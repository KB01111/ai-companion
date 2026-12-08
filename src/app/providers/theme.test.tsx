import { renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { Accent, Theme } from "@/bindings";

import { useApplyAccent, useApplyTheme } from "./theme";

/*
 * A look change runs inside a view transition, whose callback fires on a later frame. When a newer
 * change arrives first (a late committed settings event right behind an optimistic one), the older
 * callback must not be the one that decides what the document shows.
 */

type Callback = () => void;
let pending: Callback[] = [];
const root = document.documentElement;

/** Run the transition callbacks the browser has been waiting to paint, oldest first. */
const nextFrame = () => {
  const due = pending;
  pending = [];
  for (const callback of due) callback();
};

beforeEach(() => {
  pending = [];
  root.dataset.windowVisible = "true";
  delete root.dataset.accent;
  delete root.dataset.theme;
  root.classList.remove("dark");
  Object.defineProperty(document, "startViewTransition", {
    configurable: true,
    value: (callback: Callback) => {
      pending.push(callback);
      return { ready: Promise.resolve(), finished: Promise.resolve() };
    },
  });
  vi.stubGlobal("matchMedia", () => ({
    matches: false,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  }));
});

afterEach(() => {
  Reflect.deleteProperty(document, "startViewTransition");
  vi.unstubAllGlobals();
  delete root.dataset.windowVisible;
});

it("ends on the accent that was asked for last when a newer change lands before the frame", () => {
  const view = renderHook(({ accent }: { accent: Accent }) => useApplyAccent(accent), {
    initialProps: { accent: "midnight" },
  });
  expect(root.dataset.accent).toBe("midnight"); // startup applies at once

  view.rerender({ accent: "ember" }); // the optimistic change
  nextFrame();
  expect(root.dataset.accent).toBe("ember");

  view.rerender({ accent: "midnight" }); // a late event from an older commit
  view.rerender({ accent: "ember" }); // and the newer commit right behind it
  nextFrame();
  expect(root.dataset.accent).toBe("ember");
});

it("keeps the accent it already has when a change is undone before the frame", () => {
  const view = renderHook(({ accent }: { accent: Accent }) => useApplyAccent(accent), {
    initialProps: { accent: "midnight" },
  });
  view.rerender({ accent: "ember" });
  view.rerender({ accent: "midnight" });
  nextFrame();
  expect(root.dataset.accent).toBe("midnight");
});

it("ends on the theme that was asked for last when a newer change lands before the frame", () => {
  const view = renderHook(({ theme }: { theme: Theme }) => useApplyTheme(theme), {
    initialProps: { theme: "dark" },
  });
  expect(root.dataset.theme).toBe("dark");

  view.rerender({ theme: "light" });
  view.rerender({ theme: "dark" });
  nextFrame();
  expect(root.dataset.theme).toBe("dark");
  expect(root.classList.contains("dark")).toBe(true);

  view.rerender({ theme: "light" });
  nextFrame();
  expect(root.dataset.theme).toBe("light");
  expect(root.classList.contains("dark")).toBe(false);
});
