import { beforeEach, expect, it, vi } from "vitest";
import { conversation } from "../../tests/fixtures";
import type { StoredMessage } from "@/bindings";
import { forgetTemporaryChat } from "./temporary-lifecycle";
const { loadBranchPage } = vi.hoisted(() => ({ loadBranchPage: vi.fn() }));
vi.mock("@/lib/tauri", () => ({ api: { loadBranchPage } }));
import {
  loadPagedHistory,
  earlierHistory,
  canonicalParent,
  historyPages,
  rememberDisplayedBoundary,
} from "./paged-history";
const message = (id: string, parentId: string | null): StoredMessage => ({
  id,
  parentId,
  conversationId: "conv1",
  role: "user",
  parts: [{ type: "text", text: id }],
  status: "complete",
  stopReason: null,
  provider: null,
  model: null,
  usage: null,
  error: null,
  createdAt: 1,
});
const page = (ids: string[], nextCursor: string | null) => ({
  conversation: conversation(),
  messages: ids.map((id, i) => message(id, i === 0 ? nextCursor : ids[i - 1]!)),
  headId: "new",
  nextCursor,
  branches: [{ id: "new", createdAt: 1 }],
});
beforeEach(() => {
  historyPages.set({});
  loadBranchPage.mockReset();
});
it("discards a late temporary page after close and removes its cached boundary", async () => {
  let finish!: (value: ReturnType<typeof page>) => void;
  loadBranchPage.mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const loading = loadPagedHistory("temporary-late-page");
  forgetTemporaryChat("temporary-late-page");
  finish(page(["private"], null));
  await expect(loading).rejects.toThrow("Temporary chat has closed");
  expect(historyPages.get()["temporary-late-page"]).toBeUndefined();
  expect(canonicalParent("temporary-late-page", null)).toBeNull();
});
it("loads only a page and preserves the backend parent of an edited boundary turn", async () => {
  loadBranchPage.mockResolvedValue(page(["old", "new"], "hidden"));
  const loaded = await loadPagedHistory("conv1");
  expect(loaded.messages).toHaveLength(2);
  expect(canonicalParent("conv1", null)).toBe("hidden");
  expect(canonicalParent("conv1", "old")).toBe("old");
  expect(loadBranchPage).toHaveBeenCalledTimes(1);
});
it("loads earlier IDs without duplication and reconciles only the previously visible span", async () => {
  loadBranchPage
    .mockResolvedValueOnce(page(["old", "new"], "hidden"))
    .mockResolvedValueOnce(page(["root", "hidden"], null));
  await loadPagedHistory("conv1");
  expect((await earlierHistory("conv1")).messages.map((m) => m.id)).toEqual([
    "root",
    "hidden",
    "old",
    "new",
  ]);
  expect(canonicalParent("conv1", null)).toBeNull();
  loadBranchPage
    .mockResolvedValueOnce(page(["old", "new"], "hidden"))
    .mockResolvedValueOnce(page(["root", "hidden"], null));
  expect((await loadPagedHistory("conv1")).messages.map((m) => m.id)).toEqual([
    "root",
    "hidden",
    "old",
    "new",
  ]);
  expect(loadBranchPage).toHaveBeenCalledTimes(4);
});
it("keeps the displayed boundary while a background reload has fetched a newer page", async () => {
  rememberDisplayedBoundary(page(["displayed"], "displayed-parent"));
  loadBranchPage.mockResolvedValue(page(["new"], "newer-parent"));
  await loadPagedHistory("conv1");
  expect(canonicalParent("conv1", null)).toBe("displayed-parent");
  rememberDisplayedBoundary(page(["new"], "newer-parent"));
  expect(canonicalParent("conv1", null)).toBe("newer-parent");
});
it("reconciles overlapping initial and shared loads without rejecting history initialization", async () => {
  let first!: (value: ReturnType<typeof page>) => void;
  loadBranchPage
    .mockReturnValueOnce(
      new Promise((resolve) => {
        first = resolve;
      }),
    )
    .mockResolvedValueOnce(page(["latest"], null));
  const initial = loadPagedHistory("overlap");
  await loadPagedHistory("overlap");
  first(page(["stale"], null));
  await expect(initial).resolves.toMatchObject({ messages: [{ id: "latest" }] });
});

