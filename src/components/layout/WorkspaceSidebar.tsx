import { useEffect, useState } from "react";
import { ArrowUpRightIcon as ArrowUpRight } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { CircleIcon as Circle } from "@phosphor-icons/react/dist/csr/Circle";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { ThreadList } from "@/components/assistant-ui/elements/thread-list.aui";
import { Button } from "@/components/ui/button";
import {
  openSettings,
  closeSettings,
  useSettingsDialog,
} from "@/features/window-controls/window-state";
import { useProviders } from "@/features/settings/providers-store";
import { useSettings } from "@/features/settings/settings-store";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";

export function WorkspaceSidebar() {
  const providers = useProviders();
  const configured = providers.filter((p) => p.hasKey).length;
  const { shortcut } = useSettings();
  const settings = useSettingsDialog();
  const [activeShortcut, setActiveShortcut] = useState<string>();
  useEffect(() => {
    let disposed = false;
    void api
      .getAppInfo()
      .then((info) => {
        if (!disposed) setActiveShortcut(info.shortcut.active ?? undefined);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
    };
  }, [shortcut]);
  return (
    <aside
      aria-label="Conversation navigation"
      className="workspace-sidebar flex h-full w-60 shrink-0 flex-col border-r border-border/70 bg-card/75"
    >
      <div
        className="min-h-0 flex-1 overflow-y-auto px-3 pt-5 pb-4"
        onClick={(e) => {
          if (
            (e.target as HTMLElement).closest(
              '[data-slot="aui_thread-list-item-trigger"],[data-slot="aui_thread-list-new"]',
            )
          )
            closeSettings();
        }}
      >
        <ThreadList />
      </div>
      <div className="space-y-1 border-t border-border/70 p-3">
        <Button
          variant="ghost"
          className="h-auto w-full justify-start gap-2.5 px-3 py-2.5 text-left"
          onClick={() => openSettings("providers")}
        >
          <Circle
            className={
              configured ? "size-2 fill-success text-success" : "size-2 text-muted-foreground"
            }
          />
          <span className="flex-1 text-xs text-muted-foreground">
            {configured
              ? `${configured} provider${configured === 1 ? "" : "s"} configured`
              : "Connect a provider"}
          </span>
        </Button>
        <Button
          variant="ghost"
          className="h-10 w-full justify-start gap-2.5 px-3 text-[13px]"
          onClick={() =>
            void Promise.resolve(api.showCompanion()).catch((e: unknown) =>
              notify("error", errorMessage(e)),
            )
          }
        >
          <ArrowUpRight className="size-4 text-muted-foreground" />
          <span className="flex-1 text-left">Open companion</span>
          {activeShortcut && (
            <kbd className="rounded-md border bg-background/60 px-1.5 py-0.5 text-[10px] text-muted-foreground">
              {activeShortcut}
            </kbd>
          )}
        </Button>
        <Button
          variant={settings.open ? "secondary" : "ghost"}
          className="h-10 w-full justify-start gap-2.5 px-3 text-[13px]"
          onClick={() => openSettings()}
        >
          <Settings className="size-4 text-muted-foreground" />
          Settings
        </Button>
      </div>
    </aside>
  );
}
