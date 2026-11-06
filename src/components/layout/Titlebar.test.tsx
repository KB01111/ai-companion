import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  role: "main",
  minimize: vi.fn(),
  maximize: vi.fn(),
  restore: vi.fn(),
  hide: vi.fn(),
  showMain: vi.fn(),
  settings: vi.fn(),
  pin: vi.fn(),
}));
vi.mock("@/features/window-controls/window-role", () => ({ windowRole: () => h.role }));
vi.mock("@/features/window-controls/window-state", () => ({
  minimizeMain: h.minimize,
  maximizeMain: h.maximize,
  restoreMain: h.restore,
  hideCurrentWindow: h.hide,
  toggleAlwaysOnTop: h.pin,
  openSettings: h.settings,
}));
vi.mock("@/lib/tauri", () => ({
  api: { showMain: h.showMain },
  hasNativeBackend: () => false,
  errorMessage: String,
}));
import { Titlebar } from "./Titlebar";
beforeEach(() => {
  h.role = "main";
  for (const fn of [h.minimize, h.maximize, h.restore, h.hide, h.showMain, h.settings, h.pin])
    fn.mockReset().mockResolvedValue(undefined);
});
it("gives main real window controls without companion mode or pin controls", () => {
  render(<Titlebar title="My chat" onToggleHistory={() => {}} onNewConversation={() => {}} />);
  expect(screen.getByRole("banner")).toHaveAttribute("data-tauri-drag-region");
  // The mark is a vector on a CSS tile, not the 1024px icon PNG scaled down to 28px.
  expect(screen.getByRole("banner").querySelector("img")).toBeNull();
  expect(screen.getByRole("banner").querySelector(".logo-tile svg.helios-logo")).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(h.settings).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "Minimize" }));
  fireEvent.click(screen.getByRole("button", { name: "Maximize" }));
  fireEvent.click(screen.getByRole("button", { name: "Close window" }));
  expect(h.minimize).toHaveBeenCalledOnce();
  expect(h.maximize).toHaveBeenCalledOnce();
  expect(h.hide).toHaveBeenCalledOnce();
  expect(screen.queryByRole("button", { name: "Keep on top" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Chat panel" })).not.toBeInTheDocument();
});
it("opens a persisted companion conversation in main, leaving an unpersisted draft alone", () => {
  h.role = "companion";
  const props = { title: "Quick chat", onToggleHistory: () => {}, onNewConversation: () => {} };
  const { rerender } = render(<Titlebar {...props} conversationId="saved-chat" />);
  fireEvent.click(screen.getByRole("button", { name: "Open in app" }));
  expect(h.showMain).toHaveBeenLastCalledWith({ target: "conversation", id: "saved-chat" });
  expect(screen.queryByRole("button", { name: "Minimize" })).not.toBeInTheDocument();
  expect(screen.getByRole("banner").querySelector(".logo-tile svg.helios-logo")).not.toBeNull();
  rerender(<Titlebar {...props} />);
  fireEvent.click(screen.getByRole("button", { name: "Open in app" }));
  expect(h.showMain).toHaveBeenLastCalledWith(null);
});
