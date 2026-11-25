import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, it } from "vitest";

import { buildGenerativeUiPrompt } from "./prompt";

// Vitest runs from the repository root.
const promptPath = resolve(process.cwd(), "src-tauri/src/agent/generative_ui_prompt.md");

it("keeps the Rust-embedded generative UI prompt in sync with the component library", () => {
  const expected = `${buildGenerativeUiPrompt().trim()}\n`;
  if (process.env.UPDATE_GENUI_PROMPT === "1") writeFileSync(promptPath, expected);
  // Line endings differ between checkouts; the content must not.
  const actual = readFileSync(promptPath, "utf8").replace(/\r\n/g, "\n");
  expect(actual, "run `pnpm genui:prompt` to regenerate").toBe(expected);
});

it("tells the model which fence to use and lists every component", () => {
  const prompt = buildGenerativeUiPrompt();
  expect(prompt).toContain("```openui-lang");
  for (const name of ["Stack", "Card", "Table", "BarChart", "FollowUps", "Button"]) {
    expect(prompt).toContain(`${name}(`);
  }
});
