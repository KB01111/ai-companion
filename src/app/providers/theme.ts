import { useEffect, useRef } from "react";

import type { Accent, Theme } from "@/bindings";

/*
 * public/theme-boot.js reads these keys before React mounts, so the first paint already uses the
 * saved theme and accent instead of the static dark default. They are a per-viewer cache of the
 * saved settings; the settings store stays the source of truth.
 */
const THEME_CACHE_KEY = "helios-theme";
const ACCENT_CACHE_KEY = "helios-accent";

function cache(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Storage can be blocked; the first paint then falls back to the static dark default.
  }
}

/**
 * Apply a look change as a short cross-fade instead of a hard cut. The first application (startup)
 * is instant, and so is any change while reduced motion is on, the window is hidden or the
 * webview has no View Transitions support.
 */
function applyLook(apply: () => void, animate: boolean): void {
  const root = document.documentElement;
  const canAnimate =
    animate &&
    typeof document.startViewTransition === "function" &&
    root.dataset.windowVisible === "true" &&
    !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (!canAnimate) {
    apply();
    return;
  }
  try {
    const transition = document.startViewTransition(apply);
    // A newer change skips this one; that is expected, not an error.
    transition.ready.catch(() => undefined);
    transition.finished.catch(() => undefined);
  } catch {
    apply();
  }
}

/** Apply the colour accent to the document; the presets live in tokens.css under `data-accent`. */
export function useApplyAccent(accent: Accent): void {
  const applied = useRef(false);
  // A view transition runs its callback on a later frame, and a newer change can arrive before it.
  // The callback therefore writes what is wanted when it runs, not what this effect saw: otherwise
  // an older callback fires last and leaves the document on an accent the settings no longer hold.
  const wanted = useRef(accent);
  useEffect(() => {
    wanted.current = accent;
    cache(ACCENT_CACHE_KEY, accent);
    const root = document.documentElement;
    // Nothing to animate when the accent is already in place (startup, a repeated effect).
    if (root.dataset.accent !== accent) {
      applyLook(() => {
        root.dataset.accent = wanted.current;
      }, applied.current);
    }
    applied.current = true;
  }, [accent]);
}

/** Apply the theme to the document: a `dark` class (Tailwind/shadcn) and a `data-theme` attribute. */
export function useApplyTheme(theme: Theme): void {
  const applied = useRef(false);
  // As with the accent, a view transition's callback must read the theme wanted when it runs.
  const current = useRef(theme);
  useEffect(() => {
    current.current = theme;
    cache(THEME_CACHE_KEY, theme);
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const wanted = () =>
      current.current === "dark" || (current.current === "system" && query.matches)
        ? "dark"
        : "light";
    const apply = () => {
      const dark = wanted() === "dark";
      document.documentElement.classList.toggle("dark", dark);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
    };
    // Animate only a visible change; a repeated effect or matching startup state applies quietly.
    const update = (animate: boolean) =>
      applyLook(apply, animate && document.documentElement.dataset.theme !== wanted());
    update(applied.current);
    applied.current = true;
    const onChange = () => update(true);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, [theme]);
}
