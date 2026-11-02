import { beforeEach, expect, it, vi } from "vitest";
import { conversation } from "../../tests/fixtures";
import type { StoredMessage } from "@/bindings";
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
