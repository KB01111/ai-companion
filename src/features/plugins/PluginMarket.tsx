import { useMemo, useState, type FormEvent } from "react";
import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { CircleNotchIcon as Loader } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { GithubLogoIcon as Github } from "@phosphor-icons/react/dist/csr/GithubLogo";
import { MagnifyingGlassIcon as Search } from "@phosphor-icons/react/dist/csr/MagnifyingGlass";
import { StorefrontIcon as Storefront } from "@phosphor-icons/react/dist/csr/Storefront";
import { XIcon as Close } from "@phosphor-icons/react/dist/csr/X";

import type { InstalledPlugin, MarketplacePreview, PluginPreview } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Field } from "@/features/settings/Field";
import { Segmented } from "@/features/settings/Segmented";
import { SettingsGroup } from "@/features/settings/SettingsGroup";

import { Chip, ComponentChips, Disclosure, PluginTile, Report, plural } from "./parts";
import { SUGGESTED, repoPath, type Source } from "./sources";
import { BouncyPanel } from "@/components/motion/bouncy-panel";

/** Cards rendered at once; a large marketplace lists hundreds of plugins. */
const PAGE = 24;
type Show = "ready" | "all";

function needsReview(plugin: PluginPreview): boolean {
  return plugin.reportHash === "github-pending-v1";
}

interface PluginMarketProps {
  installed: InstalledPlugin[];
  /** Marketplaces opened before on this device. */
  recent: Source[];
  preview: MarketplacePreview | null;
  /** The address being fetched, if any. */
  loading: string | null;
  /** The plugin being installed, if any. */
  installing: string | null;
  reviewing: string | null;
  /** True while anything on the page is writing, so two actions never overlap. */
  busy: boolean;
  /** What the backend said after each install in this marketplace, by plugin name. */
  notes: Record<string, string[]>;
  error: string;
  onBrowse: (url: string, reference: string | null) => void;
  onClose: () => void;
  onReview: (plugin: PluginPreview) => void;
  onInstall: (plugin: PluginPreview, enableTools: boolean) => void;
}

export function PluginMarket({
  installed,
  recent,
  preview,
  loading,
  installing,
  reviewing,
  busy,
  notes,
  error,
  onBrowse,
  onClose,
  onReview,
  onInstall,
}: PluginMarketProps) {
  const [url, setUrl] = useState("");
  const [reference, setReference] = useState("");
  const [pinning, setPinning] = useState(false);
  const sources = useMemo(() => {
    const seen = new Set<string>();
    return [...SUGGESTED, ...recent].filter((source) => {
      const key = source.url.toLowerCase();
      return !seen.has(key) && seen.add(key);
    });
  }, [recent]);

  return (
    <SettingsGroup
      title="Marketplace"
      description="Open a plugin marketplace on GitHub, in Claude Code or Codex format, and add what you like with one click."
    >
      <div className="space-y-3 py-3">
        <ul aria-label="Marketplaces" className="grid gap-2 sm:grid-cols-2">
          {sources.map((source) => {
            const open = preview?.url.toLowerCase() === source.url.toLowerCase();
            return (
              <li key={source.url}>
                <button
                  type="button"
                  className="market-source"
                  aria-label={`Browse ${source.name}`}
                  aria-current={open || undefined}
                  disabled={busy}
                  onClick={() => onBrowse(source.url, null)}
                >
                  <span aria-hidden className="market-source-icon">
                    {loading === source.url ? (
                      <Loader className="size-4 animate-spin" />
                    ) : (
                      <Storefront className="size-4" />
                    )}
                  </span>
                  <span className="min-w-0 flex-1 text-left">
                    <span className="block truncate text-sm font-medium">{source.name}</span>
                    <span className="block truncate font-mono text-caption text-muted-foreground">
                      {repoPath(source.url)}
                    </span>
                  </span>
                  {source.note && <Chip tone="accent">{source.note}</Chip>}
                </button>
              </li>
            );
          })}
        </ul>

        <form
          className="space-y-2"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            onBrowse(url.trim(), (pinning && reference.trim()) || null);
          }}
        >
          <div className="flex gap-2">
            <div className="relative flex-1">
              <Github
                aria-hidden
                className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
              />
              <Input
                aria-label="GitHub marketplace URL"
                type="url"
                required
                spellCheck={false}
                autoComplete="off"
                placeholder="https://github.com/owner/marketplace"
                value={url}
                onChange={(event) => setUrl(event.target.value)}
                className="h-8 pl-8 text-sm"
              />
            </div>
            <Button type="submit" size="sm" variant="outline" disabled={busy || !url.trim()}>
              {loading !== null && loading === url.trim() && <Loader className="animate-spin" />}
              Browse
            </Button>
          </div>
          {pinning ? (
            <Input
              aria-label="Branch, tag or commit"
              autoFocus
              spellCheck={false}
              autoComplete="off"
              placeholder="Branch, tag or commit. Empty uses the default branch."
              value={reference}
              onChange={(event) => setReference(event.target.value)}
              className="animate-fade h-8 font-mono text-xs"
            />
          ) : (
            <button type="button" className="plugin-disclosure" onClick={() => setPinning(true)}>
              Use a branch, tag or commit
            </button>
          )}
        </form>

        {error && (
          <p role="alert" className="px-1 text-xs text-destructive">
            {error}
          </p>
        )}
      </div>

      {loading !== null && !preview && (
        <div aria-label="Reading the marketplace" role="status" className="space-y-3 py-4">
          {[0, 1, 2].map((row) => (
            <div key={row} className="flex items-center gap-3">
              <Skeleton className="size-9 rounded-lg" />
              <div className="flex-1 space-y-1.5">
                <Skeleton className="h-3.5 w-40" />
                <Skeleton className="h-3 w-3/4" />
              </div>
              <Skeleton className="h-8 w-20 rounded-md" />
            </div>
          ))}
        </div>
      )}

      {preview && (
        <Shelf
          // A new commit or marketplace starts from the top with a clean filter.
          key={`${preview.url}@${preview.commitSha}`}
          preview={preview}
          installed={installed}
          installing={installing}
          reviewing={reviewing}
          busy={busy}
          notes={notes}
          onClose={onClose}
          onReview={onReview}
          onInstall={onInstall}
        />
      )}
    </SettingsGroup>
  );
}

