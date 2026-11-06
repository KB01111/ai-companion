import { useEffect, useRef } from "react";
import { ArrowLeftIcon as ArrowLeft } from "@phosphor-icons/react/dist/csr/ArrowLeft";
import { PaintBrushIcon as Brush } from "@phosphor-icons/react/dist/csr/PaintBrush";
import { DatabaseIcon as Database } from "@phosphor-icons/react/dist/csr/Database";
import { InfoIcon as Info } from "@phosphor-icons/react/dist/csr/Info";
import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { GearSixIcon as Settings } from "@phosphor-icons/react/dist/csr/GearSix";
import { CpuIcon as Cpu } from "@phosphor-icons/react/dist/csr/Cpu";
import { ShieldIcon as Shield } from "@phosphor-icons/react/dist/csr/Shield";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  closeSettings,
  openSettings,
  useSettingsDialog,
  settingsDialogStore,
  type SettingsSection,
} from "@/features/window-controls/window-state";
import { AgentSettings } from "./AgentSettings";
import { AboutSettings } from "./AboutSettings";
import { AppearanceSettings } from "./AppearanceSettings";
import { DataSettings } from "./DataSettings";
import { VectorSettings } from "./VectorSettings";
import { GeneralSettings } from "./GeneralSettings";
import { ProviderSettings } from "./ProviderSettings";
import { SandboxSettings } from "./SandboxSettings";
import { CapabilitySettings } from "./CapabilitySettings";
import { IntegrationSettings } from "./IntegrationSettings";
import { AutomationPanel } from "./AutomationPanel";
import { ScheduledWork } from "@/runtime/ScheduledWork";
const sections = [
  {
    id: "general",
    label: "General",
    icon: Settings,
    description: "Make the app work the way you do.",
  },
  {
    id: "agent",
    label: "Agent",
    icon: Cpu,
    description: "Choose the runtime that drives your assistant and what it may use.",
  },
  {
    id: "providers",
    label: "Providers",
    icon: KeyRound,
    description: "Connect your models with your own API keys.",
  },
  {
    id: "commands",
    label: "Commands",
    icon: Shield,
    description: "Control the commands your assistant can propose.",
  },
  {
    id: "graphics",
    label: "Appearance",
    icon: Brush,
    description: "Choose your theme and background.",
  },
  {
    id: "data",
    label: "Data",
    icon: Database,
    description: "Export, back up and recover your conversations.",
  },
  {
    id: "about",
    label: "About",
    icon: Info,
    description: "App information and signed update status.",
  },
] as const;

/** Kept under its existing import name; settings are now a full main-window view. */
export function SettingsDialog() {
  const { open, section } = useSettingsDialog();
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    back.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" &&
        !event.defaultPrevented &&
        !document.querySelector(
          '[role="dialog"],[role="alertdialog"],[role="menu"],[role="listbox"]',
        )
      )
        closeSettings();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      requestAnimationFrame(() => {
        if (!settingsDialogStore.get().open)
          document.querySelector<HTMLTextAreaElement>(".aui-composer-input")?.focus();
      });
    };
  }, [open]);
  if (!open) return null;
  const current = sections.find((s) => s.id === section) ?? sections[0];
  return (
    <section aria-label="Settings" className="settings-page flex min-h-0 flex-1 flex-col">
      <div className="shrink-0 px-7 pt-5 pb-5">
        <Button
          ref={back}
          variant="ghost"
          size="sm"
          className="-ml-2 mb-4 gap-2 text-muted-foreground"
          onClick={closeSettings}
        >
          <ArrowLeft className="size-4" />
          Back to chat
        </Button>
        <h1 className="text-2xl font-semibold tracking-tight">Settings</h1>
      </div>
      <Tabs
        orientation="vertical"
        value={section}
        onValueChange={(value) => openSettings(value as SettingsSection)}
        className="flex min-h-0 flex-1 flex-row gap-6 px-7 pb-7"
      >
        <TabsList
          aria-label="Settings sections"
          className="h-fit w-36 shrink-0 flex-col items-stretch gap-1 bg-transparent p-0"
        >
          {sections.map(({ id, label, icon: Icon }) => (
            <TabsTrigger key={id} value={id} className="h-10 justify-start gap-2.5 rounded-lg px-3">
              <Icon className="size-4" />
              {label}
            </TabsTrigger>
          ))}
        </TabsList>
        <ScrollArea className="min-h-0 min-w-0 flex-1 pr-3">
          <div className="mx-auto w-full max-w-2xl">
            <div className="mb-4 border-b pb-5">
              <h2 className="text-lg font-semibold">{current.label}</h2>
              <p className="mt-1 text-sm text-muted-foreground">{current.description}</p>
            </div>
            <TabsContent value="general">
              <GeneralSettings />
            </TabsContent>
            <TabsContent value="agent">
              <AgentSettings />
            </TabsContent>
            <TabsContent value="providers">
              <ProviderSettings />
              <CapabilitySettings />
            </TabsContent>
            <TabsContent value="commands">
              <SandboxSettings />
              <IntegrationSettings />
              <AutomationPanel />
              <ScheduledWork manage />
            </TabsContent>
            <TabsContent value="graphics">
              <AppearanceSettings />
            </TabsContent>
            <TabsContent value="data">
              <DataSettings />
              <VectorSettings />
            </TabsContent>
            <TabsContent value="about">
              <AboutSettings />
            </TabsContent>
          </div>
        </ScrollArea>
      </Tabs>
    </section>
  );
}
