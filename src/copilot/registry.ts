import { z } from "zod";
import type { FrontendToolOutcome, Presentation, Theme } from "@/bindings";
import type { CopilotHandle, RunContext } from "./bridge";

/** Interface actions have no provider, filesystem, or network authority. */
export interface AppControls {
  setTheme(theme: Theme): Promise<void>;
  setWindowMode(mode: Presentation): Promise<void>;
  openSettings(section?: string): void;
  newConversation(): void;
  renameConversation(title: string): Promise<void>;
}
export type ContextFact = RunContext;

function action<T extends z.ZodType>(
  name: string,
  description: string,
  schema: T,
  handler: (
    args: z.output<T>,
  ) => Promise<FrontendToolOutcome["value"]> | FrontendToolOutcome["value"],
) {
  const parameters = z.toJSONSchema(schema);
  delete parameters.$schema;
  return {
    tool: { name, description, parameters },
    async execute(args: unknown, signal: AbortSignal): Promise<FrontendToolOutcome> {
      try {
        signal.throwIfAborted();
        const parsed = schema.safeParse(args);
        if (!parsed.success)
          return {
            ok: false,
            value: null,
            error: `Invalid arguments: ${parsed.error.issues.map((i) => i.message).join("; ")}`,
          };
        signal.throwIfAborted();
        let onAbort = () => {};
        const cancelled = new Promise<never>((_resolve, reject) => {
          onAbort = () => reject(new DOMException("Interface action cancelled.", "AbortError"));
          signal.addEventListener("abort", onAbort, { once: true });
        });
        try {
          // An app control already committed cannot be rolled back; stop waiting for it on cancel.
          const value = await Promise.race([handler(parsed.data), cancelled]);
          signal.throwIfAborted();
          return { ok: true, value, error: null };
        } finally {
          signal.removeEventListener("abort", onAbort);
        }
      } catch (error) {
        return {
          ok: false,
          value: null,
          error: error instanceof Error ? error.message : String(error),
        };
      }
    },
  };
}

export function createInterfaceRegistry(
  controls: AppControls,
  facts: readonly ContextFact[],
): CopilotHandle {
  const entries = [
    action(
      "app_set_theme",
      "Set the app theme: light, dark or system.",
      z.strictObject({ theme: z.enum(["light", "dark", "system"]) }),
      async ({ theme }) => {
        await controls.setTheme(theme);
        return { theme };
      },
    ),
    action(
      "app_set_window_mode",
      "Open the companion (panel) or the full app (expanded).",
      z.strictObject({ mode: z.enum(["panel", "expanded"]) }),
      async ({ mode }) => {
        await controls.setWindowMode(mode);
        return { mode };
      },
    ),
    action(
      "app_open_settings",
      "Open Settings, optionally at a section.",
      z.strictObject({
        section: z
          .enum([
            "general",
            "agent",
            "plugins",
            "knowledge",
            "providers",
            "commands",
            "graphics",
            "data",
            "about",
          ])
          .optional(),
      }),
      ({ section }) => {
        controls.openSettings(section);
        return { opened: section ?? "general" };
      },
    ),
    action(
      "app_new_conversation",
      "Start an empty conversation only when requested.",
      z.strictObject({}),
      () => {
        controls.newConversation();
        return { started: true };
      },
    ),
    action(
      "app_rename_conversation",
      "Rename the current conversation.",
      z.strictObject({ title: z.string().trim().min(1).max(120) }),
      async ({ title }) => {
        await controls.renameConversation(title);
        return { title };
      },
    ),
  ];
  const registry = new Map(entries.map((entry) => [entry.tool.name, entry]));
  return {
    runExtras: () => ({
      tools: entries.map((entry) => entry.tool),
      context: facts.map((fact) => ({ ...fact })),
    }),
    async runFrontendTool(_toolCallId, name, args, signal) {
      const entry = registry.get(name);
      return entry
        ? entry.execute(args, signal)
        : { ok: false, value: null, error: `The app has no interface action named '${name}'.` };
    },
  };
}
