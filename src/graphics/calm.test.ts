import { afterEach, describe, expect, it } from "vitest";

import { measureCalm } from "./controller";
import { STATE_PARAMS } from "./engine/state-params";

function box(element: HTMLElement, left: number, top: number, width: number, height: number) {
  element.getBoundingClientRect = () => new DOMRect(left, top, width, height);
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("the rain's calm zone", () => {
  it("is the visible part of the reading column, in device pixels of the window", () => {
    const container = document.createElement("div");
    const column = document.createElement("div");
    column.dataset.rainCalm = "";
    document.body.append(container, column);
    box(container, 0, 48, 1000, 700);
    // Taller than the window (a long, scrolled conversation): clipped to what is on screen.
    box(column, 300, 20, 600, 3000);

    expect(measureCalm(container, 2)).toEqual([600, 0, 1800, 1400]);
  });

  it("is absent without a column, or when the column is off screen", () => {
    const container = document.createElement("div");
    document.body.append(container);
    box(container, 0, 0, 800, 600);
    expect(measureCalm(container, 1)).toBeNull();

    const column = document.createElement("div");
    column.dataset.rainCalm = "";
    document.body.append(column);
    box(column, 900, 0, 200, 600);
    expect(measureCalm(container, 1)).toBeNull();
  });
});

describe("the rain's pace", () => {
  it("holds nearly still while waiting for approval and quickens while answering", () => {
    expect(STATE_PARAMS["awaiting-approval"].rain).toBeLessThan(0.5);
    expect(STATE_PARAMS.error.rain).toBeLessThan(STATE_PARAMS.idle.rain);
    expect(STATE_PARAMS.streaming.rain).toBeGreaterThan(STATE_PARAMS.idle.rain);
    expect(STATE_PARAMS.tool.rain).toBeGreaterThan(STATE_PARAMS.idle.rain);
  });
});
