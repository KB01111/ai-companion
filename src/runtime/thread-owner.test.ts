import { describe, expect, it, vi } from "vitest";

import { resolveThreadOwner } from "./thread-owner";

describe("resolveThreadOwner", () => {
  it("returns the caller-supplied id without touching threadListItem", async () => {
    const threadListItem = vi.fn();
    await expect(resolveThreadOwner({ threadListItem }, "conv-known")).resolves.toBe("conv-known");
    expect(threadListItem).not.toHaveBeenCalled();
  });

  it("returns an existing remoteId without calling initialize", async () => {
    const initialize = vi.fn();
    const aui = {
      threadListItem: () => ({
        getState: () => ({ remoteId: "conv-existing" }),
        initialize,
      }),
    };
    await expect(resolveThreadOwner(aui)).resolves.toBe("conv-existing");
    expect(initialize).not.toHaveBeenCalled();
  });

  it("initializes an unsaved thread when remoteId is absent", async () => {
    const initialize = vi.fn().mockResolvedValue({ remoteId: "conv-new" });
    const aui = {
      threadListItem: () => ({
        getState: () => ({ remoteId: undefined }),
        initialize,
      }),
    };
    await expect(resolveThreadOwner(aui)).resolves.toBe("conv-new");
    expect(initialize).toHaveBeenCalledTimes(1);
  });

  it("works when a test double omits getState", async () => {
    const initialize = vi.fn().mockResolvedValue({ remoteId: "conv-init" });
    const aui = { threadListItem: () => ({ initialize }) };
    await expect(resolveThreadOwner(aui)).resolves.toBe("conv-init");
    expect(initialize).toHaveBeenCalledTimes(1);
  });
});
