import type {
  Accent,
  AgentEngine,
  AppSettings,
  DesktopDriverChoice,
  GraphicsProfile,
  PiToolAccess,
  Presentation,
  SandboxBackendChoice,
  SettingsPatch,
  Theme,
} from "@/bindings";
import { Store, useStore } from "@/lib/store";
import { api } from "@/lib/tauri";

/**
 * The backend serialises settings with defaults for anything missing, so the generated type marks
 * every field optional. The UI works with this fully populated shape instead.
 */
export type Settings = {
  theme: Theme;
  accent: Accent;
  textSize: number;
  sidebarCollapsed: boolean;
  graphicsEnabled: boolean;
  /** GPU glow effects on interface elements (composer, working indicator, logo). */
  uiEffects: boolean;
  graphicsProfile: GraphicsProfile;
  /** Background frame-rate ceiling; 0 = auto (follow the quality profile / display). */
  maxFps: number;
  auroraIntensity: number;
  alwaysOnTop: boolean;
  hideOnBlur: boolean;
  /** The closed companion stays on screen as a floating pill. */
  companionDot: boolean;
  shortcut: string;
  notifications: boolean;
  customInstructions: string;
  sandboxEnabled: boolean;
  sandboxBackend: SandboxBackendChoice;
  webSearchEnabled: boolean;
  /** The engine that runs new chats: Prime (contained) or the user's own Pi agent. */
  agentEngine: AgentEngine;
  /** What Pi's own tools may do. Pi runs outside the Helios sandbox, so the default is read-only. */
  piToolAccess: PiToolAccess;
  /** Whether the model is taught to answer with interactive interface blocks. */
  generativeUi: boolean;
  /** Prime run limits (Settings > Agent). A run keeps the limits it started with. */
  primeMaxSteps: number;
  primeStallTimeoutSecs: number;
  primeRetries: number;
  primeSubagents: boolean;
  /** Whether computer-use screenshots may go to a vision-capable model. Off by default. */
  computerUseScreenshots: boolean;
  /** Step budget for runs that drive the desktop or a browser. */
  computerUseSteps: number;
  /** Built-in tools switched off in Settings > Tools. */
  disabledTools: string[];
  /** Desktop computer-use driver the assistant may use. */
  desktopDriver: DesktopDriverChoice;
  /** Whether the assistant may browse with agent-browser. */
  browserDriver: boolean;
  /** Whether Personal chats may search the knowledge base (Settings > Knowledge). */
  knowledgeBaseEnabled: boolean;
  knowledgeBaseResults: number;
  lastConversationId: string | null;
  lastMainConversationId: string | null;
  lastCompanionConversationId: string | null;
  defaultProvider: string | null;
  defaultModel: string | null;
  presentation: Presentation;
  expandedWidth: number;
  expandedHeight: number;
  /** Whether the app looks for updates when it starts. Off by default. */
  autoUpdateCheck: boolean;
};

export const DEFAULT_SETTINGS: Settings = {
  theme: "dark",
  accent: "midnight",
  textSize: 0,
  sidebarCollapsed: false,
  graphicsEnabled: true,
  uiEffects: true,
  graphicsProfile: "balanced",
  maxFps: 0,
  auroraIntensity: 0.6,
  alwaysOnTop: false,
  hideOnBlur: false,
  companionDot: true,
  shortcut: "Alt+Space",
  notifications: true,
  customInstructions: "",
  sandboxEnabled: true,
  sandboxBackend: "processContainer",
  webSearchEnabled: true,
  agentEngine: "harness",
  piToolAccess: "readOnly",
  generativeUi: true,
  primeMaxSteps: 8,
  primeStallTimeoutSecs: 120,
  primeRetries: 2,
  primeSubagents: true,
  computerUseScreenshots: false,
  computerUseSteps: 40,
  disabledTools: [],
  desktopDriver: "off",
  browserDriver: false,
  knowledgeBaseEnabled: false,
  knowledgeBaseResults: 4,
  lastConversationId: null,
  lastMainConversationId: null,
  lastCompanionConversationId: null,
  defaultProvider: null,
  defaultModel: null,
  presentation: "panel",
  expandedWidth: 620,
  expandedHeight: 720,
  autoUpdateCheck: false,
};

