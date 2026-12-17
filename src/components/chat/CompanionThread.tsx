import { Thread, type ThreadComponents } from "@/components/assistant-ui/elements/thread.aui";
import { ModelSelector } from "@/features/model-selector/ModelSelector";
import { ProfileSelector } from "@/features/profiles/ProfileSelector";
import { ContextPanel } from "@/features/conversations/ContextPanel";

import { ToolCard } from "./ToolCard";
import { ToolGroup } from "./ToolGroup";
import { StarterPrompts } from "./StarterPrompts";
import { Welcome } from "./Welcome";
import { WorkspaceButton } from "./WorkspaceButton";
import { AttachButton } from "./AttachButton";
import { CapabilityActions } from "./CapabilityActions";
import { ComposerMoreMenu } from "./ComposerMoreMenu";
import { WebSearchToggle } from "./WebSearchToggle";
import { MediaControls } from "@/features/media/MediaControls";
import { PluginPresets } from "@/features/plugins/PluginPresets";

/**
 * The row under the message: the "+" menu (attachments and occasional tools), then what is set
 * per conversation (model, profile, web search). Chips appear only for state worth seeing at a
 * glance: a workspace folder, a temporary chat, a live voice session.
 */
function ComposerExtra() {
  return (
    <>
      <ComposerMoreMenu>
        <AttachButton />
        <CapabilityActions />
        <WorkspaceButton />
        <MediaControls />
        <ContextPanel />
      </ComposerMoreMenu>
      <ModelSelector />
      <ProfileSelector />
      <WebSearchToggle />
      <PluginPresets />
    </>
  );
}

// Stable identity: the thread re-renders every part when this object changes.
const components: ThreadComponents = {
  Welcome,
  StarterPrompts,
  ComposerExtra,
  ToolFallback: ToolCard,
  ToolGroup,
};

/** The full conversation view: assistant-ui's thread with this app's tool cards and composer extras. */
export function CompanionThread() {
  return <Thread components={components} autoFocus />;
}
