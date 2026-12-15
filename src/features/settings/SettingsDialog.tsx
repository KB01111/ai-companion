import { Fragment, useEffect, useMemo, useRef, useState, type ComponentType } from "react";
import { Component, type ReactNode } from "react";
import { ArrowLeftIcon as ArrowLeft } from "@phosphor-icons/react/dist/csr/ArrowLeft";
import { MagnifyingGlassIcon as Search } from "@phosphor-icons/react/dist/csr/MagnifyingGlass";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  settingsGroups,
  settingsPages,
  settingsSections,
  settingsSearchText,
  isSettingsSection,
} from "./settings-pages";
import type { SettingsSection } from "@/bindings";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  closeSettings,
  openSettings,
  useSettingsDialog,
  settingsDialogStore,
} from "@/features/window-controls/window-state";
import { AgentSettings } from "./AgentSettings";
import { AboutSettings } from "./AboutSettings";
import { AppearanceSettings } from "./AppearanceSettings";
import { DataSettings } from "./DataSettings";
import { GeneralSettings } from "./GeneralSettings";
import { KnowledgeSettings } from "./KnowledgeSettings";
import { ProviderSettings } from "./ProviderSettings";
import { SandboxSettings } from "./SandboxSettings";
import { IntegrationSettings } from "./IntegrationSettings";
import { PluginSettings } from "./PluginSettings";
import { AutomationPanel } from "./AutomationPanel";
import { SettingsGroup } from "./SettingsGroup";
import { ScheduledWork } from "@/runtime/ScheduledWork";
import { ShortcutSettings } from "./ShortcutSettings";
import { ToolSettings } from "./ToolSettings";
const panels = {
  general: GeneralSettings,
  agent: AgentSettings,
  plugins: () => (
    <div className="space-y-6 pb-4">
      <PluginSettings />
      <IntegrationSettings />
    </div>
  ),
  providers: ProviderSettings,
  commands: () => (
    <div className="space-y-6 pb-4">
      <SettingsGroup title="Sandbox">
        <SandboxSettings />
      </SettingsGroup>
      <AutomationPanel />
      <ScheduledWork manage />
    </div>
  ),
  tools: ToolSettings,
  shortcuts: ShortcutSettings,
  graphics: AppearanceSettings,
  data: DataSettings,
  about: AboutSettings,
} satisfies Record<SettingsSection, ComponentType>;

/** Kept under its existing import name; settings are now a full main-window view. */
class SettingsSectionErrorBoundary extends Component<
  { section: string; children: ReactNode },
  { error: string | null }
> {
  override state: { error: string | null } = { error: null };
  static getDerivedStateFromError(error: unknown) {
    return { error: error instanceof Error ? error.message : "Something went wrong." };
  }
  override componentDidUpdate(prevProps: { section: string }) {
    if (this.state.error && prevProps.section !== this.props.section) {
      this.setState({ error: null });
    }
  }
  override render() {
    if (this.state.error) {
      return (
        <div role="alert" className="space-y-2 rounded-xl border border-destructive/30 p-4 text-sm">
          <p className="font-medium text-destructive">This settings section could not be shown.</p>
          <p className="text-xs text-muted-foreground">{this.state.error}</p>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => this.setState({ error: null })}
          >
            Try again
          </Button>
        </div>
      );
    }
    return this.props.children;
  }
}

