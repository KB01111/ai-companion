import { useState, type ReactNode } from "react";
import { CircleNotchIcon as Loader } from "@phosphor-icons/react/dist/csr/CircleNotch";

import type { InstalledPlugin } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { SettingsGroup } from "@/features/settings/SettingsGroup";

import { Chip, Disclosure, PluginTile, Report, plural } from "./parts";
import { repoPath } from "./sources";
import { BouncyPanel } from "@/components/motion/bouncy-panel";

interface InstalledPluginsProps {
  plugins: InstalledPlugin[] | null;
  /** The id of the plugin being changed, if any. */
  changing: string | null;
  busy: boolean;
  onToggle: (plugin: InstalledPlugin, enabled: boolean) => void;
  onUninstall: (plugin: InstalledPlugin) => void;
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div>
      <h5 className="mb-1 text-caption font-medium tracking-[0.14em] text-muted-foreground uppercase">
        {title}
      </h5>
      {children}
    </div>
  );
}

function Skills({ plugin }: { plugin: InstalledPlugin }) {
  if (plugin.skills.length === 0) return null;
  return (
    <Part title="Skills Prime can read">
      <ul className="space-y-1 text-xs">
        {plugin.skills.map((skill) => (
          <li key={skill.name}>
            <span className="font-medium">{skill.name}</span>
            <span className="text-muted-foreground">
              {" "}
              · {skill.chars.toLocaleString()} characters
            </span>
            <span className="block text-muted-foreground">{skill.description}</span>
          </li>
        ))}
      </ul>
    </Part>
  );
}

function Prompts({ plugin }: { plugin: InstalledPlugin }) {
  if (plugin.presets.length === 0) return null;
  return (
    <Part title="Prompts in the composer">
      <ul className="space-y-1 text-xs">
        {plugin.presets.map((preset) => (
          <li key={preset.name}>
            <span className="font-medium">
              {preset.name}
              {preset.argumentHint ? ` ${preset.argumentHint}` : ""}
            </span>
            {preset.description && (
              <span className="block text-muted-foreground">{preset.description}</span>
            )}
          </li>
        ))}
      </ul>
    </Part>
  );
}

function Connectors({ plugin }: { plugin: InstalledPlugin }) {
  if (plugin.connectors.length === 0) return null;
  return (
    <Part title="Connectors">
      <ul className="space-y-1 text-xs">
        {plugin.connectors.map((connector) => (
          <li key={connector.id} className="flex items-center gap-2">
            <span className="truncate font-medium">{connector.title}</span>
            <Chip tone={connector.enabled ? "ok" : undefined}>
              {connector.enabled ? "On" : "Off"}
            </Chip>
          </li>
        ))}
      </ul>
      <p className="mt-1.5 text-caption leading-5 text-muted-foreground">
        Add a key or sign in, and choose its tools, under Connectors below. Turning this plugin off
        turns its connectors off and clears their saved credentials.
      </p>
    </Part>
  );
}

/** Uninstall is two clicks: the first only asks, the second removes. */
function UninstallRow({
  plugin,
  busy,
  onUninstall,
}: Pick<InstalledPluginsProps, "busy"> & {
  plugin: InstalledPlugin;
  onUninstall: (plugin: InstalledPlugin) => void;
}) {
  const [confirming, setConfirming] = useState(false);
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-2.5">
        <p className="min-w-0 text-caption text-muted-foreground">
          {plugin.marketplaceName} ·{" "}
          <span className="font-mono">@{plugin.commitSha.slice(0, 12)}</span> · added{" "}
          {new Date(plugin.installedAt).toLocaleDateString()}
        </p>
        {confirming ? (
          <div className="flex gap-1.5">
            <Button
              size="sm"
              variant="destructive"
              className="h-7 px-2.5 text-xs"
              disabled={busy}
              onClick={() => onUninstall(plugin)}
            >
              Uninstall {plugin.name}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              className="h-7 px-2.5 text-xs"
              onClick={() => setConfirming(false)}
            >
              Keep
            </Button>
          </div>
        ) : (
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2.5 text-xs text-muted-foreground hover:text-destructive"
            aria-label={`Uninstall ${plugin.name}…`}
            onClick={() => setConfirming(true)}
          >
            Uninstall…
          </Button>
        )}
      </div>
      {confirming && (
        <p role="status" className="text-caption text-muted-foreground">
          This removes its skills, prompts and connectors, and their saved credentials.
        </p>
      )}
    </>
  );
}

