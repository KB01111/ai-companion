import { useState, type SubmitEvent } from "react";
import { PlugsIcon } from "@phosphor-icons/react/dist/csr/Plugs";

import type { Connector, IntegrationAction } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { openSettings } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";

import type { DokployConnection } from "./use-dokploy-connection";

/** An HTTPS URL, or the reason it is not one. */
function endpointProblem(value: string): string | undefined {
  try {
    const url = new URL(value);
    if (url.protocol !== "https:") return "Use an https:// address.";
    if (url.username || url.password || url.search || url.hash)
      return "Enter the endpoint without credentials, query parameters, or a fragment.";
    return undefined;
  } catch {
    return "Enter the full address of your server's MCP endpoint.";
  }
}

// Submitting the action returns a job ID before the native operation finishes.
async function completeSetupAction(action: IntegrationAction): Promise<void> {
  const id = await api.integrationAction(action);
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    const job = (await api.listCapabilityJobs()).find((entry) => entry.id === id);
    if (job?.status === "completed") return;
    if (job && job.status !== "running") {
      throw new Error(job.error ?? "Dokploy setup did not complete.");
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 250));
  }
  throw new Error("Dokploy setup is still pending. Check the operation in the workspace.");
}

/**
 * Guided setup for the Dokploy MCP connector: an endpoint and an API key, saved as an ordinary
 * connector (the key goes to Credential Manager), then tools are discovered so the pages light up.
 */
export function DokployConnectCard({
  connection,
  onChanged,
}: {
  connection: DokployConnection;
  onChanged: () => Promise<void>;
}) {
  const [endpoint, setEndpoint] = useState("");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pending = connection.state === "pending" ? connection.view : undefined;

  async function save(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const problem = endpointProblem(endpoint.trim());
    if (problem) {
      setError(problem);
      return;
    }
    if (!key.trim()) {
      setError("Enter the API key created in Dokploy.");
      return;
    }
    setBusy(true);
    setError("");
    const config: Connector = {
      id: crypto.randomUUID(),
      title: "Dokploy",
      transport: { type: "https", endpoint: endpoint.trim(), header: "x-api-key" },
      oauth: null,
      publicNetworkOnly: false,
      enabled: true,
      revision: 0,
      tools: [],
    };
    try {
      await completeSetupAction({ type: "save", config, key: key.trim() });
      setKey("");
      await completeSetupAction({ type: "discoverDokploy", id: config.id });
    } catch (e) {
      setKey(""); // never leave a typed secret sitting in the form after a failed attempt
      setError(errorMessage(e));
    } finally {
      await onChanged();
      setBusy(false);
    }
  }

  async function discover(id: string) {
    setBusy(true);
    setError("");
    try {
      await completeSetupAction({ type: "discoverDokploy", id });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      await onChanged();
      setBusy(false);
    }
  }

  return (
    <section
      aria-label="Connect Dokploy"
      className="space-y-4 rounded-xl border bg-card p-4 @min-[42rem]/page:p-5"
    >
      <div className="flex items-start gap-3">
        <span aria-hidden className="grid size-9 shrink-0 place-items-center rounded-lg border">
          <PlugsIcon className="size-[18px]" />
        </span>
        <div className="min-w-0 space-y-1">
          <h2 className="text-base font-semibold">Connect your Dokploy server</h2>
          <p className="text-sm text-muted-foreground">
            Your assistant deploys and inspects through your server&rsquo;s MCP endpoint. You
            approve every call, and the API key stays in Credential Manager.
          </p>
        </div>
      </div>
      {connection.state === "loading" ? (
        <p role="status" className="text-sm text-muted-foreground">
          Checking connector setup…
        </p>
      ) : connection.state === "unavailable" ? (
        <Button size="sm" onClick={() => void onChanged()}>
          Retry
        </Button>
      ) : pending ? (
        <div className="space-y-3 text-sm">
          <p className="text-muted-foreground">
            {pending.state === "revoked"
              ? "Enable your saved connector in Settings."
              : pending.state === "credentialRequired"
                ? "Add a credential for your saved connector in Settings."
                : pending.config.tools.length === 0
                  ? "Discover the tools available from your saved connector."
                  : "Enable the deployment listing tool in Settings."}
          </p>
          <div className="flex flex-wrap gap-2">
            {pending.state === "configured" && (
              <Button size="sm" disabled={busy} onClick={() => void discover(pending.config.id)}>
                {busy ? "Discovering…" : "Discover tools"}
              </Button>
            )}
            <Button size="sm" variant="ghost" onClick={() => openSettings("plugins")}>
              Edit in settings
            </Button>
          </div>
        </div>
      ) : (
        <form aria-label="Dokploy connection" className="space-y-3" onSubmit={(e) => void save(e)}>
          <label className="block space-y-1 text-xs font-medium">
            <span>MCP endpoint</span>
            <Input
              required
              type="url"
              spellCheck={false}
              placeholder="https://dokploy.example.com/mcp"
              className="h-9 font-mono text-xs"
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
            />
          </label>
          <label className="block space-y-1 text-xs font-medium">
            <span>API key</span>
            <Input
              required
              type="password"
              autoComplete="off"
              spellCheck={false}
              placeholder="Created in Dokploy under Settings → Profile → API/CLI"
              className="h-9 font-mono text-xs"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          </label>
          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" size="sm" disabled={busy}>
              {busy ? "Connecting…" : "Connect"}
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={() => openSettings("plugins")}>
              Other setups
            </Button>
          </div>
        </form>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}
