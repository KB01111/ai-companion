import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { notifyPluginsChanged } from "@/features/plugins/events";
import type {
  ComponentReport,
  InstalledPlugin,
  MarketplacePreview,
  PluginPreview,
} from "@/bindings";

const KIND_LABEL: Record<ComponentReport["kind"], string> = {
  skill: "Skill",
  command: "Command",
  mcpServer: "MCP server",
  agent: "Agent",
  hook: "Hook",
  executable: "Executable",
  other: "Other",
};

function Report({ components, warnings }: { components: ComponentReport[]; warnings: string[] }) {
  return (
    <div className="space-y-1 text-xs">
      {components.length === 0 && <p className="text-muted-foreground">No components found.</p>}
      <ul className="space-y-1">
        {components.map((c, i) => (
          <li key={`${c.kind}-${c.name}-${i}`} className="flex gap-2">
            <span
              className={
                c.status === "installs"
                  ? "shrink-0 font-medium text-emerald-600 dark:text-emerald-400"
                  : "shrink-0 font-medium text-amber-600 dark:text-amber-400"
              }
            >
              {c.status === "installs" ? "Installs" : "Skipped"}
            </span>
            <span className="min-w-0">
              <span className="font-medium">
                {KIND_LABEL[c.kind]}: {c.name}
              </span>
              <span className="block text-muted-foreground">{c.detail}</span>
            </span>
          </li>
        ))}
      </ul>
      {warnings.map((w) => (
        <p key={w} className="text-amber-600 dark:text-amber-400">
          {w}
        </p>
      ))}
    </div>
  );
}

