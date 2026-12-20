import { useAuiState } from "@assistant-ui/react";
import { CaretDownIcon as ChevronDown } from "@phosphor-icons/react/dist/csr/CaretDown";
import { useAui } from "@assistant-ui/react";
import { CpuIcon as Cpu } from "@phosphor-icons/react/dist/csr/Cpu";
import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { ArrowClockwiseIcon as RefreshCw } from "@phosphor-icons/react/dist/csr/ArrowClockwise";
import { SlidersHorizontalIcon as SlidersHorizontal } from "@phosphor-icons/react/dist/csr/SlidersHorizontal";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { ModelInfo, ModelSettings, ProviderId } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { DURATION, EASE_OUT } from "@/components/motion/springs";
import { putConversation, useConversation } from "@/features/conversations/conversation-store";
import { windowRole } from "@/features/window-controls/window-role";
import { openSettings } from "@/features/window-controls/window-state";
import { loadSettings, useSettings } from "@/features/settings/settings-store";
import {
  PROVIDER_ORDER,
  providerMetadataRevision,
  providerLabel,
  refreshProviders,
  useProviders,
} from "@/features/settings/providers-store";
import { useStore } from "@/lib/store";
import { resolveThreadOwner } from "@/runtime/thread-owner";
import { api, errorMessage } from "@/lib/tauri";
import { cn } from "@/lib/utils";

import { modelPickerOpenStore as openStore } from "./picker-state";
import { modelDisplayName } from "./model-name";

interface LoadedModels {
  provider: ProviderId;
  models: ModelInfo[];
  error?: string;
}

/**
 * A provider's model list. "Loading" is derived (nothing has arrived for this provider yet) rather
 * than stored, so no state is set while the effect starts. Nothing is requested without a key.
 */
function useModels(provider: ProviderId, enabled: boolean) {
  const revision = useStore(providerMetadataRevision);
  const [loaded, setLoaded] = useState<LoadedModels | null>(null);
  const [refreshingProvider, setRefreshingProvider] = useState<ProviderId | null>(null);

  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    api.listModels(provider, false).then(
      (models) => {
        if (!cancelled) setLoaded({ provider, models });
      },
      (error: unknown) => {
        if (!cancelled) setLoaded({ provider, models: [], error: errorMessage(error) });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [provider, enabled, revision]);

  const refreshSeq = useRef(0);
  const activeProvider = useRef(provider);
  useEffect(() => {
    activeProvider.current = provider;
  }, [provider]);

  const refresh = useCallback(async () => {
    const target = provider;
    const seq = ++refreshSeq.current;
    setRefreshingProvider(target);
    try {
      const models = await api.listModels(target, true);
      if (activeProvider.current === target && refreshSeq.current === seq) {
        setLoaded({ provider: target, models });
      }
    } catch (error) {
      if (activeProvider.current === target && refreshSeq.current === seq) {
        setLoaded({ provider: target, models: [], error: errorMessage(error) });
      }
    } finally {
      if (refreshSeq.current === seq) {
        setRefreshingProvider((prev) => (prev === target ? null : prev));
      }
    }
  }, [provider]);

  const current = loaded?.provider === provider ? loaded : null;
  return {
    models: current?.models ?? [],
    loading: enabled && (refreshingProvider === provider || current === null),
    error: current?.error,
    refresh,
  };
}

export function ModelSelector() {
  const conversationId = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(conversationId);
  const settings = useSettings();
  const open = useStore(openStore);
  const reduceMotion = useReducedMotion();

  const provider = (conversation?.provider ?? settings.defaultProvider) as ProviderId | null;
  const model = conversation?.model ?? settings.defaultModel;
  const label = model ? `${model}` : "Choose a model";

  // Pi brings its own model and sign-in, so there is nothing to choose here.
  if (settings.agentEngine === "pi") {
    return (
      <span
        className="no-drag text-muted-foreground inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-xs"
        title="Pi uses the model set in your own Pi configuration"
      >
        <Cpu className="size-3.5 shrink-0" />
        Pi · your own model
      </span>
    );
  }

  const shown = model ? modelDisplayName(model) : windowRole() === "companion" ? "Model" : label;
  const trigger = (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      className="model-picker group/model-trigger no-drag h-7 max-w-[min(20rem,50vw)] gap-1 rounded-full px-2.5 text-xs font-medium text-muted-foreground hover:text-foreground"
      aria-label={`Model: ${label}. Change model`}
      title={provider ? `${label} · ${providerLabel(provider)}` : label}
    >
      {/* The name rolls over when the model changes, as in skecher-ui's AI Chat Box. */}
      <span className="relative grid min-w-0 overflow-hidden">
        <AnimatePresence initial={false} mode="popLayout">
          <motion.span
            key={shown}
            className="min-w-0 truncate"
            initial={reduceMotion ? false : { opacity: 0, y: 8, filter: "blur(3px)" }}
            animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
            exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -8, filter: "blur(3px)" }}
            transition={{ duration: reduceMotion ? 0 : DURATION.base, ease: EASE_OUT }}
          >
            {shown}
          </motion.span>
        </AnimatePresence>
      </span>
      <ChevronDown className="size-3 shrink-0 opacity-60 transition-transform duration-200 group-data-[state=open]/model-trigger:rotate-180 motion-reduce:transition-none" />
    </Button>
  );

  return (
    <Popover open={open} onOpenChange={(v) => openStore.set(v)}>
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        className="max-h-[calc(100vh-2rem)] w-[34rem] max-w-[calc(100vw-1rem)] overflow-y-auto p-0"
        onOpenAutoFocus={(e) => e.preventDefault()}
      >
        {/* Mounted only while open, so its search text, tab and error start fresh every time. */}
        <PickerBody conversationId={conversationId} provider={provider} />
      </PopoverContent>
    </Popover>
  );
}

