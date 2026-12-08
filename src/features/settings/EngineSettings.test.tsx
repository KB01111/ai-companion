import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const update = vi.hoisted(() => vi.fn());
const piStatus = vi.hoisted(() => vi.fn());
const harnessStatus = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: {
    updateSettings: update,
    getSettings: vi.fn(),
    getPiStatus: piStatus,
    getHarnessStatus: harnessStatus,
    checkHarnessUpdate: vi
      .fn()
      .mockResolvedValue({ latest: "4faab6e", installed: null, upToDate: false }),
    getHarnessInstallState: vi
      .fn()
      .mockResolvedValue({ phase: "idle", message: "", commit: null, error: null }),
    installHarnessRuntime: vi.fn(),
    cancelHarnessInstall: vi.fn(),
  },
  errorMessage: String,
}));

import { EngineSettings } from "./EngineSettings";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  update
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
  piStatus.mockReset().mockResolvedValue({
    found: true,
    command: "C:/Users/me/.pi/agent/bin/pi.cmd",
    agentDir: "C:/Users/me/.pi/agent",
    defaultModel: "nvidia/moonshotai/kimi-k3",
    detail: "Pi was found. Runs use your own Pi configuration, models and sign-ins.",
  });
  harnessStatus.mockReset().mockResolvedValue({
    found: true,
    nodeVersion: "v24.15.0",
    detail: "The Helios harness is ready (Node.js 24.15.0).",
    source: "bundled",
    commit: null,
    harnessVersion: null,
  });
});

it("makes the Helios harness the engine by default and hides Pi's controls", async () => {
  render(<EngineSettings />);
  expect(screen.getByRole("radio", { name: "Helios harness engine" })).toBeChecked();
  expect(screen.queryByRole("radio", { name: "Pi may only read" })).not.toBeInTheDocument();
  expect(await screen.findByText(/The Helios harness is ready/)).toBeInTheDocument();
  expect(screen.getByText(/behind the same approvals/)).toBeInTheDocument();
  expect(screen.getByText("KB01111/helios-piharness")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Download and build the latest" })).toBeInTheDocument();
});

it("says when the harness is unavailable and chats fall back to Prime", async () => {
  harnessStatus.mockResolvedValue({
    found: false,
    nodeVersion: null,
    detail:
      "Node.js 22.19 or newer is required for the Helios harness and was not found. Chats use Prime until then.",
    source: null,
    commit: null,
    harnessVersion: null,
  });
  render(<EngineSettings />);
  const status = await screen.findByText(/Chats use Prime until then/);
  expect(status).toHaveAttribute("data-found", "false");
});

it("describes Prime as the contained engine when it is chosen", () => {
  settingsStore.set({ ...DEFAULT_SETTINGS, agentEngine: "prime" });
  render(<EngineSettings />);
  expect(screen.getByRole("radio", { name: "Prime engine" })).toBeChecked();
  expect(screen.getByText(/locked-down container/)).toBeInTheDocument();
  expect(harnessStatus).not.toHaveBeenCalled();
});

it("switches to Pi as one change", async () => {
  render(<EngineSettings />);
  await userEvent.click(screen.getByRole("radio", { name: "Pi engine" }));
  expect(update).toHaveBeenCalledExactlyOnceWith({ agentEngine: "pi" });
});

it("tells the user what Pi is and which model it will use, and defaults to read-only", async () => {
  settingsStore.set({ ...DEFAULT_SETTINGS, agentEngine: "pi" });
  render(<EngineSettings />);
  await waitFor(() => expect(screen.getByText("nvidia/moonshotai/kimi-k3")).toBeInTheDocument());
  expect(screen.getByText(/do not go through Helios approvals/)).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Pi may only read" })).toBeChecked();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("warns plainly before and after Pi is given full access", async () => {
  settingsStore.set({ ...DEFAULT_SETTINGS, agentEngine: "pi" });
  render(<EngineSettings />);
  await userEvent.click(
    screen.getByRole("radio", { name: "Pi may change files and run commands" }),
  );
  expect(update).toHaveBeenCalledExactlyOnceWith({ piToolAccess: "full" });
  settingsStore.set({ ...settingsStore.get(), piToolAccess: "full" });
  expect(await screen.findByRole("alert")).toHaveTextContent(/without asking/);
});

it("says so when Pi cannot be found", async () => {
  piStatus.mockResolvedValue({ found: false, detail: "Pi was not found. Install it." });
  settingsStore.set({ ...DEFAULT_SETTINGS, agentEngine: "pi" });
  render(<EngineSettings />);
  expect(await screen.findByText(/Pi was not found/)).toBeInTheDocument();
});

it("toggles interface blocks", async () => {
  render(<EngineSettings />);
  await userEvent.click(screen.getByRole("switch", { name: "Interface blocks" }));
  expect(update).toHaveBeenCalledExactlyOnceWith({ generativeUi: false });
});
