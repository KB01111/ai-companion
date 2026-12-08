import { TextMorph } from "@/components/ui/text-morphing";
import { useAgentVisual } from "@/graphics/agent-state";
import type { AgentVisualState } from "@/graphics/protocol";
import { useFxRegion } from "@/graphics/useFxRegion";

/** The state in words, only for what the backend reports; tool calls narrate themselves. */
function workingLabel(state: AgentVisualState): string | null {
  if (state === "thinking") return "Thinking";
  if (state === "awaiting-approval") return "Waiting for you";
  return null;
}

/**
 * The "assistant is working" indicator: a small plasma orb the overlay renders (CSS when it cannot),
 * with the state beside it. The whole indicator is one polite live region whose text is the state in
 * words, so a screen reader hears "Thinking", then "Waiting for you" when an approval is pending.
 * The orb and the morphing letters are decoration and stay hidden from it.
 */
export function WorkingIndicator() {
  const fx = useFxRegion<HTMLSpanElement>({ kind: "orb", level: 1 });
  const label = workingLabel(useAgentVisual());
  return (
    <span
      role="status"
      aria-live="polite"
      aria-atomic="true"
      className="inline-flex items-center gap-2 align-middle"
    >
      <span
        {...fx}
        aria-hidden
        data-slot="aui_assistant-message-indicator"
        className="ms-0.5 inline-block size-3.5"
      />
      <span className="sr-only">{label ?? "Assistant is working"}</span>
      {label && (
        <span
          aria-hidden
          className="shimmer animate-fade text-muted-foreground text-xs motion-reduce:animate-none"
        >
          <TextMorph>{label}</TextMorph>
        </span>
      )}
    </span>
  );
}
