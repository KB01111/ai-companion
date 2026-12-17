import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { ArrowClockwiseIcon as RefreshCw } from "@phosphor-icons/react/dist/csr/ArrowClockwise";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import type { ModelInfo, ProviderId, ProviderStatus } from "@/bindings";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { PROVIDER_ORDER } from "@/features/settings/providers-store";
import { cn } from "@/lib/utils";

import { formatContext, type ModelCatalogueController } from "./use-model-catalogue";

const ALL = "all";

interface ModelPickerProps {
  providers: readonly ProviderStatus[];
  /** The model in use right now, marked in the list. */
  value: { provider: ProviderId | null; model: string | null };
  /** Open on this provider's models; null starts on every connected provider. */
  initialProvider?: ProviderId | null;
  trigger: ReactNode;
  models: ModelCatalogueController;
  onChoose: (provider: ProviderId, model: string) => Promise<void>;
  /** A provider with no key is one click from the row that fixes it. */
  onNeedKey: (provider: ProviderId) => void;
}

/**
 * The settings model picker: every connected provider's own model list, fetched when it opens,
 * searched as one list and grouped by provider. A provider without a key is a prompt to add one
 * rather than an empty group.
 */
export function ModelPicker({
  providers,
  value,
  initialProvider = null,
  trigger,
  models,
  onChoose,
  onNeedKey,
}: ModelPickerProps) {
  const [session, setSession] = useState({ open: false, id: 0 });
  const content = useRef<HTMLDivElement>(null);
  return (
    <Popover
      open={session.open}
      onOpenChange={(open) => setSession((current) => ({ open, id: current.id + Number(open) }))}
    >
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent
        align="end"
        className="max-h-[calc(100vh-2rem)] w-[30rem] max-w-[calc(100vw-1rem)] overflow-y-auto p-0"
        ref={content}
        onOpenAutoFocus={(event) => {
          const target =
            content.current?.querySelector<HTMLElement>('input[role="combobox"]') ??
            content.current?.querySelector<HTMLElement>('button[aria-pressed="true"]') ??
            content.current?.querySelector<HTMLElement>("button");
          if (target) {
            event.preventDefault();
            target.focus();
          }
        }}
      >
        {/* The key resets scope and search even if Radix is still animating a previous close. */}
        <PickerBody
          key={session.id}
          models={models}
          providers={providers}
          value={value}
          initialProvider={initialProvider}
          onChoose={async (provider, model) => {
            await onChoose(provider, model);
            setSession((current) =>
              current.id === session.id ? { ...current, open: false } : current,
            );
          }}
          onNeedKey={(provider) => {
            setSession((current) => ({ ...current, open: false }));
            onNeedKey(provider);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

function PickerBody({
  providers,
  models: { catalogue, load },
  value,
  initialProvider,
  onChoose,
  onNeedKey,
}: Omit<ModelPickerProps, "trigger">) {
  const connected = useMemo(
    () =>
      PROVIDER_ORDER.map((id) => providers.find((provider) => provider.id === id)).filter(
        (provider): provider is ProviderStatus => provider !== undefined,
      ),
    [providers],
  );
  const [scope, setScope] = useState<string>(initialProvider ?? ALL);
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string>();
  const [choosing, setChoosing] = useState(false);

  const scoped = scope === ALL ? connected : connected.filter((provider) => provider.id === scope);
  const scopedWithKey = scoped.filter((provider) => provider.hasKey);
  useEffect(() => {
    for (const provider of connected) {
      if ((scope === ALL || provider.id === scope) && provider.hasKey) {
        void load(provider.id);
      }
    }
  }, [connected, scope, load]);

  const total = scopedWithKey.reduce(
    (count, provider) => count + (catalogue[provider.id]?.models.length ?? 0),
    0,
  );
  const loading = scopedWithKey.some((provider) => catalogue[provider.id]?.loading ?? true);
  const trimmed = typed.trim();
  const known = scopedWithKey.some((provider) =>
    catalogue[provider.id]?.models.some((model) => model.id === trimmed),
  );
  // A typed id goes to the provider in use, else the first one shown: the same place a search
  // result would come from.
  const customTarget =
    scopedWithKey.find((provider) => provider.id === value.provider) ?? scopedWithKey[0];

  async function choose(provider: ProviderId, model: string) {
    if (choosing) return;
    setChoosing(true);
    setError(undefined);
    try {
      await onChoose(provider, model);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setChoosing(false);
    }
  }

  return (
    <>
      <div className="flex flex-wrap gap-1 border-b p-1.5" role="group" aria-label="Provider">
        <button
          type="button"
          aria-pressed={scope === ALL}
          className={cn(
            "h-7 rounded-md px-2 text-xs",
            scope === ALL
              ? "bg-secondary text-foreground"
              : "text-muted-foreground hover:text-foreground",
          )}
          onClick={() => setScope(ALL)}
        >
          All providers
        </button>
        {connected.map((provider) => (
          <button
            key={provider.id}
            type="button"
            aria-pressed={scope === provider.id}
            className={cn(
              "flex h-7 items-center gap-1 rounded-md px-2 text-xs",
              scope === provider.id
                ? "bg-secondary text-foreground"
                : "text-muted-foreground hover:text-foreground",
            )}
            onClick={() => setScope(provider.id)}
          >
            <span
              aria-hidden
              className={cn(
                "size-1.5 rounded-full",
                provider.hasKey ? "bg-success" : "bg-muted-foreground/40",
              )}
            />
            {provider.label}
          </button>
        ))}
      </div>

      {scoped.length === 0 ? (
        <p className="p-4 text-sm text-muted-foreground">No providers are set up yet.</p>
      ) : scopedWithKey.length === 0 ? (
        <div className="space-y-2 p-4 text-sm">
          <p className="text-muted-foreground">
            {scope === ALL
              ? "None of your providers has a key yet, so there are no models to list."
              : `${scoped[0]?.label ?? "This provider"} has no key yet, so there are no models to list.`}
          </p>
          <p className="text-xs text-muted-foreground">
            Add its key in the provider list, then come back here.
          </p>
          <Button size="sm" onClick={() => onNeedKey(scoped[0]?.id ?? "openai")}>
            Add a key
          </Button>
        </div>
      ) : (
        <Command shouldFilter>
          <CommandInput
            value={typed}
            onValueChange={setTyped}
            placeholder="Search or type a model id…"
          />
          <CommandList className="max-h-80">
            {loading && (
              <div className="flex items-center gap-2 p-3 text-xs text-muted-foreground">
                <Loader2 className="size-3.5 animate-spin" /> Loading models…
              </div>
            )}
            <CommandEmpty>No matching models.</CommandEmpty>
            {scopedWithKey.map((provider) => (
              <CommandGroup key={provider.id} heading={provider.label}>
                {catalogue[provider.id]?.models.map((model) => (
                  <ModelRow
                    key={`${provider.id}:${model.id}`}
                    provider={provider}
                    model={model}
                    current={value.provider === provider.id && value.model === model.id}
                    onSelect={() => void choose(provider.id, model.id)}
                  />
                ))}
              </CommandGroup>
            ))}
            {/* Its own group: cmdk hides a group with no matches, which would hide this option in
                exactly the case it exists for (the typed id matches nothing in the list). */}
            {trimmed && !known && (
              <CommandGroup forceMount>
                <CommandItem
                  value={`use-${trimmed}`}
                  forceMount
                  onSelect={() => {
                    const target = customTarget;
                    if (target) void choose(target.id, trimmed);
                  }}
                >
                  Use “{trimmed}”{customTarget ? ` on ${customTarget.label}` : ""}
                </CommandItem>
              </CommandGroup>
            )}
          </CommandList>
          {scopedWithKey.map(({ id, label }) => {
            const failure = catalogue[id]?.error;
            if (!failure) return null;
            return (
              <div
                key={id}
                className="flex items-center justify-between gap-2 border-t p-2 text-xs"
              >
                <span role="alert" className="text-destructive">
                  {label}: {failure}
                </span>
                <Button
                  size="sm"
                  variant="ghost"
                  className="h-6 px-2 text-caption"
                  aria-label={`Retry ${label}`}
                  onClick={() => void load(id, true)}
                >
                  Retry
                </Button>
              </div>
            );
          })}
          <div className="flex items-center justify-between border-t px-2 py-1">
            <span className="text-caption text-muted-foreground">
              {total} {total === 1 ? "model" : "models"}
            </span>
            <Button
              size="sm"
              variant="ghost"
              className="h-6 gap-1 px-2 text-caption"
              onClick={() => {
                for (const provider of scopedWithKey) void load(provider.id, true);
              }}
            >
              <RefreshCw className="size-3" /> Refresh
            </Button>
          </div>
        </Command>
      )}

      {error && (
        <p role="alert" className="border-t p-2 text-xs text-destructive">
          {error}
        </p>
      )}
    </>
  );
}

function ModelRow({
  provider,
  model,
  current,
  onSelect,
}: {
  provider: ProviderStatus;
  model: ModelInfo;
  current: boolean;
  onSelect: () => void;
}) {
  const context = formatContext(model.contextWindow);
  const named = model.name ?? model.id;
  return (
    <CommandItem
      // Provider and name are searchable too, so "anthropic" narrows to its models and duplicate
      // ids across providers stay distinct rows for the keyboard.
      value={`${provider.label} ${named} ${model.id}`}
      className="items-start"
      onSelect={onSelect}
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="break-words leading-snug">{named}</span>
        {named !== model.id && (
          <span className="break-all font-mono text-caption leading-snug text-muted-foreground group-data-[selected=true]/command-item:text-accent-foreground">
            {model.id}
          </span>
        )}
      </span>
      {context && <Badge tone="accent">{context}</Badge>}
      {current && <Check className="size-3.5 shrink-0" aria-label="In use" />}
    </CommandItem>
  );
}
