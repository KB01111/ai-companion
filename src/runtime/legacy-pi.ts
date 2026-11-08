/** Inspection only. Importing this module never opens storage or loads the old harness. */
export interface LegacyPiRecord {
  label: string;
  raw: string;
}
export interface LegacyPiInspection {
  status: "missing" | "ready" | "unsupported" | "limited" | "unavailable";
  records: LegacyPiRecord[];
  truncated: boolean;
  message?: string;
}
type Status = LegacyPiInspection["status"];
type Row = Record<string, unknown>;
const DATABASE = "helios-pi-durable";
// Pinned pi-durable 1.5.0 storage/indexeddb.js, database schema v1.
const SCHEMA = {
  meta: "key",
  record_ids: "id",
  conversations: "id",
  entries: "id",
  tasks: "id",
  submissions: "id",
  documents: "id",
  document_revisions: ["documentId", "seq"],
};
const MAX_SCAN = 5000;
const MAX_RECORDS = 64;
const MAX_OUTPUT = 64 * 1024;
const opening = new WeakSet<IDBFactory>();
class InspectionFailure extends Error {
  constructor(
    readonly status: Status,
    message: string,
  ) {
    super(message);
  }
}
function row(value: unknown): Row | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Row)
    : undefined;
}
const id = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value > 0;
const name = (value: unknown): value is string =>
  typeof value === "string" && value.length > 0 && value.length <= 200;
