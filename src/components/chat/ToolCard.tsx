import { useAuiState, type ToolCallMessagePartComponent } from "@assistant-ui/react";
import { ShimmerLabel } from "@/components/assistant-ui/elements/surfaces";
import { WarningIcon as AlertTriangle } from "@phosphor-icons/react/dist/csr/Warning";
import { ProhibitIcon as Ban } from "@phosphor-icons/react/dist/csr/Prohibit";
import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { CaretRightIcon as ChevronRight } from "@phosphor-icons/react/dist/csr/CaretRight";
import { ClockIcon as Clock } from "@phosphor-icons/react/dist/csr/Clock";
import { HandPalmIcon as Hand } from "@phosphor-icons/react/dist/csr/HandPalm";
import { useState, type ReactNode } from "react";

import { ApprovalCard } from "@/features/approvals/ApprovalCard";
import { useFxRegion } from "@/graphics/useFxRegion";
import { useToolLive } from "@/runtime/approvals-store";
import { cn } from "@/lib/utils";

import { isWebTool, str, summarize, toolLabel } from "./tool-labels";
import { SourcePanel } from "./SourcePanel";
import { ToolKindIcon, ToolScene } from "./ToolActivity";
import { WebSearchAnimation } from "./WebSearchAnimation";
import { GlobeIcon as Globe } from "@phosphor-icons/react/dist/csr/Globe";
import type { Citation } from "@/bindings";

function pretty(value: unknown): string {
  try {
    const text = typeof value === "string" ? value : JSON.stringify(value, null, 2);
    return text.length > 4000 ? `${text.slice(0, 4000)}\n… truncated` : text;
  } catch {
    return String(value);
  }
}

function Row({ icon, tone, children }: { icon: ReactNode; tone: string; children: ReactNode }) {
  return (
    <div className={cn("flex items-center gap-2", tone)}>
      <span className="shrink-0 [&_svg:not(.tool-scene)]:size-3.5">{icon}</span>
      <span className="min-w-0 truncate">{children}</span>
    </div>
  );
}

/**
 * How a tool call looks in the transcript. Approval requests render as an inline decision card;
 * everything else is a compact status line that expands to show the arguments and result.
 */
