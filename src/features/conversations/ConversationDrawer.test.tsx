import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { ConversationDrawer } from "./ConversationDrawer";

vi.mock("@/components/assistant-ui/elements/thread-list.aui", () => ({
  ThreadList: () => <input aria-label="Search threads" />,
}));

function Harness() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <TooltipIconButton tooltip="Conversations" onClick={() => setOpen(true)}>
        <svg aria-hidden="true" />
      </TooltipIconButton>
      <ConversationDrawer open={open} onClose={() => setOpen(false)} />
    </>
  );
}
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
