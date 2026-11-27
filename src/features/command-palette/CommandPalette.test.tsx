import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const { api, switchToThread, role } = vi.hoisted(() => ({
  api: {
    createTemporaryChat: vi.fn(),
    exportConversation: vi.fn(),
    showCompanion: vi.fn(),
    showMain: vi.fn(),
    quitApp: vi.fn(),
    updateSettings: vi.fn(),
  },
  switchToThread: vi.fn(),
  role: vi.fn(() => "main"),
}));
vi.mock("@/lib/tauri", () => ({ api, errorMessage: (e: Error) => e.message }));
vi.mock("@/features/window-controls/window-role", () => ({ windowRole: role }));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({ threads: () => ({ switchToThread }) }),
  useAuiState: (select: (s: unknown) => unknown) =>
    select({ threadListItem: { remoteId: "current" } }),
}));

import type { ConversationSummary } from "@/bindings";
import { conversationStore } from "@/features/conversations/conversation-store";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { settingsDialogStore } from "@/features/window-controls/window-state";

import { CommandPalette, type PaletteActions } from "./CommandPalette";
import { closePalette, openPalette, paletteStore } from "./palette-store";

const conversation = (id: string, title: string, lastMessageAt: number, extra = {}) =>
  ({ id, title, lastMessageAt, createdAt: 0, archived: false, ...extra }) as ConversationSummary;

let actions: PaletteActions;
beforeEach(() => {
  // cmdk scrolls the selected item into view and measures its list; jsdom has neither.
  Element.prototype.scrollIntoView = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
  Object.values(api).forEach((fn) => fn.mockReset().mockResolvedValue(undefined));
  switchToThread.mockReset();
  role.mockReturnValue("main");
  closePalette();
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: false, section: "general" });
  conversationStore.set({
    current: conversation("current", "The open one", 50),
    old: conversation("old", "Holiday plans", 10),
    recent: conversation("recent", "Tax questions", 40),
    gone: conversation("gone", "Archived chat", 60, { archived: true }),
    "temporary-1": conversation("temporary-1", "Scratch", 70),
  });
  actions = {
    newConversation: vi.fn(),
    searchConversations: vi.fn(),
    toggleSidebar: vi.fn(),
    showShortcuts: vi.fn(),
  };
});

it("opens and closes with Ctrl+Shift+P, and leaves another open dialog alone", () => {
  const { rerender } = render(<CommandPalette actions={actions} />);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  fireEvent.keyDown(window, { key: "P", ctrlKey: true, shiftKey: true });
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  fireEvent.keyDown(window, { key: "P", ctrlKey: true, shiftKey: true });
  expect(paletteStore.get()).toBe(false);

  rerender(
    <>
      <div role="dialog" aria-label="Something else" />
      <CommandPalette actions={actions} />
    </>,
  );
  fireEvent.keyDown(window, { key: "p", ctrlKey: true, shiftKey: true });
  expect(paletteStore.get()).toBe(false);
});

it("runs a window action and closes itself", async () => {
  render(<CommandPalette actions={actions} />);
  act(openPalette);
  await userEvent.click(screen.getByRole("option", { name: /New conversation/ }));
  expect(actions.newConversation).toHaveBeenCalledOnce();
  expect(paletteStore.get()).toBe(false);
});

it("finds a settings page by what is on it and opens it", async () => {
  render(<CommandPalette actions={actions} />);
  act(openPalette);
  await userEvent.type(screen.getByRole("combobox"), "backup");
  const options = screen.getAllByRole("option");
  expect(options.map((option) => option.textContent)).toEqual(["Settings · Data"]);
  await userEvent.click(options[0]!);
  expect(settingsDialogStore.get()).toEqual({ open: true, section: "data" });
});

it("lists recent conversations newest first, without the open, archived or temporary ones", async () => {
  render(<CommandPalette actions={actions} />);
  act(openPalette);
  const titles = screen
    .getAllByRole("option")
    .map((o) => o.textContent)
    .filter((t) =>
      ["Tax questions", "Holiday plans", "Archived chat", "Scratch"].includes(t ?? ""),
    );
  expect(titles).toEqual(["Tax questions", "Holiday plans"]);
  expect(screen.queryByRole("option", { name: "The open one" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("option", { name: "Tax questions" }));
  expect(switchToThread).toHaveBeenCalledWith("recent");
});

it("starts a temporary chat and switches to it", async () => {
  api.createTemporaryChat.mockResolvedValue(conversation("temporary-9", "Temporary", 0));
  render(<CommandPalette actions={actions} />);
  act(openPalette);
  await userEvent.click(screen.getByRole("option", { name: "New temporary chat" }));
  await waitFor(() => expect(switchToThread).toHaveBeenCalledWith("temporary-9"));
});

it("offers only the themes that are not active, and no sidebar toggle in the companion", async () => {
  role.mockReturnValue("companion");
  api.updateSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, theme: "light" });
  render(<CommandPalette actions={actions} />);
  act(openPalette);
  expect(screen.queryByRole("option", { name: /Dark/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("option", { name: /Toggle sidebar/ })).not.toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Open in the app" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("option", { name: /Light/ }));
  await waitFor(() => expect(api.updateSettings).toHaveBeenCalledWith({ theme: "light" }));
});
