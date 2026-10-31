import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { SandboxStatus } from "@/bindings";

const getSandboxStatus = vi.fn();
const updateSettingsCommand = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: {
    getSandboxStatus: () => getSandboxStatus(),
    updateSettings: (patch: unknown) => updateSettingsCommand(patch),
  },
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

import { notice } from "../notices/helpers.test-util";
import { SandboxSettings } from "./SandboxSettings";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

const status = (over: Partial<SandboxStatus> = {}): SandboxStatus => ({
  enabled: true,
  backend: "processContainer",
  processContainerAvailable: true,
  isolationSessionAvailable: true,
  active: true,
  ...over,
});

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  getSandboxStatus.mockReset().mockResolvedValue(status());
  updateSettingsCommand.mockReset().mockImplementation((patch: object) => Promise.resolve(patch));
  notice.clear();
});

describe("SandboxSettings", () => {
  it("explains that every command needs approval and reports that the tool is active", async () => {
    render(<SandboxSettings />);
    expect(screen.getByText(/approve it first, every time/i)).toBeInTheDocument();
    expect(await screen.findByText(/Each one needs your approval/)).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: /allow sandboxed commands/i })).toBeChecked();
  });

  it("recommends the process container and describes what it enforces", async () => {
    render(<SandboxSettings />);
    const container = await screen.findByRole("radio", { name: /process container/i });
    expect(container).toBeChecked();
    expect(screen.getByText("Recommended")).toBeInTheDocument();
    expect(screen.getByText(/workspace is read-only/i)).toBeInTheDocument();
    expect(screen.getByText(/there is no network/i)).toBeInTheDocument();
  });

  it("warns plainly that the isolation session cannot restrict the network", async () => {
    render(<SandboxSettings />);
    await screen.findByRole("radio", { name: /isolation session/i });
    expect(screen.getByText(/network access cannot be restricted/i)).toBeInTheDocument();
    expect(screen.getByText(/cannot see your workspace/i)).toBeInTheDocument();
  });

  it("switches the sandbox type, saving the choice", async () => {
    render(<SandboxSettings />);
    await userEvent.click(await screen.findByRole("radio", { name: /isolation session/i }));
    expect(updateSettingsCommand).toHaveBeenCalledWith({ sandboxBackend: "isolationSession" });
    await waitFor(() => expect(settingsStore.get().sandboxBackend).toBe("isolationSession"));
  });

  it("turns the feature off and says the assistant is no longer offered the tool", async () => {
    getSandboxStatus
      .mockResolvedValueOnce(status())
      .mockResolvedValue(status({ enabled: false, active: false }));
    render(<SandboxSettings />);
    await userEvent.click(await screen.findByRole("switch", { name: /allow sandboxed commands/i }));
    expect(updateSettingsCommand).toHaveBeenCalledWith({ sandboxEnabled: false });
    expect(await screen.findByText(/not offered the command tool/i)).toBeInTheDocument();
  });

  it("disables a backend this computer does not have", async () => {
    getSandboxStatus.mockResolvedValue(status({ isolationSessionAvailable: false }));
    render(<SandboxSettings />);
    const isolation = await screen.findByRole("radio", { name: /isolation session/i });
    await waitFor(() => expect(isolation).toBeDisabled());
    expect(screen.getByText(/Not available on this computer/)).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: /process container/i })).toBeEnabled();
  });

  it("says so when the chosen sandbox is unavailable, instead of implying it works", async () => {
    getSandboxStatus.mockResolvedValue(status({ processContainerAvailable: false, active: false }));
    render(<SandboxSettings />);
    expect(
      await screen.findByText(/selected sandbox is not available on this computer/i),
    ).toBeInTheDocument();
  });

  it("shows an error notice when a change cannot be saved", async () => {
    updateSettingsCommand.mockRejectedValue(new Error("disk full"));
    render(<SandboxSettings />);
    await userEvent.click(await screen.findByRole("radio", { name: /isolation session/i }));
    await waitFor(() => expect(notice.texts()).toContain("disk full"));
    expect(settingsStore.get().sandboxBackend).toBe("processContainer"); // rolled back
  });
});