function Details({
  plugin,
  busy,
  onUninstall,
}: Pick<InstalledPluginsProps, "busy" | "onUninstall"> & { plugin: InstalledPlugin }) {
  return (
    <div className="plugin-panel space-y-3">
      <Skills plugin={plugin} />
      <Prompts plugin={plugin} />
      <Connectors plugin={plugin} />
      <Part title="Compatibility report">
        <Report components={plugin.components} warnings={plugin.warnings} />
      </Part>
      <UninstallRow plugin={plugin} busy={busy} onUninstall={onUninstall} />
    </div>
  );
}

function Counts({ plugin }: { plugin: InstalledPlugin }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {plugin.skills.length > 0 && <Chip tone="ok">{plural(plugin.skills.length, "skill")}</Chip>}
      {plugin.presets.length > 0 && (
        <Chip tone="ok">{plural(plugin.presets.length, "prompt")}</Chip>
      )}
      {plugin.connectors.length > 0 && (
        <Chip tone="ok">{plural(plugin.connectors.length, "connector")}</Chip>
      )}
      {!plugin.enabled && <Chip>Off</Chip>}
    </div>
  );
}

function Row({
  plugin,
  changing,
  busy,
  onToggle,
  onUninstall,
}: Omit<InstalledPluginsProps, "plugins" | "changing"> & {
  plugin: InstalledPlugin;
  changing: boolean;
}) {
  const [open, setOpen] = useState(false);
  return (
    <li className="plugin-row" data-muted={!plugin.enabled} data-open={open || undefined}>
      <PluginTile name={plugin.name} />
      <div className="min-w-0 flex-1 space-y-1.5">
        <div className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">
              {plugin.name}
              {plugin.version && (
                <span className="ml-1.5 text-xs font-normal text-muted-foreground tabular-nums">
                  {plugin.version}
                </span>
              )}
            </p>
            <p className="truncate text-xs text-muted-foreground">
              {plugin.description ??
                `From ${plugin.marketplaceName} · ${repoPath(plugin.marketplaceUrl)}`}
            </p>
          </div>
          {changing && (
            <Loader aria-hidden className="mt-0.5 size-4 animate-spin text-muted-foreground" />
          )}
          <Switch
            aria-label={`${plugin.name} enabled`}
            className="mt-0.5"
            checked={plugin.enabled}
            disabled={busy}
            onCheckedChange={(enabled) => onToggle(plugin, enabled)}
          />
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
          <Counts plugin={plugin} />
          <Disclosure
            open={open}
            label={`Details for ${plugin.name}`}
            onToggle={() => setOpen(!open)}
          >
            Details
          </Disclosure>
        </div>
        <BouncyPanel open={open}>
          <Details plugin={plugin} busy={busy} onUninstall={onUninstall} />
        </BouncyPanel>
      </div>
    </li>
  );
}

export function InstalledPlugins({
  plugins,
  changing,
  busy,
  onToggle,
  onUninstall,
}: InstalledPluginsProps) {
  const list = plugins ?? [];
  return (
    <SettingsGroup
      title="Installed"
      aside={
        list.length > 0 && (
          <span className="text-xs text-muted-foreground tabular-nums">
            {list.filter((plugin) => plugin.enabled).length} of {list.length} on
          </span>
        )
      }
    >
      {list.length === 0 ? (
        <p className="py-6 text-center text-xs text-muted-foreground">
          {plugins
            ? "No plugins installed. Open a marketplace below and add one with a click."
            : "Loading your plugins"}
        </p>
      ) : (
        <ul aria-label="Installed plugins" className="divide-y">
          {list.map((plugin) => (
            <Row
              key={plugin.id}
              plugin={plugin}
              changing={changing === plugin.id}
              busy={busy}
              onToggle={onToggle}
              onUninstall={onUninstall}
            />
          ))}
        </ul>
      )}
    </SettingsGroup>
  );
}
