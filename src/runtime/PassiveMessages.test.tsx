import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { AssistantRuntimeProvider, useLocalRuntime } from "@assistant-ui/react";
import { beforeEach, expect, it, vi } from "vitest";
import { Store, useStore } from "@/lib/store";
import type { ActiveRunSnapshot } from "@/bindings";
import userEvent from "@testing-library/user-event";

const { runStore, stop, model } = vi.hoisted(() => {
  const runStore: { current: unknown } = { current: null };
  return { runStore, stop: vi.fn(), model: vi.fn() };
});
type Run = {
  snapshot: ActiveRunSnapshot | null;
  isBusy: boolean;
  isRemoteOwner: boolean;
  stop: () => Promise<void>;
};
vi.mock("./conversation-run", () => ({
  useConversationRun: () => useStore(runStore.current as Store<Run>),
}));
vi.mock("@/features/window-controls/window-state", () => ({ useWindowVisible: () => true }));
import { Thread } from "@/components/assistant-ui/elements/thread.aui";

function Harness() {
  const runtime = useLocalRuntime(
    { run: model },
    { initialMessages: [{ id: "u", role: "user", content: [{ type: "text", text: "question" }] }] },
  );
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <Thread autoFocus={false} />
    </AssistantRuntimeProvider>
  );
}
beforeEach(() => {
  runStore.current = new Store<Run>({ snapshot: null, isBusy: false, isRemoteOwner: false, stop });
  stop.mockReset().mockResolvedValue(undefined);
  model.mockReset();
});
it("preserves the original composer draft while passive text streams and only enables native Stop", async () => {
  render(<Harness />);
  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "my private draft" } });
  const snapshot: ActiveRunSnapshot = {
    runId: "r",
    conversationId: "c",
    ownerWindow: "companion",
    assistantMessageId: "a",
    userMessageId: "u",
    provider: "openai",
    model: "m",
    lastSeq: 2,
    parts: [{ type: "text", text: "observed response" }],
    approvals: [],
    context: null,
    runtime: null,
    usage: null,
    terminal: null,
  };
  act(() =>
    (runStore.current as Store<Run>).set({ snapshot, isBusy: true, isRemoteOwner: true, stop }),
  );
  await screen.findByText("observed response");
  expect(screen.getByRole("textbox")).toBe(input);
  expect(input).toHaveValue("my private draft");
  expect(screen.getByRole("button", { name: "Send message" })).toBeDisabled();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(model).not.toHaveBeenCalled();
  const stopButton = screen.getByRole("button", { name: "Stop responding" });
  stopButton.focus();
  await userEvent.keyboard("{Enter}");
  expect(stop).toHaveBeenCalledTimes(1);
  act(() =>
    (runStore.current as Store<Run>).set({
      snapshot: { ...snapshot, terminal: { type: "run.cancelled", parts: snapshot.parts } },
      isBusy: false,
      isRemoteOwner: true,
      stop,
    }),
  );
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Stop responding" })).not.toBeInTheDocument(),
  );
  expect(screen.getByRole("textbox")).toBe(input);
  expect(input).toHaveValue("my private draft");
});
