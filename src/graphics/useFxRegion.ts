import { useEffect, useRef, useState } from "react";

import { useSettings } from "@/features/settings/settings-store";

import { fxRegistry } from "./fx-regions";
import { useForcedColors } from "./hooks";
import type { FxKind } from "./protocol";
import { useGraphicsMode } from "./status";

type FxMode = "gpu" | "css" | "static";

interface Options {
  kind: FxKind;
  /** 0..1 strength. 0 keeps the region registered but invisible. */
  level: number;
}

/**
 * Ask for a GPU effect around (or inside) an element. Returns props to spread on that element:
 *
 * - `ref` registers the element with the overlay while the GPU path is active;
 * - `data-fx` / `data-fx-kind` / `data-fx-level` let CSS draw the equivalent when it is not
 *   (`css` = WebGPU unavailable, an animated gradient; `static` = effects off, a quiet still one).
 *   They are absent while the GPU path is active, so the two never stack.
 */
export function useFxRegion<T extends HTMLElement>({ kind, level }: Options) {
  const settings = useSettings();
  const rendererMode = useGraphicsMode();
  const [element, setElement] = useState<T | null>(null);
  const idRef = useRef<number | null>(null);

  // While the renderer is still starting (mode "off") the GPU path is assumed, so the CSS version
  // never flashes up for a moment before the overlay takes over.
  // Forced colours shuts the renderer down on purpose (status "off" forever), so unlike startup it
  // must not be mistaken for a GPU path that is about to appear.
  const forcedColors = useForcedColors();
  const effects = settings.graphicsEnabled && settings.uiEffects && !forcedColors;
  const mode: FxMode = !effects ? "static" : rendererMode === "css-fallback" ? "css" : "gpu";

  // Regions at strength 0 are not registered at all: the overlay holds only eight, and an idle
  // element has nothing to draw.
  const registered = mode === "gpu" && level > 0.01;
  const latest = useRef({ kind, level });
  useEffect(() => {
    latest.current = { kind, level };
  });

  useEffect(() => {
    if (!element || !registered) return;
    const id = fxRegistry.add({ element, ...latest.current });
    idRef.current = id;
    return () => {
      fxRegistry.remove(id);
      idRef.current = null;
    };
  }, [element, registered]);

  useEffect(() => {
    if (idRef.current !== null) fxRegistry.update(idRef.current, { kind, level });
  }, [kind, level]);

  return {
    ref: setElement,
    ...(mode === "gpu"
      ? {
          // Marks the element as owned by the GPU overlay so the CSS halo in
          // index.css can stay off. Keeps a single glow: without this both the
          // instant CSS :focus-within ring and the overlay rim (which trails by
          // a frame while autosize resizes the shell) draw at once, looking
          // like a misaligned/double text box border.
          "data-gpu-fx": "on",
        }
      : {
          "data-fx": mode,
          "data-fx-kind": kind,
          "data-fx-level": level >= 0.66 ? "high" : level > 0.05 ? "low" : "off",
        }),
  } as const;
}
