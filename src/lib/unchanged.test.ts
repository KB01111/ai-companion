import { expect, it } from "vitest";

import { unchanged } from "./unchanged";

it("keeps the previous reference when a poll returned equal data", () => {
  const previous = { schedules: [{ id: "a", paused: false }], runs: [] };
  expect(unchanged({ schedules: [{ id: "a", paused: false }], runs: [] })(previous)).toBe(previous);
});

it("takes the new value when anything differs", () => {
  const previous = [{ id: "a", paused: false }];
  const next = [{ id: "a", paused: true }];
  expect(unchanged(next)(previous)).toBe(next);
});
