import { useCallback, useEffect, useState } from "react";

import { AssistantRuntime } from "@/runtime/assistant-runtime";
import { LogoTile } from "@/components/brand/Logo";
import { Button } from "@/components/ui/button";
import { putConversation } from "@/features/conversations/conversation-store";
import { refreshProviders } from "@/features/settings/providers-store";
import { loadSettings, useSettings } from "@/features/settings/settings-store";
import { markBoot, measureBoot } from "@/runtime/bootstrap";
import { api, errorMessage, hasNativeBackend } from "@/lib/tauri";
import { hideCurrentWindow, visibilityStore } from "@/features/window-controls/window-state";
import { conversationSelectionKey, windowRole } from "@/features/window-controls/window-role";
import { CompanionDot } from "@/components/layout/CompanionDot";

import { Companion } from "./Companion";
import { ErrorBoundary } from "./ErrorBoundary";
import { useApplyAccent, useApplyTheme } from "./providers/theme";

type Boot =
  | { status: "loading" }
  | { status: "ready"; threadId: string | undefined }
  | { status: "failed"; message: string };

/**
 * Everything the first screen needs from the backend: the settings, the provider list, and which
 * conversation to continue. A conversation that no longer exists is ignored rather than loaded.
 */
async function bootstrap(): Promise<string | undefined> {
  if (!hasNativeBackend()) {
    throw new Error(
      "This page only works inside the Helios AI app. Start the app instead of opening the page in a browser.",
    );
  }
  const settings = await loadSettings();
  // Not needed to paint; the model picker shows its empty state until this lands.
  void refreshProviders().catch(() => undefined);
  const lastConversationId = settings[conversationSelectionKey()];
  if (!lastConversationId) return undefined;
  try {
    const conversation = await api.getConversation(lastConversationId);
    putConversation(conversation);
    return conversation.id;
  } catch (error) {
    if (error && typeof error === "object" && "code" in error && error.code === "not_found")
      return undefined;
    throw error;
  }
}

/** Tell the backend the first frame is on screen so it can reveal the window (no blank flash). */
function useRevealWindow(show: boolean): void {
  useEffect(() => {
    if (!show) return;
    let second = 0;
    const first = requestAnimationFrame(() => {
      second = requestAnimationFrame(() => {
        const revealStart = markBoot("app-ready:start");
        void Promise.resolve(api.appReady())
          .then((visible) => {
            measureBoot("app-ready", revealStart, markBoot("app-ready:end"));
            if (typeof visible === "boolean") {
              visibilityStore.set(visible);
              document.documentElement.dataset.windowVisible = String(visible);
            }
          })
          .catch(() => undefined);
      });
    });
    return () => {
      cancelAnimationFrame(first);
      cancelAnimationFrame(second);
    };
  }, [show]);
}

function StartupFailure({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="flex h-full flex-col bg-background">
      <div className="drag-region h-8 shrink-0" />
      <div
        role="alert"
        className="flex flex-1 flex-col items-center justify-center gap-3 px-6 text-center"
      >
        <p className="text-sm font-medium">Helios AI could not start</p>
        <p className="max-w-md text-xs text-muted-foreground">{message}</p>
        <div className="no-drag flex gap-2">
          <Button size="sm" onClick={onRetry}>
            Try again
          </Button>
          <Button size="sm" variant="ghost" onClick={() => void hideCurrentWindow()}>
            Hide
          </Button>
        </div>
      </div>
    </div>
  );
}

/** The companion window can shrink to the Helios dot in any boot state, so the dot sits beside it. */
export function App() {
  const content = <AppContent />;
  if (windowRole() !== "companion") return content;
  return (
    <>
      {content}
      <CompanionDot />
    </>
  );
}

function AppContent() {
  const { theme, accent } = useSettings();
  useApplyTheme(theme);
  useApplyAccent(accent);

  const [boot, setBoot] = useState<Boot>({ status: "loading" });
  const [threadId, setThreadId] = useState<string | undefined>(undefined);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    const dataStart = markBoot("app-data:start");
    bootstrap().then(
      (initial) => {
        if (cancelled) return;
        measureBoot("app-data", dataStart, markBoot("app-data:end"));
        setThreadId(initial);
        setBoot({ status: "ready", threadId: initial });
      },
      (error: unknown) => {
        if (!cancelled) setBoot({ status: "failed", message: errorMessage(error) });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [attempt]);

  // Reveal on success and on failure: a failure screen the user cannot see is no help.
  useRevealWindow(boot.status !== "loading");
  const retry = useCallback(() => {
    setBoot({ status: "loading" });
    setAttempt((n) => n + 1);
  }, []);

  if (boot.status === "loading") {
    return (
      <div
        role="status"
        aria-label="Starting Helios AI"
        className="grid h-full place-items-center bg-background"
      >
        <LogoTile intro animation="thinking" className="size-16 rounded-2xl shadow-soft" />
      </div>
    );
  }
  if (boot.status === "failed") return <StartupFailure message={boot.message} onRetry={retry} />;

  return (
    <ErrorBoundary
      fallback={(error, reset) => (
        <StartupFailure
          message={`Something went wrong while drawing the window: ${error.message}`}
          onRetry={() => {
            reset();
            retry();
          }}
        />
      )}
    >
      <AssistantRuntime threadId={threadId} onThreadIdChange={setThreadId}>
        <Companion />
      </AssistantRuntime>
    </ErrorBoundary>
  );
}
