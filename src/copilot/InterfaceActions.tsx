import { useLayoutEffect } from "react";
import { copilotBridge } from "./bridge";
import { createInterfaceRegistry, type AppControls, type ContextFact } from "./registry";
export type { AppControls, ContextFact } from "./registry";

export default function InterfaceActions({
  controls,
  facts,
  conversationId,
}: {
  controls: AppControls;
  facts: readonly ContextFact[];
  conversationId: string | undefined;
}) {
  useLayoutEffect(
    () => copilotBridge.attach(createInterfaceRegistry(controls, facts), conversationId),
    [controls, facts, conversationId],
  );
  return null;
}