/** One opened marketplace: what it is pinned to, and its plugins. */
function Shelf({
  preview,
  installed,
  installing,
  reviewing,
  busy,
  notes,
  onClose,
  onReview,
  onInstall,
}: Pick<
  PluginMarketProps,
  "installed" | "installing" | "reviewing" | "busy" | "notes" | "onClose" | "onReview" | "onInstall"
> & {
  preview: MarketplacePreview;
}) {
  const ready = preview.plugins.filter((plugin) => plugin.installable).length;
  const pending = preview.plugins.filter(needsReview).length;
  const unsupported = preview.plugins.length - ready - pending;
  const [show, setShow] = useState<Show>(ready > 0 ? "ready" : "all");
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(PAGE);
  const [enableTools, setEnableTools] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);

  const needle = query.trim().toLowerCase();
  const matches = preview.plugins.filter(
    (plugin) =>
      (show === "all" || plugin.installable) &&
      (!needle ||
        plugin.name.toLowerCase().includes(needle) ||
        (plugin.description ?? "").toLowerCase().includes(needle)),
  );
  const offersTools = preview.plugins.some((plugin) =>
    plugin.components.some((c) => c.kind === "mcpServer" && c.status === "installs"),
  );
  const isInstalled = (name: string) =>
    installed.some((plugin) => plugin.marketplaceUrl === preview.url && plugin.name === name);

  return (
    <section aria-label="Available plugins" className="animate-fade py-3">
      <div className="flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <h4 className="truncate text-sm font-semibold">{preview.name}</h4>
            <Chip>{preview.format}</Chip>
            <Chip>
              <span className="font-mono">@{preview.commitSha.slice(0, 7)}</span>
            </Chip>
          </div>
          <p className="mt-1 text-xs text-muted-foreground">
            {plural(ready, "plugin")} ready to install
            {pending > 0 && ` · ${pending} awaiting source review`}
            {unsupported > 0 && ` · ${unsupported} not importable`}
          </p>
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          className="text-muted-foreground"
          aria-label={`Close ${preview.name}`}
          onClick={onClose}
        >
          <Close />
        </Button>
      </div>
      <p className="mt-2 text-caption leading-5 text-muted-foreground">
        Pinned to commit {preview.commitSha.slice(0, 12)}. External source review uses this
        marketplace commit. Install fetches the marketplace and any reviewed source at their exact
        commits, and stops if anything differs from the report.
      </p>

      {preview.plugins.length > 0 && (
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <div className="relative min-w-40 flex-1">
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              aria-label="Search plugins"
              type="search"
              placeholder="Search plugins"
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setLimit(PAGE);
              }}
              className="h-8 pl-8 text-sm"
            />
          </div>
          {ready > 0 && ready < preview.plugins.length && (
            <Segmented
              label="Show"
              className="w-40"
              options={[
                { value: "ready", label: "Ready" },
                { value: "all", label: "All" },
              ]}
              value={show}
              onChange={(value) => {
                setShow(value);
                setLimit(PAGE);
              }}
            />
          )}
        </div>
      )}

      {offersTools && (
        <div className="mt-1">
          <Field
            id="plugin-enable-tools"
            label="Turn connector tools on at install"
            hint="Off: tools arrive switched off and you pick which to allow. Either way, every call still asks for your approval."
            control={
              <Switch
                id="plugin-enable-tools"
                checked={enableTools}
                onCheckedChange={setEnableTools}
              />
            }
          />
        </div>
      )}

      {matches.length === 0 ? (
        <p className="py-6 text-center text-xs text-muted-foreground">
          {preview.plugins.length === 0
            ? "This marketplace lists no plugins."
            : "No plugin matches."}
        </p>
      ) : (
        <ul aria-label="Plugins" className="mt-2 divide-y border-t">
          {matches.slice(0, limit).map((plugin) => {
            const done = isInstalled(plugin.name);
            const open = expanded === plugin.name;
            const said = notes[plugin.name];
            return (
              <li
                key={plugin.name}
                className="plugin-row"
                data-muted={!plugin.installable}
                data-open={open || undefined}
              >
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
                      <p className="line-clamp-2 text-xs text-muted-foreground">
                        {plugin.description ?? plugin.source}
                      </p>
                    </div>
                    {done ? (
                      <span className="plugin-installed">
                        <Check aria-hidden weight="bold" className="size-3.5" /> Installed
                      </span>
                    ) : plugin.installable ? (
                      <Button
                        size="sm"
                        aria-label={`Install ${plugin.name}`}
                        disabled={busy}
                        onClick={() => onInstall(plugin, enableTools)}
                      >
                        {installing === plugin.name && <Loader className="animate-spin" />}
                        {installing === plugin.name ? "Installing" : "Install"}
                      </Button>
                    ) : needsReview(plugin) ? (
                      <Button
                        size="sm"
                        variant="outline"
                        aria-label={`Review source for ${plugin.name}`}
                        disabled={busy}
                        onClick={() => {
                          setExpanded(plugin.name);
                          onReview(plugin);
                        }}
                      >
                        {reviewing === plugin.name && <Loader className="animate-spin" />}
                        {reviewing === plugin.name ? "Reviewing" : "Review source"}
                      </Button>
                    ) : (
                      <Chip>Not importable</Chip>
                    )}
                  </div>
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                    <ComponentChips components={plugin.components} />
                    <Disclosure
                      open={open}
                      label={`What ${plugin.name} installs`}
                      onToggle={() => setExpanded(open ? null : plugin.name)}
                    >
                      {plugin.installable
                        ? "What installs"
                        : needsReview(plugin)
                          ? "Source review"
                          : "Why not"}
                    </Disclosure>
                  </div>
                  <BouncyPanel open={open}>
                    <div className="plugin-panel">
                      <Report components={plugin.components} warnings={plugin.warnings} />
                      <p className="mt-2 text-caption text-muted-foreground">
                        Source: {plugin.source}
                      </p>
                    </div>
                  </BouncyPanel>
                  {said?.map((line) => (
                    <p key={line} role="status" className="text-xs text-muted-foreground">
                      {line}
                    </p>
                  ))}
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {matches.length > limit && (
        <Button
          variant="ghost"
          size="sm"
          className="mt-2 w-full text-xs text-muted-foreground"
          onClick={() => setLimit(limit + PAGE)}
        >
          Show {Math.min(PAGE, matches.length - limit)} more of {matches.length}
        </Button>
      )}
    </section>
  );
}