export const ToolCard: ToolCallMessagePartComponent = ({
  toolCallId,
  toolName,
  args,
  result,
  isError,
}) => {
  const messageId = useAuiState((s) => s.message.id);
  const live = useToolLive(toolCallId, messageId);
  const [open, setOpen] = useState(false);
  // Only a call seen running here marks its finish; history loads in already settled.
  const [sawRunning] = useState(result === undefined);
  // A running tool gets a soft edge glow; the approval card draws its own.
  const fx = useFxRegion<HTMLDivElement>({ kind: "rim", level: result === undefined ? 0.6 : 0 });

  if (live?.phase === "awaiting-approval") {
    return (
      <ApprovalCard
        toolCallId={toolCallId}
        messageId={messageId}
        approval={live.approval}
        deciding={live.deciding}
        error={live.error}
      />
    );
  }

  const finished = result !== undefined;
  const researchResult: unknown = result;
  const sourceValues: unknown =
    researchResult && typeof researchResult === "object" && "sources" in researchResult
      ? researchResult.sources
      : undefined;
  const researchSources =
    finished &&
    !isError &&
    (toolName === "tavily_search" || toolName === "tavily_extract") &&
    Array.isArray(sourceValues)
      ? sourceValues.slice(0, 5).flatMap((source: unknown, i: number): Citation[] => {
          if (
            !source ||
            typeof source !== "object" ||
            !("url" in source) ||
            !("title" in source) ||
            !("excerpt" in source) ||
            typeof source.url !== "string" ||
            typeof source.title !== "string" ||
            typeof source.excerpt !== "string"
          )
            return [];
          return [
            {
              id: `${toolCallId}-${i}`,
              url: source.url,
              title: source.title,
              excerpt: source.excerpt,
              retrievedAt:
                "retrievedAt" in source && typeof source.retrievedAt === "number"
                  ? source.retrievedAt
                  : null,
            },
          ];
        })
      : [];
  let status: ReactNode;
  if (!finished) {
    status = (
      <Row
        icon={
          isWebTool(toolName) ? (
            <Globe className="animate-pulse" />
          ) : (
            <ToolScene toolName={toolName} className="w-6" />
          )
        }
        tone="text-muted-foreground"
      >
        <ShimmerLabel>{`${toolLabel(toolName)}…`}</ShimmerLabel>
      </Row>
    );
  } else if (isError || live?.phase === "failed") {
    const kind = live?.phase === "failed" ? live.failure.kind : "error";
    const message =
      live?.phase === "failed"
        ? live.failure.message
        : (str((result as Record<string, unknown> | null)?.error) ?? "The action failed.");
    const heading =
      kind === "rejected"
        ? { icon: <Hand />, text: "You rejected this action", tone: "text-muted-foreground" }
        : kind === "expired"
          ? { icon: <Clock />, text: "Approval expired", tone: "text-warning" }
          : kind === "denied"
            ? { icon: <Ban />, text: "Not allowed", tone: "text-destructive" }
            : kind === "cancelled"
              ? { icon: <Ban />, text: "Cancelled", tone: "text-muted-foreground" }
              : { icon: <AlertTriangle />, text: "Failed", tone: "text-destructive" };
    status = (
      <Row icon={heading.icon} tone={heading.tone}>
        <span className="font-medium">{toolLabel(toolName)}</span> · {heading.text}
        {kind === "denied" || kind === "error" ? `: ${message}` : ""}
      </Row>
    );
  } else {
    status = (
      <Row
        icon={
          <span className="tool-done" data-fresh={sawRunning ? "" : undefined}>
            <ToolKindIcon toolName={toolName} />
            <Check weight="bold" className="tool-done-check" />
          </span>
        }
        tone="text-muted-foreground"
      >
        {summarize(toolName, args, result)}
      </Row>
    );
  }

  return (
    <div
      {...fx}
      className="tool-card border-border/80 bg-card/60 dark:border-white/[0.08] dark:bg-[#0F1623]/80 my-0.5 overflow-hidden rounded-xl border text-[13px] transition-colors duration-200"
    >
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="no-drag hover:bg-accent/40 dark:hover:bg-[#162033]/75 flex w-full items-center gap-2 px-3 py-1.5 text-left transition-[background-color,transform] duration-150 active:scale-[0.99] motion-reduce:transition-none"
      >
        <ChevronRight
          className={cn(
            "text-muted-foreground size-3.5 shrink-0 transition-transform duration-200 ease-(--ease-spring) motion-reduce:transition-none",
            open && "rotate-90",
          )}
        />
        <div className="min-w-0 flex-1">{status}</div>
      </button>
      {!finished && isWebTool(toolName) && (
        <WebSearchAnimation toolName={toolName} args={args as unknown} />
      )}
      {researchSources.length > 0 && (
        <div className="search-found px-3">
          <SourcePanel sources={researchSources} />
        </div>
      )}
      {open && (
        <div
          data-selectable
          className="border-border/70 bg-background/40 dark:border-white/[0.08] dark:bg-[#080C14]/65 space-y-2 border-t px-3 py-2.5 font-mono text-[12px]"
        >
          <div>
            <div className="text-muted-foreground mb-0.5 font-mono text-[10px] tracking-wider uppercase">
              Arguments
            </div>
            <pre className="max-h-40 overflow-auto whitespace-pre-wrap">{pretty(args)}</pre>
          </div>
          {finished && (
            <div>
              <div className="text-muted-foreground mb-0.5 font-mono text-[10px] tracking-wider uppercase">
                Result
              </div>
              <pre className="max-h-48 overflow-auto whitespace-pre-wrap">{pretty(result)}</pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
};
