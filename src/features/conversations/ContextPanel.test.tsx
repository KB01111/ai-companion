import { act, render, screen, waitFor, within } from "@testing-library/react";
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
import { ContextDrawer } from "./ContextDrawer";
import { ContextPanel } from "./ContextPanel";
import { historyRevision } from "@/runtime/shared-state";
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

it("filters memory categories and requires a new approval after an exact category edit", async () => {
  let memories = [
    {
      id: "preference",
      scope: "profile",
      profileId: "personal",
      kind: "preference",
      body: "Prefer concise replies",
      status: "approved",
      revision: 4,
    },
    {
      id: "fact",
      scope: "profile",
      profileId: "personal",
      kind: "fact",
      body: "Office is upstairs",
      status: "approved",
      revision: 2,
    },
  ];
  h.get.mockResolvedValue({ ...state, memories });
  h.edit.mockReset().mockImplementation(async (_id, action) => {
    if (action.type === "setMemoryKind") {
      memories = memories.map((memory) =>
        memory.id === action.id
          ? { ...memory, kind: action.kind, status: "edited", revision: memory.revision + 1 }
          : memory,
      );
    }
    return { ...state, memories };
  });
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  await user.selectOptions(await screen.findByLabelText("Filter memory category"), "preference");
  expect(screen.getByDisplayValue("Prefer concise replies")).toBeInTheDocument();
  expect(screen.queryByDisplayValue("Office is upstairs")).not.toBeInTheDocument();
  const card = screen.getByRole("group", { name: "Memory preference" });
  await user.selectOptions(within(card).getByLabelText("Memory category"), "workflow");
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "setMemoryKind",
      id: "preference",
      kind: "workflow",
      expectedRevision: 4,
    }),
  );
  expect(screen.queryByDisplayValue("Prefer concise replies")).not.toBeInTheDocument();
  await user.selectOptions(screen.getByLabelText("Filter memory category"), "workflow");
  expect(screen.getByRole("group", { name: "Memory preference" })).toHaveTextContent("edited");
  expect(screen.getByRole("group", { name: "Memory preference" })).toHaveTextContent("revision 5");
  expect(h.edit).toHaveBeenCalledTimes(1);
});

it("keeps unassigned legacy memories out of recall and binds assignment to the displayed revision", async () => {
  const memory = {
    id: "legacy",
    scope: "global",
    body: "Old preference",
    status: "approved",
    revision: 4,
    sourceConversationId: "old-chat",
    sourceMessageId: null,
    profileId: null,
    kind: "legacy",
  };
  h.get.mockResolvedValue({
    ...state,
    profile: {
      id: "personal",
      name: "Personal",
      instructions: "",
      tools: null,
      approvalMode: "review-each-action",
      provider: null,
      model: null,
      revision: 1,
    },
    unassignedMemories: [memory],
  });
  h.edit.mockResolvedValue({
    ...state,
    unassignedMemories: [],
    memories: [
      { ...memory, scope: "profile", profileId: "personal", status: "edited", revision: 5 },
    ],
  });
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  expect(
    await screen.findByRole("region", { name: "Unassigned legacy memories" }),
  ).toHaveTextContent("excluded from automatic recall");
  await user.click(screen.getByRole("button", { name: "Assign to Personal" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "assignMemory",
      id: "legacy",
      expectedRevision: 4,
      shared: false,
    }),
  );
  expect(await screen.findByLabelText("Memory text")).toHaveValue("Old preference");
  expect(
    screen.queryByRole("region", { name: "Unassigned legacy memories" }),
  ).not.toBeInTheDocument();
});
it("moves an owned preference into shared scope as an unapproved revision", async () => {
  const memory = {
    id: "preference",
    profileId: "personal",
    kind: "preference",
    scope: "profile",
    body: "Prefer concise replies",
    status: "approved",
    revision: 4,
  };
  h.get.mockResolvedValue({ ...state, memories: [memory] });
  h.edit.mockReset().mockResolvedValue({
    ...state,
    memories: [
      {
        ...memory,
        profileId: null,
        kind: "shared-preference",
        scope: "shared",
        status: "edited",
        revision: 5,
      },
    ],
  });
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  await user.click(await screen.findByRole("button", { name: "Move to shared preferences" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "assignMemory",
      id: "preference",
      expectedRevision: 4,
      shared: true,
    }),
  );
  expect(screen.getByRole("group", { name: "Memory preference" })).toHaveTextContent(
    "shared-preference · shared · edited · revision 5",
  );
  expect(h.edit).toHaveBeenCalledTimes(1);
});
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

