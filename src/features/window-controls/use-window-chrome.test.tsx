import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  native: true,
  isMaximized: vi.fn(),
  onResized: vi.fn(),
  unlisten: vi.fn(),
  resized: () => {},
}));
vi.mock("@/lib/tauri", () => ({ hasNativeBackend: () => h.native }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ isMaximized: h.isMaximized, onResized: h.onResized }),
}));
import { useWindowChrome } from "./use-window-chrome";

beforeEach(() => {
  h.native = true;
  h.unlisten.mockReset();
  h.isMaximized.mockReset().mockResolvedValue(false);
  h.onResized.mockReset().mockImplementation((callback: () => void) => {
    h.resized = callback;
    return Promise.resolve(h.unlisten);
  });
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});

it("reads native maximize state and follows maximize and restore resize events", async () => {
  h.isMaximized.mockResolvedValue(true);
  const { result, unmount } = renderHook(useWindowChrome);
  await waitFor(() => expect(result.current.maximized).toBe(true));
  h.isMaximized.mockResolvedValue(false);
  await act(async () => h.resized());
  expect(result.current.maximized).toBe(false);
  unmount();
  expect(h.unlisten).toHaveBeenCalledOnce();
});

it("tracks document focus without adding native permissions and removes DOM listeners", async () => {
  h.native = false;
  const remove = vi.spyOn(window, "removeEventListener");
  const { result, unmount } = renderHook(useWindowChrome);
  expect(result.current.focused).toBe(true);
  await act(async () => {
    window.dispatchEvent(new Event("blur"));
  });
  expect(result.current.focused).toBe(false);
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
  expect(result.current.focused).toBe(true);
  expect(h.isMaximized).not.toHaveBeenCalled();
  unmount();
  expect(remove).toHaveBeenCalledWith("focus", expect.any(Function));
  expect(remove).toHaveBeenCalledWith("blur", expect.any(Function));
});

it("cleans up a native listener that resolves after unmount", async () => {
  let finish!: (unlisten: () => void) => void;
  h.onResized.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const { unmount } = renderHook(useWindowChrome);
  unmount();
  await act(async () => finish(h.unlisten));
  expect(h.unlisten).toHaveBeenCalledOnce();
});

it("ignores stale maximize queries when resize events arrive out of order", async () => {
  const { result } = renderHook(useWindowChrome);
  await act(async () => {});
  let finish!: (value: boolean) => void;
  h.isMaximized.mockImplementationOnce(
    () =>
      new Promise<boolean>((resolve) => {
        finish = resolve;
      }),
  );
  act(() => h.resized());
  h.isMaximized.mockResolvedValue(true);
  await act(async () => h.resized());
  expect(result.current.maximized).toBe(true);
  await act(async () => finish(false));
  expect(result.current.maximized).toBe(true);
});

it("keeps usable presentation defaults when native queries or listener registration fail", async () => {
  h.isMaximized.mockRejectedValue(new Error("unavailable"));
  h.onResized.mockRejectedValue(new Error("unavailable"));
  const { result, unmount } = renderHook(useWindowChrome);
  await act(async () => {});
  expect(result.current).toEqual({ focused: true, maximized: false });
  unmount();
});
