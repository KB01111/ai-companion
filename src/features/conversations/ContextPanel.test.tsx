import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi, it, expect } from "vitest";
const h = vi.hoisted(() => ({ edit: vi.fn(), get: vi.fn(), temporary: vi.fn(), switch: vi.fn() }));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threads: () => ({ switchToThread: h.switch }),
    threadListItem: () => ({ initialize: async () => ({ remoteId: "c" }) }),
  }),
  useAuiState: () => "c",
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    getContext: h.get,
    editContext: h.edit,
    listTools: async () => [],
    createTemporaryChat: h.temporary,
    getConversation: async () => ({ id: "c" }),
  },
  errorMessage: String,
}));
import { ContextPanel } from "./ContextPanel";
const state = {
  config: { projectId: null, presetId: null, instructions: "", reasoning: null },
  projects: [],
  presets: [],
  memories: [],
  knowledge: [],
  summaries: [],
  usedMemoryIds: [],
  usedMemories: [],
  citations: [],
  temporary: false,
  metadata: {
    contextWindow: 128000,
    vision: true,
    reasoningLevels: [],
    source: "built-in supported model limit",
  },
};
it("creates a real project and assigns the current chat", async () => {
  h.get.mockResolvedValue(state);
  h.edit.mockImplementation(async (_id, action) =>
    action.type === "saveProject"
      ? { ...state, projects: [{ id: "p", title: "Research", instructions: "", libraryId: "l" }] }
      : state,
  );
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  await user.type(await screen.findByLabelText("Project name"), "Research");
  await user.click(screen.getByRole("button", { name: "Create project" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith(
      "c",
      expect.objectContaining({
        type: "configure",
        config: expect.objectContaining({ projectId: "p" }),
      }),
    ),
  );
});
it("starts a temporary chat through the backend", async () => {
  h.get.mockResolvedValue(state);
  h.temporary.mockResolvedValue({ id: "temporary-owned" });
  render(<ContextPanel />);
  await userEvent.click(screen.getByRole("button", { name: "Chat context" }));
  await userEvent.click(await screen.findByRole("button", { name: "New temporary chat" }));
  await waitFor(() => expect(h.switch).toHaveBeenCalledWith("temporary-owned"));
});
