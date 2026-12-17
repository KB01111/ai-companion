import { afterEach, expect, it, vi } from "vitest";

import { armSendMorph, playSendMorph } from "./send-morph";

const rect = (left: number, top: number, width: number, height: number) =>
  ({
    left,
    top,
    width,
    height,
    x: left,
    y: top,
    right: left + width,
    bottom: top + height,
  }) as DOMRect;

function element(box: DOMRect) {
  const node = document.createElement("div");
  node.getBoundingClientRect = () => box;
  document.body.append(node);
  return node;
}

function stubAnimate(node: HTMLElement) {
  let resolve: () => void = () => undefined;
  const finished = new Promise<void>((r) => (resolve = r));
  const animate = vi.fn(() => ({ finished, cancel: vi.fn() }) as unknown as Animation);
  node.animate = animate;
  HTMLElement.prototype.animate = animate;
  return { animate, land: () => resolve() };
}

afterEach(() => {
  document.body.replaceChildren();
  // @ts-expect-error restore jsdom, which has no Web Animations
  delete HTMLElement.prototype.animate;
});

it("grows the bubble of the message the composer just sent out of the composer", async () => {
  const composer = element(rect(10, 300, 400, 56));
  const bubble = element(rect(200, 120, 180, 40));
  const row = document.createElement("div");
  row.dataset.slot = "aui_user-message-root";
  const wrapper = document.createElement("div");
  wrapper.append(bubble);
  row.append(wrapper);
  document.body.append(row);
  const { animate, land } = stubAnimate(bubble);

  armSendMorph(composer, "Hello  there\n");
  const stop = playSendMorph(bubble, "Hello there");

  expect(stop).toBeTypeOf("function");
  expect(bubble.dataset.morphing).toBe("true");
  const ghost = document.querySelector(".send-morph");
  expect(ghost).toHaveTextContent("Hello there");
  expect(animate).toHaveBeenCalled();

  land();
  await vi.waitFor(() => expect(document.querySelector(".send-morph")).toBeNull());
  expect(bubble.dataset.morphing).toBeUndefined();
  expect(row).toHaveAttribute("data-morphed", "true");
});

it("leaves other messages to their ordinary arrival", () => {
  const composer = element(rect(10, 300, 400, 56));
  const bubble = element(rect(200, 120, 180, 40));
  stubAnimate(bubble);

  // Nothing armed: history, or a message from another window.
  expect(playSendMorph(bubble, "Hello")).toBeNull();
  // Armed for a different text: not this message.
  armSendMorph(composer, "Something else");
  expect(playSendMorph(bubble, "Hello")).toBeNull();
  // A hidden layout has nowhere to land.
  armSendMorph(composer, "Hello");
  expect(playSendMorph(element(rect(0, 0, 0, 0)), "Hello")).toBeNull();
  expect(document.querySelector(".send-morph")).toBeNull();
});
