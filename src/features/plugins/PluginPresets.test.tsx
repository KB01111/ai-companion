import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { InstalledPlugin } from "@/bindings";

const h = vi.hoisted(() => ({
  pluginState: vi.fn(),
  setText: vi.fn(),
}));

vi.mock("@/lib/tauri", () => ({
  api: {
    pluginState: () => h.pluginState(),
  },
}));

vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    composer: () => ({ setText: h.setText }),
  }),
}));

import { notifyPluginsChanged } from "./events";
import { PluginPresets } from "./PluginPresets";
import { loadRecent, rememberRecent, repoPath } from "./sources";

function makePlugin(overrides: Partial<InstalledPlugin> = {}): InstalledPlugin {
  return {
    id: "p1",
    name: "Helper Pack",
    version: "1.0.0",
    description: "Helpful presets",
    marketplaceUrl: "https://github.com/example/pack",
    marketplaceName: "Example Market",
    commitSha: "abc123",
    enabled: true,
    installedAt: 1,
    components: [],
    warnings: [],
    presets: [
      {
        name: "/summarize",
        description: "Summarize selection",
        argumentHint: "<topic>",
        body: "Summarize the following carefully:",
      },
    ],
    skills: [],
    connectors: [],
    ...overrides,
  };
}

beforeEach(() => {
  h.pluginState.mockReset();
  h.setText.mockReset();
  localStorage.clear();
});

describe("PluginPresets", () => {
  it("renders nothing when no enabled plugin provides presets", async () => {
    h.pluginState.mockResolvedValue([makePlugin({ enabled: false })]);
    const { container } = render(<PluginPresets />);
    await waitFor(() => expect(h.pluginState).toHaveBeenCalledTimes(1));
    expect(container).toBeEmptyDOMElement();
  });

  it("loads presets, inserts selected preset body into composer, and reloads on plugin change events", async () => {
    h.pluginState.mockResolvedValueOnce([makePlugin()]);
    render(<PluginPresets />);

    const trigger = await screen.findByRole("button", { name: "Plugin prompts" });
    fireEvent.click(trigger);

    const item = await screen.findByRole("button", { name: /\/summarize/ });
    expect(screen.getByText("Helper Pack")).toBeInTheDocument();
    expect(screen.getByText("Summarize selection")).toBeInTheDocument();

    fireEvent.click(item);
    expect(h.setText).toHaveBeenCalledWith("Summarize the following carefully:");

    h.pluginState.mockResolvedValueOnce([]);
    act(() => {
      notifyPluginsChanged();
    });
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Plugin prompts" })).not.toBeInTheDocument(),
    );
  });
});

describe("plugin marketplace sources", () => {
  it("normalizes GitHub repository paths", () => {
    expect(repoPath("https://github.com/owner/repo/")).toBe("owner/repo");
    expect(repoPath("https://example.com/custom")).toBe("https://example.com/custom");
  });

  it("remembers unique valid recent marketplaces up to the cap and ignores malformed storage", () => {
    localStorage.setItem("helios.plugin-marketplaces", "{not-json");
    expect(loadRecent()).toEqual([]);

    localStorage.setItem(
      "helios.plugin-marketplaces",
      JSON.stringify([
        { url: "http://insecure.example/repo", name: "Bad" },
        { url: "https://github.com/a/b", name: "Good" },
      ]),
    );
    expect(loadRecent()).toEqual([{ url: "https://github.com/a/b", name: "Good" }]);

    const list = rememberRecent({ url: "https://github.com/c/d", name: "Second" });
    expect(list.map((s) => s.name)).toEqual(["Second", "Good"]);

    // Case-insensitive deduplication moves an existing entry to the front.
    const deduped = rememberRecent({ url: "https://github.com/A/B", name: "Good Updated" });
    expect(deduped.map((s) => s.name)).toEqual(["Good Updated", "Second"]);
  });
});
