import { CheckCircleIcon as CheckCircle2 } from "@phosphor-icons/react/dist/csr/CheckCircle";
import { EyeIcon as Eye } from "@phosphor-icons/react/dist/csr/Eye";
import { EyeSlashIcon as EyeOff } from "@phosphor-icons/react/dist/csr/EyeSlash";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { TrashIcon as Trash2 } from "@phosphor-icons/react/dist/csr/Trash";
import { useState } from "react";

import type { ProviderId, ProviderStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { refreshProviders, useProviders, useProviderLoadState } from "./providers-store";

type Outcome = { kind: "ok" | "error"; text: string } | null;

const KEY_HELP: Record<ProviderId, string> = {
  openai: "Create a key in your OpenAI dashboard. Models are discovered automatically.",
  anthropic: "Create a key in the Anthropic Console. Models are discovered automatically.",
  openrouter: "One key reaches many vendors' models. Create it in your OpenRouter account.",
};

function ProviderCard({ provider }: { provider: ProviderStatus }) {
  const [key, setKey] = useState("");
  const [reveal, setReveal] = useState(false);
  const [busy, setBusy] = useState<"test" | "save" | "remove" | null>(null);
  const [outcome, setOutcome] = useState<Outcome>(null);
  const [endpoint, setEndpoint] = useState(provider.customEndpoint ? provider.endpoint : "");

  async function run<T>(
    kind: NonNullable<typeof busy>,
    action: () => Promise<T>,
    done: (value: T) => Outcome,
  ) {
    setBusy(kind);
    setOutcome(null);
    try {
      setOutcome(done(await action()));
    } catch (error) {
      setOutcome({ kind: "error", text: errorMessage(error) });
    } finally {
      setBusy(null);
    }
  }

  return (
    <section className="space-y-3 rounded-xl border bg-card/40 p-4" aria-label={provider.label}>
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-semibold">{provider.label}</h3>
        {provider.hasKey && (
          <span className="flex items-center gap-1 text-xs text-success">
            <CheckCircle2 className="size-3.5" /> Key saved
          </span>
        )}
      </div>
      <p className="text-xs text-muted-foreground">{KEY_HELP[provider.id]}</p>

      <div className="flex gap-2">
        <div className="relative flex-1">
          <Input
            type={reveal ? "text" : "password"}
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={
              provider.hasKey ? "Enter a new key to replace the saved one" : "Paste your API key"
            }
            aria-label={`${provider.label} API key`}
            className="h-8 pr-8 font-mono text-xs"
          />
          <button
            type="button"
            className="absolute top-1/2 right-2 -translate-y-1/2 text-muted-foreground hover:text-foreground"
            aria-label={reveal ? "Hide key" : "Show key"}
            onClick={() => setReveal((v) => !v)}
          >
            {reveal ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
          </button>
        </div>
        <Button
          size="sm"
          variant="outline"
          disabled={busy !== null || (!key.trim() && !provider.hasKey)}
          onClick={() =>
            void run(
              "test",
              () => api.testProvider(provider.id, key.trim() || null),
              (msg) => ({ kind: "ok", text: msg }),
            )
          }
        >
          {busy === "test" && <Loader2 className="animate-spin" />} Test
        </Button>
        <Button
          size="sm"
          disabled={busy !== null || !key.trim()}
          onClick={() =>
            void run(
              "save",
              async () => {
                await api.saveApiKey(provider.id, key.trim());
                setKey("");
                await refreshProviders();
              },
              () => ({ kind: "ok", text: "Saved to Windows Credential Manager." }),
            )
          }
        >
          {busy === "save" && <Loader2 className="animate-spin" />} Save
        </Button>
        {provider.hasKey && (
          <Button
            size="icon"
            variant="ghost"
            className="size-8 text-muted-foreground hover:text-destructive"
            aria-label={`Remove the saved ${provider.label} key`}
            disabled={busy !== null}
            onClick={() =>
              void run(
                "remove",
                async () => {
                  await api.removeApiKey(provider.id);
                  await refreshProviders();
                },
                () => ({ kind: "ok", text: "Key removed." }),
              )
            }
          >
            <Trash2 />
          </Button>
        )}
      </div>

      {outcome && (
        <p
          role={outcome.kind === "error" ? "alert" : "status"}
          className={outcome.kind === "error" ? "text-xs text-destructive" : "text-xs text-success"}
        >
          {outcome.text}
        </p>
      )}

      <details className="text-xs">
        <summary className="cursor-pointer text-muted-foreground select-none hover:text-foreground">
          Advanced: endpoint
        </summary>
        <div className="mt-2 space-y-1.5">
          <div className="flex gap-2">
            <Input
              value={endpoint}
              onChange={(e) => setEndpoint(e.target.value)}
              placeholder={provider.defaultEndpoint}
              aria-label={`${provider.label} endpoint`}
              className="h-8 font-mono text-xs"
            />
            <Button
              size="sm"
              variant="outline"
              onClick={() =>
                void api
                  .setProviderEndpoint(provider.id, endpoint.trim() || null)
                  .then(refreshProviders)
                  .then(() =>
                    notify(
                      "info",
                      endpoint.trim() ? "Endpoint saved." : "Default endpoint restored.",
                    ),
                  )
                  .catch((e: unknown) => notify("error", errorMessage(e)))
              }
            >
              Save
            </Button>
          </div>
          <p className="text-muted-foreground">
            HTTPS only (plain HTTP is allowed for localhost). Use this for an OpenAI-compatible
            local server.
          </p>
        </div>
      </details>
    </section>
  );
}

export function ProviderSettings() {
  const providers = useProviders();
  const load = useProviderLoadState();
  return (
    <div className="space-y-3">
      <p className="text-xs text-muted-foreground">
        Keys are stored in the Windows Credential Manager. They are never written to the database,
        settings, or logs, and the interface can only learn whether a key exists, not read it back.
      </p>
      {load.loading && providers.length === 0 && (
        <p role="status" className="text-sm text-muted-foreground">
          Loading providers…
        </p>
      )}
      {load.error && (
        <div role="alert" className="space-y-2 rounded-xl border border-destructive/30 p-3 text-sm">
          <p>{load.error}</p>
          <Button
            variant="outline"
            size="sm"
            onClick={() => void refreshProviders().catch(() => undefined)}
          >
            Try again
          </Button>
        </div>
      )}
      {providers.map((p) => (
        <ProviderCard key={`${p.id}:${p.endpoint}`} provider={p} />
      ))}
    </div>
  );
}
