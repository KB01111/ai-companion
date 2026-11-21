import { Thread, type ThreadComponents } from "@/components/assistant-ui/elements/thread.aui";
import { ModelSelector } from "@/features/model-selector/ModelSelector";
import { ProfileSelector } from "@/features/profiles/ProfileSelector";
import { ContextPanel } from "@/features/conversations/ContextPanel";

import { ToolCard } from "./ToolCard";
import { ToolGroup } from "./ToolGroup";
import { ThinkingAccordion } from "./ThinkingAccordion";
import { Welcome } from "./Welcome";
import { WorkspaceButton } from "./WorkspaceButton";
import { AttachButton } from "./AttachButton";
import { CapabilityActions } from "./CapabilityActions";
import { ComposerMoreMenu } from "./ComposerMoreMenu";
import { WebSearchToggle } from "./WebSearchToggle";
import { MediaControls } from "@/features/media/MediaControls";
import { PluginPresets } from "@/features/plugins/PluginPresets";

function ComposerExtra() {
  return (
    <>
      <ModelSelector />
      <ProfileSelector />
      <ContextPanel />
      <WorkspaceButton />
      <AttachButton />
      <WebSearchToggle />
      <ComposerMoreMenu>
        <CapabilityActions />
        <MediaControls />
      </ComposerMoreMenu>
      <PluginPresets />
    </>
  );
}

// Stable identity: the thread re-renders every part when this object changes.
const components: ThreadComponents = {
  Welcome,
  ComposerExtra,
  ToolFallback: ToolCard,
  ToolGroup,
  ReasoningGroup: ThinkingAccordion,
};

/** The full conversation view: assistant-ui's thread with this app's tool cards and composer extras. */
export function CompanionThread() {
  return <Thread components={components} autoFocus />;
}
