import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
const native = vi.hoisted(() => ({
  state: vi.fn(async (): Promise<unknown[]> => []),
  preview: vi.fn(),
  action: vi.fn(async (): Promise<string[]> => []),
}));
vi.mock("@/lib/tauri", () => ({
  api: { pluginState: native.state, pluginPreview: native.preview, pluginAction: native.action },
  errorMessage: String,
}));
import { PluginSettings } from "./PluginSettings";

const sha = "0123456789abcdef0123456789abcdef01234567";
const marketplace = {
  url: "https://github.com/o/r",
  name: "demo-market",
  format: "Claude Code",
  commitSha: sha,
  plugins: [
    {
      name: "helper",
      version: "1.0.0",
      description: "Helps",
      source: "./plugins/helper",
      installable: true,
      reportHash: "hash-1",
      warnings: [],
      components: [
        { kind: "skill", name: "triage", status: "installs", detail: "12 characters" },
        { kind: "mcpServer", name: "docs", status: "installs", detail: "Remote MCP server at x" },
        {
          kind: "hook",
          name: "hooks",
          status: "skipped",
          detail: "Hooks run arbitrary shell commands.",
        },
      ],
    },
    {
      name: "elsewhere",
      version: null,
      description: null,
      source: "GitHub repository o/other",
      installable: false,
      reportHash: "hash-2",
      warnings: ["lives outside this marketplace repository"],
      components: [],
    },
  ],
};

beforeEach(() => {
  vi.clearAllMocks();
  native.state.mockResolvedValue([]);
});

it("shows the compatibility report before install and installs the reviewed commit", async () => {
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  fireEvent.change(screen.getByLabelText("GitHub marketplace URL"), {
    target: { value: "https://github.com/o/r" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Import marketplace" }));
  await screen.findByText(/pinned to commit 0123456789ab/);
  expect(native.preview).toHaveBeenCalledWith({ url: "https://github.com/o/r", reference: null });
  expect(screen.getByText(/Hooks run arbitrary shell commands/)).toBeInTheDocument();
  expect(screen.getAllByText("Skipped").length).toBeGreaterThan(0);
  expect(screen.getByRole("button", { name: "Install elsewhere" })).toBeDisabled();
  expect(native.action).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Install helper" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith({
      type: "install",
      request: {
        url: "https://github.com/o/r",
        sha,
        plugin: "helper",
        reportHash: "hash-1",
        enableTools: false,
      },
    }),
  );
});

it("lists installed plugins and can disable and uninstall them", async () => {
  native.state.mockResolvedValue([
    {
      id: "p1",
      name: "helper",
      version: "1.0.0",
      description: null,
      marketplaceUrl: "https://github.com/o/r",
      marketplaceName: "demo-market",
      commitSha: sha,
      enabled: true,
      installedAt: 1,
      components: [],
      warnings: [],
      skills: [{ name: "triage", description: "d", chars: 5 }],
      presets: [],
      connectors: [],
    },
  ]);
  render(<PluginSettings />);
  fireEvent.click(await screen.findByRole("button", { name: "Disable helper" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith({ type: "setEnabled", id: "p1", enabled: false }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Uninstall helper" }));
  await waitFor(() => expect(native.action).toHaveBeenCalledWith({ type: "uninstall", id: "p1" }));
});

it("shows backend errors", async () => {
  native.preview.mockRejectedValue("Enter a GitHub repository URL");
  render(<PluginSettings />);
  fireEvent.change(screen.getByLabelText("GitHub marketplace URL"), {
    target: { value: "https://example.com/x" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Import marketplace" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Enter a GitHub repository URL");
});

it("tells the composer to reload presets after a plugin changes", async () => {
  const changed = vi.fn();
  window.addEventListener("helios:plugins-changed", changed);
  native.state.mockResolvedValue([
    {
      id: "p1",
      name: "helper",
      version: null,
      description: null,
      marketplaceUrl: "https://github.com/o/r",
      marketplaceName: "m",
      commitSha: sha,
      enabled: true,
      installedAt: 1,
      components: [],
      warnings: [],
      skills: [],
      presets: [],
      connectors: [],
    },
  ]);
  render(<PluginSettings />);
  fireEvent.click(await screen.findByRole("button", { name: "Uninstall helper" }));
  await waitFor(() => expect(changed).toHaveBeenCalled());
  window.removeEventListener("helios:plugins-changed", changed);
});
