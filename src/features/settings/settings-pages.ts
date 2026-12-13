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

export const settingsPages = {
  general: {
    label: "General",
    icon: Settings,
    description: "Companion behavior, startup, notifications and chat defaults.",
    keywords:
      "activation shortcut startup notifications pin hide companion custom instructions updates",
  },
  agent: {
    label: "Agent",
    icon: Cpu,
    description: "Choose an engine and configure its limits, tools and computer access.",
    keywords:
      "prime steps retries subagents limits engine harness pi patience computer drivers interface blocks",
  },
  plugins: {
    label: "Plugins",
    icon: Puzzle,
    description: "Add skills, prompts and connectors to Prime from a marketplace.",
    keywords: "marketplace skills connectors integrations mcp server remote",
  },
  knowledge: {
    label: "Knowledge",
    icon: Books,
    description: "Give your assistant your own notes and documents to look things up in.",
    keywords: "notes documents files search embedding retrieval index",
  },
  providers: {
    label: "Providers",
    icon: KeyRound,
    description: "Manage model providers, accounts and capability services.",
    keywords: "api key models accounts endpoint local AI vision image voice tavily",
  },
  commands: {
    label: "Commands",
    icon: Shield,
    description: "Configure the sandbox, review automation and manage scheduled work.",
    keywords: "sandbox automation schedules approvals scheduled work process container",
  },
  tools: {
    label: "Tools",
    icon: Wrench,
    description: "See what your assistant can do, and what it asks you about first.",
    keywords: "permissions capabilities what can it do",
  },
  graphics: {
    label: "Appearance",
    icon: Brush,
    description: "Choose your theme and background.",
    keywords:
      "theme accent look clean neutral midnight aurora ember forest rose graphite text size fps frame rate intensity effects quality background rain",
  },
  shortcuts: {
    label: "Shortcuts",
    icon: Keyboard,
    description: "Every keyboard shortcut in one place.",
    keywords: "keyboard keys hotkeys",
  },
  data: {
    label: "Data",
    icon: Database,
    description: "Export, back up and recover your conversations.",
    keywords: "export backup restore reset diagnostics",
  },
  about: {
    label: "About",
    icon: Info,
    description: "App information and signed update status.",
    keywords: "version updates sign in quit privacy",
  },
} satisfies Record<
  SettingsSection,
  { label: string; description: string; icon: typeof Settings; keywords: string }
>;

export const settingsSections = Object.keys(settingsPages) as SettingsSection[];

export function isSettingsSection(value: unknown): value is SettingsSection {
  return typeof value === "string" && Object.hasOwn(settingsPages, value);
}
