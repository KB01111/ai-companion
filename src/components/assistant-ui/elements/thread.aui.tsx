"use client";

import type { ThreadComponents } from "@/components/chat/MessageBubble";
import { MessageStream } from "@/components/chat/MessageStream";
import type { ThreadGroupPart } from "@/components/chat/ThinkingAccordion";
import { ConversationRunProvider } from "@/runtime/PassiveMessages";
import { createContext, type FC } from "react";

export type { ThreadComponents, ThreadGroupPart };

export type ThreadProps = {
  components?: ThreadComponents | undefined;
  autoFocus?: boolean | undefined;
};

const EMPTY_COMPONENTS: ThreadComponents = {};

export const ThreadComponentsContext = createContext<ThreadComponents>(EMPTY_COMPONENTS);

export const Thread: FC<ThreadProps> = ({ components = EMPTY_COMPONENTS, autoFocus = true }) => {
  return (
    <ThreadComponentsContext.Provider value={components}>
      <ConversationRunProvider>
        <MessageStream autoFocus={autoFocus} />
      </ConversationRunProvider>
    </ThreadComponentsContext.Provider>
  );
};
