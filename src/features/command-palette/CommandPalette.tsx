import { useAui, useAuiState } from "@assistant-ui/react";
import { useEffect, useMemo, type ReactNode } from "react";
import { ArrowUpRightIcon } from "@phosphor-icons/react/dist/csr/ArrowUpRight";
import { ChatCircleIcon } from "@phosphor-icons/react/dist/csr/ChatCircle";
import { DownloadSimpleIcon } from "@phosphor-icons/react/dist/csr/DownloadSimple";
import { GearSixIcon } from "@phosphor-icons/react/dist/csr/GearSix";
import { GhostIcon } from "@phosphor-icons/react/dist/csr/Ghost";
import { KeyboardIcon } from "@phosphor-icons/react/dist/csr/Keyboard";
import { MagnifyingGlassIcon } from "@phosphor-icons/react/dist/csr/MagnifyingGlass";
import { MoonIcon } from "@phosphor-icons/react/dist/csr/Moon";
import { NotePencilIcon } from "@phosphor-icons/react/dist/csr/NotePencil";
import { PowerIcon } from "@phosphor-icons/react/dist/csr/Power";
import { SidebarSimpleIcon } from "@phosphor-icons/react/dist/csr/SidebarSimple";
import { SunIcon } from "@phosphor-icons/react/dist/csr/Sun";
import { MonitorIcon } from "@phosphor-icons/react/dist/csr/Monitor";

import type { Theme } from "@/bindings";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandShortcut,
} from "@/components/ui/command";
import { conversationStore, putConversation } from "@/features/conversations/conversation-store";
import { notify } from "@/features/notices/notice-store";
import { updateSettings, useSettings } from "@/features/settings/settings-store";
import { PALETTE_SHORTCUT } from "@/features/shortcuts/shortcuts";
import {
  closeSettings,
  openSettings,
  type SettingsSection,
} from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { useStore } from "@/lib/store";
import { api, errorMessage } from "@/lib/tauri";

import { closePalette, openPalette, paletteStore, usePaletteOpen } from "./palette-store";

/** What the palette needs from the window it lives in. */
export interface PaletteActions {
  newConversation: () => void;
  searchConversations: () => void;
  toggleSidebar: () => void;
  showShortcuts: () => void;
}

const SETTINGS_PAGES: readonly { section: SettingsSection; label: string; keywords: string }[] = [
  { section: "general", label: "General", keywords: "activation shortcut startup notifications" },
  { section: "agent", label: "Agent", keywords: "prime steps retries subagents limits" },
  { section: "plugins", label: "Plugins", keywords: "marketplace skills connectors integrations" },
  { section: "knowledge", label: "Knowledge", keywords: "notes documents files search" },
  { section: "providers", label: "Providers", keywords: "api key models accounts endpoint" },
  { section: "commands", label: "Commands", keywords: "sandbox automation schedules approvals" },
  { section: "tools", label: "Tools", keywords: "permissions capabilities what can it do" },
  { section: "graphics", label: "Appearance", keywords: "theme accent background text size" },
  { section: "shortcuts", label: "Shortcuts", keywords: "keyboard keys hotkeys" },
  { section: "data", label: "Data", keywords: "export backup restore reset diagnostics" },
  { section: "about", label: "About", keywords: "version updates sign in" },
];

const THEMES: readonly { value: Theme; label: string; icon: ReactNode }[] = [
  { value: "dark", label: "Dark", icon: <MoonIcon /> },
  { value: "light", label: "Light", icon: <SunIcon /> },
  { value: "system", label: "Match Windows", icon: <MonitorIcon /> },
];

const RECENT_LIMIT = 8;

const report = (action: Promise<unknown>) =>
  void action.catch((error: unknown) => notify("error", errorMessage(error)));

/**
 * Ctrl+Shift+P: every page and action by name. It only calls what the rest of the interface
 * already offers, so there is nothing here that cannot also be reached with the mouse.
 */
