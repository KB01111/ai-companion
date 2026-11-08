import { api, hasNativeBackend } from "@/lib/tauri";
import { nativePrimeRuntime } from "./native-runtime";

interface RuntimeBootstrap {
  native: boolean;
  info: () => Promise<{ nativePrime: boolean }>;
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
