import { Component, memo, useCallback, useMemo, useState, type FC, type ReactNode } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import type { SyntaxHighlighterProps } from "@assistant-ui/react-markdown";
import { Renderer, type ParseResult } from "@openuidev/react-lang";

import { openHttpUrl } from "@/lib/open-http-url";
import { useDisplayedConversationRun } from "@/runtime/conversation-run-context";
import {
  GenerativeUiActionsContext,
  generativeUiLibrary,
  type GenerativeUiActions,
} from "./library";

/** Longest program the renderer will parse; anything bigger is shown as source instead. */
const MAX_PROGRAM_CHARS = 60_000;

/** True when the parse produced something the library can actually show. */
function renderable(result: ParseResult | null): boolean {
  if (!result) return false;
  const errors = result.meta?.errors ?? [];
  if (errors.some((error) => error.code === "no-root")) return false;
  return Boolean(result.root);
}

class GenerativeUiErrorBoundary extends Component<
  { resetKey: string; fallback: ReactNode; children: ReactNode },
  { crashed: boolean }
> {
  override state = { crashed: false };
  static getDerivedStateFromError() {
    return { crashed: true };
  }
  override componentDidUpdate(prevProps: { resetKey: string }) {
    if (this.state.crashed && prevProps.resetKey !== this.props.resetKey) {
      this.setState({ crashed: false });
    }
  }
  override render() {
    return this.state.crashed ? this.props.fallback : this.props.children;
  }
}

/**
 * Renders a fenced `openui-lang` block as an interface built only from the app's own component
 * library. While the message streams the program is re-parsed on every chunk; a program that never
 * becomes renderable falls back to its source so nothing the model wrote is hidden.
 */
const GenerativeUiBlockImpl: FC<SyntaxHighlighterProps> = ({ code }) => {
  const aui = useAui();
  const streaming = useAuiState((s) => s.message.status?.type === "running");
  const threadRunning = useAuiState((s) => s.thread.isRunning);
  const remoteRun = useDisplayedConversationRun();
  const [parsedEntry, setParsedEntry] = useState<{
    code: string;
    result: ParseResult | null;
  } | null>(null);
  const parsed = parsedEntry?.code === code ? parsedEntry.result : null;
  const handleParseResult = useCallback(
    (result: ParseResult | null) => setParsedEntry({ code, result }),
    [code],
  );
  const oversize = code.length > MAX_PROGRAM_CHARS;

  const actions = useMemo<GenerativeUiActions>(
    () => ({
      sendMessage: (text) => {
        if (threadRunning || remoteRun?.isBusy || remoteRun?.isRemoteOwner) return;
        const trimmed = text.trim();
        if (!trimmed) return;
        aui.thread().append(trimmed);
      },
      openUrl: openHttpUrl,
    }),
    [aui, threadRunning, remoteRun?.isBusy, remoteRun?.isRemoteOwner],
  );

  const sourceFallback = (
    <pre className="aui-genui-source border-border/50 bg-muted/30 my-3 overflow-x-auto rounded-xl border p-3.5 text-[13px] leading-relaxed">
      <code>{code}</code>
    </pre>
  );

  if (oversize || (!streaming && parsed !== null && !renderable(parsed))) {
    return sourceFallback;
  }

  return (
    <GenerativeUiActionsContext.Provider value={actions}>
      <GenerativeUiErrorBoundary resetKey={code} fallback={sourceFallback}>
        <div className="aui-genui my-3" data-streaming={streaming ? "true" : "false"}>
          <Renderer
            response={code}
            library={generativeUiLibrary}
            isStreaming={streaming}
            onParseResult={handleParseResult}
          />
        </div>
      </GenerativeUiErrorBoundary>
    </GenerativeUiActionsContext.Provider>
  );
};

export const GenerativeUiBlock = memo(GenerativeUiBlockImpl);
