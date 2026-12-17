import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const update = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: {
    updateSettings: update,
    getSettings: vi.fn(),
    getPiStatus: vi.fn().mockResolvedValue({ found: false, detail: "Pi was not found." }),
    getHarnessStatus: vi
      .fn()
      .mockResolvedValue({ found: false, nodeVersion: null, detail: "Not installed." }),
    computerDrivers: vi.fn().mockResolvedValue([]),
    computerDriverAction: vi.fn(),
  },
  errorMessage: String,
}));
// Capability services moved into this page; they have their own suite.
vi.mock("./CapabilitySettings", () => ({ CapabilitySettings: () => null }));

import { noticeStore } from "@/features/notices/notice-store";
import { setAgentVisual } from "@/graphics/agent-state";
import { nativePrimeRuntime } from "@/runtime/native-runtime";
import { AgentSettings } from "./AgentSettings";
import { formatPatience, paceFor } from "./prime-limits";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

beforeEach(() => {
  // These tests cover Prime's own settings; the harness engine adds its own status line.
  settingsStore.set({ ...DEFAULT_SETTINGS, agentEngine: "prime" });
  nativePrimeRuntime.set(true);
  // The backend answers with the full settings; echo the patch over what is stored.
  update
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
});
afterEach(() => {
  nativePrimeRuntime.set(false);
  setAgentVisual("idle");
  noticeStore.set([]);
});

it("shows Prime as ready with the default pace and step budget", () => {
  render(<AgentSettings />);
  expect(screen.getByRole("status")).toHaveTextContent("Ready");
  expect(screen.getByRole("radio", { name: /Balanced/ })).toBeChecked();
  expect(screen.getByRole("img", { name: "Step budget: 8 of 24" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reset" })).not.toBeInTheDocument();
});

it("reports what Prime is doing, and says so when the build has no Prime", () => {
  setAgentVisual("awaiting-approval");
  const { unmount } = render(<AgentSettings />);
  expect(screen.getByRole("status")).toHaveTextContent("Waiting for you");
  unmount();
  nativePrimeRuntime.set(false);
  render(<AgentSettings />);
  expect(screen.getByRole("status")).toHaveTextContent("Not available in this build");
});

it("applies a pace as one change and offers a way back to the default", async () => {
  render(<AgentSettings />);
  await userEvent.click(screen.getByRole("radio", { name: /Deep/ }));
  expect(update).toHaveBeenCalledExactlyOnceWith({
    primeMaxSteps: 16,
    primeStallTimeoutSecs: 300,
    primeRetries: 3,
  });
  await waitFor(() => expect(screen.getByRole("radio", { name: /Deep/ })).toBeChecked());
  expect(screen.getByRole("img", { name: "Step budget: 16 of 24" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Reset" }));
  expect(update).toHaveBeenLastCalledWith({
    primeMaxSteps: 8,
    primeStallTimeoutSecs: 120,
    primeRetries: 2,
  });
});

it("saves a hand-tuned limit and shows the pace as custom", async () => {
  render(<AgentSettings />);
  const steps = screen.getByRole("slider", { name: "Step budget" });
  steps.focus();
  fireEvent.keyDown(steps, { key: "ArrowRight" });
  await waitFor(() => expect(update).toHaveBeenCalledWith({ primeMaxSteps: 9 }));
  await waitFor(() => expect(screen.getByText("Custom: tuned by hand below.")).toBeVisible());
  for (const pace of within(screen.getByRole("radiogroup", { name: "Pace" })).getAllByRole("radio"))
    expect(pace).not.toBeChecked();

  await userEvent.click(screen.getByRole("radio", { name: "No retries" }));
  expect(update).toHaveBeenLastCalledWith({ primeRetries: 0 });
});

it("turns delegation and web search on and off", async () => {
  render(<AgentSettings />);
  await userEvent.click(screen.getByRole("switch", { name: "Let Prime delegate" }));
  expect(update).toHaveBeenLastCalledWith({ primeSubagents: false });
  await userEvent.click(screen.getByRole("switch", { name: "Allow web search" }));
  expect(update).toHaveBeenLastCalledWith({ webSearchEnabled: false });
});

it("keeps screenshots local by default and saves the computer-use limits", async () => {
  render(<AgentSettings />);
  const screenshots = screen.getByRole("switch", { name: "Send screenshots to the model" });
  expect(screenshots).not.toBeChecked();
  await userEvent.click(screenshots);
  expect(update).toHaveBeenLastCalledWith({ computerUseScreenshots: true });
  const steps = screen.getByRole("slider", { name: "Computer-use step budget" });
  steps.focus();
  fireEvent.keyDown(steps, { key: "ArrowRight" });
  await waitFor(() => expect(update).toHaveBeenLastCalledWith({ computerUseSteps: 45 }));
});

it("puts a rejected change back and explains why", async () => {
  update.mockRejectedValueOnce("the step budget must be between 4 and 24");
  render(<AgentSettings />);
  await userEvent.click(screen.getByRole("radio", { name: /Quick/ }));
  await waitFor(() => expect(screen.getByRole("radio", { name: /Balanced/ })).toBeChecked());
  expect(noticeStore.get().at(-1)?.text).toContain("step budget");
});

it("names paces and patience in plain words", () => {
  expect(paceFor({ primeMaxSteps: 6, primeStallTimeoutSecs: 60, primeRetries: 1 })).toBe("quick");
  expect(paceFor({ primeMaxSteps: 6, primeStallTimeoutSecs: 90, primeRetries: 1 })).toBeNull();
  expect(formatPatience(30)).toBe("30 sec");
  expect(formatPatience(120)).toBe("2 min");
  expect(formatPatience(150)).toBe("2 min 30 sec");
});