export function CommandPalette({ actions }: { actions: PaletteActions }) {
  const aui = useAui();
  const open = usePaletteOpen();
  const companion = windowRole() === "companion";
  const { theme } = useSettings();
  const currentId = useAuiState((s) => s.threadListItem.remoteId);
  const conversations = useStore(conversationStore);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.repeat ||
        event.isComposing ||
        !event.ctrlKey ||
        !event.shiftKey ||
        event.altKey ||
        event.metaKey ||
        event.key.toLowerCase() !== "p"
      )
        return;
      // Another dialog or menu owns the keyboard; the palette itself toggles shut.
      if (
        !paletteStore.get() &&
        document.querySelector(
          '[role="dialog"],[role="alertdialog"],[role="menu"],[role="listbox"]',
        )
      )
        return;
      event.preventDefault();
      paletteStore.update((value) => !value);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const recent = useMemo(
    () =>
      Object.values(conversations)
        .filter((c) => !c.archived && !c.id.startsWith("temporary-") && c.id !== currentId)
        .sort((a, b) => (b.lastMessageAt ?? b.createdAt) - (a.lastMessageAt ?? a.createdAt))
        .slice(0, RECENT_LIMIT),
    [conversations, currentId],
  );

  /** Close first: the dialog hands focus back before the action moves it somewhere new. */
  const run = (action: () => void) => () => {
    closePalette();
    requestAnimationFrame(action);
  };

  return (
    <CommandDialog
      open={open}
      onOpenChange={(next) => (next ? openPalette() : closePalette())}
      title="Command palette"
      description="Search pages, conversations and actions."
      showCloseButton={false}
      className="top-[18%] translate-y-0 sm:max-w-xl"
    >
      <CommandInput placeholder="Search pages, conversations and actions…" />
      <CommandList className="max-h-[min(60vh,420px)]">
        <CommandEmpty>Nothing matches.</CommandEmpty>
        <CommandGroup heading="Chat">
          <CommandItem onSelect={run(actions.newConversation)}>
            <NotePencilIcon />
            New conversation
            <CommandShortcut>Ctrl+N</CommandShortcut>
          </CommandItem>
          <CommandItem
            keywords={["private", "incognito", "discard"]}
            onSelect={run(() =>
              report(
                api.createTemporaryChat().then((conversation) => {
                  putConversation(conversation);
                  closeSettings();
                  return aui.threads().switchToThread(conversation.id);
                }),
              ),
            )}
          >
            <GhostIcon />
            New temporary chat
          </CommandItem>
          <CommandItem onSelect={run(actions.searchConversations)}>
            <MagnifyingGlassIcon />
            Search conversations
            <CommandShortcut>Ctrl+K</CommandShortcut>
          </CommandItem>
          {currentId && !currentId.startsWith("temporary-") && (
            <CommandItem
              keywords={["save", "markdown", "download"]}
              onSelect={run(() => report(api.exportConversation(currentId)))}
            >
              <DownloadSimpleIcon />
              Export this conversation
            </CommandItem>
          )}
        </CommandGroup>
        {recent.length > 0 && (
          <CommandGroup heading="Recent conversations">
            {recent.map((conversation) => (
              <CommandItem
                key={conversation.id}
                value={`${conversation.title} ${conversation.id}`}
                onSelect={run(() => {
                  closeSettings();
                  report(Promise.resolve(aui.threads().switchToThread(conversation.id)));
                })}
              >
                <ChatCircleIcon />
                <span className="truncate">{conversation.title || "New conversation"}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
        <CommandGroup heading="Settings">
          {SETTINGS_PAGES.map((page) => (
            <CommandItem
              key={page.section}
              value={`Settings ${page.label}`}
              keywords={page.keywords.split(" ")}
              onSelect={run(() => openSettings(page.section))}
            >
              <GearSixIcon />
              <span>
                <span className="text-muted-foreground">Settings · </span>
                {page.label}
              </span>
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandGroup heading="Theme">
          {THEMES.filter((item) => item.value !== theme).map((item) => (
            <CommandItem
              key={item.value}
              value={`Theme ${item.label}`}
              keywords={["appearance", "colour", "color", "mode"]}
              onSelect={run(() => report(updateSettings({ theme: item.value })))}
            >
              {item.icon}
              <span>
                <span className="text-muted-foreground">Theme · </span>
                {item.label}
              </span>
            </CommandItem>
          ))}
        </CommandGroup>
        <CommandGroup heading="App">
          {!companion && (
            <CommandItem onSelect={run(actions.toggleSidebar)}>
              <SidebarSimpleIcon />
              Toggle sidebar
              <CommandShortcut>Ctrl+B</CommandShortcut>
            </CommandItem>
          )}
          <CommandItem
            keywords={["window", "workspace", "quick"]}
            onSelect={run(() =>
              report(
                companion
                  ? api.showMain(currentId ? { target: "conversation", id: currentId } : null)
                  : Promise.resolve(api.showCompanion()),
              ),
            )}
          >
            <ArrowUpRightIcon />
            {companion ? "Open in the app" : "Open companion"}
          </CommandItem>
          <CommandItem keywords={["keys", "hotkeys", "help"]} onSelect={run(actions.showShortcuts)}>
            <KeyboardIcon />
            Keyboard shortcuts
            <CommandShortcut>Ctrl+/</CommandShortcut>
          </CommandItem>
          <CommandItem
            keywords={["exit", "close", "stop"]}
            onSelect={run(() => report(Promise.resolve(api.quitApp())))}
          >
            <PowerIcon />
            Quit Helios AI
          </CommandItem>
        </CommandGroup>
      </CommandList>
      <p className="border-t px-3 py-2 text-caption text-muted-foreground">
        {PALETTE_SHORTCUT} opens this from anywhere in the app.
      </p>
    </CommandDialog>
  );
}
