import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CapabilityJob } from "@/bindings";
const mock = vi.hoisted(() => ({
  get: vi.fn(),
  test: vi.fn(),
  save: vi.fn(),
  remove: vi.fn(),
  shared: [] as ((e: { payload: { kind: string } }) => void)[],
  listeners: [] as ((e: { payload: { job: CapabilityJob } }) => void)[],
}));
vi.mock("@/bindings", () => ({
  events: {
    sharedStateChanged: {
      listen: async (fn: (e: { payload: { kind: string } }) => void) => {
        mock.shared.push(fn);
        return () => {};
      },
    },
    capabilityJobChanged: {
      listen: async (fn: (e: { payload: { job: CapabilityJob } }) => void) => {
        mock.listeners.push(fn);
        return () => {};
      },
    },
  },
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    getCapabilityProfile: (...a: unknown[]) => mock.get(...a),
    testCapabilityService: (...a: unknown[]) => mock.test(...a),
    saveCapabilityService: (...a: unknown[]) => mock.save(...a),
    removeCapabilityKey: (...a: unknown[]) => mock.remove(...a),
    listCapabilityJobs: async () => [],
  },
  errorMessage: String,
}));
import { CapabilitySettings } from "./CapabilitySettings";
beforeEach(() => {
  mock.listeners = [];
  mock.shared = [];
  mock.get.mockReset().mockResolvedValue({
    openaiKeySet: false,
    tavilyKeySet: false,
    visionModel: null,
    transcriptionModel: "gpt-transcribe",
    realtimeModel: "gpt-realtime-2.1-mini",
    imageModel: "gpt-image-2.5-sunburst",
  });
  mock.test.mockReset().mockResolvedValue("test-job");
  mock.save.mockReset().mockResolvedValue(undefined);
});
it("reconciles clean vision selections across two shared profile revisions", async () => {
  const base = await mock.get();
  mock.get.mockResolvedValue({ ...base, openaiKeySet: true, visionModel: "gpt-4.1" });
  render(<CapabilitySettings />);
  const select = await screen.findByLabelText("Vision model");
  expect(select).toHaveValue("gpt-4.1");
  mock.get.mockResolvedValue({ ...base, openaiKeySet: true, visionModel: "gpt-4o" });
  act(() => mock.shared.forEach((fn) => fn({ payload: { kind: "providers" } })));
  await waitFor(() => expect(select).toHaveValue("gpt-4o"));
  mock.get.mockResolvedValue({ ...base, openaiKeySet: true, visionModel: "gpt-5" });
  act(() => mock.shared.forEach((fn) => fn({ payload: { kind: "providers" } })));
  await waitFor(() => expect(select).toHaveValue("gpt-5"));
});
it("surfaces a conflict when another window changes the base of a local vision edit", async () => {
  const base = await mock.get();
  mock.get.mockResolvedValue({ ...base, visionModel: "gpt-4.1" });
  render(<CapabilitySettings />);
  const select = await screen.findByLabelText("Vision model");
  fireEvent.change(select, { target: { value: "" } });
  mock.get.mockResolvedValue({ ...base, visionModel: "gpt-4o" });
  act(() => mock.shared.forEach((fn) => fn({ payload: { kind: "providers" } })));
  expect(await screen.findByRole("alert")).toHaveTextContent("saved vision model changed");
  expect(select).toHaveValue("");
  fireEvent.change(select, { target: { value: "gpt-4o" } });
  expect(screen.queryByRole("alert")).toBeNull();
});
it("tests the separate capability key and saves an explicitly selected vision model", async () => {
  render(<CapabilitySettings />);
  const group = await screen.findByRole("group", { name: "OpenAI capabilities" });
  const ui = within(group);
  expect(ui.getByRole("button", { name: "Save service" })).toBeDisabled();
  fireEvent.change(ui.getByLabelText("OpenAI capabilities API key"), {
    target: { value: "isolated-capability-key" },
  });
  fireEvent.click(ui.getByRole("button", { name: "Test connection" }));
  await waitFor(() => expect(mock.test).toHaveBeenCalledWith("openai", "isolated-capability-key"));
  const job: CapabilityJob = {
    id: "test-job",
    conversationId: null,
    capability: "service-test",
    status: "completed",
    progress: 100,
    result: { type: "connection", models: ["gpt-4.1"] },
    error: null,
    updatedAt: 1,
  };
  act(() => mock.listeners.forEach((fn) => fn({ payload: { job } })));
  await waitFor(() => expect(ui.getByRole("button", { name: "Save service" })).toBeEnabled());
  fireEvent.change(ui.getByLabelText("Vision model"), { target: { value: "gpt-4.1" } });
  fireEvent.click(ui.getByRole("button", { name: "Save service" }));
  await waitFor(() =>
    expect(mock.save).toHaveBeenCalledWith("openai", "isolated-capability-key", "gpt-4.1"),
  );
  await screen.findByText("Capability service saved in Credential Manager.");
  expect(ui.getByLabelText("OpenAI capabilities API key")).toHaveValue("");
});
