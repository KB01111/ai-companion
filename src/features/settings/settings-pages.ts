import { PaintBrushIcon as Brush } from "@phosphor-icons/react/dist/csr/PaintBrush";
import { DatabaseIcon as Database } from "@phosphor-icons/react/dist/csr/Database";
import { InfoIcon as Info } from "@phosphor-icons/react/dist/csr/Info";
import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { CpuIcon as Cpu } from "@phosphor-icons/react/dist/csr/Cpu";
import { BooksIcon as Books } from "@phosphor-icons/react/dist/csr/Books";
import { PuzzlePieceIcon as Puzzle } from "@phosphor-icons/react/dist/csr/PuzzlePiece";
import { ShieldIcon as Shield } from "@phosphor-icons/react/dist/csr/Shield";
import { KeyboardIcon as Keyboard } from "@phosphor-icons/react/dist/csr/Keyboard";
import { WrenchIcon as Wrench } from "@phosphor-icons/react/dist/csr/Wrench";
import type { SettingsSection } from "@/bindings";

/** The nav lists its sections in a few named clusters instead of one long column. */
type SettingsSectionGroup = "chat" | "model" | "workspace";

export const settingsGroups: readonly { id: SettingsSectionGroup; label: string }[] = [
  { id: "chat", label: "Chat" },
  { id: "model", label: "Model and services" },
  { id: "workspace", label: "Workspace" },
];

export const settingsPages = {
  general: {
    label: "General",
    icon: Settings,
    group: "chat",
    description: "Companion behavior, startup, notifications and chat defaults.",
    keywords:
      "activation shortcut startup notifications pin hide companion custom instructions updates",
  },
  agent: {
    label: "Agent",
    icon: Cpu,
    group: "chat",
    description: "Choose an engine and configure its limits, tools and computer access.",
    keywords:
      "prime steps retries subagents limits engine harness pi patience computer drivers interface blocks vision image voice tavily transcribe transcription realtime capability services",
  },
  knowledge: {
    label: "Knowledge",
    icon: Books,
    group: "chat",
    description: "Give your assistant your own notes and documents to look things up in.",
    keywords: "notes documents files search embedding retrieval index",
  },
  plugins: {
    label: "Plugins",
    icon: Puzzle,
    group: "chat",
    description: "Add skills, prompts and connectors to Prime from a marketplace.",
    keywords: "marketplace skills connectors integrations mcp server remote",
  },
  providers: {
    label: "Providers",
    icon: KeyRound,
    group: "model",
    description: "Choose the model your chats use and connect the provider that serves it.",
    keywords: "api key models accounts endpoint local AI openai anthropic openrouter",
  },
  tools: {
    label: "Tools",
    icon: Wrench,
    group: "model",
    description: "See what your assistant can do, and what it asks you about first.",
    keywords: "permissions capabilities what can it do search research",
  },
  commands: {
    label: "Commands",
    icon: Shield,
    group: "workspace",
    description: "Configure the sandbox, review automation and manage scheduled work.",
    keywords: "sandbox automation schedules approvals scheduled work process container",
  },
  shortcuts: {
    label: "Shortcuts",
    icon: Keyboard,
    group: "workspace",
    description: "Every keyboard shortcut in one place.",
    keywords: "keyboard keys hotkeys",
  },
  graphics: {
    label: "Appearance",
    icon: Brush,
    group: "workspace",
    description: "Choose your theme and background.",
    keywords:
      "theme accent look clean neutral midnight aurora ember forest rose graphite text size fps frame rate intensity effects quality background rain",
  },
  data: {
    label: "Data",
    icon: Database,
    group: "workspace",
    description: "Export, back up and recover your conversations.",
    keywords: "export backup restore reset diagnostics",
  },
  about: {
    label: "About",
    icon: Info,
    group: "workspace",
    description: "App information and signed update status.",
    keywords: "version updates sign in quit privacy",
  },
} satisfies Record<
  SettingsSection,
  {
    label: string;
    description: string;
    icon: typeof Settings;
    group: SettingsSectionGroup;
    keywords: string;
  }
>;

export const settingsSections = Object.keys(settingsPages) as SettingsSection[];

export function isSettingsSection(value: unknown): value is SettingsSection {
  return typeof value === "string" && Object.hasOwn(settingsPages, value);
}

/** What the nav's search box matches a section against. */
export function settingsSearchText(id: SettingsSection): string {
  const page = settingsPages[id];
  return `${page.label} ${page.keywords}`.toLowerCase();
}
