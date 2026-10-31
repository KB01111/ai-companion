/**
 * The CopilotKit layer.
 *
 * Loaded lazily (it is a large dependency and not needed to paint the composer). It mounts
 * CopilotKit's provider with the native agent registered as a self-managed AG-UI agent, then
 * contributes three things to every run:
 *
 *  1. **Interface tools** (`useFrontendTool`): actions that change the app's own UI, which the
 *     model may call when the user asks ("switch to light mode", "open settings").
 *  2. **App context** (`useAgentContext`): short facts about the app's state.
 *  3. The `CopilotHandle` the chat runtime uses to collect both and to execute interface tools.
 *
 * CopilotKit never gets file-system or provider access, and does not render the chat: assistant-ui
 * does. Approvals for sensitive native tools stay in the Rust backend (see approvals-store).
 */
import {
  CopilotKit,
  useAgentContext,
  useCopilotKit,
  useFrontendTool,
} from "@copilotkit/react-core/v2";
import { schemaToJsonSchema } from "@copilotkit/shared";
import { useEffect, useMemo } from "react";
import { z } from "zod";

import type { FrontendToolOutcome, Presentation, Theme } from "@/bindings";

import { AGENT_ID, copilotBridge, type RunContext, type RunTool } from "./bridge";
import { getAgent } from "./tauri-agent";

/** What the interface tools are allowed to do. Implemented by the app shell. */
export interface AppControls {
  setTheme(theme: Theme): Promise<void>;
  setWindowMode(mode: Presentation): Promise<void>;
  openSettings(section?: string): void;
  newConversation(): void;
  renameConversation(title: string): Promise<void>;
}

export interface ContextFact {
  description: string;
  value: string;
}

export interface CopilotLayerProps {
  controls: AppControls;
  facts: readonly ContextFact[];
  licenseKey: string;
}

const EMPTY_PARAMS = { type: "object", properties: {} } as const;

/** Registers the interface tools. Their handlers run in the webview, with the app's own authority. */
function AppTools({ controls }: { controls: AppControls }) {
  useFrontendTool({
    name: "app_set_theme",
    description: "Switch the app's colour theme between light, dark, or following the system.",
    parameters: z.object({ theme: z.enum(["light", "dark", "system"]) }),
    agentId: AGENT_ID,
    handler: async ({ theme }) => {
      await controls.setTheme(theme);
      return { theme };
    },
  });

  useFrontendTool({
    name: "app_set_window_mode",
    description:
      "Switch the companion window between the small launcher (compact) and the full conversation view (expanded).",
    parameters: z.object({ mode: z.enum(["compact", "expanded"]) }),
    agentId: AGENT_ID,
    handler: async ({ mode }) => {
      await controls.setWindowMode(mode);
      return { mode };
    },
  });

  useFrontendTool({
    name: "app_open_settings",
    description: "Open the Settings dialog, optionally on a specific section.",
    parameters: z.object({
      section: z.enum(["general", "providers", "commands", "graphics", "about"]).optional(),
    }),
    agentId: AGENT_ID,
    handler: ({ section }) => {
      controls.openSettings(section);
      return Promise.resolve({ opened: section ?? "general" });
    },
  });

  useFrontendTool({
    name: "app_new_conversation",
    description: "Start a new, empty conversation. Use only when the user asks to start over.",
    parameters: z.object({}),
    agentId: AGENT_ID,
    handler: () => {
      controls.newConversation();
      return Promise.resolve({ started: true });
    },
  });

  useFrontendTool({
    name: "app_rename_conversation",
    description: "Rename the current conversation.",
    parameters: z.object({ title: z.string().trim().min(1).max(120) }),
    agentId: AGENT_ID,
    handler: async ({ title }) => {
      await controls.renameConversation(title);
      return { title };
    },
  });

  return null;
}

function Fact({ description, value }: ContextFact) {
  useAgentContext({ description, value });
  return null;
}

function toJsonValue(value: unknown): FrontendToolOutcome["value"] {
  if (value === undefined) return { ok: true };
  try {
    return JSON.parse(JSON.stringify(value)) as FrontendToolOutcome["value"];
  } catch {
    return { ok: true };
  }
}

/** Publishes the registry to the chat runtime. */
function CoreBridge() {
  const { copilotkit } = useCopilotKit();

  useEffect(
    () =>
      copilotBridge.attach({
        runExtras() {
          const tools: RunTool[] = copilotkit.tools
            .filter((t) => t.available !== false && (!t.agentId || t.agentId === AGENT_ID))
            .map((t) => ({
              name: t.name,
              description: t.description ?? "",
              parameters: t.parameters ? schemaToJsonSchema(t.parameters) : { ...EMPTY_PARAMS },
            }));
          const context: RunContext[] = copilotkit.getContextForAgent(AGENT_ID).map((c) => ({
            description: c.description,
            value: typeof c.value === "string" ? c.value : JSON.stringify(c.value),
          }));
          return { tools, context };
        },

        async runFrontendTool(toolCallId, name, args, signal): Promise<FrontendToolOutcome> {
          const tool = copilotkit.getTool({ toolName: name, agentId: AGENT_ID });
          if (!tool?.handler) {
            return {
              ok: false,
              value: null,
              error: `The app has no interface action named '${name}'.`,
            };
          }
          try {
            // Validate with the same schema the model was shown before running anything.
            let validated: Record<string, unknown> = args;
            if (tool.parameters) {
              const result = await tool.parameters["~standard"].validate(args);
              if (result.issues) {
                const detail = result.issues.map((i) => i.message).join("; ");
                return { ok: false, value: null, error: `Invalid arguments: ${detail}` };
              }
              validated = result.value as Record<string, unknown>;
            }
            const value = await tool.handler(validated, {
              toolCall: {
                id: toolCallId,
                type: "function",
                function: { name, arguments: JSON.stringify(args) },
              },
              signal,
            });
            return { ok: true, value: toJsonValue(value), error: null };
          } catch (error) {
            return {
              ok: false,
              value: null,
              error: error instanceof Error ? error.message : String(error),
            };
          }
        },
      }),
    [copilotkit],
  );

  return null;
}

export default function CopilotLayer({ controls, facts, licenseKey }: CopilotLayerProps) {
  // Must be referentially stable: CopilotKit re-registers agents when the object changes.
  const agents = useMemo(() => ({ [AGENT_ID]: getAgent() }), []);

  return (
    <CopilotKit
      selfManagedAgents={agents}
      publicLicenseKey={licenseKey || undefined}
      showIntelligenceIndicator={false}
      enableInspector={false}
    >
      <CoreBridge />
      <AppTools controls={controls} />
      {facts.map((fact) => (
        <Fact key={fact.description} {...fact} />
      ))}
    </CopilotKit>
  );
}
