import { expect, it } from "vitest";

import { modelDisplayName } from "./model-name";

it.each([
  ["claude-sonnet-5-5", "Claude Sonnet 5.5"],
  ["claude-opus-4-1-20250805", "Claude Opus 4.1"],
  ["gpt-5.1-mini", "GPT-5.1 Mini"],
  ["gpt-test", "GPT-test"],
  ["gemini-2.5-flash", "Gemini 2.5 Flash"],
  ["deepseek-chat", "DeepSeek Chat"],
  ["mistral-large-latest", "Mistral Large"],
  ["openai/gpt-4o", "GPT-4o"],
])("reads %s as %s", (id, name) => {
  expect(modelDisplayName(id)).toBe(name);
});

it.each(["llama3.2:3b", "o3", "Qwen/Qwen2.5-72B-Instruct", "my_custom_model"])(
  "leaves %s as written apart from a vendor prefix",
  (id) => {
    expect(modelDisplayName(id)).toBe(id.slice(id.lastIndexOf("/") + 1));
  },
);
