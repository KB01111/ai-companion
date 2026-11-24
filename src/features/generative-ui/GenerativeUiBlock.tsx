import { memo, useMemo, useState, type FC } from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import type { SyntaxHighlighterProps } from "@assistant-ui/react-markdown";
import { Renderer, type ParseResult } from "@openuidev/react-lang";

import { openHttpUrl } from "@/lib/open-http-url";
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

/**
 * Renders a fenced `openui-lang` block as an interface built only from the app's own component
 * library. While the message streams the program is re-parsed on every chunk; a program that never
 * becomes renderable falls back to its source so nothing the model wrote is hidden.
 */
const GenerativeUiBlockImpl: FC<SyntaxHighlighterProps> = ({ code }) => {
  const aui = useAui();
  const streaming = useAuiState((s) => s.message.status?.type === "running");
  const [parsed, setParsed] = useState<ParseResult | null>(null);
  const oversize = code.length > MAX_PROGRAM_CHARS;

  const actions = useMemo<GenerativeUiActions>(
    () => ({
      sendMessage: (text) => {
        const composer = aui.thread().composer();
        composer.setText(text);
        composer.send();
      },
      openUrl: openHttpUrl,
    }),
    [aui],
  );

  if (oversize || (!streaming && parsed !== null && !renderable(parsed))) {
    return (
      <pre className="aui-genui-source border-border/50 bg-muted/30 my-3 overflow-x-auto rounded-xl border p-3.5 text-[13px] leading-relaxed">
        <code>{code}</code>
      </pre>
    );
  }

  return (
    <GenerativeUiActionsContext.Provider value={actions}>
      <div className="aui-genui my-3" data-streaming={streaming ? "true" : "false"}>
        <Renderer
          response={code}
          library={generativeUiLibrary}
          isStreaming={streaming}
          onParseResult={setParsed}
        />
      </div>
    </GenerativeUiActionsContext.Provider>
  );
};

export const GenerativeUiBlock = memo(GenerativeUiBlockImpl);
