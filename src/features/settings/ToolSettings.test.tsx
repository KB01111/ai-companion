import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const listTools = vi.hoisted(() => vi.fn());
const updateSettings = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: { listTools, updateSettings, getSettings: vi.fn() },
  errorMessage: (e: Error) => e.message,
}));

import { settingsDialogStore } from "@/features/window-controls/window-state";

import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";
import { ToolSettings } from "./ToolSettings";

const tools = [
  { name: "read_text_file", description: "Reads a file in the workspace.", permission: "read" },
  { name: "tavily_search", description: "Searches the web.", permission: "read" },
  { name: "write_text_file", description: "Writes a file in the workspace.", permission: "write" },
];

beforeEach(() => {
  listTools.mockReset().mockResolvedValue(tools);
  settingsDialogStore.set({ open: true, section: "tools" });
  settingsStore.set(DEFAULT_SETTINGS);
  updateSettings
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
});

it("switches a tool off and back on", async () => {
  render(<ToolSettings />);
  const toggle = await screen.findByRole("switch", { name: "Offer Write file to the assistant" });
  expect(toggle).toBeChecked();
  await userEvent.click(toggle);
  expect(updateSettings).toHaveBeenLastCalledWith({ disabledTools: ["write_text_file"] });
  await waitFor(() => expect(toggle).not.toBeChecked());
  await userEvent.click(toggle);
  expect(updateSettings).toHaveBeenLastCalledWith({ disabledTools: [] });
});

it("groups tools by whether they need an approval", async () => {
  render(<ToolSettings />);
  const free = await screen.findByRole("region", { name: "Runs without asking" });
  expect(within(free).getByText("Read file")).toBeInTheDocument();
  expect(within(free).getByText("tavily_search")).toBeInTheDocument();
  const asks = screen.getByRole("region", { name: "Asks you first" });
  expect(within(asks).getByText("write_text_file")).toBeInTheDocument();
  expect(within(asks).queryByText("Read file")).not.toBeInTheDocument();
});

it("filters by name, label or description and says when nothing matches", async () => {
  render(<ToolSettings />);
  const search = await screen.findByRole("searchbox", { name: "Search tools" });
  await userEvent.type(search, "web");
  expect(screen.getByText("tavily_search")).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "Asks you first" })).not.toBeInTheDocument();
  await userEvent.clear(search);
  await userEvent.type(search, "zzz");
  expect(screen.getByText(/No tool matches/)).toBeInTheDocument();
});

it("shows a load failure with a retry instead of an empty list", async () => {
  listTools.mockRejectedValueOnce(new Error("Backend unavailable"));
  render(<ToolSettings />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Backend unavailable");
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Read file")).toBeInTheDocument();
});

it("links to the pages that change what is offered", async () => {
  render(<ToolSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Manage plugins" }));
  expect(settingsDialogStore.get().section).toBe("plugins");
});