it("requires saving dirty memory text inactive before approving the displayed revision", async () => {
  let memory = {
    id: "m",
    scope: "chat",
    scopeId: "c",
    body: "Stored A",
    status: "proposed",
    revision: 1,
    sourceConversationId: "c",
    sourceMessageId: null,
  };
  h.get.mockResolvedValue({ ...state, memories: [memory] });
  h.edit.mockReset().mockImplementation(async (_id, action) => {
    if (action.type === "reviewMemory")
      memory = {
        ...memory,
        body: action.body ?? memory.body,
        status: action.status,
        revision: memory.revision + 1,
      };
    return { ...state, memories: [memory] };
  });
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  const text = await screen.findByLabelText("Memory text");
  await user.clear(text);
  await user.type(text, "Displayed B");
  const approve = screen.getByRole("button", { name: "Approve" });
  expect(approve).toBeDisabled();
  await user.click(approve);
  expect(h.edit).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Save edit" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "reviewMemory",
      id: "m",
      status: "edited",
      body: "Displayed B",
      expectedRevision: 1,
    }),
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled());
  expect(screen.getByLabelText("Memory text")).toHaveValue("Displayed B");
  await user.click(screen.getByRole("button", { name: "Approve" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "reviewMemory",
      id: "m",
      status: "approved",
      body: null,
      expectedRevision: 2,
    }),
  );
});

it("keeps an edit bound to its original revision after another window refreshes the memory", async () => {
  const original = {
    id: "stale",
    scope: "chat",
    scopeId: "c",
    body: "Original A",
    status: "proposed",
    revision: 1,
    sourceConversationId: "c",
    sourceMessageId: null,
  };
  h.get.mockResolvedValue({ ...state, memories: [original] });
  h.edit.mockReset().mockRejectedValue(new Error("Memory changed. Review current text."));
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  const text = await screen.findByLabelText("Memory text");
  await user.clear(text);
  await user.type(text, "Local B");
  h.get.mockResolvedValue({
    ...state,
    memories: [{ ...original, body: "Other window C", status: "edited", revision: 2 }],
  });
  act(() => historyRevision.update((n) => n + 1));
  await screen.findByText(/revision 2/);
  expect(text).toHaveValue("Local B");
  expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Save edit" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenCalledWith("c", {
      type: "reviewMemory",
      id: "stale",
      status: "edited",
      body: "Local B",
      expectedRevision: 1,
    }),
  );
  await screen.findByRole("alert");
  await user.click(screen.getByRole("button", { name: "Discard edits" }));
  expect(text).toHaveValue("Other window C");
  expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
});

it("preserves later typing during a successful save and reviews it against the saved revision", async () => {
  const original = {
    id: "inflight",
    scope: "chat",
    scopeId: "c",
    body: "Original A",
    status: "proposed",
    revision: 1,
    sourceConversationId: "c",
    sourceMessageId: null,
  };
  let finish!: (value: unknown) => void;
  h.get.mockResolvedValue({ ...state, memories: [original] });
  h.edit
    .mockReset()
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValue({
      ...state,
      memories: [{ ...original, body: "Later C", status: "edited", revision: 3 }],
    });
  render(<ContextPanel />);
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Chat context" }));
  const text = await screen.findByLabelText("Memory text");
  await user.clear(text);
  await user.type(text, "Saved B");
  await user.click(screen.getByRole("button", { name: "Save edit" }));
  await user.clear(text);
  await user.type(text, "Later C");
  await act(async () =>
    finish({
      ...state,
      memories: [{ ...original, body: "Saved B", status: "edited", revision: 2 }],
    }),
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Save edit" })).toBeEnabled());
  expect(text).toHaveValue("Later C");
  expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Save edit" }));
  await waitFor(() =>
    expect(h.edit).toHaveBeenLastCalledWith("c", {
      type: "reviewMemory",
      id: "inflight",
      status: "edited",
      body: "Later C",
      expectedRevision: 2,
    }),
  );
});

it("renders ContextDrawer as a right-docked slide-over with telemetry and organized sections", async () => {
  h.get.mockResolvedValue(state);
  render(<ContextDrawer />);
  await userEvent.click(screen.getByRole("button", { name: "Chat context" }));
  const dialog = await screen.findByRole("dialog", { name: "Chat context" });
  expect(dialog.className).toContain("slide-in-from-right");
  expect(dialog.className).toContain("bg-[#0F1623]/95");
  expect(await screen.findByText(/Model capacity: 128000 tokens/)).toBeInTheDocument();
  expect(screen.getByText(/System Telemetry & Session/i)).toBeInTheDocument();
  expect(screen.getByText(/Persona, Profile & Presets/i)).toBeInTheDocument();
  expect(screen.getByText(/Active Memories & Transfers/i)).toBeInTheDocument();
});
