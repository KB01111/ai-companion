import { useState, type FC, type PropsWithChildren } from "react";

import type { ThreadGroupPart } from "@/components/assistant-ui/elements/thread.aui";
import {
  ToolGroupContent,
  ToolGroupRoot,
  ToolGroupTrigger,
} from "@/components/assistant-ui/elements/tool-group.aui";
import { useApprovalPending } from "@/runtime/approvals-store";

/**
 * A run of tool calls, collapsed to one line by default. It opens by itself while one of its calls
 * needs the user's approval: assistant-ui only knows its own "requires action" status, and the
 * approvals here are decided by the backend, so without this a request for permission could sit
 * unseen inside a collapsed row while the whole run waits.
 */
export const ToolGroup: FC<PropsWithChildren<{ group: ThreadGroupPart }>> = ({
  group,
  children,
}) => {
  const [open, setOpen] = useState(false);
  const approvalPending = useApprovalPending();
  // Approvals only exist for the active run, and the only group still running is that run's.
  const needsAttention =
    group.counts.requiresAction > 0 || (approvalPending && group.status.type === "running");

  return (
    <ToolGroupRoot variant="ghost" open={open || needsAttention} onOpenChange={setOpen}>
      <ToolGroupTrigger count={group.indices.length} active={group.status.type === "running"} />
      <ToolGroupContent>{children}</ToolGroupContent>
    </ToolGroupRoot>
  );
};
