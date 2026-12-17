const BRANDS: Record<string, string> = {
  gpt: "GPT",
  claude: "Claude",
  gemini: "Gemini",
  gemma: "Gemma",
  llama: "Llama",
  mistral: "Mistral",
  mixtral: "Mixtral",
  qwen: "Qwen",
  deepseek: "DeepSeek",
  grok: "Grok",
  phi: "Phi",
  command: "Command",
};

/**
 * A readable name for a model id in the composer, e.g. `claude-sonnet-5-5` → "Claude Sonnet 5.5"
 * and `gpt-5.1-mini` → "GPT-5.1 Mini". Only plain hyphenated ids are reshaped: anything else (a
 * path, a tag such as `llama3.2:3b`, mixed case) is shown as written, apart from a leading
 * `vendor/` prefix. A trailing release date or `latest` is dropped; the full id stays in the
 * picker and the trigger's tooltip.
 */
export function modelDisplayName(id: string): string {
  const base = id.slice(id.lastIndexOf("/") + 1);
  if (!/^[a-z][a-z0-9.]*(-[a-z0-9.]+)+$/.test(base)) return base || id;
  const tokens = base.split("-");
  while (tokens.length > 1 && /^(\d{8}|latest)$/.test(tokens[tokens.length - 1]!)) tokens.pop();
  // Adjacent one- or two-digit parts are a version: claude-sonnet-5-5 → 5.5.
  const merged: string[] = [];
  for (const token of tokens) {
    const previous = merged[merged.length - 1];
    if (previous && /^\d{1,2}(\.\d{1,2})*$/.test(previous) && /^\d{1,2}$/.test(token)) {
      merged[merged.length - 1] = `${previous}.${token}`;
    } else merged.push(token);
  }
  const words = merged.map((token) => BRANDS[token] ?? token[0]!.toUpperCase() + token.slice(1));
  // GPT names read as one word with their version: GPT-5.1.
  if (merged[0] === "gpt" && words.length > 1) words.splice(0, 2, `GPT-${merged[1]}`);
  return words.join(" ");
}
