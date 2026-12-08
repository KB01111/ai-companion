import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import {
  openWorkspacePage,
  useWorkspacePage,
  workspacePageIds,
  workspacePages,
} from "@/features/workspace/workspace-page";
import { useSettingsDialog } from "@/features/window-controls/window-state";
import { cn } from "@/lib/utils";

/**
 * The slim icon rail of the workspace's pages (Chat, Deployments, DevOps), one icon per page with
 * its name in a tooltip. Settings is a separate view, so while it is open no page shows as current.
 */
export function WorkspaceRail() {
  const current = useWorkspacePage();
  const settingsOpen = useSettingsDialog().open;
  return (
    <TooltipProvider delayDuration={150}>
      <nav
        aria-label="Workspace pages"
        className="workspace-rail hidden w-12 shrink-0 flex-col items-center gap-1 border-r border-border/50 bg-(--veil-side) py-2 min-[960px]:flex"
      >
        {workspacePageIds.map((id) => {
          const { label, icon: Icon } = workspacePages[id];
          const active = !settingsOpen && current === id;
          return (
            <Tooltip key={id}>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={label}
                  aria-current={active ? "page" : undefined}
                  className={cn(
                    "size-9 rounded-xl text-muted-foreground hover:text-foreground motion-reduce:transition-none [&_svg]:size-[18px]",
                    active && "bg-muted text-foreground",
                  )}
                  onClick={() => openWorkspacePage(id)}
                >
                  <Icon />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="right" sideOffset={8} className="motion-reduce:animate-none">
                {label}
              </TooltipContent>
            </Tooltip>
          );
        })}
      </nav>
    </TooltipProvider>
  );
}
