import { useEffect, useState } from "react";

import type { Theme } from "@/bindings";

function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mq = window.matchMedia(query);
    const update = () => setMatches(mq.matches);
    update();
    mq.addEventListener("change", update);
    return () => mq.removeEventListener("change", update);
  }, [query]);
  return matches;
}

export function usePrefersReducedMotion(): boolean {
  return useMediaQuery("(prefers-reduced-motion: reduce)");
}

export function useForcedColors(): boolean {
  return useMediaQuery("(forced-colors: active)");
}

/** The theme actually on screen: "system" resolves to whatever Windows is set to. */
export function useResolvedTheme(theme: Theme): "dark" | "light" {
  const systemDark = useMediaQuery("(prefers-color-scheme: dark)");
  if (theme === "system") return systemDark ? "dark" : "light";
  return theme;
}
