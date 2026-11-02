import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
vi.mock("@/components/assistant-ui/elements/thread-list.aui", () => ({
  ThreadList: () => <button>Saved conversation</button>,
}));
import { ConversationDrawer } from "./ConversationDrawer";
it("treats conversation history as a dialog and consumes Escape before window hide", () => {
  const close = vi.fn();
  render(<ConversationDrawer open onClose={close} />);
  const dialog = screen.getByRole("dialog", { name: "Conversations" });
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(close).toHaveBeenCalledOnce();
});
