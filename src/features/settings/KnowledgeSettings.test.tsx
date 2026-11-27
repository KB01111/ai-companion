import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { KnowledgeState } from "@/bindings";

const { api } = vi.hoisted(() => ({
  api: {
    updateSettings: vi.fn(),
    getSettings: vi.fn(),
    knowledgeState: vi.fn(),
    knowledgeConfigure: vi.fn(),
    knowledgeAddNote: vi.fn(),
    knowledgeAddFile: vi.fn(),
    knowledgeRemove: vi.fn(),
    knowledgeSearch: vi.fn(),
  },
}));
vi.mock("@/lib/tauri", () => ({ api, errorMessage: (e: Error) => e.message }));

import { noticeStore } from "@/features/notices/notice-store";
import { KnowledgeSettings } from "./KnowledgeSettings";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

const empty: KnowledgeState = {
  embedding: null,
  needsEmbeddingModel: false,
  remoteSync: false,
  documents: [],
  passages: 0,
};
const configured: KnowledgeState = {
  ...empty,
  embedding: { provider: "openai", model: "text-embedding-3-small", dimension: 1536, local: false },
};
const stocked: KnowledgeState = {
  ...configured,
  documents: [
    { id: "d1", title: "Brewing", origin: "note", bytes: 420, passages: 1, createdAt: 0 },
    { id: "d2", title: "manual.pdf", origin: "file", bytes: 52_000, passages: 48, createdAt: 0 },
  ],
  passages: 49,
};

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  Object.values(api).forEach((fn) => fn.mockReset());
  api.updateSettings.mockImplementation((patch: object) =>
    Promise.resolve({ ...settingsStore.get(), ...patch }),
  );
});
afterEach(() => noticeStore.set([]));

