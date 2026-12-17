import { CaretDownIcon as ChevronDown } from "@phosphor-icons/react/dist/csr/CaretDown";
import { EyeIcon as Eye } from "@phosphor-icons/react/dist/csr/Eye";
import { EyeSlashIcon as EyeSlash } from "@phosphor-icons/react/dist/csr/EyeSlash";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { TrashIcon as Trash2 } from "@phosphor-icons/react/dist/csr/Trash";
import { useEffect, useState } from "react";
import { useAuiState } from "@assistant-ui/react";

import type { ProviderId, ProviderStatus } from "@/bindings";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";
import { useStore } from "@/lib/store";
import { cn } from "@/lib/utils";

import { ManagedAccounts } from "./ManagedAccounts";
import { ManagedLocalAi } from "./ManagedLocalAi";
import { ModelPicker } from "./ModelPicker";
import { SettingsGroup } from "./SettingsGroup";
import {
  formatContext,
  useModelCatalogue,
  type ModelCatalogueController,
} from "./use-model-catalogue";
import {
  providerMetadataRevision,
  refreshProviders,
  useProviders,
  useProviderLoadState,
} from "./providers-store";
import { updateSettings, useSettings } from "./settings-store";
import { putConversation, useConversation } from "@/features/conversations/conversation-store";

type Outcome =
  | { kind: "ok" | "error"; text: string }
  | { kind: "unsupported"; text: string; endpoint: string }
  | null;

function verificationUnsupported(error: unknown): boolean {
  // These prefixes come from ProviderError::from_status, before any server-supplied message.
  if (!(error instanceof Error) || !("code" in error) || error.code !== "provider") return false;
  return /^(?:Model or endpoint not found|The provider rejected the request \(405\)|The provider had a server error \(501\))(?::|$)/.test(
    error.message,
  );
}

const KEY_HELP: Record<ProviderId, string> = {
  openai: "Create a key in your OpenAI dashboard.",
  anthropic: "Create a key in the Anthropic Console.",
  openrouter: "One key reaches many vendors' models. Create it in your OpenRouter account.",
  opencodego: "Use your OpenCode Go subscription key from the OpenCode console.",
  commandcode:
    "Create an API key in your Command Code account. Change the endpoint below if your plan uses a different one.",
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
            Enter its API key (in Unsloth Studio: Settings, then API), then click Save and choose a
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
          <li>Enter that client key here, then click Save and choose a model.</li>
        </ol>
      </details>
      <p className="rounded-lg bg-warning/10 p-2 text-xs text-muted-foreground">
        Each service decides whether its subscription may be used from other apps. Some restrict it,
        and an account can be limited or closed for it. Check the terms of your plan first.
      </p>
    </>
  );
}

function endpointHost(endpoint: string): string {
  try {
    return new URL(endpoint).host;
  } catch {
    return endpoint;
  }
}

