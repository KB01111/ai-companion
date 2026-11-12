import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
const helper = {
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
};

async function browse(url = "https://github.com/o/r") {
  fireEvent.change(screen.getByLabelText("GitHub marketplace URL"), { target: { value: url } });
  fireEvent.click(screen.getByRole("button", { name: "Browse" }));
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  native.state.mockResolvedValue([]);
  native.action.mockResolvedValue([]);
});

it("installs a plugin with one click, from the exact commit and report that were shown", async () => {
  native.preview.mockResolvedValue(marketplace);
  native.action.mockResolvedValue(["Installed 1 skill."]);
  render(<PluginSettings />);
  await browse();
  await screen.findByText(/Pinned to commit 0123456789ab/);
  expect(native.preview).toHaveBeenCalledWith({ url: "https://github.com/o/r", reference: null });
  expect(screen.getByText("1 plugin ready to install · 1 kept elsewhere, not importable yet"));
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
  expect(await screen.findByText("Installed 1 skill.")).toBeInTheDocument();
});

it("shows what installs and what is left out before anything is added", async () => {
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  await browse();
  const row = (await screen.findByText("helper")).closest("li")!;
  expect(within(row).getByText("1 skill")).toBeInTheDocument();
  expect(within(row).getByText("1 connector")).toBeInTheDocument();
  expect(within(row).getByText("1 left out")).toBeInTheDocument();
  fireEvent.click(within(row).getByRole("button", { name: "What helper installs" }));
  expect(within(row).getByText(/Hooks run arbitrary shell commands/)).toBeInTheDocument();
  expect(within(row).getByText("Skipped")).toBeInTheDocument();
  expect(native.action).not.toHaveBeenCalled();
});

it("hides plugins that cannot be imported until asked, and never offers to install them", async () => {
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  await browse();
  await screen.findByText("helper");
  expect(screen.queryByText("elsewhere")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("radio", { name: "All" }));
  const row = screen.getByText("elsewhere").closest("li")!;
  expect(within(row).getByText("Not importable")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Install elsewhere" })).not.toBeInTheDocument();
  fireEvent.click(within(row).getByRole("button", { name: "What elsewhere installs" }));
  expect(within(row).getByText(/lives outside this marketplace/)).toBeInTheDocument();
});

it("opts in to enabled connector tools only when the switch is on", async () => {
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  await browse();
  fireEvent.click(
    await screen.findByRole("switch", { name: "Turn connector tools on at install" }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Install helper" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith(
      expect.objectContaining({ request: expect.objectContaining({ enableTools: true }) }),
    ),
  );
});

it("opens a suggested marketplace in one click and remembers opened ones", async () => {
  native.preview.mockResolvedValue(marketplace);
  const first = render(<PluginSettings />);
  fireEvent.click(screen.getByRole("button", { name: "Browse Claude plugins" }));
  await screen.findByText(/Pinned to commit/);
  expect(native.preview).toHaveBeenCalledWith({
    url: "https://github.com/anthropics/claude-plugins-official",
    reference: null,
  });
  first.unmount();
  render(<PluginSettings />);
  expect(screen.getByRole("button", { name: "Browse demo-market" })).toBeInTheDocument();
});

it("pins a marketplace to a branch, tag or commit on request", async () => {
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  fireEvent.click(screen.getByRole("button", { name: "Use a branch, tag or commit" }));
  fireEvent.change(screen.getByLabelText("Branch, tag or commit"), { target: { value: "v2" } });
  await browse();
  await waitFor(() =>
    expect(native.preview).toHaveBeenCalledWith({ url: "https://github.com/o/r", reference: "v2" }),
  );
});

it("marks a plugin that is already installed instead of offering it again", async () => {
  native.state.mockResolvedValue([helper]);
  native.preview.mockResolvedValue(marketplace);
  render(<PluginSettings />);
  await browse();
  const shelf = await screen.findByRole("region", { name: "Available plugins" });
  expect(within(shelf).getByText("Installed")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Install helper" })).not.toBeInTheDocument();
});

it("turns an installed plugin off and uninstalls it only after a second, explicit click", async () => {
  native.state.mockResolvedValue([helper]);
  render(<PluginSettings />);
  fireEvent.click(await screen.findByRole("switch", { name: "helper enabled" }));
  await waitFor(() =>
    expect(native.action).toHaveBeenCalledWith({ type: "setEnabled", id: "p1", enabled: false }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Details for helper" }));
  expect(screen.getByText("triage")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Uninstall helper…" }));
  expect(native.action).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Uninstall helper" }));
  await waitFor(() => expect(native.action).toHaveBeenCalledWith({ type: "uninstall", id: "p1" }));
});

it("sums up what the enabled plugins add", async () => {
  native.state.mockResolvedValue([helper, { ...helper, id: "p2", name: "off", enabled: false }]);
  render(<PluginSettings />);
  expect(await screen.findByText("1 on")).toBeInTheDocument();
  const skills = screen.getByText("Skills").closest("div")!;
  expect(within(skills).getByText("1")).toBeInTheDocument();
});

it("shows backend errors", async () => {
  native.preview.mockRejectedValue("Enter a GitHub repository URL");
  render(<PluginSettings />);
  await browse("https://example.com/x");
  expect(await screen.findByRole("alert")).toHaveTextContent("Enter a GitHub repository URL");
});

it("tells the composer to reload presets after a plugin changes", async () => {
  const changed = vi.fn();
  window.addEventListener("helios:plugins-changed", changed);
  native.state.mockResolvedValue([helper]);
  render(<PluginSettings />);
  fireEvent.click(await screen.findByRole("switch", { name: "helper enabled" }));
  await waitFor(() => expect(changed).toHaveBeenCalled());
  window.removeEventListener("helios:plugins-changed", changed);
});
