import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { PlugsIcon as Plugs } from "@phosphor-icons/react/dist/csr/Plugs";
import { PlusIcon as Plus } from "@phosphor-icons/react/dist/csr/Plus";

import type { Connector, ConnectorView, IntegrationAction } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { Chip, Disclosure } from "@/features/plugins/parts";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { Badge, type BadgeTone } from "@/components/ui/badge";
import { api, errorMessage } from "@/lib/tauri";
import { unchanged } from "@/lib/unchanged";

import { Segmented } from "./Segmented";
import { SettingsGroup } from "./SettingsGroup";
import { BouncyPanel } from "@/components/motion/bouncy-panel";

const blank = (): Connector => ({
  id: crypto.randomUUID(),
  title: "",
  transport: { type: "https", endpoint: "", header: "authorization" },
  oauth: null,
  publicNetworkOnly: false,
  enabled: true,
  revision: 0,
  tools: [],
});

const STATE: Record<string, readonly [tone: BadgeTone, text: string]> = {
  toolsReady: ["done", "Ready"],
  configured: ["off", "No tools yet"],
  credentialRequired: ["warn", "Needs a credential"],
  revoked: ["off", "Revoked"],
};

/** Where a connector goes: the service's host, or the program's file name. */
function destination(connector: Connector): string {
  if (connector.transport.type === "stdio")
    return connector.transport.program.split(/[\\/]/).pop() || "Local program";
  try {
    return new URL(connector.transport.endpoint).host;
  } catch {
    return connector.transport.endpoint;
  }
}

function Labelled({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="block space-y-1 text-xs font-medium">
      <span className="block">{label}</span>
      {children}
    </label>
  );
}

