import { fireEvent } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { handleChatShortcut } from "./chat-shortcuts";
it("handles navigation shortcuts and leaves editable and modal contexts alone", () => {
  const handlers = {
    newChat: vi.fn(),
    search: vi.fn(),
    composer: vi.fn(),
    sidebar: vi.fn(),
    help: vi.fn(),
  };
  const listener = (event: KeyboardEvent) => handleChatShortcut(event, handlers);
  window.addEventListener("keydown", listener);
  for (const key of ["n", "k", "l", "b", "/"])
    fireEvent.keyDown(document.body, { key, ctrlKey: true });
  for (const handler of Object.values(handlers)) expect(handler).toHaveBeenCalledTimes(1);
  const input = document.createElement("textarea");
  document.body.append(input);
  fireEvent.keyDown(input, { key: "b", ctrlKey: true });
  expect(handlers.sidebar).toHaveBeenCalledTimes(1);
  for (const key of ["n", "k", "l"]) fireEvent.keyDown(input, { key, ctrlKey: true });
  expect(handlers.newChat).toHaveBeenCalledTimes(1);
  expect(handlers.search).toHaveBeenCalledTimes(1);
  expect(handlers.composer).toHaveBeenCalledTimes(1);
  input.className = "aui-composer-input";
  for (const key of ["n", "k", "l", "b"]) fireEvent.keyDown(input, { key, ctrlKey: true });
  expect(handlers.newChat).toHaveBeenCalledTimes(2);
  expect(handlers.search).toHaveBeenCalledTimes(2);
  expect(handlers.composer).toHaveBeenCalledTimes(2);
  expect(handlers.sidebar).toHaveBeenCalledTimes(1);
  const modal = document.createElement("div");
  modal.setAttribute("role", "dialog");
  document.body.append(modal);
  fireEvent.keyDown(document.body, { key: "n", ctrlKey: true });
  expect(handlers.newChat).toHaveBeenCalledTimes(2);
  modal.remove();
  input.remove();
  window.removeEventListener("keydown", listener);
});
