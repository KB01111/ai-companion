import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";

import { setAgentVisual } from "@/graphics/agent-state";

import { WorkingIndicator } from "./WorkingIndicator";

/** What a screen reader reads from a node: its text minus anything aria-hidden, at any depth. */
const spoken = (node: Node): string => {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (!(node instanceof Element) || node.getAttribute("aria-hidden") === "true") return "";
  return [...node.childNodes].map(spoken).join("");
};

afterEach(() => act(() => setAgentVisual("idle")));

it("tells a screen reader what the assistant is doing, in words, as the state changes", () => {
  act(() => setAgentVisual("streaming"));
  render(<WorkingIndicator />);
  const status = screen.getByRole("status");
  expect(status).toHaveAttribute("aria-live", "polite");
  expect(status).toHaveAttribute("aria-atomic", "true");
  expect(spoken(status)).toBe("Assistant is working");

  act(() => setAgentVisual("thinking"));
  expect(spoken(status)).toBe("Thinking");

  act(() => setAgentVisual("awaiting-approval"));
  expect(spoken(status)).toBe("Waiting for you");
});

it("keeps the orb and the morphing letters out of the accessibility tree", () => {
  act(() => setAgentVisual("thinking"));
  const { container } = render(<WorkingIndicator />);
  const orb = container.querySelector("[data-slot='aui_assistant-message-indicator']");
  expect(orb).toHaveAttribute("aria-hidden", "true");
  // Only the one visually hidden sentence is exposed; the visible label is aria-hidden.
  expect(spoken(screen.getByRole("status"))).toBe("Thinking");
});

it("does not count text inside a nested aria-hidden element as spoken", () => {
  const host = document.createElement("div");
  host.innerHTML = '<span>Said</span><span><b aria-hidden="true">Hidden</b></span>';
  expect(spoken(host)).toBe("Said");
});
