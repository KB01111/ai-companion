import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";

import { setAgentVisual } from "@/graphics/agent-state";

import { WorkingIndicator } from "./WorkingIndicator";

/** What a screen reader reads from the live region: its text minus anything aria-hidden. */
const spoken = (element: Element) =>
  [...element.children]
    .filter((child) => child.getAttribute("aria-hidden") !== "true")
    .map((child) => child.textContent)
    .join("");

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
  const exposed = [...screen.getByRole("status").children].filter(
    (child) => child.getAttribute("aria-hidden") !== "true",
  );
  expect(exposed.map((child) => child.textContent)).toEqual(["Thinking"]);
});