export function normalizeSettings(raw: AppSettings): Settings {
  const d = DEFAULT_SETTINGS;
  return {
    theme: raw.theme ?? d.theme,
    accent: raw.accent ?? d.accent,
    textSize: raw.textSize ?? d.textSize,
    sidebarCollapsed: raw.sidebarCollapsed ?? d.sidebarCollapsed,
    graphicsEnabled: raw.graphicsEnabled ?? d.graphicsEnabled,
    uiEffects: raw.uiEffects ?? d.uiEffects,
    graphicsProfile: raw.graphicsProfile ?? d.graphicsProfile,
    maxFps: raw.maxFps ?? d.maxFps,
    auroraIntensity: raw.auroraIntensity ?? d.auroraIntensity,
    alwaysOnTop: raw.alwaysOnTop ?? d.alwaysOnTop,
    hideOnBlur: raw.hideOnBlur ?? d.hideOnBlur,
    companionDot: raw.companionDot ?? d.companionDot,
    shortcut: raw.shortcut ?? d.shortcut,
    notifications: raw.notifications ?? d.notifications,
    customInstructions: raw.customInstructions ?? d.customInstructions,
    sandboxEnabled: raw.sandboxEnabled ?? d.sandboxEnabled,
    sandboxBackend: raw.sandboxBackend ?? d.sandboxBackend,
    webSearchEnabled: raw.webSearchEnabled ?? d.webSearchEnabled,
    agentEngine: raw.agentEngine ?? d.agentEngine,
    piToolAccess: raw.piToolAccess ?? d.piToolAccess,
    generativeUi: raw.generativeUi ?? d.generativeUi,
    primeMaxSteps: raw.primeMaxSteps ?? d.primeMaxSteps,
    primeStallTimeoutSecs: raw.primeStallTimeoutSecs ?? d.primeStallTimeoutSecs,
    primeRetries: raw.primeRetries ?? d.primeRetries,
    primeSubagents: raw.primeSubagents ?? d.primeSubagents,
    computerUseScreenshots: raw.computerUseScreenshots ?? d.computerUseScreenshots,
    computerUseSteps: raw.computerUseSteps ?? d.computerUseSteps,
    disabledTools: raw.disabledTools ?? d.disabledTools,
    desktopDriver: raw.desktopDriver ?? d.desktopDriver,
    browserDriver: raw.browserDriver ?? d.browserDriver,
    knowledgeBaseEnabled: raw.knowledgeBaseEnabled ?? d.knowledgeBaseEnabled,
    knowledgeBaseResults: raw.knowledgeBaseResults ?? d.knowledgeBaseResults,
    lastConversationId: raw.lastConversationId ?? null,
    lastMainConversationId:
      raw.lastMainConversationId === undefined
        ? (raw.lastConversationId ?? null)
        : raw.lastMainConversationId,
    lastCompanionConversationId: raw.lastCompanionConversationId ?? null,
    defaultProvider: raw.defaultProvider ?? null,
    defaultModel: raw.defaultModel ?? null,
    presentation: raw.presentation ?? d.presentation,
    expandedWidth: raw.expandedWidth ?? d.expandedWidth,
    expandedHeight: raw.expandedHeight ?? d.expandedHeight,
    autoUpdateCheck: raw.autoUpdateCheck ?? d.autoUpdateCheck,
  };
}

/** Settings are owned by the backend; this store is a synchronised read-through cache. */
export const settingsStore = new Store<Settings>(DEFAULT_SETTINGS);

let committedRevision = 0;
export function acceptCommittedSettings(revision: number, settings: AppSettings): void {
  if (revision <= committedRevision) return;
  committedRevision = revision;
  settingsStore.set(normalizeSettings(settings));
}

export function loadSettings(): Promise<Settings> {
  return serializeSettingsMutation(async () => {
    const revision = committedRevision;
    const settings = normalizeSettings(await api.getSettings());
    if (revision === committedRevision) settingsStore.set(settings);
    return settingsStore.get();
  });
}

/** Apply a change optimistically, then reconcile with what the backend actually stored. */
const SETTINGS_MUTATION_TIMEOUT_MS = 15_000;
const mutations: (() => void)[] = [];
let mutating = false;

export function serializeSettingsMutation<T>(
  action: (signal: AbortSignal) => Promise<T>,
  timeoutMs: number = SETTINGS_MUTATION_TIMEOUT_MS,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const run = () => {
      mutating = true;
      let settled = false;
      const controller = new AbortController();
      const finish = () => {
        const next = mutations.shift();
        if (next) next();
        else mutating = false;
      };
      const timer =
        timeoutMs > 0
          ? setTimeout(() => {
              if (settled) return;
              settled = true;
              controller.abort();
              reject(new Error("Settings update timed out."));
              finish();
            }, timeoutMs)
          : undefined;
      let pending: Promise<T>;
      try {
        pending = action(controller.signal);
      } catch (error: unknown) {
        if (!settled) {
          settled = true;
          if (timer !== undefined) clearTimeout(timer);
          reject(error instanceof Error ? error : new Error(String(error)));
          finish();
        }
        return;
      }
      void pending.then(
        (value) => {
          if (settled) return;
          settled = true;
          if (timer !== undefined) clearTimeout(timer);
          resolve(value);
          finish();
        },
        (error: unknown) => {
          if (settled) return;
          settled = true;
          if (timer !== undefined) clearTimeout(timer);
          reject(error instanceof Error ? error : new Error(String(error)));
          finish();
        },
      );
    };
    if (mutating) mutations.push(run);
    else run();
  });
}

export function updateSettings(
  patch: SettingsPatch,
  timeoutMs: number = SETTINGS_MUTATION_TIMEOUT_MS,
): Promise<Settings> {
  return serializeSettingsMutation((signal) => persistSettings(patch, signal), timeoutMs);
}

async function persistSettings(patch: SettingsPatch, signal: AbortSignal): Promise<Settings> {
  const revision = committedRevision;
  const before = settingsStore.get();
  const optimistic: Record<string, unknown> = { ...before };
  for (const [key, value] of Object.entries(patch)) {
    if (value !== undefined && value !== null && key in optimistic) optimistic[key] = value;
  }
  settingsStore.set(optimistic as Settings);
  const onAbort = () => {
    if (revision === committedRevision) settingsStore.set(before);
  };
  signal.addEventListener("abort", onAbort, { once: true });
  try {
    const saved = normalizeSettings(await api.updateSettings(patch));
    if (!signal.aborted && revision === committedRevision) settingsStore.set(saved);
    return settingsStore.get();
  } catch (error) {
    if (!signal.aborted && revision === committedRevision) settingsStore.set(before);
    throw error;
  } finally {
    signal.removeEventListener("abort", onAbort);
  }
}

export function useSettings(): Settings {
  return useStore(settingsStore);
}
