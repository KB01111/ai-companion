/** Prime run limits: the bounds, the named paces, and how they read in the interface. */
import { DEFAULT_SETTINGS, type Settings } from "./settings-store";

/** The same bounds the backend enforces (settings.rs). */
export const PRIME_LIMITS = {
  steps: { min: 4, max: 24 },
  stall: { min: 30, max: 600, step: 30 },
  retries: { min: 0, max: 4 },
  computerUseSteps: { min: 10, max: 200, step: 5 },
} as const;

type Pace = "quick" | "balanced" | "deep";
export type Limits = Pick<Settings, "primeMaxSteps" | "primeStallTimeoutSecs" | "primeRetries">;

export const PACES: readonly {
  value: Pace;
  label: string;
  hint: string;
  about: string;
  limits: Limits;
}[] = [
  {
    value: "quick",
    label: "Quick",
    hint: "6 steps",
    about: "Short answers and small tasks. Prime stops early rather than wandering.",
    limits: { primeMaxSteps: 6, primeStallTimeoutSecs: 60, primeRetries: 1 },
  },
  {
    value: "balanced",
    label: "Balanced",
    hint: "8 steps",
    about: "The everyday default: room for a few tool calls and a considered answer.",
    limits: {
      primeMaxSteps: DEFAULT_SETTINGS.primeMaxSteps,
      primeStallTimeoutSecs: DEFAULT_SETTINGS.primeStallTimeoutSecs,
      primeRetries: DEFAULT_SETTINGS.primeRetries,
    },
  },
  {
    value: "deep",
    label: "Deep",
    hint: "16 steps",
    about:
      "Longer chains of work and slower models. Runs take longer and use more of your provider quota.",
    limits: { primeMaxSteps: 16, primeStallTimeoutSecs: 300, primeRetries: 3 },
  },
];

export function paceFor(limits: Limits): Pace | null {
  const match = PACES.find(
    (pace) =>
      pace.limits.primeMaxSteps === limits.primeMaxSteps &&
      pace.limits.primeStallTimeoutSecs === limits.primeStallTimeoutSecs &&
      pace.limits.primeRetries === limits.primeRetries,
  );
  return match?.value ?? null;
}

export function formatPatience(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes === 0) return `${rest} sec`;
  return rest === 0 ? `${minutes} min` : `${minutes} min ${rest} sec`;
}