it("asks for an embedding model first and saves the chosen preset after one check", async () => {
  api.knowledgeState.mockResolvedValue(empty);
  api.knowledgeConfigure.mockResolvedValue(configured);
  render(<KnowledgeSettings />);
  expect(await screen.findByRole("status")).toHaveTextContent("Needs a model");
  expect(screen.getByRole("button", { name: /Add file/ })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Write a note" })).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  expect(api.knowledgeConfigure).toHaveBeenCalledWith({
    provider: "openai",
    model: "text-embedding-3-small",
    dimension: 1536,
  });
  // Once saved the choice is shown, not offered again, and the user is told where text goes.
  expect(await screen.findByText(/To OpenAI to be embedded/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Check and save" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Add file/ })).toBeEnabled();
});

it("takes a custom local model only with a name and a valid dimension", async () => {
  api.knowledgeState.mockResolvedValue(empty);
  api.knowledgeConfigure.mockRejectedValue(new Error("The model did not return a usable vector."));
  render(<KnowledgeSettings />);
  await userEvent.click(await screen.findByRole("radio", { name: /Local or custom/ }));
  const save = screen.getByRole("button", { name: "Check and save" });
  expect(save).toBeDisabled();
  await userEvent.type(screen.getByRole("textbox", { name: "Model name" }), " nomic-embed-text ");
  const dimension = screen.getByRole("textbox", { name: "Dimension" });
  await userEvent.clear(dimension);
  expect(save).toBeDisabled();
  await userEvent.type(dimension, "7x68");
  await userEvent.click(save);
  expect(api.knowledgeConfigure).toHaveBeenCalledWith({
    provider: "openai",
    model: "nomic-embed-text",
    dimension: 768,
  });
  // A failed check leaves the form in place so the user can correct it.
  expect(await screen.findByRole("alert")).toHaveTextContent("did not return a usable vector");
  expect(screen.getByRole("button", { name: "Check and save" })).toBeInTheDocument();
});

it("is off until switched on, and saves the passage count", async () => {
  api.knowledgeState.mockResolvedValue(stocked);
  render(<KnowledgeSettings />);
  expect(await screen.findByRole("status")).toHaveTextContent("Off");
  expect(screen.getByText("2 documents · 49 passages indexed on this device")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("switch", { name: "Use in Personal chats" }));
  expect(api.updateSettings).toHaveBeenLastCalledWith({ knowledgeBaseEnabled: true });
  expect(await screen.findByRole("status")).toHaveTextContent("In use");
  await userEvent.selectOptions(screen.getByRole("combobox", { name: "Passages per search" }), "8");
  expect(api.updateSettings).toHaveBeenLastCalledWith({ knowledgeBaseResults: 8 });
});

it("adds a note, keeps the draft when saving fails, and removes a document", async () => {
  api.knowledgeState.mockResolvedValue(configured);
  api.knowledgeAddNote.mockRejectedValueOnce(new Error("The embedding model did not answer."));
  api.knowledgeAddNote.mockResolvedValue(stocked);
  api.knowledgeRemove.mockResolvedValue({ ...stocked, documents: [stocked.documents[1]!] });
  render(<KnowledgeSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Write a note" }));
  const form = screen.getByRole("form", { name: "New note" });
  const add = within(form).getByRole("button", { name: "Add to knowledge base" });
  expect(add).toBeDisabled();
  await userEvent.type(within(form).getByRole("textbox", { name: "Note title" }), "Brewing");
  await userEvent.type(within(form).getByRole("textbox", { name: "Note text" }), "Green tea, 80°.");
  await userEvent.click(add);
  expect(api.knowledgeAddNote).toHaveBeenCalledWith("Brewing", "Green tea, 80°.");
  expect(await screen.findByRole("alert")).toHaveTextContent("did not answer");
  expect(within(form).getByRole("textbox", { name: "Note text" })).toHaveValue("Green tea, 80°.");
  await userEvent.click(add);
  const list = await screen.findByRole("list", { name: "Indexed documents" });
  expect(screen.queryByRole("form", { name: "New note" })).not.toBeInTheDocument();
  expect(within(list).getAllByRole("listitem")).toHaveLength(2);
  await userEvent.click(screen.getByRole("button", { name: "Remove Brewing" }));
  expect(api.knowledgeRemove).toHaveBeenCalledWith("d1");
  expect(await within(list).findAllByRole("listitem")).toHaveLength(1);
});

it("adds a file through the native picker and ignores a cancelled pick", async () => {
  api.knowledgeState.mockResolvedValue(configured);
  api.knowledgeAddFile.mockResolvedValueOnce(null).mockResolvedValue(stocked);
  render(<KnowledgeSettings />);
  const add = await screen.findByRole("button", { name: /Add file/ });
  await userEvent.click(add);
  expect(screen.queryByRole("list", { name: "Indexed documents" })).not.toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  await userEvent.click(add);
  expect(await screen.findByText("manual.pdf")).toBeInTheDocument();
});

it("shows what a search returns, including when nothing matches", async () => {
  api.knowledgeState.mockResolvedValue(stocked);
  api.knowledgeSearch.mockResolvedValueOnce([
    { documentId: "d1", title: "Brewing", passage: 1, text: "Green tea, 80°.", score: 0.874 },
  ]);
  api.knowledgeSearch.mockResolvedValue([]);
  render(<KnowledgeSettings />);
  const search = await screen.findByRole("button", { name: "Search" });
  expect(search).toBeDisabled();
  await userEvent.type(screen.getByRole("textbox", { name: "Try a search" }), "tea temperature");
  await userEvent.click(search);
  expect(api.knowledgeSearch).toHaveBeenCalledWith("tea temperature");
  const results = await screen.findByRole("list", { name: "Search results" });
  expect(results).toHaveTextContent("Brewing · passage 1");
  expect(results).toHaveTextContent("87% match");
  await userEvent.click(search);
  expect(await screen.findByText("No passage matched.")).toBeInTheDocument();
});
