/** Plain-language names and one-line summaries for tool calls. */

const LABELS: Record<string, string> = {
  list_directory: "List folder",
  read_text_file: "Read file",
  write_text_file: "Write file",
  tavily_search: "Search web",
  tavily_extract: "Extract web source",
};

/** Tool names that reach out to the public web. */
export function isWebTool(name: string): boolean {
  return name === "tavily_search" || name === "tavily_extract";
}

export function toolLabel(name: string): string {
  if (LABELS[name]) return LABELS[name];
  if (name.startsWith("app_")) return "App action";
  return name.replaceAll("_", " ");
}

export function str(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

function summarizeWeb(
  name: string,
  a: Record<string, unknown>,
  r: Record<string, unknown>,
): string {
  if (name === "tavily_extract") return `Read ${str(a.url) ?? "web source"}`;
  const count = Array.isArray(r.sources) ? r.sources.length : 0;
  const query = str(a.query);
  return `Found ${count} source${count === 1 ? "" : "s"}${query ? ` for “${query}”` : ""}`;
}

/** One line describing what a finished tool call did. */
export function summarize(name: string, args: unknown, result: unknown): string {
  const a = (typeof args === "object" && args !== null ? args : {}) as Record<string, unknown>;
  const r = (typeof result === "object" && result !== null ? result : {}) as Record<
    string,
    unknown
  >;
  switch (name) {
    case "list_directory": {
      const count = Array.isArray(r.entries) ? r.entries.length : 0;
      return `Listed ${count} item${count === 1 ? "" : "s"} in ${str(r.path) ?? str(a.path) ?? "."}`;
    }
    case "read_text_file":
      return `Read ${str(r.path) ?? str(a.path) ?? "file"}${r.truncated ? " (truncated)" : ""}`;
    case "write_text_file":
      return `${r.created ? "Created" : "Updated"} ${str(r.path) ?? str(a.path) ?? "file"}`;
    case "tavily_search":
    case "tavily_extract":
      return summarizeWeb(name, a, r);
    default:
      return name.startsWith("app_") ? `Done: ${toolLabel(name).toLowerCase()}` : "Completed";
  }
}
