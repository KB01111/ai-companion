import { createContext, useContext } from "react";
import type { useConversationRun } from "./conversation-run";
export const ConversationRunContext = createContext<ReturnType<typeof useConversationRun> | null>(
  null,
);
export function useDisplayedConversationRun() {
  return useContext(ConversationRunContext);
}
