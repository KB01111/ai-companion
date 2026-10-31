import { useEffect, useState } from "react";

import type { Theme } from "@/bindings";

import { MAINS, type PowerContext } from "./performance/profile";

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

interface BatteryManager extends EventTarget {
  charging: boolean;
  level: number;
}

/** Power state via the Battery Status API; reports mains power when the API does not exist. */
export function usePowerContext(): PowerContext {
  const [power, setPower] = useState<PowerContext>(MAINS);
  useEffect(() => {
    const nav = navigator as Navigator & { getBattery?: () => Promise<BatteryManager> };
    if (!nav.getBattery) return;
    let cancelled = false;
    let battery: BatteryManager | undefined;
    const update = () => {
      if (battery) setPower({ onBattery: !battery.charging, batteryLevel: battery.level });
    };
    void nav
      .getBattery()
      .then((b) => {
        if (cancelled) return;
        battery = b;
        update();
        b.addEventListener("chargingchange", update);
        b.addEventListener("levelchange", update);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      battery?.removeEventListener("chargingchange", update);
      battery?.removeEventListener("levelchange", update);
    };
  }, []);
  return power;
}
