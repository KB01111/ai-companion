import { ComposerPrimitive } from "@assistant-ui/react";
import { ArrowUp, Maximize2 } from "lucide-react";

import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { Button } from "@/components/ui/button";
import { ModelSelector } from "@/features/model-selector/ModelSelector";
import { setPresentation } from "@/features/window-controls/window-state";

/**
 * The 560×120 launcher: one line of input and the model. Sending grows the window into the full
 * conversation, so the compact and expanded views share a single composer and thread (no state is
 * lost when switching).
 */
export function CompactLauncher() {
  return (
    <div className="flex min-h-0 flex-1 flex-col px-3 pb-3">
      <ComposerPrimitive.Root
        className="flex min-h-0 flex-1 flex-col justify-between rounded-2xl border bg-card/70 p-2 shadow-soft transition-colors focus-within:border-foreground/25"
        onSubmit={() => void setPresentation("expanded")}
      >
        <ComposerPrimitive.Input
          autoFocus
          rows={1}
          placeholder="Ask anything…"
          aria-label="Message input"
          className="aui-composer-input no-drag h-8 max-h-8 w-full resize-none bg-transparent px-2 py-1 text-[15px] leading-6 caret-primary outline-none placeholder:text-muted-foreground/60"
        />
        <div className="flex items-center justify-between">
          <ModelSelector compact />
          <div className="flex items-center gap-1">
            <TooltipIconButton
              tooltip="Open conversation"
              side="bottom"
              variant="ghost"
              className="size-7 rounded-full text-muted-foreground"
              onClick={() => void setPresentation("expanded")}
            >
              <Maximize2 className="size-3.5" />
            </TooltipIconButton>
            <ComposerPrimitive.Send asChild>
              {/* Clicking Send sends directly and never reaches the form's submit handler (only the
                  Enter key does), so growing the window has to happen here too. */}
              <Button
                type="submit"
                size="icon"
                className="size-7 rounded-full"
                aria-label="Send message"
                onClick={() => void setPresentation("expanded")}
              >
                <ArrowUp className="size-4" />
              </Button>
            </ComposerPrimitive.Send>
          </div>
        </div>
      </ComposerPrimitive.Root>
    </div>
  );
}
