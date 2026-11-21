import { act, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { agentVisualStore } from "@/graphics/agent-state";
import type { AgentVisualState } from "@/graphics/protocol";

import { Logo, LogoTile } from "./Logo";
import { LOGO_INTRO_MS, resolveLogoState } from "./logo-state";
import { BRAND, MARK, arcPath } from "./mark-geometry.mjs";

const states: AgentVisualState[] = [
  "idle",
  "thinking",
  "streaming",
  "tool",
  "awaiting-approval",
  "completed",
  "error",
];

beforeEach(() => agentVisualStore.set("idle"));
afterEach(() => vi.restoreAllMocks());

const svgOf = (container: HTMLElement) => container.querySelector<HTMLElement>(".helios-logo")!;
const reducedMotion = (matches: boolean) =>
  vi.spyOn(window, "matchMedia").mockReturnValue({ matches } as MediaQueryList);

it.each(states)("maps the agent state %s to the same logo animation", (state) => {
  expect(resolveLogoState({ visual: state, intro: false, reducedMotion: false })).toBe(state);
});

it("lets an explicit animation, none, the intro and reduced motion override the agent state", () => {
  const base = { visual: "streaming", intro: false, reducedMotion: false } as const;
  expect(resolveLogoState({ ...base, animation: "tool" })).toBe("tool");
  expect(resolveLogoState({ ...base, animation: "none" })).toBe("static");
  expect(resolveLogoState({ ...base, intro: true })).toBe("intro");
  expect(resolveLogoState({ ...base, animation: "thinking", intro: true })).toBe("intro");
  expect(resolveLogoState({ ...base, intro: true, reducedMotion: true })).toBe("static");
  expect(resolveLogoState({ ...base, animation: "error", reducedMotion: true })).toBe("static");
});

it("follows the agent's visual state while it runs", () => {
  const { container } = render(<Logo />);
  expect(svgOf(container)).toHaveAttribute("data-logo-state", "idle");
  for (const state of states) {
    act(() => agentVisualStore.set(state));
    expect(svgOf(container)).toHaveAttribute("data-logo-state", state);
  }
});

it("ignores the agent state when an animation is forced", () => {
  agentVisualStore.set("streaming");
  const { container } = render(<Logo animation="none" />);
  expect(svgOf(container)).toHaveAttribute("data-logo-state", "static");
});

it("renders a complete, still mark under reduced motion, with no intro or state animation", () => {
  reducedMotion(true);
  agentVisualStore.set("thinking");
  const { container } = render(<Logo intro />);
  const svg = svgOf(container);
  expect(svg).toHaveAttribute("data-logo-state", "static");
  for (const part of ["core", "arc-outer", "spark"]) {
    expect(svg.querySelector(`[data-part="${part}"]`), part).not.toBeNull();
  }
  expect(svg.querySelectorAll("[style*=animation]")).toHaveLength(0);
});

it("is stilled by the global reduced-motion stylesheet rule, which carries the CSS-driven animations", () => {
  // Vitest does not load CSS, and the logo animations live in index.css, so the inline-style check
  // above cannot see them. Assert the stylesheet rule that silences every animation instead.
  const css = readFileSync(resolve(process.cwd(), "src/styles/index.css"), "utf8");
  const block = css.match(
    /@media \(prefers-reduced-motion: reduce\), \(forced-colors: active\) \{[\s\S]*?\n\}/,
  )?.[0];
  expect(block).toBeDefined();
  expect(block).toMatch(/\*,\s*\*::before,\s*\*::after/);
  expect(block).toMatch(/animation: none !important/);
  expect(css).toMatch(/\.logo-|data-logo-state/); // the animations that rule must cover exist
});

it("plays the draw-on intro once, then settles into the agent state", () => {
  vi.useFakeTimers();
  reducedMotion(false);
  agentVisualStore.set("thinking");
  const { container } = render(<Logo intro />);
  expect(svgOf(container)).toHaveAttribute("data-logo-state", "intro");
  act(() => void vi.advanceTimersByTime(LOGO_INTRO_MS + 1));
  expect(svgOf(container)).toHaveAttribute("data-logo-state", "thinking");
});

it("draws the shared geometry in the shared brand colours", () => {
  const { container } = render(<Logo />);
  const paths = [...container.querySelectorAll('[data-part^="arc"] path')].map((p) =>
    p.getAttribute("d"),
  );
  expect(paths).toEqual(MARK.full.arcs.map((arc) => arcPath(arc)));
  const stops = [...container.querySelectorAll("linearGradient stop")]
    .map((s) => s.getAttribute("style"))
    .join(" ");
  expect(stops).toContain(BRAND.teal);
  expect(stops).toContain(BRAND.indigo);
  expect(stops).toContain(BRAND.orchid);
});

it("drops the spark in the small variant", () => {
  const { container } = render(<Logo variant="small" />);
  expect(container.querySelector('[data-part="spark"]')).toBeNull();
  expect(container.querySelector('[data-part="arc-outer"]')).not.toBeNull();
});

it("puts the mark on a CSS tile instead of a bitmap and tracks live agent state on the tile", () => {
  const { container } = render(<LogoTile interactive />);
  expect(container.querySelector("img")).toBeNull();
  const tile = container.querySelector(".logo-tile");
  expect(tile).toHaveAttribute("data-logo-tile-state", "idle");
  expect(container.querySelector(".logo-tile .helios-logo")).toHaveAttribute(
    "data-logo-interactive",
  );
  act(() => agentVisualStore.set("thinking"));
  expect(tile).toHaveAttribute("data-logo-tile-state", "thinking");
  act(() => agentVisualStore.set("streaming"));
  expect(tile).toHaveAttribute("data-logo-tile-state", "streaming");
});