function requireActive(signal: AbortSignal) {
  if (signal.aborted)
    throw new InspectionFailure(
      "unavailable",
      "Inspection stopped. The saved database was not changed.",
    );
}
function openExisting(factory: IDBFactory, signal: AbortSignal): Promise<IDBDatabase> {
  requireActive(signal);
  if (opening.has(factory))
    throw new InspectionFailure("unavailable", "The old database is still busy. Try again later.");
  opening.add(factory);
  return new Promise((resolve, reject) => {
    let request: IDBOpenDBRequest;
    let settled = false;
    const fail = (message: string) => {
      settled = true;
      reject(new InspectionFailure("unavailable", message));
    };
    const aborted = () => fail("Inspection stopped. The saved database was not changed.");
    try {
      request = factory.open(DATABASE, 1);
    } catch {
      opening.delete(factory);
      fail("The old database could not be opened for inspection.");
      return;
    }
    signal.addEventListener("abort", aborted, { once: true });
    request.addEventListener("upgradeneeded", () => {
      // Enumeration and open are not atomic. Abort a create/upgrade race; never create stores.
      request.transaction?.abort();
      fail("The old database changed before it could be inspected. Nothing was upgraded.");
    });
    request.addEventListener("blocked", () =>
      fail("The old database is busy in another window. Try again later."),
    );
    request.addEventListener("error", () => {
      opening.delete(factory);
      signal.removeEventListener("abort", aborted);
      fail("The old database could not be opened without changing its version.");
    });
    request.addEventListener("success", () => {
      opening.delete(factory);
      signal.removeEventListener("abort", aborted);
      if (settled || signal.aborted) {
        request.result.close();
        return;
      }
      settled = true;
      resolve(request.result);
    });
  });
}
function scan(
  transaction: IDBTransaction,
  store: string,
  visit: (value: unknown) => void,
): Promise<void> {
  return new Promise((resolve, reject) => {
    let scanned = 0;
    const request = transaction.objectStore(store).openCursor();
    request.addEventListener("error", () =>
      reject(new InspectionFailure("unavailable", "A saved record could not be read.")),
    );
    request.addEventListener("success", () => {
      const cursor = request.result;
      if (!cursor) {
        resolve();
        return;
      }
      if (++scanned > MAX_SCAN) {
        reject(
          new InspectionFailure(
            "limited",
            "The database exceeds the safe scan limit. No incomplete ownership results are shown.",
          ),
        );
        return;
      }
      try {
        visit(cursor.value);
        cursor.continue();
      } catch (error) {
        reject(
          error instanceof Error
            ? error
            : new InspectionFailure("unavailable", "A saved record could not be inspected."),
        );
      }
    });
  });
}
function record(value: unknown, kind: "entry" | "task"): Row {
  const outer = row(value);
  const inner = row(outer?.record);
  if (
    !outer ||
    !inner ||
    !id(inner.id) ||
    inner.id !== outer.id ||
    !id(inner.conversationId) ||
    inner.conversationId !== outer.conversationId ||
    !name(inner.kind)
  )
    throw new InspectionFailure(
      "unsupported",
      `Unrecognized saved ${kind} schema. The database was left untouched.`,
    );
  return inner;
}
/** Bounded, inert text projection; no delta application, hydration or executable deserializer. */
function raw(value: unknown): { text: string; truncated: boolean } {
  let nodes = 0;
  let truncated = false;
  const seen = new WeakSet<object>();
  function safe(value: unknown, depth: number): unknown {
    if (++nodes > 1500 || depth > 8) {
      truncated = true;
      return "[display limit]";
    }
    if (typeof value === "string") {
      if (value.length > 2048) {
        truncated = true;
        return value.slice(0, 2048) + "… [display limit]";
      }
      return value;
    }
    if (value === null || typeof value === "boolean" || typeof value === "number") return value;
    if (typeof value !== "object") return `[${typeof value}]`;
    if (seen.has(value)) {
      truncated = true;
      return "[repeated object]";
    }
    seen.add(value);
    if (Array.isArray(value)) {
      if (value.length > 40) truncated = true;
      return value.slice(0, 40).map((item: unknown) => safe(item, depth + 1));
    }
    const fields = Object.getOwnPropertyDescriptors(value);
    const keys = Object.keys(fields);
    if (keys.length > 40) truncated = true;
    return Object.fromEntries(
      keys.slice(0, 40).map((key) => {
        const field = fields[key];
        return [
          key.slice(0, 200),
          field && "value" in field ? safe(field.value, depth + 1) : "[unreadable field]",
        ];
      }),
    );
  }
  const serialized = JSON.stringify(safe(value, 0), null, 2);
  if (serialized.length > 4096) {
    truncated = true;
    return { text: serialized.slice(0, 4096) + "\n[display limit]", truncated };
  }
  return { text: serialized, truncated };
}
async function readDatabase(
  database: IDBDatabase,
  conversationId: string,
  signal: AbortSignal,
): Promise<LegacyPiInspection> {
  const names = Object.keys(SCHEMA);
  if (
    database.version !== 1 ||
    Array.from(database.objectStoreNames).sort().join() !== names.sort().join()
  )
    throw new InspectionFailure(
      "unsupported",
      "This old database has an unknown schema. It was left untouched.",
    );
  const transaction = database.transaction(names, "readonly");
  const done = new Promise<void>((resolve, reject) => {
    transaction.addEventListener("complete", () => resolve());
    transaction.addEventListener("abort", () =>
      reject(
        new InspectionFailure(
          "unavailable",
          "Inspection stopped. The saved database was not changed.",
        ),
      ),
    );
    transaction.addEventListener("error", () =>
      reject(new InspectionFailure("unavailable", "The old database could not be read.")),
    );
  });
  void done.catch(() => {});
  const stop = () => {
    try {
      transaction.abort();
    } catch {
      /* Already complete. */
    }
  };
  signal.addEventListener("abort", stop, { once: true });
  try {
    for (const [store, keyPath] of Object.entries(SCHEMA)) {
      if (JSON.stringify(transaction.objectStore(store).keyPath) !== JSON.stringify(keyPath))
        throw new InspectionFailure(
          "unsupported",
          "This old database has unknown record keys. It was left untouched.",
        );
    }
    const links = new Map<number, string | null>();
    await scan(transaction, "entries", (value) => {
      const entry = record(value, "entry");
      if (entry.kind !== "helios.run") return;
      const owner = row(row(entry.data)?.request)?.conversationId;
      const next = name(owner) ? owner : null;
      const numeric = entry.conversationId as number;
      links.set(numeric, links.has(numeric) && links.get(numeric) !== next ? null : next);
    });
    const owned = new Set(
      [...links].filter(([, owner]) => owner === conversationId).map(([numeric]) => numeric),
    );
    if (owned.size > 128)
      throw new InspectionFailure(
        "limited",
        "Too many preserved sessions exist for one bounded inspection.",
      );
    const result: LegacyPiInspection = { status: "ready", records: [], truncated: false };
    let output = 0;
    const add = (label: string, value: unknown) => {
      if (result.records.length >= MAX_RECORDS || output >= MAX_OUTPUT) {
        result.truncated = true;
        return;
      }
      const item = raw(value);
      if (output + item.text.length + label.length > MAX_OUTPUT) {
        result.truncated = true;
        return;
      }
      output += item.text.length + label.length;
      result.truncated ||= item.truncated;
      result.records.push({ label, raw: item.text });
    };
    if (owned.size) {
      await scan(transaction, "conversations", (value) => {
        const outer = row(value);
        const saved = row(outer?.record);
        if (outer && saved && owned.has(outer.id as number) && saved.id === outer.id)
          add("Preserved conversation metadata", saved);
      });
      await scan(transaction, "entries", (value) => {
        const entry = record(value, "entry");
        if (owned.has(entry.conversationId as number))
          add(`Preserved entry: ${String(entry.kind)}`, entry);
      });
      const tasks = new Set<number>();
      await scan(transaction, "tasks", (value) => {
        const task = record(value, "task");
        if (owned.has(task.conversationId as number)) {
          tasks.add(task.id as number);
          add("Preserved task checkpoint (not resumed)", task);
        }
      });
      const documents = new Map<number, string>();
      await scan(transaction, "documents", (value) => {
        const outer = row(value);
        const saved = row(outer?.record);
        const scope = row(saved?.scope);
        if (
          !outer ||
          !saved ||
          !scope ||
          !id(saved.id) ||
          saved.id !== outer.id ||
          !name(saved.kind)
        )
          return;
        const numeric =
          scope.kind === "conversation"
            ? scope.conversationId
            : scope.kind === "task"
              ? scope.taskId
              : undefined;
        if (outer.scopeKind !== scope.kind || outer.ownerId !== numeric) return;
        const included =
          scope.kind === "conversation"
            ? owned.has(numeric as number)
            : scope.kind === "task" && tasks.has(numeric as number);
        if (included) {
          documents.set(saved.id, saved.kind);
          add(`Preserved document metadata: ${saved.kind}`, saved);
        }
      });
      await scan(transaction, "document_revisions", (value) => {
        const revision = row(value);
        const kind =
          revision && id(revision.documentId) ? documents.get(revision.documentId) : undefined;
        if (!revision || !kind) return;
        const label =
          kind === "pi.provider" && revision.kind === "base" && revision.version === 1
            ? "Provider session identity (not a response)"
            : revision.kind === "delta"
              ? `Raw document delta (not decoded): ${kind}`
              : `Raw document checkpoint: ${kind}`;
        add(label, revision);
      });
    }
    requireActive(signal);
    await done;
    return result;
  } catch (error) {
    stop();
    await done.catch(() => {});
    throw error;
  } finally {
    signal.removeEventListener("abort", stop);
  }
}

