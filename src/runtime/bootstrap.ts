import { api, hasNativeBackend } from "@/lib/tauri";
import { nativePrimeRuntime } from "./native-runtime";

interface RuntimeBootstrap {
  native: boolean;
  info: () => Promise<{ nativePrime: boolean }>;
}

/**
 * Startup timing marks that feed docs/perf-baseline.md. The names stay stable so a recorded
 * session's `performance.getEntriesByType("measure")` can be diffed against the baseline.
 * Start and end marks carry distinct `:start` / `:end` names: `performance.measure` resolves
 * a name to its latest mark, so reusing one name would record a zero-length span.
 */
const BOOT_PREFIX = "helios:boot";

/** Drops a named mark and returns its name, for pairing with {@linkcode measureBoot}. */
export function markBoot(name: string): string {
  performance.mark(`${BOOT_PREFIX}:${name}`);
  return `${BOOT_PREFIX}:${name}`;
}

/**
 * Records a boot span and reports it through the app's existing log sink (the console, like the
 * recoverable-failure warnings in the graphics engine): one line per measure, `[perf]` prefixed.
 * `performance.measure` resolves a mark name to its latest entry, so repeated attempts simply
 * supersede earlier ones.
 */
export function measureBoot(name: string, startMark: string, endMark: string): void {
  const measure = `${BOOT_PREFIX}:${name}`;
  performance.measure(measure, startMark, endMark);
  const entry = performance.getEntriesByName(measure, "measure").at(-1);
  // The app has no logger beyond the console (the recoverable-failure warnings in the graphics
  // engine), and the lint rule allows only failure methods — the boot report takes one
  // deliberate exception so the numbers are visible in devtools next to the marks.
  // eslint-disable-next-line no-console
  console.info(`[perf] ${name} took ${Math.round(entry?.duration ?? 0)}ms`);
}

export async function initializeNativeRuntime(
  deps: RuntimeBootstrap = {
    native: hasNativeBackend(),
    info: api.getAppInfo,
  },
): Promise<void> {
  nativePrimeRuntime.set(false);
  if (!deps.native) return;
  const info = await deps.info();
  if (typeof info.nativePrime !== "boolean") {
    throw new Error(
      "The native runtime and app interface are incompatible. Restart or reinstall this Helios build.",
    );
  }
  if (!info.nativePrime) {
    throw new Error(
      "Prime runtime is unavailable in this build. Install a compatible Helios build.",
    );
  }
  nativePrimeRuntime.set(true);
}
