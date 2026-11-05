import { beforeEach, expect, it, vi } from "vitest";
import { createAssetAdapter, assetAttachment } from "./asset-attachments";
const api = vi.hoisted(() => ({ importAssetBytes: vi.fn() }));
vi.mock("@/lib/tauri", () => ({ api }));
const asset = {
  id: "a",
  conversationId: "c",
  projectId: null,
  sha256: "hash",
  mime: "text/plain",
  size: 4,
  filename: "n.txt",
  provenance: "user",
};
beforeEach(() => api.importAssetBytes.mockReset().mockResolvedValue(asset));
it("checks the drop cap before reading bytes or creating a conversation", async () => {
  const owner = vi.fn().mockResolvedValue("c");
  const adapter = createAssetAdapter(owner);
  const file = new File([new Uint8Array(4 * 1024 * 1024 + 1)], "large.txt");
  await expect(adapter.add({ file })).rejects.toThrow("4 MiB");
  expect(owner).not.toHaveBeenCalled();
  expect(api.importAssetBytes).not.toHaveBeenCalled();
});
it("returns only backend-owned reference content for sending and reopening attachments", async () => {
  const file = new File(["note"], "n.txt");
  Object.defineProperty(file, "arrayBuffer", {
    value: async () => new TextEncoder().encode("note").buffer,
  });
  const adapter = createAssetAdapter(async () => "c");
  const pending = await adapter.add({ file });
  expect(api.importAssetBytes).toHaveBeenCalledWith("c", "n.txt", [110, 111, 116, 101]);
  if (Symbol.asyncIterator in pending) throw new Error("Unexpected streaming adapter");
  expect((await adapter.send(pending)).content).toEqual(assetAttachment(asset).content);
});
it("queues multiple drops to preserve same-chat capability admission", async () => {
  let release!: (value: typeof asset) => void;
  api.importAssetBytes.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  const adapter = createAssetAdapter(async () => "c");
  const file = new File(["note"], "n.txt");
  Object.defineProperty(file, "arrayBuffer", {
    value: async () => new TextEncoder().encode("note").buffer,
  });
  const first = adapter.add({ file });
  const second = adapter.add({ file });
  await new Promise((resolve) => setTimeout(resolve, 0));
  const simultaneous = api.importAssetBytes.mock.calls.length;
  release(asset);
  await Promise.all([first, second]);
  expect(simultaneous).toBe(1);
  expect(api.importAssetBytes).toHaveBeenCalledTimes(2);
});
