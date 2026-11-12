import { useAuiState, type AssistantState } from "@assistant-ui/react";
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

type Parts = AssistantState["message"]["parts"];
type ToolCall = Extract<Parts[number], { type: "tool-call" }>;

/** The group's tool calls, in order. */
function toolCalls(parts: Parts, indices: readonly number[]): ToolCall[] {
  return indices.flatMap((index) => {
    const part = parts[index];
    return part?.type === "tool-call" ? [part] : [];
  });
}

/** The latest call that has no result yet. */
function inFlight(parts: Parts, indices: readonly number[]): ToolCall | undefined {
  return toolCalls(parts, indices).findLast((call) => call.result === undefined);
}

/**
 * What the calls did. A call is done when it returned without an error and failed when it is
 * marked as an error. One with neither is left out: saved history drops a `null` result, so a
 * call that succeeded with nothing to return looks the same as one that was cut short, and the
 * line should neither claim it nor report it as a failure.
 */
function summaryOf(parts: Parts, indices: readonly number[]): string {
  return summarizeGroup(
    toolCalls(parts, indices)
      .filter((call) => call.isError || call.result !== undefined)
      .map((call) => ({ toolName: call.toolName, ok: !call.isError })),
  );
}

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
  const current = useAuiState((s) => inFlight(s.message.parts, group.indices)?.toolName);
  const target = useAuiState((s) => activityTarget(inFlight(s.message.parts, group.indices)?.args));
  const summary = useAuiState((s) => summaryOf(s.message.parts, group.indices));
  // Running with a call in flight: narrate it. Running between calls: the default count.
  const line =
    running && current !== undefined
      ? {
          label: activityLabel(current),
          detail: target,
          icon: <ToolScene toolName={current} className="w-7" />,
        }
      : { label: running ? undefined : summary };

  return (
    <ToolGroupRoot variant="ghost" open={open || needsAttention} onOpenChange={setOpen}>
      <ToolGroupTrigger count={group.indices.length} active={running} {...line} />
      <ToolGroupContent>{children}</ToolGroupContent>
    </ToolGroupRoot>
  );
};
