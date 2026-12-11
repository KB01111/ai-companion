import { ArrowsOutIcon } from "@phosphor-icons/react/dist/csr/ArrowsOut";
import { ArrowsInIcon } from "@phosphor-icons/react/dist/csr/ArrowsIn";
import { Logo } from "@/components/brand/Logo";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { notify } from "@/features/notices/notice-store";
import { useSettings } from "@/features/settings/settings-store";
import { togglePresentation } from "@/features/window-controls/window-state";
import { errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

/** The Helios mark at the start of the bar: the handle that moves the window. */
export function CompanionBarGrip() {
  return (
    <div className="companion-bar-grip" data-tauri-drag-region aria-hidden>
      <Logo variant="small" className="companion-bar-grip__mark" />
    </div>
  );
}

export function CompanionPresentationButton({ className }: { className?: string }) {
  const expanded = useSettings().presentation === "expanded";
  return (
    <TooltipIconButton
      tooltip={expanded ? "Restore compact companion" : "Expand companion"}
      className={cn("no-drag chrome-button", className)}
      onClick={() =>
        void togglePresentation().catch((error: unknown) => notify("error", errorMessage(error)))
      }
    >
      {expanded ? <ArrowsInIcon /> : <ArrowsOutIcon />}
    </TooltipIconButton>
  );
}