export async function inspectLegacyPi(
  conversationId: string,
  options: { indexedDB?: IDBFactory; signal?: AbortSignal } = {},
): Promise<LegacyPiInspection> {
  const controller = new AbortController();
  const abort = () => controller.abort();
  options.signal?.addEventListener("abort", abort, { once: true });
  if (options.signal?.aborted) abort();
  const timer = setTimeout(abort, 5000);
  const stopped = new Promise<never>((_, reject) => {
    const fail = () =>
      reject(
        new InspectionFailure(
          "unavailable",
          "Inspection stopped or timed out. The saved database was not changed.",
        ),
      );
    if (controller.signal.aborted) fail();
    else controller.signal.addEventListener("abort", fail, { once: true });
  });
  const inspect = async (): Promise<LegacyPiInspection> => {
    requireActive(controller.signal);
    if (
      !name(conversationId) ||
      [...conversationId].some((character) => character.charCodeAt(0) < 32)
    )
      throw new InspectionFailure(
        "unavailable",
        "Select a saved conversation before inspecting old checkpoints.",
      );
    const factory = options.indexedDB ?? globalThis.indexedDB;
    if (!factory || typeof factory.databases !== "function")
      throw new InspectionFailure(
        "unavailable",
        "This browser cannot inspect existing databases without risking creation. Nothing was opened.",
      );
    const databases = await factory.databases();
    requireActive(controller.signal);
    const existing = databases.find((database) => database.name === DATABASE);
    if (!existing) return { status: "missing", records: [], truncated: false };
    if (existing.version !== 1)
      throw new InspectionFailure(
        "unsupported",
        "This old database version cannot safely be inspected. Nothing was changed.",
      );
    const database = await openExisting(factory, controller.signal);
    database.addEventListener("versionchange", abort);
    try {
      return await readDatabase(database, conversationId, controller.signal);
    } finally {
      database.removeEventListener("versionchange", abort);
      database.close();
    }
  };
  try {
    return await Promise.race([inspect(), stopped]);
  } catch (error) {
    return {
      status: error instanceof InspectionFailure ? error.status : "unavailable",
      records: [],
      truncated: error instanceof InspectionFailure && error.status === "limited",
      message:
        error instanceof InspectionFailure
          ? error.message
          : "The old checkpoints could not be inspected. The database was left untouched.",
    };
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener("abort", abort);
  }
}
