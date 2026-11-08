import { api, hasNativeBackend } from "@/lib/tauri";
import { nativePrimeRuntime } from "./native-runtime";

interface RuntimeBootstrap {
  native: boolean;
  info: () => Promise<{ nativePrime: boolean }>;
  loadLegacy: () => Promise<void>;
}

export async function initializeNativeRuntime(
  deps: RuntimeBootstrap = {
    native: hasNativeBackend(),
    info: api.getAppInfo,
    loadLegacy: async () => {
      (await import("./harness/pi/register")).registerPiHarness();
    },
  },
): Promise<void> {
  if (!deps.native) return;
  const info = await deps.info();
  if (typeof info.nativePrime !== "boolean") {
    throw new Error(
      "The native runtime and app interface are incompatible. Restart or reinstall this Helios build.",
    );
  }
  nativePrimeRuntime.set(info.nativePrime);
  if (!info.nativePrime) await deps.loadLegacy();
}
