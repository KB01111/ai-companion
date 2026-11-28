import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { ShieldWarningIcon as ShieldAlert } from "@phosphor-icons/react/dist/csr/ShieldWarning";
import { XIcon as X } from "@phosphor-icons/react/dist/csr/X";
import { useEffect, useState } from "react";

import { Button } from "@/components/ui/button";
import type { ApprovalRequiredValue } from "@/copilot/ag-ui";
import { decide } from "@/runtime/approvals-store";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { useFxRegion } from "@/graphics/useFxRegion";

import { DiffView } from "./DiffView";

function useRemaining(expiresAt: number): number {
  const [now, setNow] = useState(() => Date.now());
  const visible = useWindowVisible();
  useEffect(() => {
    if (!visible) return;
    const immediate = window.setTimeout(() => setNow(Date.now()), 0);
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => {
      window.clearTimeout(immediate);
      window.clearInterval(id);
    };
  }, [visible]);
  return Math.max(0, expiresAt - now);
}

function formatRemaining(ms: number): string {
  const total = Math.ceil(ms / 1000);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

interface ApprovalCardProps {
  messageId?: string;
  toolCallId: string;
  approval: ApprovalRequiredValue;
  deciding: boolean;
  error?: string | undefined;
}

/**
 * Asks the user to approve one specific action. What is shown here is exactly what the backend
 * bound the approval to (a hash of the validated parameters), and the click only relays the
 * decision: the backend verifies it and is the final authority.
 */
export function ApprovalCard({
  toolCallId,
  messageId,
  approval,
  deciding,
  error,
}: ApprovalCardProps) {
  const { preview } = approval;
  const remaining = useRemaining(approval.expiresAt);
  const expired = remaining === 0;
  const fx = useFxRegion<HTMLElement>({ kind: "rim", level: expired ? 0 : 1 });

  return (
    <section
      {...fx}
      aria-label="Approval required"
      className="approval-card animate-enter my-1 rounded-xl border border-warning/40 bg-warning/[0.06] p-3 text-sm"
    >
      <div className="flex items-start gap-2">
        <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden />
        <div className="min-w-0 flex-1">
          <div className="font-medium [overflow-wrap:anywhere]">
            {preview.action}: <span className="font-mono text-ui">{preview.target}</span>
          </div>
          <p className="mt-0.5 text-muted-foreground">{preview.effect}</p>
        </div>
      </div>

      {preview.params.length > 0 && (
        <dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5 text-xs">
          {preview.params.map((field) => (
            <div key={field.label} className="contents">
              <dt className="text-muted-foreground">{field.label}</dt>
              <dd
                data-selectable
                tabIndex={0}
                className="max-h-40 overflow-auto whitespace-pre-wrap font-mono [overflow-wrap:anywhere]"
              >
                {field.value}
              </dd>
            </div>
          ))}
        </dl>
      )}

      {preview.diff && <DiffView diff={preview.diff} className="mt-2" />}

      {error && (
        <p role="alert" className="mt-2 text-xs text-destructive">
          {error}
        </p>
      )}

      <div className="mt-3 flex items-center gap-2">
        <Button
          size="sm"
          disabled={deciding || expired}
          onClick={() => void decide(toolCallId, "approve", messageId)}
        >
          <Check /> Approve
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={deciding || expired}
          onClick={() => void decide(toolCallId, "reject", messageId)}
        >
          <X /> Reject
        </Button>
        <span className="ml-auto text-xs text-muted-foreground" aria-live="off">
          {expired ? "Expired" : `Expires in ${formatRemaining(remaining)}`}
        </span>
      </div>
    </section>
  );
}
