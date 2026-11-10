import { afterEach, expect, it, vi } from "vitest";
import { inspectLegacyPi } from "./legacy-pi";

const stores = {
  meta: "key",
  record_ids: "id",
  conversations: "id",
  entries: "id",
  tasks: "id",
  submissions: "id",
  documents: "id",
  document_revisions: ["documentId", "seq"],
};
type Rows = Partial<Record<keyof typeof stores, unknown[]>>;
function fixture(
  rows: Rows = {},
  options: { missing?: boolean; version?: number; upgrade?: boolean; unknown?: boolean } = {},
) {
  const modes: string[] = [];
  let scanned = 0;
  const close = vi.fn();
  const upgradeAbort = vi.fn();
  const names = Object.keys(stores).filter((name) => !options.unknown || name !== "entries");
  const database = {
    version: options.version ?? 1,
    objectStoreNames: Object.assign(names, { contains: (name: string) => names.includes(name) }),
    close,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    transaction: vi.fn((_names: unknown, mode: string) => {
      modes.push(mode);
      if (mode !== "readonly") throw new Error("Writes forbidden in inspection");
      let pending = 0;
      let generation = 0;
      let aborted = false;
      const transaction = Object.assign(new EventTarget(), {
        abort: vi.fn(() => {
          aborted = true;
          transaction.dispatchEvent(new Event("abort"));
        }),
        error: null,
        objectStore: (name: keyof typeof stores) => ({
          keyPath: stores[name],
          openCursor: () => {
            pending++;
            generation++;
            const request: EventTarget & { result: unknown; error: null } = Object.assign(
              new EventTarget(),
              {
                result: null,
                error: null,
              },
            );
            let index = 0;
            const next = () =>
              queueMicrotask(() => {
                if (aborted) return;
                const value = rows[name]?.[index++];
                if (value !== undefined) {
                  scanned++;
                  request.result = { value, continue: next };
                } else {
                  request.result = null;
                  pending--;
                }
                request.dispatchEvent(new Event("success"));
                if (!pending) {
                  const current = generation;
                  setTimeout(() => {
                    if (!aborted && pending === 0 && current === generation)
                      transaction.dispatchEvent(new Event("complete"));
                  }, 0);
                }
              });
            next();
            return request;
          },
        }),
      });
      return transaction;
    }),
  };
  const factory = {
    databases: vi.fn(async () =>
      options.missing ? [] : [{ name: "helios-pi-durable", version: options.version ?? 1 }],
    ),
    open: vi.fn(() => {
      const request = Object.assign(new EventTarget(), {
        result: database,
        error: null,
        transaction: { abort: upgradeAbort },
      });
      queueMicrotask(() =>
        request.dispatchEvent(new Event(options.upgrade ? "upgradeneeded" : "success")),
      );
      return request;
    }),
    deleteDatabase: vi.fn(() => {
      throw new Error("Deletion forbidden");
    }),
  };
  return {
    factory: factory as unknown as IDBFactory,
    database,
    modes,
    close,
    upgradeAbort,
    scanned: () => scanned,
  };
}
function entry(id: number, owner: number, kind: string, data: unknown) {
  return { id, conversationId: owner, record: { id, conversationId: owner, kind, data } };
}
const run = (id: number, owner: number, conversationId: string) =>
  entry(id, owner, "helios.run", { request: { conversationId, runId: `run-${id}` } });
function document(id: number, owner: number, kind: string, scopeKind = "conversation") {
  const scope =
    scopeKind === "task"
      ? { kind: "task", taskId: owner }
      : { kind: scopeKind, conversationId: owner };
  return {
    id,
    kind,
    scopeKind,
    ownerId: owner,
    record: { id, kind, scope, history: "latest", createdAt: 1 },
  };
}

