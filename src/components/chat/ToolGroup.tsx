import { useAuiState } from "@assistant-ui/react";
import { useState, type FC, type PropsWithChildren } from "react";

import type { ThreadGroupPart } from "@/components/assistant-ui/elements/thread.aui";
import {
  ToolGroupContent,
  ToolGroupRoot,
  ToolGroupTrigger,
} from "@/components/assistant-ui/elements/tool-group.aui";
import { useApprovalPending } from "@/runtime/approvals-store";

import { ToolScene } from "./ToolActivity";
import { activityLabel, activityTarget, summarizeGroup } from "./tool-labels";

/**
 * A run of tool calls, collapsed to one line by default. It opens by itself while one of its calls
 * needs the user's approval: assistant-ui only knows its own "requires action" status, and the
 * approvals here are decided by the backend, so without this a request for permission could sit
 * unseen inside a collapsed row while the whole run waits.
 *
 * The collapsed line says what is happening rather than counting: the call in flight while the
 * group runs ("Searching the web · tauri updater", beside a small animation of it), and what the
 * calls did once they are finished ("Searched the web, read 2 files").
 */
export const ToolGroup: FC<PropsWithChildren<{ group: ThreadGroupPart }>> = ({
  group,
  children,
}) => {
  const [open, setOpen] = useState(false);
  const approvalPending = useApprovalPending();
  // Approvals only exist for the active run, and the only group still running is that run's.
  const running = group.status.type === "running";
  const needsAttention = group.counts.requiresAction > 0 || (approvalPending && running);
  // Selectors return strings so the trigger only re-renders when what it says changes.
  const current = useAuiState((s) => {
    for (let i = group.indices.length - 1; i >= 0; i -= 1) {
      const part = s.message.parts[group.indices[i]!];
      if (part?.type === "tool-call" && part.result === undefined) return part.toolName;
    }
    return undefined;
  });
  const target = useAuiState((s) => {
    for (let i = group.indices.length - 1; i >= 0; i -= 1) {
      const part = s.message.parts[group.indices[i]!];
      if (part?.type === "tool-call" && part.result === undefined) return activityTarget(part.args);
    }
    return undefined;
  });
  const summary = useAuiState((s) =>
    summarizeGroup(
      group.indices.flatMap((index) => {
        const part = s.message.parts[index];
        return part?.type === "tool-call"
          ? [{ toolName: part.toolName, ok: part.result !== undefined && !part.isError }]
          : [];
      }),
    ),
  );
  const live = running && current !== undefined;

  return (
    <ToolGroupRoot variant="ghost" open={open || needsAttention} onOpenChange={setOpen}>
      <ToolGroupTrigger
        count={group.indices.length}
        active={running}
        label={live ? activityLabel(current) : running ? undefined : summary}
        detail={live ? target : undefined}
        icon={live ? <ToolScene toolName={current} className="w-7" /> : undefined}
      />
      <ToolGroupContent>{children}</ToolGroupContent>
    </ToolGroupRoot>
  );
};
