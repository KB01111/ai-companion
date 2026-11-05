import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const updateSettings = vi.hoisted(() => vi.fn(() => Promise.resolve()));
const settings = vi.hoisted(() => ({ webSearchEnabled: true }));
vi.mock("@/features/settings/settings-store", () => ({
  updateSettings,
  useSettings: () => settings,
}));
vi.mock("@/lib/tauri", () => ({ errorMessage: String }));

import { WebSearchAnimation } from "./WebSearchAnimation";
import { WebSearchToggle } from "./WebSearchToggle";
import { isWebTool, summarize } from "./tool-labels";

describe("web search animation", () => {
  it("recognises only the web tools", () => {
    expect(isWebTool("tavily_search")).toBe(true);
    expect(isWebTool("tavily_extract")).toBe(true);
    expect(isWebTool("read_text_file")).toBe(false);
  });

  it("announces the search and shows what is being searched", () => {
    render(<WebSearchAnimation toolName="tavily_search" args={{ query: "tauri updater" }} />);
    expect(screen.getByRole("status", { name: "Searching the web" })).toBeInTheDocument();
    expect(screen.getByText("tauri updater")).toBeInTheDocument();
  });

  it("describes a finished search", () => {
    expect(summarize("tavily_search", { query: "q" }, { sources: [{}, {}] })).toBe(
      "Found 2 sources for “q”",
    );
  });
});

describe("web search toggle", () => {
  beforeEach(() => {
    updateSettings.mockClear();
    settings.webSearchEnabled = true;
  });

  it("is a switch that reflects and flips the saved setting", async () => {
    render(<WebSearchToggle />);
    const toggle = screen.getByRole("switch", { name: "Web search" });
    expect(toggle).toBeChecked();
    await userEvent.click(toggle);
    expect(updateSettings).toHaveBeenCalledWith({ webSearchEnabled: false });
  });
});
