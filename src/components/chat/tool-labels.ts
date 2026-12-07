/** Plain-language names and one-line summaries for tool calls. */

const LABELS: Record<string, string> = {
  list_directory: "List folder",
  read_text_file: "Read file",
  write_text_file: "Write file",
  tavily_search: "Search web",
  tavily_extract: "Extract web source",
  read_file: "Read file",
  write_file: "Write file",
  run_sandboxed_command: "Run command",
  prime_contained_command: "Run command",
  run_shell: "Run command",
  run_python_analysis: "Run analysis",
  python_repl: "Run Python",
  edit_image: "Edit image",
  search_knowledge_base: "Search knowledge base",
  generate_image: "Generate image",
  propose_memory: "Suggest a memory",
  add_note: "Add note",
  // The user's own Pi agent.
  read: "Read file",
  write: "Write file",
  edit: "Edit file",
  bash: "Run command",
  powershell: "Run command",
  grep: "Search files",
  find: "Find files",
  ls: "List folder",
  // Helios harness built-in tools.
  plan_set: "Set plan",
  plan_update: "Update plan",
  plan_view: "Review plan",
  artifact_read: "Read artifact",
  skill_read: "Read skill",
  subagent_delegate: "Delegate to helper",
  subagent_parallel: "Run helpers in parallel",
  advisor_consult: "Consult advisor",
  tool_search: "Find tools",
};

/** What a tool call is doing, in broad strokes: picks its icon, animation and wording. */
export type ToolKind =
  | "web"
  | "read"
  | "write"
  | "folder"
  | "command"
  | "analysis"
  | "knowledge"
  | "image"
  | "memory"
  | "app"
  | "generic";

const KINDS: Record<string, ToolKind> = {
  tavily_search: "web",
  tavily_extract: "web",
  read_text_file: "read",
  read_file: "read",
  write_text_file: "write",
  write_file: "write",
  list_directory: "folder",
  run_sandboxed_command: "command",
  prime_contained_command: "command",
  run_shell: "command",
  run_python_analysis: "analysis",
  python_repl: "analysis",
  search_knowledge_base: "knowledge",
  generate_image: "image",
  edit_image: "image",
  propose_memory: "memory",
  add_note: "memory",
  read: "read",
  write: "write",
  edit: "write",
  bash: "command",
  powershell: "command",
  grep: "folder",
  find: "folder",
  ls: "folder",
};

/** Anything unrecognised (integration and plugin tools) is "generic". */
export function toolKind(name: string): ToolKind {
  return KINDS[name] ?? (name.startsWith("app_") ? "app" : "generic");
}

const ACTIVITY: Record<ToolKind, string> = {
  web: "Searching the web",
  read: "Reading a file",
  write: "Writing a file",
  folder: "Looking through a folder",
  command: "Running a command",
  analysis: "Running an analysis",
  knowledge: "Searching your knowledge base",
  image: "Creating an image",
  memory: "Noting a memory",
  app: "Adjusting the app",
  generic: "Using a tool",
};

/** What a running tool call is doing, as a short present-tense phrase. */
export function activityLabel(name: string): string {
  if (name === "tavily_extract") return "Reading a web page";
  if (name === "edit_image") return "Editing an image";
  const kind = toolKind(name);
  // Integration tools are namespaced ("server__tool"), which leaves runs of spaces.
  return kind === "generic"
    ? `Using ${toolLabel(name).replace(/\s+/g, " ").trim()}`
    : ACTIVITY[kind];
}

/** The thing a tool call is acting on (a query, path, command or prompt), when its arguments say. */
export function activityTarget(args: unknown): string | undefined {
  const a = (typeof args === "object" && args !== null ? args : {}) as Record<string, unknown>;
  for (const key of ["query", "url", "path", "command", "prompt", "title"]) {
    const value = str(a[key])?.trim();
    if (value) return value.length > 120 ? `${value.slice(0, 120)}…` : value;
  }
  return undefined;
}

const DONE: Record<ToolKind, (n: number) => string> = {
  web: (n) => (n === 1 ? "searched the web" : `searched the web ${n} times`),
  read: (n) => `read ${n} file${n === 1 ? "" : "s"}`,
  write: (n) => `wrote ${n} file${n === 1 ? "" : "s"}`,
  folder: (n) => `looked through ${n} folder${n === 1 ? "" : "s"}`,
  command: (n) => `ran ${n} command${n === 1 ? "" : "s"}`,
  analysis: (n) => (n === 1 ? "ran an analysis" : `ran ${n} analyses`),
  knowledge: () => "searched your knowledge base",
  image: (n) => `created ${n} image${n === 1 ? "" : "s"}`,
  memory: (n) => (n === 1 ? "noted a memory" : `noted ${n} memories`),
  app: (n) => `adjusted the app${n === 1 ? "" : ` ${n} times`}`,
  generic: (n) => `used ${n} tool${n === 1 ? "" : "s"}`,
};

/**
 * One line for a finished run of tool calls, e.g. "Searched the web, read 2 files". Only calls
 * that succeeded are described as done; the rest are counted, never claimed.
 */
export function summarizeGroup(calls: readonly { toolName: string; ok: boolean }[]): string {
  const counts = new Map<ToolKind, number>();
  let failed = 0;
  for (const call of calls) {
    if (!call.ok) failed += 1;
    else counts.set(toolKind(call.toolName), (counts.get(toolKind(call.toolName)) ?? 0) + 1);
  }
  const phrases = [...counts].map(([kind, n]) => DONE[kind](n));
  const shown = phrases.slice(0, 3);
  if (phrases.length > 3) shown.push(`${phrases.length - 3} more`);
  if (failed > 0) shown.push(`${failed} not completed`);
  const text = shown.join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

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
