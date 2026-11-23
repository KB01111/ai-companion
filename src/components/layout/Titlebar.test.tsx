import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type * as WindowState from "@/features/window-controls/window-state";
const h = vi.hoisted(() => ({
  role: "main",
  minimize: vi.fn(),
  maximize: vi.fn(),
  restore: vi.fn(),
  hide: vi.fn(),
  showMain: vi.fn(),
  settings: vi.fn(),
  pin: vi.fn(),
  snap: vi.fn(),
  notify: vi.fn(),
}));
vi.mock("@/features/window-controls/window-role", () => ({ windowRole: () => h.role }));
vi.mock("@/features/window-controls/window-state", async (importOriginal) => {
  const actual = await importOriginal<typeof WindowState>();
  return {
    ...actual,
    minimizeMain: h.minimize,
    maximizeMain: h.maximize,
    restoreMain: h.restore,
    hideCurrentWindow: h.hide,
    toggleAlwaysOnTop: h.pin,
    openSettings: h.settings,
    snapMain: h.snap,
  };
});
vi.mock("@/lib/tauri", () => ({
  api: { showMain: h.showMain },
  hasNativeBackend: () => false,
  errorMessage: String,
}));
vi.mock("@/features/notices/notice-store", () => ({ notify: h.notify }));
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { agentActivityStore, agentVisualStore } from "@/graphics/agent-state";
import {
  CompanionHeader,
  PresenceCore,
  type CompanionPresenceState,
  type PresenceCoreProps,
} from "./CompanionHeader";
import { Titlebar } from "./Titlebar";
beforeEach(() => {
  h.role = "main";
  settingsStore.set(DEFAULT_SETTINGS);
  agentVisualStore.set("idle");
  agentActivityStore.set("none");
  h.notify.mockReset();
  for (const fn of [
    h.minimize,
    h.maximize,
    h.restore,
    h.hide,
    h.showMain,
    h.settings,
    h.pin,
    h.snap,
  ])
    fn.mockReset().mockResolvedValue(undefined);
});
afterEach(() => vi.restoreAllMocks());
it("uses shared maximize state for the restore action and preserves the full conversation title", () => {
  const props = {
    title: "A long conversation title",
    onToggleHistory: vi.fn(),
    onNewConversation: vi.fn(),
  };
  const { rerender } = render(<Titlebar {...props} maximized />);
  fireEvent.click(screen.getByRole("button", { name: "Restore" }));
  expect(h.restore).toHaveBeenCalledOnce();
  expect(screen.getByTitle(props.title)).toHaveAttribute("data-tauri-drag-region");
  rerender(<Titlebar {...props} maximized={false} navigationOpen />);
  expect(screen.getByRole("button", { name: "Maximize" })).toBeInTheDocument();
  const navigation = screen.getByRole("button", { name: "Conversations" });
  expect(navigation).toHaveAttribute("aria-expanded", "true");
  expect(navigation).toHaveClass("no-drag");
  fireEvent.click(navigation);
  expect(props.onToggleHistory).toHaveBeenCalledOnce();
});

it("keeps companion navigation, pin feedback, settings and tray hiding accessible", () => {
  h.role = "companion";
  const props = { title: "Quick chat", onToggleHistory: vi.fn(), onNewConversation: vi.fn() };
  const { rerender } = render(<Titlebar {...props} navigationOpen={false} />);
  fireEvent.click(screen.getByRole("button", { name: "Conversations" }));
  fireEvent.click(screen.getByRole("button", { name: "New conversation" }));
  expect(props.onToggleHistory).toHaveBeenCalledOnce();
  expect(props.onNewConversation).toHaveBeenCalledOnce();
  const pin = screen.getByRole("button", { name: "Keep on top" });
  expect(pin).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(pin);
  expect(h.pin).toHaveBeenCalledOnce();
  settingsStore.set({ ...DEFAULT_SETTINGS, alwaysOnTop: true });
  rerender(<Titlebar {...props} navigationOpen />);
  expect(screen.getByRole("button", { name: "Unpin from top" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  fireEvent.click(screen.getByRole("button", { name: "Settings" }));
  fireEvent.click(screen.getByRole("button", { name: "Hide (keeps running in the tray)" }));
  expect(h.settings).toHaveBeenCalledOnce();
  expect(h.hide).toHaveBeenCalledOnce();
});

it.each(["main", "companion"])(
  "reports a failed window action in %s without losing controls",
  async (role) => {
    h.role = role;
    h.hide.mockRejectedValueOnce(new Error("Window action failed"));
    render(<Titlebar title="Draft" onToggleHistory={() => {}} onNewConversation={() => {}} />);
    fireEvent.click(
      screen.getByRole("button", {
        name: role === "main" ? "Close window" : "Hide (keeps running in the tray)",
      }),
    );
    await waitFor(() =>
      expect(h.notify).toHaveBeenCalledWith("error", "Error: Window action failed"),
    );
    expect(screen.getByRole("banner")).toBeInTheDocument();
  },
);
it("gives main real window controls without companion mode or pin controls", () => {
  render(<Titlebar title="My chat" onToggleHistory={() => {}} onNewConversation={() => {}} />);
  expect(screen.getByRole("banner")).toHaveAttribute("data-tauri-drag-region");
  // The mark is a vector on a CSS tile, not the 1024px icon PNG scaled down to 28px.
  expect(screen.getByRole("banner").querySelector("img")).toBeNull();
  expect(screen.getByRole("banner").querySelector(".logo-tile .helios-logo")).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(h.settings).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "Minimize" }));
  fireEvent.click(screen.getByRole("button", { name: "Maximize" }));
  fireEvent.click(screen.getByRole("button", { name: "Close window" }));
  expect(h.minimize).toHaveBeenCalledOnce();
  expect(h.maximize).toHaveBeenCalledOnce();
  expect(h.hide).toHaveBeenCalledOnce();
  // The snap flyout never opens by itself when the caption buttons are just used.
  expect(screen.queryByRole("group", { name: "Halves" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Keep on top" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Chat panel" })).not.toBeInTheDocument();
});

