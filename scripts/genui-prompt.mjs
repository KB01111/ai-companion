// Regenerates src-tauri/src/agent/generative_ui_prompt.md from the generative UI component library.
// The Rust runtime embeds that file; `prompt.test.ts` fails when it is out of date.
import { spawnSync } from "node:child_process";

const result = spawnSync(
  "pnpm",
  ["exec", "vitest", "run", "src/features/generative-ui/prompt.test.ts"],
  {
    stdio: "inherit",
    shell: true,
    env: { ...process.env, UPDATE_GENUI_PROMPT: "1" },
  },
);
process.exit(result.status ?? 1);
