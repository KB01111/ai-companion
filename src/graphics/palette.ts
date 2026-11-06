import { useEffect, useState } from "react";

import { DEFAULT_PALETTE, parseCssColor, palettesEqual, type Palette, type Rgb } from "@/lib/color";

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

/**
 * The live aurora palette. The theme class, `data-theme` and `data-accent` are applied by effects
 * elsewhere (after this component's own effects), so watching the root element is the reliable way
 * to notice a theme or accent change.
 */
export function useAuroraPalette(): Palette {
  const [palette, setPalette] = useState<Palette>(() => resolveAuroraPalette());
  useEffect(() => {
    const update = () => {
      const next = resolveAuroraPalette();
      setPalette((current) => (palettesEqual(current, next) ? current : next));
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "data-theme", "data-accent", "style"],
    });
    return () => observer.disconnect();
  }, []);
  return palette;
}
