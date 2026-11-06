import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { SyncStatus, VectorConfig } from "@/bindings";

const mocks = vi.hoisted(() => ({
  status: vi.fn(),
  configure: vi.fn(),
  upsert: vi.fn(),
  search: vi.fn(),
  delete: vi.fn(),
  setText: vi.fn(),
  close: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    composer: () => ({ getState: () => ({ text: "Existing draft" }), setText: mocks.setText }),
  }),
}));
vi.mock("@/features/window-controls/window-state", () => ({ closeSettings: mocks.close }));
vi.mock("@/lib/tauri", () => ({
  api: {
    vectorSyncStatus: mocks.status,
    vectorConfigure: mocks.configure,
    vectorUpsert: mocks.upsert,
    vectorSearch: mocks.search,
    vectorDelete: mocks.delete,
  },
  errorMessage: String,
}));
import { VectorSettings } from "./VectorSettings";

const config: VectorConfig = {
  dimension: 1536,
  distance: "cosine",
  embedding: { provider: "openai", model: "text-embedding-3-small" },
  remote: null,
};
const status = (configured = true): SyncStatus => ({
  config: configured ? config : null,
  configured,
  remoteEnabled: false,
  pending: 0,
  attempts: 0,
  nextRetryMs: null,
  lastScrollMs: null,
  lastError: null,
});
beforeEach(() => {
  vi.clearAllMocks();
  mocks.status.mockResolvedValue(status());
  mocks.configure.mockResolvedValue(status());
  mocks.upsert.mockResolvedValue({});
  mocks.delete.mockResolvedValue({});
  mocks.search.mockResolvedValue([
    { id: "note-id", source: "Meeting", text: "Selected note", distance: 0.1, updatedAtMs: 1 },
  ]);
});

it("sets up local notes without uploading a synthetic document or sending credentials", async () => {
  mocks.status.mockResolvedValue(status(false));
  render(<VectorSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Set up saved notes" }));
  expect(mocks.configure).toHaveBeenCalledWith({ config, remoteApiKey: null });
  expect(mocks.upsert).not.toHaveBeenCalled();
});

it("requires destination-specific consent before attaching cloud sync", async () => {
  render(<VectorSettings />);
  await screen.findByText(/Local storage/);
  await userEvent.click(screen.getByText("Optional cloud sync"));
  await userEvent.type(
    screen.getByLabelText("Qdrant HTTPS endpoint"),
    "https://example.cloud.qdrant.io:6334",
  );
  await userEvent.type(screen.getByLabelText("Collection"), "notes");
  await userEvent.type(screen.getByLabelText("Qdrant API key"), "private-test-key");
  const connect = screen.getByRole("button", { name: "Connect cloud sync" });
  expect(connect).toBeDisabled();
  await userEvent.click(screen.getByRole("checkbox", { name: /I agree to sync/ }));
  await userEvent.type(screen.getByLabelText("Collection"), "2");
  expect(connect).toBeDisabled();
  await userEvent.click(screen.getByRole("checkbox", { name: /I agree to sync/ }));
  await userEvent.click(connect);
  expect(mocks.configure).toHaveBeenCalledWith({
    config: {
      ...config,
      remote: { endpoint: "https://example.cloud.qdrant.io:6334", collection: "notes2" },
    },
    remoteApiKey: "private-test-key",
  });
  await waitFor(() => expect(screen.getByLabelText("Qdrant API key")).toHaveValue(""));
});

it("saves only entered notes and adds only a selected search result while preserving the draft", async () => {
  render(<VectorSettings />);
  await screen.findByLabelText("Note");
  await userEvent.type(screen.getByLabelText("Source or title"), "Meeting");
  await userEvent.type(screen.getByLabelText("Note"), "Selected note");
  await userEvent.click(screen.getByRole("button", { name: "Save note" }));
  expect(mocks.upsert).toHaveBeenCalledWith(
    expect.objectContaining({
      text: "Selected note",
      source: "Meeting",
      config: null,
      remoteApiKey: null,
    }),
  );
  await userEvent.type(screen.getByLabelText("Search saved notes"), "meeting");
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  await screen.findByText("Selected note");
  expect(mocks.setText).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Add to current draft" }));
  expect(mocks.setText).toHaveBeenCalledWith(
    "Existing draft\n\nReference note (Meeting):\nSelected note",
  );
  expect(mocks.close).toHaveBeenCalledOnce();
});

it("deletes the selected note and reports provider failures without changing the draft", async () => {
  render(<VectorSettings />);
  const input = await screen.findByLabelText("Search saved notes");
  await userEvent.type(input, "meeting");
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  await userEvent.click(await screen.findByRole("button", { name: "Delete note" }));
  expect(mocks.delete).toHaveBeenCalledWith({ id: "note-id", updatedAtMs: null });
  await waitFor(() => expect(screen.queryByText("Selected note")).not.toBeInTheDocument());
  mocks.search.mockRejectedValue(new Error("Provider unavailable"));
  fireEvent.submit(input.closest("form")!);
  expect(await screen.findByRole("alert")).toHaveTextContent("Provider unavailable");
  expect(mocks.setText).not.toHaveBeenCalled();
});
