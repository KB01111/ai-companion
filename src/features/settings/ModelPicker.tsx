import { CheckIcon as Check } from "@phosphor-icons/react/dist/csr/Check";
import { CircleNotchIcon as Loader2 } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { ArrowClockwiseIcon as RefreshCw } from "@phosphor-icons/react/dist/csr/ArrowClockwise";
import { useMemo, useState, type ReactNode } from "react";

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

import { formatContext, useModelCatalogue } from "./use-model-catalogue";

const ALL = "all";

interface ModelPickerProps {
  providers: readonly ProviderStatus[];
  /** The model in use right now, marked in the list. */
  value: { provider: ProviderId | null; model: string | null };
  /** Open on this provider's models; null starts on every connected provider. */
  initialProvider?: ProviderId | null;
  trigger: ReactNode;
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
  onChoose,
  onNeedKey,
}: ModelPickerProps) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent
        align="end"
        className="max-h-[calc(100vh-2rem)] w-[30rem] max-w-[calc(100vw-1rem)] overflow-y-auto p-0"
        onOpenAutoFocus={(event) => event.preventDefault()}
      >
        {/* Mounted only while open, so its search text and scope start fresh every time. */}
        <PickerBody
          providers={providers}
          value={value}
          initialProvider={initialProvider}
          onChoose={async (provider, model) => {
            await onChoose(provider, model);
            setOpen(false);
          }}
          onNeedKey={(provider) => {
            setOpen(false);
            onNeedKey(provider);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

function PickerBody({
  providers,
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
  const { catalogue, refresh, retry } = useModelCatalogue(
    scopedWithKey.map((provider) => provider.id),
    true,
  );

  const total = scopedWithKey.reduce(
    (count, provider) => count + (catalogue[provider.id]?.models.length ?? 0),
    0,
  );
  const loading = scopedWithKey.some(
    (provider) => !catalogue[provider.id] || catalogue[provider.id].loading,
  );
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
            Add its key in the provider list below, then come back here.
          </p>
          <Button size="sm" onClick={() => onNeedKey((scoped[0]?.id ?? "openai") as ProviderId)}>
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
              <CommandGroup
                key={provider.id}
                heading={scopedWithKey.length === 1 ? provider.label : undefined}
              >
                {catalogue[provider.id]?.error && (
                  <div className="flex items-center justify-between gap-2 p-2 text-xs text-destructive">
                    <span>{catalogue[provider.id]?.error}</span>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-6 px-2 text-caption"
                      onClick={() => retry(provider.id)}
                    >
                      Retry
                    </Button>
                  </div>
                )}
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
          <div className="flex items-center justify-between border-t px-2 py-1">
            <span className="text-caption text-muted-foreground">
              {total} {total === 1 ? "model" : "models"}
            </span>
            <Button
              size="sm"
              variant="ghost"
              className="h-6 gap-1 px-2 text-caption"
              onClick={refresh}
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
