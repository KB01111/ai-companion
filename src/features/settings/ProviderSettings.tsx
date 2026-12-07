import { CheckCircleIcon as CheckCircle2 } from "@phosphor-icons/react/dist/csr/CheckCircle";
import { EyeIcon as Eye } from "@phosphor-icons/react/dist/csr/Eye";
import { EyeSlashIcon as EyeOff } from "@phosphor-icons/react/dist/csr/EyeSlash";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { TrashIcon as Trash2 } from "@phosphor-icons/react/dist/csr/Trash";
import { useState } from "react";
import { useAuiState } from "@assistant-ui/react";

import type { ModelInfo, ProviderId, ProviderStatus } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { ManagedAccounts } from "./ManagedAccounts";
import { ManagedLocalAi } from "./ManagedLocalAi";
import { refreshProviders, useProviders, useProviderLoadState } from "./providers-store";
import { updateSettings } from "./settings-store";
import { putConversation, useConversation } from "@/features/conversations/conversation-store";

type Outcome = { kind: "ok" | "error"; text: string } | null;

const KEY_HELP: Record<ProviderId, string> = {
  openai: "Create a key in your OpenAI dashboard. Models are discovered automatically.",
  anthropic: "Create a key in the Anthropic Console. Models are discovered automatically.",
  openrouter: "One key reaches many vendors' models. Create it in your OpenRouter account.",
  opencodego:
    "Use your OpenCode Go subscription key from the OpenCode console. Models are discovered automatically.",
  commandcode:
    "Create an API key in your Command Code account. Models are discovered automatically; change the endpoint if your plan uses a different one.",
  accounts:
    "Use your own ChatGPT, Claude, Grok or Meta AI sign-in, paid or free, instead of an API key. The sign-ins stay in CLIProxyAPI, an open-source server you run on this PC. This app only talks to that server.",
  localai:
    "Run an open model on this PC with no account and no usage fees. Chats stay on your computer. It uses Unsloth's GGUF models with the llama.cpp server, and works offline once downloaded.",
};

