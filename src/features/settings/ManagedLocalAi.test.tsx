import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  localAiStatus: vi.fn(),
  localAiAction: vi.fn(),
  localAiCancel: vi.fn(),
  listProviders: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({
  api: h,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
import type { LocalAiStatus } from "@/bindings";
import { ManagedLocalAi } from "./ManagedLocalAi";

const model = (id: string, label: string, sizeBytes: number, extra = {}) => ({
  id,
  label,
  description: `${label} description.`,
  sizeBytes,
  memoryGb: 8,
  license: "Apache-2.0",
  downloaded: false,
  partial: false,
  selected: false,
  recommended: false,
  ...extra,
});
const fresh: LocalAiStatus = {
  supported: true,
  serverVersion: "b12556",
  serverBytes: 38_690_012,
  installed: false,
  damaged: false,
  configured: false,
  running: false,
  port: null,
  gpu: true,
  progress: null,
  models: [
    model("small", "Qwen3 1.7B", 1_107_409_472),
    model("mid", "Qwen3 4B Instruct", 2_497_281_120, { recommended: true }),
    model("big", "Qwen3 8B", 5_027_784_512),
  ],
};
const running: LocalAiStatus = {
  ...fresh,
  installed: true,
  configured: true,
  running: true,
  port: 8321,
  models: fresh.models.map((m) =>
    m.id === "mid" ? { ...m, downloaded: true, selected: true } : m,
  ),
};

beforeEach(() => {
  Object.values(h).forEach((fn) => fn.mockReset());
  h.listProviders.mockResolvedValue([]);
  h.localAiStatus.mockResolvedValue(fresh);
  h.localAiCancel.mockResolvedValue(null);
});

it("says what one-click setup downloads, preselects the recommended model, and installs it on request", async () => {
  h.localAiAction.mockResolvedValue(running);
  render(<ManagedLocalAi />);
  expect(await screen.findByText(/llama\.cpp b12556 \(39 MB\)/)).toBeInTheDocument();
  expect(screen.getByText(/Nothing is downloaded until you choose this/)).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: /Qwen3 4B Instruct · 2\.5 GB/ })).toBeChecked();
  expect(h.localAiAction).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Set up for me" }));
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "setUp", model: "mid" });
  expect(await screen.findByText("Running on this PC")).toBeInTheDocument();
  expect(h.listProviders).toHaveBeenCalled();
});

it("sets up the model the user picked instead", async () => {
  h.localAiAction.mockResolvedValue(running);
  render(<ManagedLocalAi />);
  await userEvent.click(await screen.findByRole("radio", { name: /Qwen3 1\.7B · 1\.1 GB/ }));
  await userEvent.click(screen.getByRole("button", { name: "Set up for me" }));
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "setUp", model: "small" });
});

it("shows how far a download is and lets the user cancel it", async () => {
  let finish: (s: LocalAiStatus) => void = () => undefined;
  h.localAiAction.mockReturnValue(new Promise<LocalAiStatus>((r) => (finish = r)));
  render(<ManagedLocalAi />);
  await userEvent.click(await screen.findByRole("button", { name: "Set up for me" }));
  h.localAiStatus.mockResolvedValue({
    ...fresh,
    progress: { phase: "model", model: "mid", doneBytes: 1_248_640_560, totalBytes: 2_497_281_120 },
  });
  const bar = await screen.findByRole("progressbar");
  await waitFor(() => expect(bar).toHaveAttribute("aria-valuenow", "50"));
  expect(screen.getByText("Downloading Qwen3 4B Instruct: 1.2 GB of 2.5 GB")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(h.localAiCancel).toHaveBeenCalled();
  finish(running);
  expect(await screen.findByText("Running on this PC")).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("progressbar")).not.toBeInTheDocument());
});