it("rebases loading earlier onto an overlapping authoritative branch refresh", async () => {
  const a = { ...page(["A"], "older-A"), headId: "A" };
  const b = { ...page(["B"], "older-B"), headId: "B" };
  historyPages.set({ "branch-race": a });
  let finishRefresh!: (value: ReturnType<typeof page>) => void;
  loadBranchPage
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
    )
    .mockImplementation((_id: string, head: string) =>
      Promise.resolve({ ...page([`older-${head}`], null), headId: head }),
    );
  const refresh = loadPagedHistory("branch-race");
  const earlier = earlierHistory("branch-race");
  finishRefresh(b);
  expect((await refresh).headId).toBe("B");
  const result = await earlier;
  expect(result.headId).toBe("B");
  expect(result.messages.map((m) => m.id)).toEqual(["older-B", "B"]);
  expect(historyPages.get()["branch-race"]).toBe(result);
  expect(loadBranchPage).not.toHaveBeenCalledWith("branch-race", "A", "older-A");
});

it("preserves a newly completed same-head answer when loading earlier overlaps its refresh", async () => {
  const a = { ...page(["answer"], "older"), headId: "answer" };
  historyPages.set({ "answer-race": a });
  let finishRefresh!: (value: ReturnType<typeof page>) => void;
  loadBranchPage
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
    )
    .mockResolvedValue({ ...page(["root"], null), headId: "answer" });
  const refresh = loadPagedHistory("answer-race");
  const earlier = earlierHistory("answer-race");
  finishRefresh({
    ...a,
    messages: [{ ...a.messages[0]!, parts: [{ type: "text", text: "completed answer" }] }],
  });
  await refresh;
  const result = await earlier;
  expect(result.messages.at(-1)?.parts).toEqual([{ type: "text", text: "completed answer" }]);
  expect(historyPages.get()["answer-race"]?.messages.at(-1)?.parts).toEqual([
    { type: "text", text: "completed answer" },
  ]);
});

it("retries loading earlier from cached history after a transient refresh failure", async () => {
  loadBranchPage
    .mockResolvedValueOnce(page(["A"], "older-A"))
    .mockRejectedValueOnce(new Error("transient refresh failure"))
    .mockResolvedValueOnce(page(["older-A"], null));
  await loadPagedHistory("recovered");
  await expect(loadPagedHistory("recovered")).rejects.toThrow("transient refresh failure");
  const recovered = await earlierHistory("recovered");
  expect(recovered.messages.map((m) => m.id)).toEqual(["older-A", "A"]);
  expect(loadBranchPage).toHaveBeenCalledTimes(3);
  expect(historyPages.get()["recovered"]).toBe(recovered);
});

it("waits for a newer authoritative refresh when the stale load being awaited fails", async () => {
  loadBranchPage.mockResolvedValueOnce({ ...page(["A"], "older-A"), headId: "A" });
  await loadPagedHistory("stale-failure");
  let failStale!: (error: Error) => void;
  let finishNew!: (value: ReturnType<typeof page>) => void;
  loadBranchPage
    .mockReturnValueOnce(
      new Promise((_resolve, reject) => {
        failStale = reject;
      }),
    )
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finishNew = resolve;
      }),
    )
    .mockImplementation((_id: string, head: string) =>
      Promise.resolve({ ...page([`older-${head}`], null), headId: head }),
    );
  const stale = loadPagedHistory("stale-failure");
  const staleFailure = expect(stale).rejects.toThrow("stale failed");
  const earlier = earlierHistory("stale-failure");
  const newer = loadPagedHistory("stale-failure");
  failStale(new Error("stale failed"));
  await staleFailure;
  expect(loadBranchPage).toHaveBeenCalledTimes(3);
  finishNew({ ...page(["B"], "older-B"), headId: "B" });
  await newer;
  const result = await earlier;
  expect(result.headId).toBe("B");
  expect(result.messages.map((m) => m.id)).toEqual(["older-B", "B"]);
  expect(loadBranchPage).not.toHaveBeenCalledWith("stale-failure", "A", "older-A");
});
