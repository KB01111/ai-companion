import { useLayoutEffect } from "react";
import { copilotBridge } from "./bridge";
import { createInterfaceRegistry, type AppControls, type ContextFact } from "./registry";
export type { AppControls, ContextFact } from "./registry";

export default function InterfaceActions({
  controls,
  facts,
}: {
  controls: AppControls;
  facts: readonly ContextFact[];
}) {
  useLayoutEffect(
    () => copilotBridge.attach(createInterfaceRegistry(controls, facts)),
    [controls, facts],
  );
  return null;
}
