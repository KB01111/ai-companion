import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

import type { DriverStatus } from "@/bindings";

const native = vi.hoisted(() => ({
  drivers: vi.fn(),
  action: vi.fn(),
  update: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    computerDrivers: native.drivers,
    computerDriverAction: native.action,
    updateSettings: native.update,
    getSettings: vi.fn(),
  },
  errorMessage: String,
}));

import { ComputerDrivers } from "./ComputerDrivers";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

const status = (installed: Partial<Record<DriverStatus["id"], boolean>>): DriverStatus[] =>
  (["agent-desktop", "cua-driver", "agent-browser"] as const).map((id) => ({
    id,
    label: id === "cua-driver" ? "Cua Driver" : id,
    version: "1.0.0",
    license: "MIT",
    source: "https://github.com/x",
    downloadBytes: 2_000_000,
    installed: installed[id] ?? false,
  }));

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  native.drivers.mockReset().mockResolvedValue(status({}));
  native.action.mockReset();
  native.update
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
});

it("starts off, and only offers drivers that are installed", async () => {
  render(<ComputerDrivers />);
  await screen.findByRole("list", { name: "Computer-use drivers" });
  expect(screen.getByRole("radio", { name: "No desktop driver" })).toBeChecked();
  expect(screen.getByRole("radio", { name: "agent-desktop" })).toBeDisabled();
  expect(screen.getByRole("switch", { name: "Let the assistant browse" })).toBeDisabled();
  expect(screen.getAllByText(/2 MB download from GitHub/)).toHaveLength(3);
});

it("shows a failed driver check with a retry instead of loading forever", async () => {
  native.drivers.mockRejectedValueOnce("Profile unavailable");
  render(<ComputerDrivers />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Profile unavailable");
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("list", { name: "Computer-use drivers" })).toBeInTheDocument();
});

it("installs a driver and then lets the user choose it", async () => {
  native.action.mockResolvedValue(status({ "agent-desktop": true }));
  render(<ComputerDrivers />);
  await userEvent.click(await screen.findByRole("button", { name: "Install agent-desktop" }));
  expect(native.action).toHaveBeenCalledWith({ type: "install", id: "agent-desktop" });
  const choice = screen.getByRole("radio", { name: "agent-desktop" });
  await waitFor(() => expect(choice).toBeEnabled());
  await userEvent.click(choice);
  expect(native.update).toHaveBeenLastCalledWith({ desktopDriver: "agent-desktop" });
  expect(screen.getByRole("button", { name: "Remove agent-desktop" })).toBeInTheDocument();
});
