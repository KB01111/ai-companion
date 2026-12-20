import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { workspacePageStore } from "@/features/workspace/workspace-page";
import { ConversationDrawer } from "./ConversationDrawer";

vi.mock("@/components/assistant-ui/elements/thread-list.aui", () => ({
  ThreadList: () => (
    <>
      <button type="button" data-slot="aui_thread-list-new">
        New conversation
      </button>
      <input aria-label="Search threads" />
    </>
  ),
}));

function Harness({ fromPill = false }: { fromPill?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <TooltipIconButton tooltip="Conversations" onClick={() => setOpen(true)}>
        <svg aria-hidden="true" />
      </TooltipIconButton>
      <textarea className="aui-composer-input" aria-label="Draft" />
      <ConversationDrawer open={open} onClose={() => setOpen(false)} returnToComposer={fromPill} />
    </>
  );
}
it("returns to the draft when the pill that opened history is no longer visible", async () => {
  render(<Harness fromPill />);
  fireEvent.click(screen.getByRole("button", { name: "Conversations" }));
  fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
  await waitFor(() => expect(screen.getByLabelText("Draft")).toHaveFocus());
});

it("returns keyboard focus to the history control after Escape closes the drawer", async () => {
  render(<Harness />);
  const trigger = screen.getByRole("button", { name: "Conversations" });
  fireEvent.click(trigger);
  await screen.findByRole("dialog");
  screen.getByRole("textbox", { name: "Search threads" }).focus();
  fireEvent.keyDown(document, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  await waitFor(() => expect(trigger).toHaveFocus());
});

it("treats conversation history as a dialog and consumes Escape before window hide", () => {
  const close = vi.fn();
  render(<ConversationDrawer open onClose={close} />);
  const dialog = screen.getByRole("dialog", { name: "Conversations" });
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(close).toHaveBeenCalledOnce();
});

it("returns to chat and closes the drawer when picking or starting a conversation", () => {
  const close = vi.fn();
  workspacePageStore.set("devops");
  render(<ConversationDrawer open onClose={close} />);
  fireEvent.click(screen.getByRole("button", { name: "New conversation" }));
  expect(workspacePageStore.get()).toBe("chat");
  expect(close).toHaveBeenCalledOnce();
});