it("shows the six snap zones after resting on the maximize button and snaps through them", async () => {
  render(<Titlebar title="My chat" onToggleHistory={() => {}} onNewConversation={() => {}} />);
  const maximize = screen.getByRole("button", { name: "Maximize" });
  expect(maximize).toHaveAttribute("aria-haspopup", "dialog");
  fireEvent.mouseEnter(maximize);
  await screen.findByRole("group", { name: "Halves" });
  for (const zone of [
    "Snap left",
    "Snap right",
    "Snap to top-left corner",
    "Snap to top-right corner",
    "Snap to bottom-left corner",
    "Snap to bottom-right corner",
  ]) {
    expect(screen.getByRole("button", { name: zone })).toBeInTheDocument();
  }
  expect(maximize).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(screen.getByRole("button", { name: "Snap to bottom-right corner" }));
  await waitFor(() => expect(h.snap).toHaveBeenCalledWith("snapBottomRight"));
  await waitFor(() =>
    expect(screen.queryByRole("group", { name: "Halves" })).not.toBeInTheDocument(),
  );
  // Snapping is not maximizing.
  expect(h.maximize).not.toHaveBeenCalled();
});

it("closes the snap flyout with Escape and keeps the button itself for maximizing", async () => {
  render(<Titlebar title="My chat" onToggleHistory={() => {}} onNewConversation={() => {}} />);
  const maximize = screen.getByRole("button", { name: "Maximize" });
  fireEvent.mouseEnter(maximize);
  await screen.findByRole("group", { name: "Halves" });
  fireEvent.keyDown(document.body, { key: "Escape" });
  await waitFor(() =>
    expect(screen.queryByRole("group", { name: "Halves" })).not.toBeInTheDocument(),
  );
  fireEvent.click(maximize);
  expect(h.maximize).toHaveBeenCalledOnce();
  expect(h.snap).not.toHaveBeenCalled();
});
it("opens a persisted companion conversation in main, leaving an unpersisted draft alone", () => {
  h.role = "companion";
  const props = { title: "Quick chat", onToggleHistory: () => {}, onNewConversation: () => {} };
  const { rerender } = render(<Titlebar {...props} conversationId="saved-chat" />);
  fireEvent.click(screen.getByRole("button", { name: "Open in app" }));
  expect(h.showMain).toHaveBeenLastCalledWith({ target: "conversation", id: "saved-chat" });
  expect(screen.queryByRole("button", { name: "Minimize" })).not.toBeInTheDocument();
  expect(screen.getByRole("banner").querySelector(".logo-tile .helios-logo")).not.toBeNull();
  rerender(<Titlebar {...props} />);
  fireEvent.click(screen.getByRole("button", { name: "Open in app" }));
  expect(h.showMain).toHaveBeenLastCalledWith(null);
});

it("maps real-time agent, voice, and memory states to presence states in CompanionHeader", () => {
  const baseProps = {
    title: "Live session",
    onToggleHistory: () => {},
    onNewConversation: () => {},
  };
  const { container, rerender } = render(<CompanionHeader {...baseProps} />);
  const pill = container.querySelector('[data-slot="companion-presence"]')!;
  expect(pill).toHaveAttribute("data-presence-state", "idle");
  expect(pill).toHaveTextContent("Idle");

  rerender(<CompanionHeader {...baseProps} listening />);
  expect(pill).toHaveAttribute("data-presence-state", "listening");
  expect(pill).toHaveTextContent("Listening");

  rerender(<CompanionHeader {...baseProps} />);
  act(() => agentVisualStore.set("thinking"));
  expect(pill).toHaveAttribute("data-presence-state", "thinking");
  expect(pill).toHaveTextContent("Thinking");

  act(() => {
    agentVisualStore.set("tool");
    agentActivityStore.set("scan");
  });
  expect(pill).toHaveAttribute("data-presence-state", "memory-sync");
  expect(pill).toHaveTextContent("Memory Sync");
  expect(pill).toHaveAttribute("data-presence-detail", "Scanning memory & files");

  act(() => agentVisualStore.set("streaming"));
  expect(pill).toHaveAttribute("data-presence-state", "responding");
  expect(pill).toHaveTextContent("Responding");

  act(() => agentVisualStore.set("awaiting-approval"));
  expect(pill).toHaveAttribute("data-presence-state", "awaiting-approval");
  expect(pill).toHaveTextContent("Awaiting Approval");

  act(() => agentVisualStore.set("error"));
  expect(pill).toHaveAttribute("data-presence-state", "error");
  expect(pill).toHaveTextContent("Error");
});

it("respects prefers-reduced-motion in PresenceCore", () => {
  vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
  const state: CompanionPresenceState = "responding";
  const coreProps: PresenceCoreProps = { presence: state, compact: true };
  const { container } = render(<PresenceCore {...coreProps} />);
  const pill = container.querySelector('[data-slot="companion-presence"]')!;
  const halo = container.querySelector('[data-slot="presence-halo"]')!;
  expect(pill).toHaveAttribute("data-reduced-motion", "true");
  expect(pill).toHaveAttribute("data-presence-state", "responding");
  expect(halo).toHaveClass("opacity-0");
});