it("says when the model is loading into memory", async () => {
  h.localAiStatus.mockResolvedValue({
    ...running,
    running: false,
    progress: { phase: "starting", model: "mid", doneBytes: 0, totalBytes: 0 },
  });
  render(<ManagedLocalAi />);
  expect(await screen.findByText("Loading Qwen3 4B Instruct into memory…")).toBeInTheDocument();
  expect(screen.getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");
  expect(screen.getByRole("button", { name: "Start" })).toBeDisabled();
});

it("starts, stops and switches models, and offers other models for download", async () => {
  const withPartial = {
    ...running,
    models: running.models.map((m) => (m.id === "big" ? { ...m, partial: true } : m)),
  };
  h.localAiStatus.mockResolvedValue(withPartial);
  h.localAiAction.mockResolvedValue(withPartial);
  render(<ManagedLocalAi />);
  await screen.findByText("Running on this PC");
  expect(screen.getByLabelText("In use")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(h.localAiAction).toHaveBeenLastCalledWith({ type: "stop" });
  await userEvent.click(screen.getByRole("button", { name: "Download Qwen3 1.7B" }));
  expect(h.localAiAction).toHaveBeenLastCalledWith({ type: "installModel", model: "small" });
  await userEvent.click(screen.getByRole("button", { name: "Continue downloading Qwen3 8B" }));
  expect(h.localAiAction).toHaveBeenLastCalledWith({ type: "installModel", model: "big" });
  expect(screen.getByText(/partly downloaded/)).toBeInTheDocument();
});

it("switches to another downloaded model and deletes one", async () => {
  const both = {
    ...running,
    models: running.models.map((m) => (m.id === "small" ? { ...m, downloaded: true } : m)),
  };
  h.localAiStatus.mockResolvedValue(both);
  h.localAiAction.mockResolvedValue(both);
  render(<ManagedLocalAi />);
  await userEvent.click(await screen.findByRole("button", { name: "Use Qwen3 1.7B" }));
  expect(h.localAiAction).toHaveBeenLastCalledWith({ type: "useModel", model: "small" });
  expect(screen.queryByRole("button", { name: "Use Qwen3 4B Instruct" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Delete Qwen3 1.7B" }));
  expect(h.localAiAction).toHaveBeenLastCalledWith({ type: "removeModel", model: "small" });
});

it("turns the graphics card off and on", async () => {
  h.localAiStatus.mockResolvedValue(running);
  h.localAiAction.mockResolvedValue({ ...running, gpu: false });
  render(<ManagedLocalAi />);
  const toggle = await screen.findByRole("switch", { name: /Use the graphics card/ });
  expect(toggle).toBeChecked();
  await userEvent.click(toggle);
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "setGpu", enabled: false });
  await waitFor(() => expect(toggle).not.toBeChecked());
});

it("shows why an action failed and re-reads the real state", async () => {
  h.localAiStatus.mockResolvedValue({ ...running, running: false });
  h.localAiAction.mockRejectedValue(
    new Error("The local AI server stopped right after starting. Its last messages: out of memory"),
  );
  render(<ManagedLocalAi />);
  await userEvent.click(await screen.findByRole("button", { name: "Start" }));
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "start" });
  expect(await screen.findByRole("alert")).toHaveTextContent("out of memory");
  expect(screen.getByText("Stopped")).toBeInTheDocument();
  expect(h.localAiStatus).toHaveBeenCalledTimes(2);
});

it("offers Repair for a damaged server and keeps Start away", async () => {
  h.localAiStatus.mockResolvedValue({ ...running, running: false, damaged: true });
  h.localAiAction.mockResolvedValue(running);
  render(<ManagedLocalAi />);
  expect(
    await screen.findByText(/does not match the checksum built into this app/),
  ).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Start" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Repair" }));
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "repair" });
});

it("removes everything only after a second, explained click", async () => {
  h.localAiStatus.mockResolvedValue(running);
  h.localAiAction.mockResolvedValue(fresh);
  render(<ManagedLocalAi />);
  await userEvent.click(await screen.findByRole("button", { name: "Remove" }));
  expect(h.localAiAction).not.toHaveBeenCalled();
  expect(screen.getByText(/every downloaded model/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Confirm remove" }));
  expect(h.localAiAction).toHaveBeenCalledWith({ type: "remove" });
  expect(await screen.findByRole("button", { name: "Set up for me" })).toBeInTheDocument();
});

it("is hidden where there is no pinned build, and says so when the status cannot be read", async () => {
  h.localAiStatus.mockResolvedValue({ ...fresh, supported: false });
  const { container, unmount } = render(<ManagedLocalAi />);
  await waitFor(() => expect(h.localAiStatus).toHaveBeenCalled());
  expect(container).toBeEmptyDOMElement();
  unmount();

  h.localAiStatus.mockRejectedValueOnce(new Error("backend is busy"));
  render(<ManagedLocalAi />);
  expect(await screen.findByRole("alert")).toHaveTextContent("backend is busy");
  h.localAiStatus.mockResolvedValue(fresh);
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("button", { name: "Set up for me" })).toBeInTheDocument();
});
