import { windowRole } from "@/features/window-controls/window-role";
import { hasNativeBackend } from "@/lib/tauri";

import { registerHarness } from "../registry";
import { createPiHarness } from "./transport";

/**
 * Make Pi Durable available as an agent harness. Called once at startup.
 *
 * Only the main window continues runs a previous process left unfinished, and it claims Pi's
 * database eagerly so it is the one that owns it. Any other window can still use Pi when nothing
 * else holds the database; otherwise its runs use the Rust runtime.
 */
export function registerPiHarness(): void {
  if (!hasNativeBackend()) return;
  const pi = createPiHarness();
  registerHarness(pi.transport);
  if (windowRole() !== "main") return;
  void pi.recover().catch((error: unknown) => {
    console.warn("Could not continue runs left over from the last session", error);
  });
}
