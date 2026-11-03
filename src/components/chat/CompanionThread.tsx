import { Thread, type ThreadComponents } from "@/components/assistant-ui/elements/thread.aui";
import { ModelSelector } from "@/features/model-selector/ModelSelector";

import { ToolCard } from "./ToolCard";
import { ToolGroup } from "./ToolGroup";
import { Welcome } from "./Welcome";
import { WorkspaceButton } from "./WorkspaceButton";
import { AttachButton } from "./AttachButton";
import { CapabilityActions } from "./CapabilityActions";

function ComposerExtra() {
  return (
    <>
      <ModelSelector />
      <WorkspaceButton />
      <AttachButton />
      <CapabilityActions />
    </>
  );
}

// Stable identity: the thread re-renders every part when this object changes.
const components: ThreadComponents = {
  Welcome,
  ComposerExtra,
  ToolFallback: ToolCard,
  ToolGroup,
};

/** The full conversation view: assistant-ui's thread with this app's tool cards and composer extras. */
export function CompanionThread() {
  return <Thread components={components} autoFocus />;
}