export function PluginSettings() {
  const [installed, setInstalled] = useState<InstalledPlugin[]>([]),
    [url, setUrl] = useState(""),
    [reference, setReference] = useState(""),
    [preview, setPreview] = useState<MarketplacePreview | null>(null),
    [enableTools, setEnableTools] = useState(false),
    [notes, setNotes] = useState<string[]>([]),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setInstalled(await api.pluginState());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      // A mutation already happened when this runs, so the composer reloads even if the read failed.
      notifyPluginsChanged();
    }
  }, []);
  useEffect(() => {
    let alive = true;
    api
      .pluginState()
      .then((list) => alive && setInstalled(list))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, []);

  async function run<T>(work: () => Promise<T>): Promise<T | undefined> {
    setBusy(true);
    setError("");
    try {
      return await work();
    } catch (e) {
      setError(errorMessage(e));
      return undefined;
    } finally {
      setBusy(false);
    }
  }
  async function importMarketplace() {
    setNotes([]);
    const result = await run(() =>
      api.pluginPreview({ url: url.trim(), reference: reference.trim() || null }),
    );
    if (result) setPreview(result);
  }
  async function install(plugin: PluginPreview) {
    if (!preview) return;
    const result = await run(() =>
      api.pluginAction({
        type: "install",
        request: {
          url: preview.url,
          sha: preview.commitSha,
          plugin: plugin.name,
          reportHash: plugin.reportHash,
          enableTools,
        },
      }),
    );
    if (result) {
      setNotes(result);
      await refresh();
    }
  }
  async function act(action: Parameters<typeof api.pluginAction>[0]) {
    await run(async () => {
      await api.pluginAction(action);
      await refresh();
    });
  }
  const isInstalled = (name: string) =>
    !!preview && installed.some((p) => p.marketplaceUrl === preview.url && p.name === name);

  return (
    <section aria-label="Plugin market" className="mt-6 space-y-3 border-t pt-5 text-sm">
      <h3 className="font-medium">Plugin market</h3>
      <p className="text-muted-foreground">
        Import a plugin marketplace from a public GitHub repository (Claude Code or Codex format).
        The repository is pinned to one commit and you see what would install before anything is
        added. Only remote HTTPS MCP servers, skill text and prompt commands are installed; hooks,
        agents, bundled programs and locally launched servers are never installed. MCP tools start
        disabled and every call still needs your approval. Skill text is offered to the assistant as
        untrusted reference text.
      </p>

      <form
        className="space-y-2 rounded-lg border p-3"
        onSubmit={(e) => {
          e.preventDefault();
          void importMarketplace();
        }}
      >
        <label className="block">
          GitHub marketplace URL
          <input
            required
            type="url"
            placeholder="https://github.com/owner/marketplace"
            className="mt-1 block w-full rounded border bg-background p-2"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </label>
        <label className="block">
          Branch, tag or commit (optional)
          <input
            className="mt-1 block w-full rounded border bg-background p-2"
            value={reference}
            onChange={(e) => setReference(e.target.value)}
          />
        </label>
        <Button size="sm" type="submit" disabled={busy || !url.trim()}>
          Import marketplace
        </Button>
      </form>

      {preview && (
        <div className="space-y-3 rounded-lg border p-3" aria-label="Available plugins">
          <p className="font-medium">
            {preview.name} · {preview.format} marketplace
          </p>
          <p className="text-xs text-muted-foreground">
            {preview.url} pinned to commit {preview.commitSha.slice(0, 12)}. Installing fetches
            exactly this commit again and refuses to install if its content differs from this
            report.
          </p>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={enableTools}
              onChange={(e) => setEnableTools(e.target.checked)}
            />
            Enable discovered MCP tools after install (each call still needs approval)
          </label>
          {preview.plugins.length === 0 && (
            <p className="text-muted-foreground">This marketplace lists no plugins.</p>
          )}
          {preview.plugins.map((p) => (
            <div key={p.name} className="space-y-2 rounded border p-3">
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0">
                  <p className="font-medium">
                    {p.name}
                    {p.version ? ` ${p.version}` : ""}
                  </p>
                  {p.description && <p className="text-muted-foreground">{p.description}</p>}
                  <p className="text-xs text-muted-foreground">Source: {p.source}</p>
                </div>
                <Button
                  size="sm"
                  variant="outline"
                  aria-label={`Install ${p.name}`}
                  disabled={busy || !p.installable || isInstalled(p.name)}
                  onClick={() => void install(p)}
                >
                  {isInstalled(p.name)
                    ? "Installed"
                    : p.installable
                      ? "Install reviewed parts"
                      : "Nothing to install"}
                </Button>
              </div>
              <Report components={p.components} warnings={p.warnings} />
            </div>
          ))}
        </div>
      )}
      {notes.map((n) => (
        <p key={n} role="status" className="text-xs text-muted-foreground">
          {n}
        </p>
      ))}

      <h4 className="pt-2 font-medium">Installed plugins</h4>
      {installed.length === 0 && <p className="text-muted-foreground">No plugins installed.</p>}
      {installed.map((p) => (
        <div key={p.id} className="space-y-2 rounded-lg border p-3">
          <p className="font-medium">
            {p.name}
            {p.version ? ` ${p.version}` : ""} · {p.enabled ? "enabled" : "disabled"}
          </p>
          <p className="text-xs text-muted-foreground">
            From {p.marketplaceName} ({p.marketplaceUrl}) at commit {p.commitSha.slice(0, 12)} ·{" "}
            {p.skills.length} skill(s), {p.presets.length} command(s), {p.connectors.length} MCP
            connector(s)
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void act({ type: "setEnabled", id: p.id, enabled: !p.enabled })}
            >
              {p.enabled ? "Disable" : "Enable"} {p.name}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => void act({ type: "uninstall", id: p.id })}
            >
              Uninstall {p.name}
            </Button>
          </div>
          {!p.enabled && p.connectors.length > 0 && (
            <p className="text-xs text-muted-foreground">
              Disabling revokes the plugin&apos;s connectors and clears their saved credentials.
            </p>
          )}
          <details>
            <summary className="cursor-pointer text-xs">Compatibility report</summary>
            <div className="mt-2">
              <Report components={p.components} warnings={p.warnings} />
            </div>
          </details>
        </div>
      ))}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
