import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import type { Connector, ConnectorView, IntegrationAction } from "@/bindings";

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
export function IntegrationSettings() {
  const [connectors, setConnectors] = useState<ConnectorView[]>([]),
    [config, setConfig] = useState(blank),
    [key, setKey] = useState(""),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const refresh = useCallback(async () => {
    try {
      setConnectors(await api.integrationState());
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);
  useEffect(() => {
    void refresh();
    const timer = setInterval(() => void refresh(), 2000);
    return () => clearInterval(timer);
  }, [refresh]);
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
  return (
    <section aria-label="MCP integrations" className="mt-6 space-y-3 border-t pt-5 text-sm">
      <h3 className="font-medium">MCP integrations</h3>
      <p className="text-muted-foreground">
        Configure a trusted local program or HTTPS service. Every tool call requires approval of its
        exact arguments. Credentials stay in Credential Manager. Changing a destination clears its
        old credential.
      </p>
      {connectors.map(({ config: c, keySet, state }) => (
        <div key={c.id} className="space-y-2 rounded-lg border p-3">
          <p className="font-medium">
            {c.title} · {state} · {keySet ? "Credential saved" : "No credential"}
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                setConfig(c);
                setKey("");
              }}
            >
              Edit connector
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={busy || !c.enabled}
              onClick={() => void action({ type: "discover", id: c.id })}
            >
              Discover tools
            </Button>
            {c.oauth && (
              <Button
                size="sm"
                variant="outline"
                disabled={busy || !c.enabled}
                onClick={() => void action({ type: "authorize", id: c.id })}
              >
                Authorize in browser
              </Button>
            )}
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => void action({ type: "revoke", id: c.id, remove: false })}
            >
              Revoke access
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => void action({ type: "revoke", id: c.id, remove: true })}
            >
              Delete connector
            </Button>
          </div>
          {c.tools.map((t) => (
            <label key={t.nativeName} className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={t.enabled}
                disabled={busy || !c.enabled}
                onChange={(e) =>
                  void action({
                    type: "tool",
                    id: c.id,
                    name: t.nativeName,
                    enabled: e.target.checked,
                  })
                }
              />
              <span>
                {t.name}
                <span className="block text-xs text-muted-foreground">{t.description}</span>
              </span>
            </label>
          ))}
        </div>
      ))}
      <form
        className="space-y-3 rounded-lg border p-3"
        onSubmit={(e) => {
          e.preventDefault();
          setBusy(true);
          setError("");
          void api
            .integrationAction({ type: "save", config, key: key || null })
            .then(() => {
              setKey("");
              setConfig(blank());
              return refresh();
            })
            .catch((e) => setError(errorMessage(e)))
            .finally(() => setBusy(false));
        }}
      >
        <label className="block">
          Connector name
          <input
            required
            className="mt-1 block w-full rounded border bg-background p-2"
            value={config.title}
            onChange={(e) => setConfig({ ...config, title: e.target.value })}
          />
        </label>
        <label className="block">
          Transport
          <select
            className="ml-2 rounded border bg-background p-2"
            value={config.transport.type}
            onChange={(e) =>
              setConfig({
                ...config,
                oauth: null,
                transport:
                  e.target.value === "stdio"
                    ? { type: "stdio", program: "", args: [], secretEnv: null }
                    : { type: "https", endpoint: "", header: "authorization" },
              })
            }
          >
            <option value="https">HTTPS</option>
            <option value="stdio">Local stdio</option>
          </select>
        </label>
        {config.transport.type === "https" ? (
          <>
            <label className="block">
              HTTPS endpoint
              <input
                required
                type="url"
                className="mt-1 block w-full rounded border bg-background p-2"
                value={config.transport.endpoint}
                onChange={(e) =>
                  setConfig((c) =>
                    c.transport.type === "https"
                      ? { ...c, transport: { ...c.transport, endpoint: e.target.value } }
                      : c,
                  )
                }
              />
            </label>
            <label className="block">
              Authentication
              <select
                className="ml-2 rounded border bg-background p-2"
                value={config.oauth ? "oauth" : (config.transport.header ?? "none")}
                onChange={(e) =>
                  setConfig((c) =>
                    c.transport.type === "https"
                      ? {
                          ...c,
                          oauth:
                            e.target.value === "oauth"
                              ? { issuer: "", clientId: "", scope: "" }
                              : null,
                          transport: {
                            ...c.transport,
                            header:
                              e.target.value === "oauth"
                                ? "authorization"
                                : e.target.value === "none"
                                  ? null
                                  : e.target.value,
                          },
                        }
                      : c,
                  )
                }
              >
                <option value="none">None</option>
                <option value="authorization">Bearer token</option>
                <option value="x-api-key">API key header</option>
                <option value="api-key">api-key header</option>
                <option value="oauth">OAuth with PKCE</option>
              </select>
            </label>
            {config.oauth && (
              <>
                {(
                  [
                    ["issuer", "OAuth issuer"],
                    ["clientId", "OAuth client ID"],
                    ["scope", "OAuth scopes"],
                  ] as const
                ).map(([field, label]) => (
                  <label key={field} className="block">
                    {label}
                    <input
                      className="mt-1 block w-full rounded border bg-background p-2"
                      required={field !== "scope"}
                      value={config.oauth?.[field] ?? ""}
                      onChange={(e) =>
                        setConfig({
                          ...config,
                          oauth: { ...config.oauth!, [field]: e.target.value },
                        })
                      }
                    />
                  </label>
                ))}
                <p className="text-xs text-muted-foreground">
                  Register a public client allowing loopback HTTP redirects. The issuer must support
                  S256 and response issuer verification. Save, then authorize in the system browser.
                </p>
              </>
            )}
          </>
        ) : (
          <>
            <label className="block">
              Absolute executable path
              <input
                required
                className="mt-1 block w-full rounded border bg-background p-2"
                value={config.transport.program}
                onChange={(e) =>
                  setConfig((c) =>
                    c.transport.type === "stdio"
                      ? { ...c, transport: { ...c.transport, program: e.target.value } }
                      : c,
                  )
                }
              />
            </label>
            <label className="block">
              Arguments, one per line
              <textarea
                className="mt-1 block w-full rounded border bg-background p-2"
                value={config.transport.args.join("\n")}
                onChange={(e) =>
                  setConfig((c) =>
                    c.transport.type === "stdio"
                      ? {
                          ...c,
                          transport: {
                            ...c.transport,
                            args: e.target.value ? e.target.value.split("\n") : [],
                          },
                        }
                      : c,
                  )
                }
              />
            </label>
            <label className="block">
              Credential environment variable
              <input
                className="mt-1 block w-full rounded border bg-background p-2"
                value={config.transport.secretEnv ?? ""}
                onChange={(e) =>
                  setConfig((c) =>
                    c.transport.type === "stdio"
                      ? { ...c, transport: { ...c.transport, secretEnv: e.target.value || null } }
                      : c,
                  )
                }
              />
            </label>
            <p className="text-xs text-muted-foreground">
              Only this credential and Windows SystemRoot are supplied. Use absolute argument paths;
              keep secrets out of arguments. This trusted program runs with your user permissions.
            </p>
          </>
        )}
        {!config.oauth && (
          <label className="block">
            Connector credential
            <input
              type="password"
              autoComplete="off"
              className="mt-1 block w-full rounded border bg-background p-2"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          </label>
        )}
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            checked={config.enabled}
            onChange={(e) => setConfig({ ...config, enabled: e.target.checked })}
          />
          Enabled
        </label>
        <Button size="sm" type="submit" disabled={busy}>
          Save connector
        </Button>
      </form>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
