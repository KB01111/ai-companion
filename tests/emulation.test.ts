/// <reference types="@wdio/globals/types" />
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@wdio/globals", () => ({
  browser: { capabilities: { "ms:edgeOptions": { debuggerAddress: "127.0.0.1:1234" } } },
}));
import { closeEmulation, viewport } from "../e2e/emulation";

afterEach(() => {
  closeEmulation();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it.each(["rejects", "times out"])(
  "closes an untracked debugger socket when identification %s",
  async (failure) => {
    vi.useFakeTimers();
    const close = vi.fn();
    class Socket extends EventTarget {
      onopen?: () => void;
      close = close;
      constructor() {
        super();
        void Promise.resolve().then(() => this.onopen?.());
      }
      send(raw: string) {
        if (failure === "rejects") {
          const { id } = JSON.parse(raw);
          this.dispatchEvent(
            new MessageEvent("message", { data: JSON.stringify({ id, error: {} }) }),
          );
        }
      }
    }
    vi.stubGlobal("WebSocket", Socket);
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        json: async () => [{ type: "page", webSocketDebuggerUrl: "ws://127.0.0.1:1234/page" }],
      }),
    );
    const result = expect(viewport("main", 800, 600)).rejects.toThrow(/Owned debugger/);
    await vi.runAllTimersAsync();
    await result;
    expect(close).toHaveBeenCalledTimes(1);
  },
);
