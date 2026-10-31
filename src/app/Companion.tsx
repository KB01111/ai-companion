import { useAui, useAuiState } from "@assistant-ui/react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from "react";

import type { AppControls, ContextFact } from "@/copilot/CopilotLayer";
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

import { Shell } from "@/components/layout/Shell";

import { ErrorBoundary } from "./ErrorBoundary";

// CopilotKit is large and not needed to paint the composer: it loads after first paint.
const CopilotLayer = lazy(() => import("@/copilot/CopilotLayer"));
const COPILOT_DELAY_MS = 400;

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
  const [copilotMounted, setCopilotMounted] = useState(false);

  const newConversation = useCallback(() => {
    void aui.threads().switchToNewThread();
  }, [aui]);

  const onNavigate = useCallback(
    (target: "new-conversation" | "settings") => {
      if (target === "settings") openSettings();
      else newConversation();
    },
    [newConversation],
  );
  useWindowEvents({ onNavigate });

  // Remember which conversation is open so the next launch continues it.
  useEffect(() => {
    if (remoteId && remoteId !== settingsStore.get().lastConversationId) {
      void updateSettings({ lastConversationId: remoteId }).catch(() => undefined);
    }
  }, [remoteId]);

  // Escape hides the window, unless something on top of it is using Escape.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector(OVERLAY_SELECTOR)) return;
      void api.hideCompanion();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Summoning the window from anywhere should land the cursor in the composer.
  useEffect(() => {
    if (!visible) return;
    const frame = requestAnimationFrame(() => {
      document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [visible, settings.presentation, remoteId]);

  useEffect(() => {
    const timer = window.setTimeout(() => setCopilotMounted(true), COPILOT_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, []);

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
          "Whether the window is the small launcher (compact) or the full conversation view (expanded)",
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
      {copilotMounted && (
        // An optional layer: if it fails to load or render, chat keeps working without interface tools.
        <ErrorBoundary
          fallback={null}
          onError={(error) =>
            notify("info", `Interface actions are unavailable: ${errorMessage(error)}`)
          }
        >
          <Suspense fallback={null}>
            <CopilotLayer
              controls={controls}
              facts={facts}
              licenseKey={settings.copilotkitLicenseKey}
            />
          </Suspense>
        </ErrorBoundary>
      )}
    </>
  );
}
