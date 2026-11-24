import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

const update = vi.hoisted(() => vi.fn());
const piStatus = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: { updateSettings: update, getSettings: vi.fn(), getPiStatus: piStatus },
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
});

it("keeps Prime as the engine by default and hides Pi's controls", () => {
  render(<EngineSettings />);
  expect(screen.getByRole("radio", { name: "Prime engine" })).toBeChecked();
  expect(screen.queryByRole("radio", { name: "Pi may only read" })).not.toBeInTheDocument();
  expect(screen.getByText(/locked-down container/)).toBeInTheDocument();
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
