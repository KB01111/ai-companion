import { useEffect, useState } from "react";

import { DEFAULT_PALETTE, parseCssColor, palettesEqual, type Palette, type Rgb } from "@/lib/color";

import { DEFAULT_LOOK } from "./performance/profile";
import type { BackgroundLook } from "./protocol";

/** Attributes whose change can switch the theme or accent (see `useApplyAccent`/`useApplyTheme`). */
const THEME_ATTRIBUTES = ["class", "data-theme", "data-accent", "style"];

/**
 * The aurora colours currently in effect (`--aurora-1/2/3`). The render worker cannot read CSS, so
 * the page resolves them and sends numbers; any token that is missing keeps its default.
 */
function resolveAuroraPalette(root: Element = document.documentElement): Palette {
  const style = getComputedStyle(root);
  const pick = (index: 0 | 1 | 2): Rgb =>
    parseCssColor(style.getPropertyValue(`--aurora-${index + 1}`)) ?? DEFAULT_PALETTE[index];
  return [pick(0), pick(1), pick(2)];
}

function resolveLook(root: Element = document.documentElement): BackgroundLook {
  const style = getComputedStyle(root);
  const read = (name: string, fallback: number) => {
    const value = Number.parseFloat(style.getPropertyValue(name));
    return Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : fallback;
  };
  return {
    curtain: read("--bg-curtain", DEFAULT_LOOK.curtain),
    bubbles: read("--bg-bubbles", DEFAULT_LOOK.bubbles),
  };
}

/** Re-resolve whenever the root's theme attributes change; `equal` keeps unchanged values stable. */
function useThemeValue<T>(resolve: () => T, equal: (a: T, b: T) => boolean): T {
  const [value, setValue] = useState<T>(resolve);
  useEffect(() => {
    const update = () => {
      const next = resolve();
      setValue((current) => (equal(current, next) ? current : next));
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: THEME_ATTRIBUTES,
    });
    return () => observer.disconnect();
  }, [resolve, equal]);
  return value;
}

const looksEqual = (a: BackgroundLook, b: BackgroundLook) =>
  a.curtain === b.curtain && a.bubbles === b.bubbles;
const readPalette = () => resolveAuroraPalette();
const readLook = () => resolveLook();

/**
 * The live aurora palette. The theme class, `data-theme` and `data-accent` are applied by effects
 * elsewhere (after this component's own effects), so watching the root element is the reliable way
 * to notice a theme or accent change.
 */
export function useAuroraPalette(): Palette {
  return useThemeValue(readPalette, palettesEqual);
}

/** How strongly the current accent draws the curtains and the bubbles (`--bg-curtain/bubbles`). */
export function useBackgroundLook(): BackgroundLook {
  return useThemeValue(readLook, looksEqual);
}
