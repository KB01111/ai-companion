import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const backup = vi.hoisted(() => vi.fn());
vi.mock("@assistant-ui/react", () => ({ useAuiState: () => "conversation" }));
vi.mock("@/lib/tauri", () => ({ api: { backupData: backup }, errorMessage: String }));
vi.mock("./GeneralSettings", () => ({ GeneralSettings: () => null }));
import { settingsDialogStore } from "@/features/window-controls/window-state";
import { settingsPages, settingsSections } from "./settings-pages";
import { SettingsDialog } from "./SettingsDialog";
beforeEach(() => {
  settingsDialogStore.set({ open: true, section: "general" });
  backup.mockReset().mockResolvedValue(true);
});
it("renders dedicated settings instead of covering the workspace with a modal", () => {
  render(<SettingsDialog />);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Back to chat" })).toBeInTheDocument();
});
it("puts working backup controls in a dedicated Data section", async () => {
  render(<SettingsDialog />);
  await userEvent.click(screen.getByRole("tab", { name: "Data" }));
  await userEvent.click(screen.getByRole("button", { name: "Back up data" }));
  expect(backup).toHaveBeenCalledOnce();
  await userEvent.click(screen.getByRole("button", { name: "Back to chat" }));
  expect(settingsDialogStore.get().open).toBe(false);
});
it("returns keyboard focus to the composer after Back or Escape", async () => {
  render(
    <>
      <textarea aria-label="Draft" className="aui-composer-input" />
      <SettingsDialog />
    </>,
  );
  const input = screen.getByRole("textbox", { name: "Draft" });
  await userEvent.click(screen.getByRole("button", { name: "Back to chat" }));
  await waitFor(() => expect(input).toHaveFocus());
  act(() => settingsDialogStore.set({ open: true, section: "general" }));
  fireEvent.keyDown(window, { key: "Escape" });
  await waitFor(() => expect(input).toHaveFocus());
});

it("groups the sections and finds one by what it does", async () => {
  render(<SettingsDialog />);
  expect(screen.getByText("Model and services")).toBeInTheDocument();
  await userEvent.type(screen.getByRole("searchbox", { name: "Search settings" }), "tavily");
  expect(screen.getByRole("tab", { name: "Agent" })).toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: "Data" })).not.toBeInTheDocument();
  await userEvent.clear(screen.getByRole("searchbox", { name: "Search settings" }));
  await userEvent.type(screen.getByRole("searchbox", { name: "Search settings" }), "zzzz");
  expect(screen.getByRole("status")).toHaveTextContent("No sections match");
  expect(screen.queryByRole("tab", { name: "General" })).not.toBeInTheDocument();
});

it("offers every settings destination in both navigation layouts", async () => {
  render(<SettingsDialog />);
  const select = screen.getByRole("combobox", { name: "Settings section" });
  for (const id of settingsSections) {
    const name = settingsPages[id].label;
    expect(screen.getByRole("tab", { name })).toBeInTheDocument();
    expect(screen.getByRole("option", { name })).toHaveValue(id);
  }
  await userEvent.selectOptions(select, "data");
  expect(screen.getByRole("heading", { level: 2, name: "Data" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Back up data" })).toBeInTheDocument();
});