/** The local AI is a server this app can install and run for you, so it needs steps an API key does not. */
function LocalAiGuide() {
  return (
    <>
      <ManagedLocalAi />
      <details className="text-xs">
        <summary className="cursor-pointer text-muted-foreground select-none hover:text-foreground">
          Use Unsloth Studio or another server instead
        </summary>
        <ol className="mt-2 list-decimal space-y-1 pl-4 text-muted-foreground">
          <li>
            Start any OpenAI-compatible server on this PC, for example Unsloth Studio (
            <span className="font-mono select-all">unsloth studio</span>) or{" "}
            <span className="font-mono select-all">llama-server</span>.
          </li>
          <li>
            Under Advanced below, set the endpoint to its address (Unsloth Studio listens on{" "}
            <span className="font-mono select-all">http://127.0.0.1:8888/v1</span>).
          </li>
          <li>
            Enter its API key (in Unsloth Studio: Settings, then API), then choose Test and choose
            model.
          </li>
        </ol>
      </details>
    </>
  );
}

/** The accounts provider is a local server the user runs, so it needs steps an API key does not. */
function AccountsGuide() {
  return (
    <>
      <ManagedAccounts />
      <details className="text-xs">
        <summary className="cursor-pointer text-muted-foreground select-none hover:text-foreground">
          Run CLIProxyAPI yourself instead
        </summary>
        <ol className="mt-2 list-decimal space-y-1 pl-4 text-muted-foreground">
          <li>
            Download CLIProxyAPI for Windows from{" "}
            <span className="font-mono select-all">
              github.com/router-for-me/CLIProxyAPI/releases
            </span>{" "}
            and unzip it.
          </li>
          <li>
            In its <span className="font-mono">config.yaml</span>, set the host to{" "}
            <span className="font-mono">127.0.0.1</span> so only this PC can reach it, and add a
            client key of your own under <span className="font-mono">api-keys</span>.
          </li>
          <li>
            Sign in to each account you want to use, following{" "}
            <span className="font-mono select-all">help.router-for.me</span>, then start the server.
          </li>
          <li>Enter that client key here, then choose Test and choose model.</li>
        </ol>
      </details>
      <p className="rounded-lg bg-warning/10 p-2 text-xs text-muted-foreground">
        Each service decides whether its subscription may be used from other apps. Some restrict it,
        and an account can be limited or closed for it. Check the terms of your plan first.
      </p>
    </>
  );
}

function ProviderCard({ provider }: { provider: ProviderStatus }) {
  const conversationId = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(conversationId);
  const [key, setKey] = useState("");
  const [reveal, setReveal] = useState(false);
  const [busy, setBusy] = useState<"test" | "save" | "remove" | "setup" | "model" | null>(null);
  const [outcome, setOutcome] = useState<Outcome>(null);
  const [endpoint, setEndpoint] = useState(provider.customEndpoint ? provider.endpoint : "");
  const [seenEndpoint, setSeenEndpoint] = useState(provider.endpoint);
  if (seenEndpoint !== provider.endpoint) {
    setSeenEndpoint(provider.endpoint);
    setEndpoint(provider.customEndpoint ? provider.endpoint : "");
  }
  const [models, setModels] = useState<ModelInfo[] | null>(null);
  const [model, setModel] = useState("");
  const accounts = provider.id === "accounts";
  const localAi = provider.id === "localai";
  const keyName = accounts || localAi ? "client key" : "API key";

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
      {accounts && <AccountsGuide />}
      {localAi && <LocalAiGuide />}
      <p className="text-xs text-muted-foreground">
        {accounts
          ? "Set up for me fills in the client key below. If you run CLIProxyAPI yourself: 1. Start it. 2. Enter its client key. 3. Test the connection and choose a model."
          : localAi
            ? "Set up for me fills in the client key below. With a server of your own: 1. Start it and set its endpoint. 2. Enter its key. 3. Test the connection and choose a model."
            : "1. Enter a key. 2. Test the connection. 3. Choose your chat model."}
      </p>

      <div className="flex gap-2">
        <div className="relative flex-1">
          <Input
            type={reveal ? "text" : "password"}
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={
              provider.hasKey
                ? "Enter a new key to replace the saved one"
                : accounts
                  ? "Paste the client key from config.yaml"
                  : localAi
                    ? "Filled in by Set up for me"
                    : "Paste your API key"
            }
            aria-label={`${provider.label} ${keyName}`}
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

      <Button
        size="sm"
        variant="outline"
        disabled={busy !== null || (!key.trim() && !provider.hasKey)}
        onClick={() =>
          void run(
            "setup",
            async () => {
              await api.testProvider(provider.id, key.trim() || null);
              if (key.trim()) {
                await api.saveApiKey(provider.id, key.trim());
                setKey("");
                await refreshProviders();
              }
              const available = await api.listModels(provider.id, true);
              setModels(available);
              setModel("");
            },
            () => ({
              kind: "ok",
              text: "Connection verified. Choose a model below, then use it to start chatting.",
            }),
          )
        }
      >
        Test and choose model
      </Button>
      {models && (
        <div className="flex flex-wrap items-center gap-2">
          {models.length > 0 ? (
            <label className="text-xs text-muted-foreground">
              Chat model
              <select
                className="ml-2 max-w-72 rounded-lg border bg-background p-2 text-foreground"
                aria-label={`${provider.label} chat model`}
                value={model}
                onChange={(e) => setModel(e.target.value)}
              >
                <option value="">Choose a model</option>
                {models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name || m.id}
                  </option>
                ))}
              </select>
            </label>
          ) : (
            <>
              <p className="text-xs text-muted-foreground">
                This server did not list models. Enter its model identifier.
              </p>
              <Input
                aria-label={`${provider.label} model identifier`}
                value={model}
                maxLength={200}
                onChange={(e) => setModel(e.target.value)}
              />
            </>
          )}
          <Button
            size="sm"
            disabled={busy !== null || !model.trim()}
            onClick={() =>
              void run(
                "model",
                async () => {
                  if (conversationId)
                    putConversation(
                      await api.setConversationModel(
                        conversationId,
                        provider.id,
                        model.trim(),
                        conversation?.modelSettings ?? {
                          temperature: null,
                          maxOutputTokens: null,
                          contextWindow: null,
                        },
                      ),
                    );
                  await updateSettings({
                    defaultProvider: provider.id,
                    defaultModel: model.trim(),
                  });
                },
                () => ({
                  kind: "ok",
                  text: "Model selected. Use Back to chat to send your first message.",
                }),
              )
            }
          >
            Use model
          </Button>
        </div>
      )}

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
            {accounts
              ? "Where CLIProxyAPI listens. Change it only if you moved it off the default port. HTTPS only (plain HTTP is allowed for localhost)."
              : localAi
                ? "Where the local AI server listens. Set up for me manages this; change it only to use a server of your own. HTTPS only (plain HTTP is allowed for localhost)."
                : "HTTPS only (plain HTTP is allowed for localhost). Use this for an OpenAI-compatible local server."}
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
        <ProviderCard key={p.id} provider={p} />
      ))}
    </div>
  );
}
