import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const getAppInfo = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({ api: { getAppInfo }, errorMessage: String }));

import { SHORTCUT_GROUPS } from "@/features/shortcuts/shortcuts";
import { settingsDialogStore } from "@/features/window-controls/window-state";

import { ShortcutSettings } from "./ShortcutSettings";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: true, section: "shortcuts" });
  getAppInfo.mockReset();
});

it("shows the activation shortcut that is really registered, not just the saved one", async () => {
  getAppInfo.mockResolvedValue({
    shortcut: { requested: "Alt+Space", active: "Ctrl+Alt+Space", conflict: "in use" },
  });
  render(<ShortcutSettings />);
  const global = screen.getByRole("region", { name: "Anywhere in Windows" });
  expect(await within(global).findByText("Ctrl")).toBeInTheDocument();
  await userEvent.click(within(global).getByRole("button", { name: "Change" }));
  expect(settingsDialogStore.get().section).toBe("general");
});

it("says so when no activation shortcut could be registered", async () => {
  getAppInfo.mockResolvedValue({
    shortcut: { requested: "Alt+Space", active: null, conflict: "in use" },
  });
  render(<ShortcutSettings />);
  expect(await screen.findByText("No shortcut is active")).toBeInTheDocument();
});

it("lists every shortcut group", () => {
  getAppInfo.mockReturnValue(new Promise(() => {}));
  render(<ShortcutSettings />);
  for (const group of SHORTCUT_GROUPS) {
    const region = screen.getByRole("region", { name: group.title });
    for (const item of group.items) expect(within(region).getByText(item.label)).toBeVisible();
  }
});