export function SettingsDialog() {
  const { open, section } = useSettingsDialog();
  const [query, setQuery] = useState("");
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
  // A closed panel starts clean; a section search that outlived it would hide the nav on reopening.
  useEffect(() => {
    if (!open) setQuery("");
  }, [open]);
  const grouped = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return settingsGroups.map((group) => ({
      ...group,
      ids: settingsSections.filter(
        (id) =>
          settingsPages[id].group === group.id &&
          (!needle || settingsSearchText(id).includes(needle)),
      ),
    }));
  }, [query]);
  if (!open) return null;
  const current = settingsPages[section];
  const CurrentIcon = current.icon;
  const Panel = panels[section];
  const navigate = (value: string) => {
    if (isSettingsSection(value)) openSettings(value);
  };
  const noMatches = grouped.every((group) => group.ids.length === 0);
  return (
    <section
      aria-label="Settings"
      className="settings-page @container/settings animate-fade flex min-h-0 flex-1 flex-col"
    >
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b px-4 py-3 @min-[42rem]/settings:px-6">
        <Button
          ref={back}
          variant="ghost"
          size="sm"
          className="order-last gap-2 text-muted-foreground"
          onClick={closeSettings}
        >
          <ArrowLeft className="size-4" />
          Back to chat
        </Button>
        <h1 className="text-lg font-semibold tracking-tight">Settings</h1>
      </div>
      <Tabs
        orientation="vertical"
        value={section}
        onValueChange={navigate}
        className="min-h-0 flex-1 flex-col gap-0 @min-[42rem]/settings:flex-row"
      >
        <div className="border-b px-4 py-2 @min-[42rem]/settings:hidden">
          <select
            aria-label="Settings section"
            className="settings-select"
            value={section}
            onChange={(event) => navigate(event.target.value)}
          >
            {settingsGroups.map((group) => (
              <optgroup key={group.id} label={group.label}>
                {settingsSections
                  .filter((id) => settingsPages[id].group === group.id)
                  .map((id) => (
                    <option key={id} value={id}>
                      {settingsPages[id].label}
                    </option>
                  ))}
              </optgroup>
            ))}
          </select>
        </div>
        <div className="hidden w-44 shrink-0 overflow-y-auto border-r bg-card/80 p-2 @min-[42rem]/settings:block">
          <div className="relative mb-1.5">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Search settings"
              aria-label="Search settings"
              className="h-8 pl-8 text-xs"
            />
          </div>
          <TabsList
            aria-label="Settings sections"
            className="settings-nav h-fit w-full flex-col items-stretch gap-1 bg-transparent p-0"
          >
            {grouped.map((group) =>
              group.ids.length === 0 ? null : (
                <Fragment key={group.id}>
                  <p className="px-3 pt-2 pb-1 text-2xs font-medium tracking-wide text-muted-foreground uppercase">
                    {group.label}
                  </p>
                  {group.ids.map((id) => {
                    const { label, icon: Icon } = settingsPages[id];
                    return (
                      <TabsTrigger
                        key={id}
                        value={id}
                        className="h-9 flex-none justify-start gap-2.5 rounded-lg px-3"
                      >
                        <Icon className="size-4" />
                        {label}
                      </TabsTrigger>
                    );
                  })}
                </Fragment>
              ),
            )}
            {noMatches && (
              <p role="status" className="px-3 py-2 text-xs text-muted-foreground">
                No sections match “{query.trim()}”.
              </p>
            )}
          </TabsList>
        </div>
        <div
          key={section}
          className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain px-4 py-5 @min-[42rem]/settings:px-6"
        >
          <div className="mx-auto w-full max-w-3xl">
            <div className="animate-enter mb-5 flex items-center gap-3 border-b pb-5">
              <span
                aria-hidden
                className="settings-heading-icon grid size-9 shrink-0 place-items-center rounded-lg border bg-card"
              >
                <CurrentIcon className="size-[18px]" />
              </span>
              <div className="min-w-0">
                <h2 className="text-2xl leading-tight font-semibold tracking-tight">
                  {current.label}
                </h2>
                <p className="text-sm text-muted-foreground">{current.description}</p>
              </div>
            </div>
            <TabsContent value={section} aria-label={current.label}>
              <SettingsSectionErrorBoundary section={section}>
                <Panel />
              </SettingsSectionErrorBoundary>
            </TabsContent>
          </div>
        </div>
      </Tabs>
    </section>
  );
}
