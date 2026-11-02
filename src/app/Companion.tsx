import { useAui, useAuiState } from "@assistant-ui/react";
import { useCallback, useEffect, useMemo } from "react";

import InterfaceActions, { type AppControls, type ContextFact } from "@/copilot/InterfaceActions";
import { useConversation } from "@/features/conversations/conversation-store";
import { notify } from "@/features/notices/notice-store";
import { settingsStore, updateSettings, useSettings } from "@/features/settings/settings-store";
import {
  isSettingsSection,
  openSettings,
  setPresentation,
  useWindowEvents,
  useWindowVisible,
} from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";
import type { Navigate } from "@/bindings";
import { conversationSelectionKey, windowRole } from "@/features/window-controls/window-role";

import { Shell } from "@/components/layout/Shell";

import { ErrorBoundary } from "./ErrorBoundary";

/** Overlays that handle Escape themselves; the window must not hide underneath them. */
const OVERLAY_SELECTOR = '[role="dialog"], [role="menu"], [role="listbox"], [role="alertdialog"]';

/**
 * Everything that needs the chat runtime to exist: the window-level behaviour (Escape hides, focus
 * follows visibility, tray navigation) and the interface actions the assistant may use.
 */
export function Companion() {
  const aui = useAui();
  const settings = useSettings();
  const visible = useWindowVisible();
  const remoteId = useAuiState((s) => s.threadListItem.remoteId);
  const title = useAuiState((s) => s.threadListItem.title);
  const conversation = useConversation(remoteId);

  const newConversation = useCallback(() => {
    void aui.threads().switchToNewThread();
  }, [aui]);

  const onNavigate = useCallback(
    (navigation: Navigate) => {
      if (navigation.target === "settings") openSettings(navigation.section);
      else if (navigation.target === "conversation")
        void aui.threads().switchToThread(navigation.id);
      else newConversation();
    },
    [aui, newConversation],
  );
  useWindowEvents({ onNavigate });

  // Remember which conversation is open so the next launch continues it.
  useEffect(() => {
    const key = conversationSelectionKey();
    if (remoteId && remoteId !== settingsStore.get()[key]) {
      void updateSettings({ [key]: remoteId }).catch(() => undefined);
    }
  }, [remoteId]);

  // Escape hides the window, unless something on top of it is using Escape.
  useEffect(() => {
    if (windowRole() !== "companion") return;
    let overlayOpen = false;
    const syncOverlay = () => {
      const open = Boolean(document.querySelector(OVERLAY_SELECTOR));
      if (open !== overlayOpen) {
        overlayOpen = open;
        void api.setOverlayOpen(open).catch(() => undefined);
      }
    };
    const observer = new MutationObserver(syncOverlay);
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["role"],
    });
    syncOverlay();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector(OVERLAY_SELECTOR)) return;
      void api.hideCompanion();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      observer.disconnect();
      window.removeEventListener("keydown", onKey);
      if (overlayOpen) void api.setOverlayOpen(false).catch(() => undefined);
    };
  }, []);

  // Summoning the window from anywhere should land the cursor in the composer.
  useEffect(() => {
    if (!visible) return;
    const frame = requestAnimationFrame(() => {
      document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [visible, settings.presentation, remoteId]);

  const controls = useMemo<AppControls>(
    () => ({
      setTheme: async (theme) => {
        await updateSettings({ theme });
      },
      setWindowMode: (mode) => setPresentation(mode),
      openSettings: (section) => openSettings(isSettingsSection(section) ? section : "general"),
      newConversation,
      renameConversation: (name) => {
        aui.threadListItem().rename(name);
        return Promise.resolve();
      },
    }),
    [aui, newConversation],
  );

  const hasWorkspace = Boolean(conversation?.workspacePath);
  const facts = useMemo<ContextFact[]>(
    () => [
      { description: "The app's colour theme setting", value: settings.theme },
      {
        description:
          "Whether the window is the chat panel (panel) or the larger conversation view (expanded)",
        value: settings.presentation,
      },
      { description: "Title of the current conversation", value: title || "New conversation" },
      {
        description: "Whether a workspace folder is selected for the current conversation",
        value: hasWorkspace ? "yes" : "no",
      },
    ],
    [settings.theme, settings.presentation, title, hasWorkspace],
  );

  return (
    <>
      <Shell />
      {/* If action registration fails, chat remains available. */}
      <ErrorBoundary
        fallback={null}
        onError={(error) =>
          notify("info", `Interface actions are unavailable: ${errorMessage(error)}`)
        }
      >
        <InterfaceActions controls={controls} facts={facts} conversationId={remoteId} />
      </ErrorBoundary>
    </>
  );
}