export function IntegrationSettings() {
  const [connectors, setConnectors] = useState<ConnectorView[]>([]),
    [config, setConfig] = useState(blank),
    [key, setKey] = useState(""),
    [editing, setEditing] = useState(false),
    [expanded, setExpanded] = useState<string | null>(null),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const visible = useWindowVisible();
  const refresh = useCallback(async () => {
    try {
      setConnectors(unchanged(await api.integrationState()));
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);
  useEffect(() => {
    void refresh();
    const timer = visible ? setInterval(() => void refresh(), 2000) : undefined;
    return () => clearInterval(timer);
  }, [refresh, visible]);
  async function action(action: IntegrationAction) {
    setBusy(true);
    setError("");
    try {
      await api.integrationAction(action);
      await refresh();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  function edit(next: Connector) {
    setConfig(next);
    setKey("");
    setEditing(true);
  }
  const quiet = "h-7 px-2.5 text-xs";
  const transport = config.transport;
  return (
    <SettingsGroup
      title="Connectors"
      description="MCP servers Prime can call: an HTTPS service or a trusted local program. Every tool call requires approval of its exact arguments, and credentials stay in Credential Manager."
      aside={
        !editing && (
          <Button variant="outline" size="sm" className={quiet} onClick={() => edit(blank())}>
            <Plus /> Add connector
          </Button>
        )
      }
    >
      {connectors.length === 0 && !editing && (
        <p className="py-6 text-center text-xs text-muted-foreground">
          No connectors yet. Add one here, or install a plugin that brings its own.
        </p>
      )}
      {connectors.length > 0 && (
        <ul aria-label="Connectors" className="divide-y">
          {connectors.map(({ config: c, keySet, state }) => {
            const [tone, text] = STATE[state] ?? ["off", state];
            const on = c.tools.filter((tool) => tool.enabled).length;
            const open = expanded === c.id;
            return (
              <li
                key={c.id}
                className="plugin-row"
                data-muted={!c.enabled}
                data-open={open || undefined}
              >
                <span aria-hidden className="market-source-icon mt-0.5">
                  <Plugs className="size-4" />
                </span>
                <div className="min-w-0 flex-1 space-y-2">
                  <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                    <p className="min-w-0 truncate text-sm font-medium">{c.title}</p>
                    <Badge as="p" dot tone={tone}>
                      {text}
                    </Badge>
                    {c.publicNetworkOnly && <Chip>From a plugin</Chip>}
                  </div>
                  <p className="truncate text-xs text-muted-foreground">
                    <span className="font-mono">{destination(c)}</span> ·{" "}
                    {c.oauth ? "OAuth" : keySet ? "Credential saved" : "No credential"}
                  </p>
                  <div className="flex flex-wrap gap-1.5">
                    <Button
                      size="sm"
                      variant="outline"
                      className={quiet}
                      disabled={busy || !c.enabled}
                      onClick={() => void action({ type: "discover", id: c.id })}
                    >
                      Discover tools
                    </Button>
                    {c.oauth && (
                      <Button
                        size="sm"
                        variant="outline"
                        className={quiet}
                        disabled={busy || !c.enabled}
                        onClick={() => void action({ type: "authorize", id: c.id })}
                      >
                        Authorize in browser
                      </Button>
                    )}
                    <Button size="sm" variant="ghost" className={quiet} onClick={() => edit(c)}>
                      Edit connector
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      className={quiet}
                      disabled={busy}
                      onClick={() => void action({ type: "revoke", id: c.id, remove: false })}
                    >
                      Revoke access
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      className={`${quiet} text-muted-foreground hover:text-destructive`}
                      disabled={busy}
                      onClick={() => void action({ type: "revoke", id: c.id, remove: true })}
                    >
                      Delete connector
                    </Button>
                  </div>
                  {c.tools.length > 0 && (
                    <Disclosure
                      open={open}
                      label={`Tools of ${c.title}`}
                      onToggle={() => setExpanded(open ? null : c.id)}
                    >
                      {on} of {c.tools.length} tools on
                    </Disclosure>
                  )}
                  <BouncyPanel open={open}>
                    <ul className="plugin-panel space-y-2.5">
                      {c.tools.map((tool) => (
                        <li key={tool.nativeName} className="flex items-start gap-3">
                          <div className="min-w-0 flex-1 text-xs">
                            <p className="font-mono font-medium">{tool.name}</p>
                            <p className="line-clamp-2 text-muted-foreground">{tool.description}</p>
                          </div>
                          <Switch
                            size="sm"
                            aria-label={`Allow ${tool.name}`}
                            checked={tool.enabled}
                            disabled={busy || !c.enabled}
                            onCheckedChange={(enabled) =>
                              void action({
                                type: "tool",
                                id: c.id,
                                name: tool.nativeName,
                                enabled,
                              })
                            }
                          />
                        </li>
                      ))}
                    </ul>
                  </BouncyPanel>
                </div>
              </li>
            );
          })}
        </ul>
      )}

      {editing && (
        <form
          aria-label="Connector"
          className="animate-fade space-y-3 py-3"
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            setBusy(true);
            setError("");
            void api
              .integrationAction({ type: "save", config, key: key || null })
              .then(() => {
                setKey("");
                setConfig(blank());
                setEditing(false);
                return refresh();
              })
              .catch((e) => setError(errorMessage(e)))
              .finally(() => setBusy(false));
          }}
        >
          <Labelled label="Connector name">
            <Input
              required
              autoFocus
              className="h-8 text-sm"
              value={config.title}
              onChange={(e) => setConfig({ ...config, title: e.target.value })}
            />
          </Labelled>
          <Segmented
            label="Transport"
            className="max-w-xs"
            options={[
              { value: "https", label: "HTTPS service" },
              { value: "stdio", label: "Local program" },
            ]}
            value={transport.type}
            onChange={(type) =>
              setConfig({
                ...config,
                oauth: null,
                transport:
                  type === "stdio"
                    ? { type: "stdio", program: "", args: [], secretEnv: null }
                    : { type: "https", endpoint: "", header: "authorization" },
              })
            }
          />
          {transport.type === "https" ? (
            <>
              <Labelled label="HTTPS endpoint">
                <Input
                  required
                  type="url"
                  spellCheck={false}
                  placeholder="https://example.com/mcp"
                  className="h-8 font-mono text-xs"
                  value={transport.endpoint}
                  onChange={(e) =>
                    setConfig({ ...config, transport: { ...transport, endpoint: e.target.value } })
                  }
                />
              </Labelled>
              <Labelled label="Authentication">
                <select
                  className="settings-select"
                  value={config.oauth ? "oauth" : (transport.header ?? "none")}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      oauth:
                        e.target.value === "oauth" ? { issuer: "", clientId: "", scope: "" } : null,
                      transport: {
                        ...transport,
                        header:
                          e.target.value === "oauth"
                            ? "authorization"
                            : e.target.value === "none"
                              ? null
                              : e.target.value,
                      },
                    })
                  }
                >
                  <option value="none">None</option>
                  <option value="authorization">Bearer token</option>
                  <option value="x-api-key">API key header</option>
                  <option value="api-key">api-key header</option>
                  <option value="oauth">OAuth with PKCE</option>
                </select>
              </Labelled>
              {config.oauth && (
                <>
                  {(
                    [
                      ["issuer", "OAuth issuer"],
                      ["clientId", "OAuth client ID"],
                      ["scope", "OAuth scopes"],
                    ] as const
                  ).map(([field, label]) => (
                    <Labelled key={field} label={label}>
                      <Input
                        className="h-8 font-mono text-xs"
                        spellCheck={false}
                        required={field !== "scope"}
                        value={config.oauth?.[field] ?? ""}
                        onChange={(e) =>
                          setConfig({
                            ...config,
                            oauth: { ...config.oauth!, [field]: e.target.value },
                          })
                        }
                      />
                    </Labelled>
                  ))}
                  <p className="text-xs text-muted-foreground">
                    Register a public client allowing loopback HTTP redirects. The issuer must
                    support S256 and response issuer verification. Save, then authorize in the
                    system browser.
                  </p>
                </>
              )}
            </>
          ) : (
            <>
              <Labelled label="Absolute executable path">
                <Input
                  required
                  spellCheck={false}
                  className="h-8 font-mono text-xs"
                  value={transport.program}
                  onChange={(e) =>
                    setConfig({ ...config, transport: { ...transport, program: e.target.value } })
                  }
                />
              </Labelled>
              <Labelled label="Arguments, one per line">
                <Textarea
                  spellCheck={false}
                  className="min-h-16 font-mono text-xs"
                  value={transport.args.join("\n")}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      transport: {
                        ...transport,
                        args: e.target.value ? e.target.value.split("\n") : [],
                      },
                    })
                  }
                />
              </Labelled>
              <Labelled label="Credential environment variable">
                <Input
                  spellCheck={false}
                  className="h-8 font-mono text-xs"
                  value={transport.secretEnv ?? ""}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      transport: { ...transport, secretEnv: e.target.value || null },
                    })
                  }
                />
              </Labelled>
              <p className="text-xs text-muted-foreground">
                Only this credential and Windows SystemRoot are supplied. Use absolute argument
                paths; keep secrets out of arguments. This trusted program runs with your user
                permissions.
              </p>
              {/* Remounts when the path changes, so a different program needs a fresh confirmation. */}
              <label key={transport.program} className="flex items-start gap-2 text-xs font-medium">
                <input type="checkbox" required className="mt-0.5" />
                <span>
                  I trust this program. It is not sandboxed: it can read and change anything my
                  Windows account can, whenever the connector is enabled.
                </span>
              </label>
            </>
          )}
          {!config.oauth && (
            <Labelled label="Connector credential">
              <Input
                type="password"
                autoComplete="off"
                className="h-8 text-sm"
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
            </Labelled>
          )}
          <p className="text-xs text-muted-foreground">
            Changing a connector&apos;s destination clears its old credential.
          </p>
          <div className="flex items-center gap-3">
            <Button size="sm" type="submit" disabled={busy}>
              Save connector
            </Button>
            <Button
              size="sm"
              type="button"
              variant="ghost"
              onClick={() => {
                setEditing(false);
                setConfig(blank());
                setKey("");
              }}
            >
              Cancel
            </Button>
            <label className="ml-auto flex items-center gap-2 text-xs font-medium">
              Enabled
              <Switch
                checked={config.enabled}
                onCheckedChange={(enabled) => setConfig({ ...config, enabled })}
              />
            </label>
          </div>
        </form>
      )}
      {error && (
        <p role="alert" className="py-3 text-xs text-destructive">
          {error}
        </p>
      )}
    </SettingsGroup>
  );
}
