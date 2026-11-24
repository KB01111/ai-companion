import { generativeUiLibrary } from "./library";

/**
 * The model-facing instructions for generative UI. The Rust runtime embeds the generated text
 * (`src-tauri/src/agent/generative_ui_prompt.md`) so it is app-authored and trusted; a test keeps
 * that file in sync with this function. Regenerate with `pnpm genui:prompt`.
 */
export function buildGenerativeUiPrompt(): string {
  return generativeUiLibrary.prompt({
    inlineMode: true,
    preamble: [
      "## Interactive interface blocks",
      "",
      "The chat can render a rich interface from a fenced `openui-lang` code block. Use one only when",
      "structure helps the reader: comparisons (Table), key figures (Stat), distributions (BarChart),",
      "grouped results (Card) or choices the user may click (Button, FollowUps). For ordinary answers,",
      "explanations and code, reply in normal Markdown with no `openui-lang` block.",
    ].join("\n"),
    additionalRules: [
      "Use only the components listed above. Never invent component names, props or HTML.",
      "A block is display-only: it cannot run code, read files or call tools.",
      "Buttons and FollowUps post a message as the user, or open a link. Keep their text short and honest about what it does.",
      "Put the answer's essential facts in normal text as well, so it still reads without the block.",
    ],
    examples: [
      [
        "root = Stack([summary, scores, next])",
        'summary = Card("Build result", [status, detail])',
        'status = Callout("success", "All 128 tests passed.")',
        'detail = Text("Finished in 42s on the main branch.", "muted")',
        'scores = Row([Stat("Passed", 128), Stat("Failed", 0), Stat("Duration", "42s")])',
        'next = FollowUps(["Show the slowest tests", "Compare with the last run"])',
      ].join("\n"),
    ],
  });
}
