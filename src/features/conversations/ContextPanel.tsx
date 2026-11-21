import { ContextDrawer } from "./ContextDrawer";

/** Both native windows share this composer control and the same authoritative commands. */
export function ContextPanel() {
  return <ContextDrawer />;
}
