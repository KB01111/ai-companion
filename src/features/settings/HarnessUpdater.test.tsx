import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { HarnessInstallState, HarnessStatus, HarnessUpdate } from "@/bindings";

const check = vi.hoisted(() => vi.fn());
const install = vi.hoisted(() => vi.fn());
const state = vi.hoisted(() => vi.fn());
const cancel = vi.hoisted(() => vi.fn());
const notify = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: {
    checkHarnessUpdate: check,
    installHarnessRuntime: install,
    getHarnessInstallState: state,
    cancelHarnessInstall: cancel,
  },
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
}));
vi.mock("@/features/notices/notice-store", () => ({ notify }));

import { HarnessUpdater } from "./HarnessUpdater";

const idle: HarnessInstallState = { phase: "idle", message: "", commit: null, error: null };
const bundled: HarnessStatus = {
  found: true,
  nodeVersion: "v24.15.0",
  detail: "ready",
  source: "bundled",
  commit: null,
  harnessVersion: null,
};
const downloaded: HarnessStatus = {
  ...bundled,
  source: "downloaded",
  commit: "4faab6e",
  harnessVersion: "0.1.0",
};
const latest = (overrides: Partial<HarnessUpdate> = {}): HarnessUpdate => ({
  latest: "4faab6e",
  installed: null,
  upToDate: false,
  ...overrides,
});

beforeEach(() => {
  check.mockReset().mockResolvedValue(latest());
  install.mockReset().mockResolvedValue(undefined);
  state.mockReset().mockResolvedValue(idle);
  cancel.mockReset().mockResolvedValue(undefined);
  notify.mockReset();
});

afterEach(() => {
  vi.useRealTimers();
});

it("offers one button that downloads and builds the latest harness", async () => {
  state.mockResolvedValueOnce(idle).mockResolvedValue({
    phase: "building",
    message: "Building the harness…",
    commit: "4faab6e",
    error: null,
  });
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  expect(screen.getByText("KB01111/helios-piharness")).toBeInTheDocument();
  expect(await screen.findByText("4faab6e")).toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Download and build the latest" }));
  expect(install).toHaveBeenCalledExactlyOnceWith(false);
  expect(await screen.findByRole("status")).toHaveTextContent("Building the harness…");
  expect(screen.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "Download and build the latest" }),
  ).not.toBeInTheDocument();
});

it("says when the downloaded harness is already the latest and can rebuild it", async () => {
  check.mockResolvedValue(latest({ installed: "4faab6e", upToDate: true }));
  render(<HarnessUpdater harness={downloaded} onInstalled={vi.fn()} />);
  expect(await screen.findByText(/up to date with GitHub/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Rebuild" }));
  expect(install).toHaveBeenCalledExactlyOnceWith(true);
});

it("offers an update when a newer commit exists", async () => {
  check.mockResolvedValue(latest({ latest: "bbbbbbb", installed: "4faab6e" }));
  render(<HarnessUpdater harness={downloaded} onInstalled={vi.fn()} />);
  expect(await screen.findByText("bbbbbbb")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Update to the latest" })).toBeInTheDocument();
});

it("refreshes the status when the install finishes", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const onInstalled = vi.fn();
  state.mockResolvedValue({
    phase: "downloading",
    message: "Downloading harness 4faab6e…",
    commit: "4faab6e",
    error: null,
  });
  render(<HarnessUpdater harness={bundled} onInstalled={onInstalled} />);
  expect(await screen.findByText(/Downloading harness/)).toBeInTheDocument();

  state.mockResolvedValue({
    phase: "done",
    message: "Installed the latest harness (4faab6e).",
    commit: "4faab6e",
    error: null,
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1000);
  });
  expect(onInstalled).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("Installed the latest harness (4faab6e).")).toBeInTheDocument();
});

it("stops the install on Cancel", async () => {
  state.mockResolvedValue({
    phase: "building",
    message: "Building the harness…",
    commit: null,
    error: null,
  });
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  await userEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(cancel).toHaveBeenCalledTimes(1);
});

it("shows why an install failed and lets the user try again", async () => {
  state.mockResolvedValue({
    phase: "failed",
    message: "The harness could not be installed.",
    commit: "4faab6e",
    error: "Building the harness failed (exit code 2). error TS2322",
  });
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  expect(await screen.findByRole("alert")).toHaveTextContent(/exit code 2/);
  expect(screen.getByRole("button", { name: "Download and build the latest" })).toBeEnabled();
});

it("says so when GitHub cannot be reached, and retries", async () => {
  check.mockRejectedValueOnce(new Error("Could not reach GitHub."));
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  expect(
    await screen.findByText(/Could not check GitHub: Could not reach GitHub/),
  ).toBeInTheDocument();
  // Installing stays possible: the install itself checks GitHub again.
  expect(screen.getByRole("button", { name: "Download and build the latest" })).toBeEnabled();
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(check).toHaveBeenCalledTimes(2);
});

it("reports a refused start", async () => {
  install.mockRejectedValue(new Error("The harness is already being downloaded and built."));
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  await userEvent.click(
    await screen.findByRole("button", { name: "Download and build the latest" }),
  );
  expect(notify).toHaveBeenCalledWith(
    "error",
    "The harness is already being downloaded and built.",
  );
});

it("keeps following an install whose first state read fails", async () => {
  state
    .mockResolvedValueOnce(idle)
    .mockRejectedValueOnce(new Error("The app is busy."))
    .mockResolvedValue({
      phase: "building",
      message: "Building the harness…",
      commit: "4faab6e",
      error: null,
    });
  render(<HarnessUpdater harness={bundled} onInstalled={vi.fn()} />);
  await userEvent.click(
    await screen.findByRole("button", { name: "Download and build the latest" }),
  );
  // The install is running, so Cancel is offered at once and the next read shows its progress.
  expect(await screen.findByRole("button", { name: "Cancel" })).toBeInTheDocument();
  expect(await screen.findByText("Building the harness…")).toBeInTheDocument();
  expect(notify).not.toHaveBeenCalled();
});