function ProviderRow({
  provider,
  providers,
  value,
  open,
  onToggle,
  onChoose,
  onNeedKey,
  models,
}: {
  provider: ProviderStatus;
  providers: readonly ProviderStatus[];
  value: { provider: ProviderId | null; model: string | null };
  open: boolean;
  onToggle: () => void;
  onNeedKey: (provider: ProviderId) => void;
  models: ModelCatalogueController;
  onChoose: (provider: ProviderId, model: string) => Promise<void>;
}) {
  const [key, setKey] = useState("");
  const [reveal, setReveal] = useState(false);
  const [busy, setBusy] = useState<"test" | "save" | "remove" | null>(null);
  const [outcome, setOutcome] = useState<Outcome>(null);
  const [endpoint, setEndpoint] = useState(provider.customEndpoint ? provider.endpoint : "");
  const [seenEndpoint, setSeenEndpoint] = useState(provider.endpoint);
  if (seenEndpoint !== provider.endpoint) {
    setSeenEndpoint(provider.endpoint);
    setEndpoint(provider.customEndpoint ? provider.endpoint : "");
  }
  const accounts = provider.id === "accounts";
  const localAi = provider.id === "localai";
  const keyName = accounts || localAi ? "client key" : "API key";
  const summary = provider.customEndpoint
    ? endpointHost(provider.endpoint)
    : provider.hasKey
      ? "Ready to use"
      : "Not connected";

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

  function save(verify: boolean) {
    const credential = key.trim();
    void run(
      "save",
      async (): Promise<Outcome> => {
        if (verify) {
          try {
            await api.testProvider(provider.id, credential);
          } catch (error) {
            if (
              !provider.customEndpoint ||
              provider.id === "anthropic" ||
              !verificationUnsupported(error)
            ) {
              throw error;
            }
            return {
              kind: "unsupported",
              text: "This endpoint does not support the key check. You can save the key without verifying it.",
              endpoint: provider.endpoint,
            };
          }
        }
        await api.saveApiKey(provider.id, credential);
        setKey("");
        await refreshProviders();
        return { kind: "ok", text: "Saved to Windows Credential Manager." };
      },
      (result) => result,
    );
  }

  return (
    <section aria-label={provider.label} className="py-1">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex w-full items-center gap-3 rounded-lg px-1 py-2.5 text-left hover:text-foreground"
      >
        <span className="min-w-0 flex-1">
          <span className="flex flex-wrap items-center gap-2 text-sm font-medium">
            {provider.label}
            {provider.hasKey ? (
              <Badge tone="ready" dot>
                Key saved
              </Badge>
            ) : (
              <span className="text-xs font-normal text-muted-foreground">Not configured</span>
            )}
          </span>
          <span className="mt-0.5 block truncate text-xs text-muted-foreground">{summary}</span>
        </span>
        <ChevronDown
          className={cn(
            "size-4 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-180",
          )}
        />
      </button>

      {(open || accounts) && (
        <div hidden={!open} className="space-y-3 pb-4">
          <p className="text-xs text-muted-foreground">{KEY_HELP[provider.id]}</p>
          {accounts && <AccountsGuide />}
          {localAi && <LocalAiGuide />}

          <div className="flex gap-2">
            <div className="relative flex-1">
              <Input
                type={reveal ? "text" : "password"}
                autoComplete="off"
                spellCheck={false}
                value={key}
                disabled={busy !== null}
                onChange={(e) => {
                  setKey(e.target.value);
                  if (outcome?.kind === "unsupported") setOutcome(null);
                }}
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
                {reveal ? <EyeSlash className="size-3.5" /> : <Eye className="size-3.5" />}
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
            <Button size="sm" disabled={busy !== null || !key.trim()} onClick={() => save(true)}>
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

          {outcome &&
            (outcome.kind !== "unsupported" || outcome.endpoint === provider.endpoint) && (
              <p
                role={outcome.kind === "ok" ? "status" : "alert"}
                className={cn(
                  "text-xs",
                  outcome.kind === "error"
                    ? "text-destructive"
                    : outcome.kind === "unsupported"
                      ? "text-muted-foreground"
                      : "text-success",
                )}
              >
                {outcome.text}
              </p>
            )}

          {outcome?.kind === "unsupported" &&
            provider.customEndpoint &&
            outcome.endpoint === provider.endpoint && (
              <Button
                size="sm"
                variant="outline"
                disabled={busy !== null || !key.trim()}
                onClick={() => save(false)}
              >
                Save without verification
              </Button>
            )}

          {open && provider.hasKey && (
            <ModelPicker
              providers={providers}
              value={value}
              initialProvider={provider.id}
              trigger={
                <Button size="sm" variant="outline">
                  Choose a model
                </Button>
              }
              onChoose={onChoose}
              onNeedKey={onNeedKey}
              models={models}
            />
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
                  Save endpoint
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
        </div>
      )}
    </section>
  );
}

export function ProviderSettings() {
  const providers = useProviders();
  const load = useProviderLoadState();
  const settings = useSettings();
  const conversationId = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(conversationId);
  const [expanded, setExpanded] = useState<ProviderId | null>(null);

  useEffect(() => {
    void refreshProviders().catch(() => undefined);
  }, []);

  const provider = (conversation?.provider ?? settings.defaultProvider) as ProviderId | null;
  const model = conversation?.model ?? settings.defaultModel;
  const modelSettings = conversation?.modelSettings;
  const models = useModelCatalogue(useStore(providerMetadataRevision));
  const { catalogue, load: loadModels } = models;
  const hasKey = providers.some((p) => p.id === provider && p.hasKey);

  useEffect(() => {
    if (provider && model && hasKey) void loadModels(provider);
  }, [provider, model, hasKey, loadModels]);

  const contextWindow =
    provider && hasKey
      ? catalogue[provider]?.models.find((entry) => entry.id === model)?.contextWindow
      : null;
  const contextLabel = formatContext(contextWindow);

  async function choose(nextProvider: ProviderId, nextModel: string) {
    nextModel = nextModel.trim();
    if (!nextModel || [...nextModel].length > 200 || /\p{Cc}/u.test(nextModel)) {
      throw new Error("The model identifier must be 1–200 printable characters.");
    }
    // Both the default for new chats and the open chat follow this choice.
    if (conversationId) {
      const sameModel =
        conversation?.provider === nextProvider && conversation?.model === nextModel;
      putConversation(
        await api.setConversationModel(conversationId, nextProvider, nextModel, {
          temperature: modelSettings?.temperature ?? null,
          maxOutputTokens: modelSettings?.maxOutputTokens ?? null,
          contextWindow: sameModel ? (modelSettings?.contextWindow ?? null) : null,
          ...(sameModel && modelSettings?.nativeAudio
            ? { nativeAudio: modelSettings.nativeAudio }
            : {}),
        }),
      );
    }
    await updateSettings({ defaultProvider: nextProvider, defaultModel: nextModel });
  }

  return (
    <div className="space-y-6 pb-4">
      <SettingsGroup
        title="Chat model"
        description="The model new chats start on. Choosing one here also switches the chat you have open."
      >
        <div className="flex flex-wrap items-center justify-between gap-3 py-3.5">
          <div className="min-w-0">
            <p className="flex flex-wrap items-center gap-2 text-sm font-medium">
              <span className="truncate">{model ?? "No model chosen"}</span>
              {contextLabel && <Badge tone="accent">{contextLabel}</Badge>}
            </p>
            <p className="mt-0.5 text-xs text-muted-foreground">
              {model
                ? (providers.find((p) => p.id === provider)?.label ?? provider)
                : "Connect a provider below, then choose from its models."}
            </p>
          </div>
          <ModelPicker
            providers={providers}
            value={{ provider, model }}
            trigger={<Button size="sm">{model ? "Change model" : "Choose a model"}</Button>}
            onChoose={choose}
            onNeedKey={setExpanded}
            models={models}
          />
        </div>
      </SettingsGroup>

      <SettingsGroup
        title="Providers"
        description="Keys are stored in the Windows Credential Manager. They are never written to the database, settings or logs, and this window can only learn whether a key exists, not read it back."
      >
        {load.loading && providers.length === 0 && (
          <p role="status" className="py-3 text-sm text-muted-foreground">
            Loading providers…
          </p>
        )}
        {load.error && (
          <div role="alert" className="space-y-2 py-3 text-sm">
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
          <ProviderRow
            key={p.id}
            provider={p}
            providers={providers}
            value={{ provider, model }}
            open={expanded === p.id}
            onToggle={() => setExpanded((current) => (current === p.id ? null : p.id))}
            onChoose={choose}
            onNeedKey={setExpanded}
            models={models}
          />
        ))}
      </SettingsGroup>
    </div>
  );
}
