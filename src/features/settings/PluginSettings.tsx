import { useEffect, useState } from "react";
import { PuzzlePieceIcon as Puzzle } from "@phosphor-icons/react/dist/csr/PuzzlePiece";

import type { InstalledPlugin, MarketplacePreview, PluginPreview } from "@/bindings";
import { InstalledPlugins } from "@/features/plugins/InstalledPlugins";
import { PluginMarket } from "@/features/plugins/PluginMarket";
import { notifyPluginsChanged } from "@/features/plugins/events";
import { plural } from "@/features/plugins/parts";
import { loadRecent, rememberRecent } from "@/features/plugins/sources";
import { api, errorMessage } from "@/lib/tauri";

/** What is in flight. One action at a time, so two writes can never race each other. */
type Busy =
  | { kind: "browse"; url: string }
  | { kind: "review"; name: string }
  | { kind: "install"; name: string }
  | { kind: "change"; id: string }
  | null;

const STATS = [
  { key: "skills", label: "Skills", about: "Reference text Prime reads" },
  { key: "presets", label: "Prompts", about: "In the composer's Prompts menu" },
  { key: "connectors", label: "Connectors", about: "Tools, approved call by call" },
] as const;

export function PluginSettings() {
  const [installed, setInstalled] = useState<InstalledPlugin[] | null>(null);
  const [recent, setRecent] = useState(loadRecent);
  const [preview, setPreview] = useState<MarketplacePreview | null>(null);
  const [notes, setNotes] = useState<Record<string, string[]>>({});
  const [busy, setBusy] = useState<Busy>(null);
  const [marketError, setMarketError] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let current = true;
    api.pluginState().then(
      (list) => current && setInstalled(list),
      (reason: unknown) => current && setError(errorMessage(reason)),
    );
    return () => {
      current = false;
    };
  }, []);

  /** An action can fail after writing, so always refresh authoritative state and prompt consumers. */
  async function refresh() {
    try {
      setInstalled(await api.pluginState());
    } catch (reason) {
      setError((previous) => [previous, errorMessage(reason)].filter(Boolean).join(" "));
    } finally {
      notifyPluginsChanged();
    }
  }

  async function browse(url: string, reference: string | null) {
    setBusy({ kind: "browse", url });
    setMarketError("");
    try {
      const next = await api.pluginPreview({ url, reference, plugin: null });
      setPreview(next);
      setNotes({});
      setRecent(rememberRecent({ url: next.url, name: next.name }));
    } catch (reason) {
      setMarketError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  }

  async function review(plugin: PluginPreview) {
    if (!preview) return;
    const market = preview;
    setBusy({ kind: "review", name: plugin.name });
    setMarketError("");
    try {
      const next = await api.pluginPreview({
        url: market.url,
        reference: market.commitSha,
        plugin: plugin.name,
      });
      const reviewed = next.plugins[0];
      if (
        next.url !== market.url ||
        next.commitSha !== market.commitSha ||
        next.plugins.length !== 1 ||
        !reviewed ||
        reviewed.name !== plugin.name
      ) {
        throw new Error("Source review did not match the displayed marketplace commit.");
      }
      setPreview((current) =>
        current && current.url === market.url && current.commitSha === market.commitSha
          ? {
              ...current,
              plugins: current.plugins.map((entry) =>
                entry.name === plugin.name ? reviewed : entry,
              ),
            }
          : current,
      );
    } catch (reason) {
      setMarketError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  }

  async function install(plugin: PluginPreview, enableTools: boolean) {
    if (!preview) return;
    setBusy({ kind: "install", name: plugin.name });
    setMarketError("");
    try {
      const said = await api.pluginAction({
        type: "install",
        request: {
          url: preview.url,
          sha: preview.commitSha,
          plugin: plugin.name,
          reportHash: plugin.reportHash,
          enableTools,
        },
      });
      setNotes((all) => ({ ...all, [plugin.name]: said }));
    } catch (reason) {
      setMarketError(errorMessage(reason));
    } finally {
      await refresh();
      setBusy(null);
    }
  }

  async function change(id: string, action: Parameters<typeof api.pluginAction>[0]) {
    setBusy({ kind: "change", id });
    setError("");
    try {
      await api.pluginAction(action);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      await refresh();
      setBusy(null);
    }
  }

  const active = (installed ?? []).filter((plugin) => plugin.enabled);
  const [tone, status] = !installed
    ? (["off", "Loading"] as const)
    : installed.length === 0
      ? (["off", "None installed"] as const)
      : active.length > 0
        ? (["live", `${active.length} on`] as const)
        : (["off", "All off"] as const);

  return (
    <div className="stagger space-y-6">
      <section aria-label="Plugins" className="prime-hero">
        <div className="flex items-center gap-4">
          <span
            aria-hidden
            className="settings-heading-icon grid size-12 shrink-0 place-items-center rounded-xl border bg-background/70"
          >
            <Puzzle className="size-6" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h3 className="text-base font-semibold tracking-tight">Plugins for Prime</h3>
              <p role="status" className="prime-status" data-tone={tone}>
                <span aria-hidden className="status-dot" />
                {status}
              </p>
            </div>
            <p className="mt-0.5 text-xs text-muted-foreground">
              {installed && installed.length > 0
                ? `${plural(installed.length, "plugin")} installed, each pinned to the commit you reviewed.`
                : "Skills, prompts and connectors from Claude Code and Codex marketplaces."}
            </p>
          </div>
        </div>
        <dl className="plugin-stats mt-4">
          {STATS.map(({ key, label, about }) => (
            <div key={key}>
              <dt>{label}</dt>
              <dd>
                <span className="plugin-stat-value">
                  {active.reduce((sum, plugin) => sum + plugin[key].length, 0)}
                </span>
                <span className="plugin-stat-about">{about}</span>
              </dd>
            </div>
          ))}
        </dl>
        <p className="mt-3 text-[11px] leading-5 text-muted-foreground">
          Only skill text, prompt commands and remote HTTPS MCP servers are installed. Hooks,
          agents, bundled programs and locally launched servers never are. Skill text reaches Prime
          labelled as untrusted reference, and it cannot grant permissions or skip an approval.
        </p>
      </section>

      {error && (
        <p role="alert" className="px-1 text-xs text-destructive">
          {error}
        </p>
      )}

      <InstalledPlugins
        plugins={installed}
        changing={busy?.kind === "change" ? busy.id : null}
        busy={busy !== null}
        onToggle={(plugin, enabled) =>
          void change(plugin.id, { type: "setEnabled", id: plugin.id, enabled })
        }
        onUninstall={(plugin) => void change(plugin.id, { type: "uninstall", id: plugin.id })}
      />

      <PluginMarket
        installed={installed ?? []}
        recent={recent}
        preview={preview}
        loading={busy?.kind === "browse" ? busy.url : null}
        installing={busy?.kind === "install" ? busy.name : null}
        reviewing={busy?.kind === "review" ? busy.name : null}
        busy={busy !== null}
        notes={notes}
        error={marketError}
        onBrowse={(url, reference) => void browse(url, reference)}
        onClose={() => setPreview(null)}
        onReview={(plugin) => void review(plugin)}
        onInstall={(plugin, enableTools) => void install(plugin, enableTools)}
      />
    </div>
  );
}