afterEach(() => vi.useRealTimers());
it("does not open or create a missing database", async () => {
  const f = fixture({}, { missing: true });
  expect((await inspectLegacyPi("chat", { indexedDB: f.factory })).status).toBe("missing");
  expect(f.factory.open).not.toHaveBeenCalled();
  expect(f.factory.deleteDatabase).not.toHaveBeenCalled();
});
it("reads real row.record ownership and labels provider identities separately from results", async () => {
  const f = fixture({
    entries: [
      run(10, 2, "chat"),
      entry(11, 2, "pi.output", { text: "OWN_RESULT" }),
      run(12, 3, "other"),
      entry(13, 3, "pi.output", { text: "FOREIGN_RESULT" }),
    ],
    conversations: [
      { id: 2, record: { id: 2 } },
      { id: 3, record: { id: 3, secret: "FOREIGN_CONVERSATION" } },
    ],
    tasks: [
      {
        id: 20,
        conversationId: 2,
        record: { id: 20, conversationId: 2, kind: "pi.generation", state: { status: "running" } },
      },
    ],
    documents: [
      document(30, 2, "pi.provider"),
      document(31, 2, "custom.result"),
      document(32, 3, "pi.agent"),
      document(33, 20, "task.result", "task"),
      document(34, 0, "global.secret", "session"),
    ],
    document_revisions: [
      { documentId: 30, seq: 1, kind: "base", version: 1, content: { sessionId: "OWN_SESSION" } },
      { documentId: 31, seq: 2, kind: "delta", version: 7, content: [{ result: "OWN_RAW_DELTA" }] },
      { documentId: 32, seq: 3, kind: "base", version: 1, content: { secret: "FOREIGN_DOCUMENT" } },
      { documentId: 33, seq: 4, kind: "base", version: 2, content: { result: "OWN_TASK_RESULT" } },
      { documentId: 34, seq: 5, kind: "base", version: 1, content: { secret: "GLOBAL_SECRET" } },
    ],
  });
  const result = await inspectLegacyPi("chat", { indexedDB: f.factory });
  const shown = JSON.stringify(result);
  expect(result.status).toBe("ready");
  expect(shown).toContain("OWN_RESULT");
  expect(shown).toContain("OWN_SESSION");
  expect(shown).toContain("OWN_RAW_DELTA");
  expect(shown).toContain("OWN_TASK_RESULT");
  expect(shown).not.toMatch(/FOREIGN_|GLOBAL_SECRET/);
  expect(result.records.find((record) => record.raw.includes("OWN_SESSION"))?.label).toMatch(
    /provider.*identity.*not a response/i,
  );
  expect(result.records.find((record) => record.raw.includes("OWN_RAW_DELTA"))?.label).toMatch(
    /raw.*delta/i,
  );
  expect(f.modes).toEqual(["readonly"]);
  expect(f.close).toHaveBeenCalledOnce();
});
it("never inherits another chat through numeric parents or an ambiguous run mapping", async () => {
  const f = fixture({
    entries: [
      run(1, 2, "chat"),
      run(2, 2, "other"),
      entry(3, 2, "output", { text: "AMBIGUOUS" }),
      run(4, 3, "chat-other"),
    ],
    conversations: [{ id: 2, record: { id: 2, parent: { conversationId: 3 } } }],
  });
  const result = await inspectLegacyPi("chat", { indexedDB: f.factory });
  expect(result.records).toEqual([]);
  expect(JSON.stringify(result)).not.toContain("AMBIGUOUS");
});
it("rejects unknown database versions and schemas without upgrading", async () => {
  for (const options of [{ version: 2 }, { unknown: true }]) {
    const f = fixture({}, options);
    expect((await inspectLegacyPi("chat", { indexedDB: f.factory })).status).toBe("unsupported");
    expect(f.upgradeAbort).not.toHaveBeenCalled();
    expect(f.factory.deleteDatabase).not.toHaveBeenCalled();
  }
});
it("aborts an upgrade race instead of initializing a vanished database", async () => {
  const f = fixture({}, { upgrade: true });
  expect((await inspectLegacyPi("chat", { indexedDB: f.factory })).status).not.toBe("ready");
  expect(f.upgradeAbort).toHaveBeenCalledOnce();
  expect(f.database.transaction).not.toHaveBeenCalled();
});
it("bounds scans before accepting incomplete ownership evidence", async () => {
  const f = fixture({
    entries: Array.from({ length: 10001 }, (_, index) => run(index + 1, 2, "chat")),
  });
  const result = await inspectLegacyPi("chat", { indexedDB: f.factory });
  expect(result.status).toBe("limited");
  expect(result.records).toEqual([]);
  expect(f.scanned()).toBeLessThan(10001);
  expect(f.close).toHaveBeenCalledOnce();
});
it("bounds raw output, nested values and cycles without executing document data", async () => {
  const cycle: Record<string, unknown> = {};
  cycle.self = cycle;
  const f = fixture({
    entries: [
      run(1, 2, "chat"),
      ...Array.from({ length: 100 }, (_, index) =>
        entry(index + 2, 2, "output", { text: "x".repeat(100000), cycle }),
      ),
    ],
  });
  const result = await inspectLegacyPi("chat", { indexedDB: f.factory });
  expect(result.status).toBe("ready");
  expect(result.truncated).toBe(true);
  expect(JSON.stringify(result).length).toBeLessThan(80000);
  expect(f.scanned()).toBeLessThan(1000);
});
it("does not open when enumeration is unavailable or cancellation has already happened", async () => {
  const f = fixture();
  const controller = new AbortController();
  controller.abort();
  expect(
    (await inspectLegacyPi("chat", { indexedDB: f.factory, signal: controller.signal })).status,
  ).not.toBe("ready");
  expect(f.factory.open).not.toHaveBeenCalled();
  const unavailable = { open: vi.fn() } as unknown as IDBFactory;
  expect((await inspectLegacyPi("chat", { indexedDB: unavailable })).status).toBe("unavailable");
  expect(unavailable.open).not.toHaveBeenCalled();
});
it("bounds a stalled database enumeration", async () => {
  vi.useFakeTimers();
  const f = fixture();
  vi.spyOn(f.factory, "databases").mockImplementation(() => new Promise(() => {}));
  const pending = inspectLegacyPi("chat", { indexedDB: f.factory });
  await vi.advanceTimersByTimeAsync(6000);
  expect((await pending).status).toBe("unavailable");
  expect(f.factory.open).not.toHaveBeenCalled();
});