function PickerBody({
  conversationId,
  provider,
}: {
  conversationId: string | undefined;
  provider: ProviderId | null;
}) {
  const aui = useAui();
  const hasMessages = useAuiState((s) => s.thread.messages.length > 0);
  const conversation = useConversation(conversationId);
  const providers = useProviders();

  const [browsing, setBrowsing] = useState<ProviderId>(provider ?? "openai");
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string>();

  const choosing = useRef(false);

  useEffect(() => {
    void refreshProviders().catch(() => undefined);
  }, []);

  const status = providers.find((p) => p.id === browsing);
  const {
    models,
    loading,
    error: listError,
    refresh,
  } = useModels(browsing, Boolean(status?.hasKey));
  const modelSettings = conversation?.modelSettings;

  const choose = useCallback(
    async (nextProvider: ProviderId, nextModel: string) => {
      if (choosing.current) return;
      choosing.current = true;
      setError(undefined);
      try {
        const owner = await resolveThreadOwner(aui, conversationId);
        const updated = await api.setConversationModel(owner, nextProvider, nextModel, {
          temperature: modelSettings?.temperature ?? null,
          maxOutputTokens: modelSettings?.maxOutputTokens ?? null,
          contextWindow:
            conversation?.provider === nextProvider && conversation?.model === nextModel
              ? (modelSettings?.contextWindow ?? null)
              : null,
          ...(conversation?.provider === nextProvider &&
          conversation?.model === nextModel &&
          modelSettings?.nativeAudio
            ? { nativeAudio: modelSettings.nativeAudio }
            : {}),
        });
        putConversation(updated);
        await loadSettings(); // the backend remembers the choice for new conversations
        openStore.set(false);
      } catch (e) {
        setError(errorMessage(e));
      } finally {
        choosing.current = false;
      }
    },
    [aui, conversationId, conversation, modelSettings],
  );

  const trimmed = typed.trim();
  const known = useMemo(() => models.some((m) => m.id === trimmed), [models, trimmed]);

  return (
    <>
      <div className="flex flex-wrap gap-1 border-b p-1.5" role="tablist" aria-label="Provider">
        {PROVIDER_ORDER.map((id) => {
          const p = providers.find((x) => x.id === id);
          return (
            <Button
              key={id}
              role="tab"
              aria-selected={browsing === id}
              size="sm"
              variant={browsing === id ? "secondary" : "ghost"}
              className="h-7 gap-1.5 px-2.5 text-xs"
              onClick={() => setBrowsing(id)}
            >
              <span className="truncate">{p?.label ?? id}</span>
              <span
                className={cn(
                  "size-1.5 shrink-0 rounded-full",
                  p?.hasKey ? "bg-success" : "bg-muted-foreground/40",
                )}
                aria-label={p?.hasKey ? "key saved" : "no key"}
              />
            </Button>
          );
        })}
      </div>

      {!status?.hasKey ? (
        <div className="space-y-2 p-4 text-sm">
          <p className="text-muted-foreground">
            {browsing === "accounts"
              ? "Use your own ChatGPT, Claude, Grok or Meta AI sign-in through CLIProxyAPI. Connect it in Settings to see its models."
              : browsing === "localai"
                ? "Run an open model on this PC, with no account and nothing sent anywhere. Set it up in Settings to see its models."
                : `Add an API key for ${providerLabel(browsing)} to use its models.`}
          </p>
          <Button
            size="sm"
            onClick={() => {
              openStore.set(false);
              openSettings("providers");
            }}
          >
            <KeyRound />{" "}
            {browsing === "accounts"
              ? "Connect accounts"
              : browsing === "localai"
                ? "Set up local AI"
                : "Add API key"}
          </Button>
        </div>
      ) : (
        <Command shouldFilter>
          <CommandInput
            value={typed}
            onValueChange={setTyped}
            placeholder="Search or type a model id…"
          />
          <CommandList className="max-h-72">
            {loading && (
              <div className="flex items-center gap-2 p-3 text-xs text-muted-foreground">
                <Loader2 className="size-3.5 animate-spin" /> Loading models…
              </div>
            )}
            {listError && <div className="p-3 text-xs text-destructive">{listError}</div>}
            <CommandEmpty>No matching models.</CommandEmpty>
            <CommandGroup>
              {models.map((m) => (
                <CommandItem
                  key={m.id}
                  value={m.id}
                  className="items-start"
                  onSelect={() => void choose(browsing, m.id)}
                >
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="break-words leading-snug">{m.name ?? m.id}</span>
                    {m.name && m.name !== m.id && (
                      <span className="break-all font-mono text-caption leading-snug text-muted-foreground group-data-[selected=true]/command-item:text-accent-foreground">
                        {m.id}
                      </span>
                    )}
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
            {/* Its own group: cmdk hides a group with no matches, which would hide this option in
                exactly the case it exists for (the typed id matches nothing in the list). */}
            {trimmed && !known && (
              <CommandGroup forceMount>
                <CommandItem
                  value={`use-${trimmed}`}
                  forceMount
                  onSelect={() => void choose(browsing, trimmed)}
                >
                  Use “{trimmed}”
                </CommandItem>
              </CommandGroup>
            )}
          </CommandList>
          <div className="flex items-center justify-between border-t px-2 py-1">
            <span className="text-caption text-muted-foreground">{models.length} models</span>
            <Button
              size="sm"
              variant="ghost"
              className="h-6 gap-1 px-2 text-caption"
              onClick={() => void refresh()}
            >
              <RefreshCw className="size-3" /> Refresh
            </Button>
          </div>
        </Command>
      )}

      {conversation && <ParameterEditor conversationId={conversation.id} />}

      {error && (
        <p role="alert" className="border-t p-2 text-xs text-destructive">
          {error}
        </p>
      )}
      {hasMessages && provider && browsing !== provider && (
        <p className="border-t bg-warning/10 p-2 text-caption text-muted-foreground">
          This conversation already has messages. Picking a model here sends the <em>next</em>{" "}
          message to {providerLabel(browsing)}; earlier replies stay marked with the model that
          wrote them.
        </p>
      )}
    </>
  );
}

/** Per-conversation sampling settings. Unset means "the provider's default". */
function ParameterEditor({ conversationId }: { conversationId: string }) {
  const conversation = useConversation(conversationId);
  const [expanded, setExpanded] = useState(false);
  const provider = conversation?.provider as ProviderId | null | undefined;
  const model = conversation?.model;
  const temperature = conversation?.modelSettings.temperature ?? null;
  const maxTokens = conversation?.modelSettings.maxOutputTokens ?? null;
  const contextWindow = conversation?.modelSettings.contextWindow ?? null;
  const nativeAudio = conversation?.modelSettings.nativeAudio;
  const providerInfo = useProviders().find((p) => p.id === provider);
  const [error, setError] = useState<string>();

  const save = useCallback(
    async (next: Partial<ModelSettings>) => {
      if (!provider || !model) return;
      try {
        putConversation(
          await api.setConversationModel(conversationId, provider, model, {
            temperature,
            maxOutputTokens: maxTokens,
            contextWindow,
            ...(nativeAudio ? { nativeAudio } : {}),
            ...next,
          }),
        );
        setError(undefined);
      } catch (e) {
        setError(errorMessage(e));
      }
    },
    [conversationId, provider, model, temperature, maxTokens, contextWindow, nativeAudio],
  );

  if (!provider || !model) return null;
  return (
    <div className="border-t">
      <button
        type="button"
        className="flex w-full items-center gap-2 px-3 py-2 text-xs text-muted-foreground hover:text-foreground"
        aria-expanded={expanded}
        onClick={() => setExpanded((v) => !v)}
      >
        <SlidersHorizontal className="size-3.5" /> Parameters
        <ChevronDown
          className={cn("ml-auto size-3 transition-transform", expanded && "rotate-180")}
        />
      </button>
      {expanded && (
        <div className="space-y-3 px-3 pb-3 text-xs">
          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <label htmlFor="temp-default">Temperature</label>
              <span className="flex items-center gap-2 text-muted-foreground">
                {temperature === null ? "default" : temperature.toFixed(1)}
                <Switch
                  id="temp-default"
                  checked={temperature !== null}
                  onCheckedChange={(on) =>
                    void save({ temperature: on ? 1 : null, maxOutputTokens: maxTokens })
                  }
                  aria-label="Override the model's default temperature"
                />
              </span>
            </div>
            <Slider
              min={0}
              max={2}
              step={0.1}
              disabled={temperature === null}
              value={[temperature ?? 1]}
              onValueCommit={([v]) =>
                void save({ temperature: v ?? 1, maxOutputTokens: maxTokens })
              }
              aria-label="Temperature"
            />
            <p className="text-caption text-muted-foreground">
              Some reasoning models reject a custom temperature.
            </p>
          </div>
          <div className="space-y-1.5">
            <label htmlFor="max-tokens">Max output tokens</label>
            <Input
              key={`max-tokens:${conversationId}:${maxTokens ?? ""}`}
              id="max-tokens"
              type="number"
              min={1}
              max={200000}
              placeholder="1024"
              className="h-8 text-xs"
              defaultValue={maxTokens ?? ""}
              onBlur={(e) => {
                const v = e.target.value.trim();
                if (!v) {
                  void save({ temperature, maxOutputTokens: null });
                  return;
                }
                const parsed = Number(v);
                if (!Number.isFinite(parsed) || parsed < 1) {
                  setError("Max output tokens must be a positive number.");
                  return;
                }
                void save({
                  temperature,
                  maxOutputTokens: Math.min(200000, Math.max(1, Math.floor(parsed))),
                });
              }}
            />
          </div>
          <div className="space-y-1.5">
            <label htmlFor="context-window">Context window tokens</label>
            <Input
              key={`context-window:${conversationId}:${contextWindow ?? ""}`}
              id="context-window"
              type="number"
              min={256}
              max={10000000}
              placeholder="Provider metadata or 4096 fallback"
              className="h-8 text-xs"
              defaultValue={contextWindow ?? ""}
              onBlur={(e) => {
                const value = e.target.value.trim();
                if (!value) {
                  void save({ contextWindow: null });
                  return;
                }
                const parsed = Number(value);
                if (!Number.isFinite(parsed) || parsed < 256) {
                  setError("Context window must be at least 256 tokens.");
                  return;
                }
                void save({ contextWindow: Math.min(10000000, Math.floor(parsed)) });
              }}
            />
            <p className="text-caption text-muted-foreground">
              Use the model's supported limit. Older complete turns may be omitted; saved history
              stays intact.
            </p>
          </div>
          {error && (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          )}
          {provider === "openai" && providerInfo?.customEndpoint && (
            <div className="space-y-1.5">
              <p className="text-muted-foreground">
                Declare only if this exact endpoint and model support OpenAI Chat Completions
                WAV/MP3 input at no more than 10 input audio tokens per second. The declaration is
                bound to this endpoint and model; changes require a new declaration. Otherwise use
                Transcribe with OpenAI on the attachment.
              </p>
              <Button
                variant="outline"
                size="sm"
                onClick={() => {
                  void api
                    .editContext(conversationId, { type: "declareNativeAudio", enabled: true })
                    .then(() => api.getConversation(conversationId))
                    .then(putConversation)
                    .catch((e) => setError(errorMessage(e)));
                }}
              >
                Declare compatible native audio
              </Button>
              {nativeAudio && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    void api
                      .editContext(conversationId, { type: "declareNativeAudio", enabled: false })
                      .then(() => api.getConversation(conversationId))
                      .then(putConversation)
                      .catch((e) => setError(errorMessage(e)));
                  }}
                >
                  Remove audio declaration
                </Button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
