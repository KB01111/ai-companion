import { useEffect, useState, type FormEvent } from "react";
import { BooksIcon as Books } from "@phosphor-icons/react/dist/csr/Books";
import { CircleNotchIcon as Loader } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { FileTextIcon as FileText } from "@phosphor-icons/react/dist/csr/FileText";
import { NoteIcon as Note } from "@phosphor-icons/react/dist/csr/Note";
import { TrashIcon as Trash } from "@phosphor-icons/react/dist/csr/Trash";

import { Badge } from "@/components/ui/badge";
import type { KnowledgeHit, KnowledgeSetup, KnowledgeState, ProviderId } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { notify } from "@/features/notices/notice-store";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { Segmented } from "./Segmented";
import { SettingsGroup } from "./SettingsGroup";
import { updateSettings, useSettings } from "./settings-store";

const PROVIDER_LABEL: Record<ProviderId, string> = {
  openai: "OpenAI",
  anthropic: "Anthropic",
  openrouter: "OpenRouter",
  opencodego: "OpenCode Go",
  commandcode: "Command Code",
  accounts: "Accounts",
  localai: "Local AI",
};

const PRESETS = [
  {
    value: "small",
    label: "OpenAI small",
    hint: "Fast, 1536 dimensions",
    setup: { provider: "openai", model: "text-embedding-3-small", dimension: 1536 },
  },
  {
    value: "large",
    label: "OpenAI large",
    hint: "Sharper, 3072 dimensions",
    setup: { provider: "openai", model: "text-embedding-3-large", dimension: 3072 },
  },
  { value: "custom", label: "Local or custom", hint: "Your own model", setup: null },
] as const satisfies readonly {
  value: string;
  label: string;
  hint: string;
  setup: KnowledgeSetup | null;
}[];
type Preset = (typeof PRESETS)[number]["value"];

/** What is in flight: one action at a time, so two writes can never race each other. */
type Busy = "setup" | "file" | "note" | "search" | `remove:${string}` | null;

function size(bytes: number): string {
  return bytes < 1000 ? `${bytes} B` : `${(bytes / 1000).toFixed(bytes < 10_000 ? 1 : 0)} KB`;
}
function count(n: number, one: string): string {
  return `${n} ${one}${n === 1 ? "" : "s"}`;
}

function Status({ state, enabled }: { state: KnowledgeState | null; enabled: boolean }) {
  const [tone, text] = !state
    ? (["off", "Loading"] as const)
    : !state.embedding
      ? (["warn", "Needs a model"] as const)
      : state.documents.length === 0
        ? (["off", "Empty"] as const)
        : enabled
          ? (["ready", "In use"] as const)
          : (["off", "Off"] as const);
  return (
    <Badge as="p" role="status" dot tone={tone}>
      {text}
    </Badge>
  );
}

function Setup({ busy, onSubmit }: { busy: Busy; onSubmit: (setup: KnowledgeSetup) => void }) {
  const [preset, setPreset] = useState<Preset>("small");
  const [provider, setProvider] = useState<ProviderId>("openai");
  const [model, setModel] = useState("");
  const [dimension, setDimension] = useState("768");
  const chosen = PRESETS.find((item) => item.value === preset)!.setup;
  const dimensions = Number(dimension);
  const custom: KnowledgeSetup | null =
    model.trim() && Number.isInteger(dimensions) && dimensions >= 1 && dimensions <= 65536
      ? { provider, model: model.trim(), dimension: dimensions }
      : null;
  const setup = chosen ?? custom;
  return (
    <SettingsGroup
      title="Embedding model"
      description="Turns text into vectors so passages can be found by meaning. Pick once: it cannot change later for this data profile."
    >
      <form
        className="space-y-3 py-3"
        onSubmit={(event: FormEvent) => {
          event.preventDefault();
          if (setup) onSubmit(setup);
        }}
      >
        <Segmented label="Embedding model" options={PRESETS} value={preset} onChange={setPreset} />
        {preset === "custom" ? (
          <div className="animate-fade space-y-3">
            <Segmented
              label="Provider"
              className="max-w-xs"
              options={[
                { value: "openai", label: "OpenAI-compatible" },
                { value: "openrouter", label: "OpenRouter" },
              ]}
              value={provider}
              onChange={setProvider}
            />
            <div className="flex gap-2">
              <Input
                aria-label="Model name"
                placeholder="Model name, for example nomic-embed-text"
                spellCheck={false}
                autoComplete="off"
                value={model}
                onChange={(event) => setModel(event.target.value)}
                className="h-8 flex-1 font-mono text-xs"
              />
              <Input
                aria-label="Dimension"
                inputMode="numeric"
                value={dimension}
                onChange={(event) =>
                  setDimension(event.target.value.replace(/\D/g, "").slice(0, 5))
                }
                className="h-8 w-20 font-mono text-xs"
              />
            </div>
            <p className="px-1 text-xs text-muted-foreground">
              To keep everything on this device, run an OpenAI-compatible server such as Ollama or
              LM Studio, set its address as the OpenAI endpoint under Providers, and save any
              placeholder key. The dimension must match what the model returns.
            </p>
          </div>
        ) : (
          <p className="animate-fade px-1 text-xs text-muted-foreground">
            Uses your saved OpenAI key. The text of each document you add, and each search, is sent
            to OpenAI to be embedded.
          </p>
        )}
        <div className="flex items-center gap-3">
          <Button type="submit" size="sm" disabled={busy !== null || !setup}>
            {busy === "setup" && <Loader className="animate-spin" />} Check and save
          </Button>
          <span className="text-xs text-muted-foreground">
            One test request confirms the key, model and dimension first.
          </span>
        </div>
      </form>
    </SettingsGroup>
  );
}

function Model({ state }: { state: KnowledgeState }) {
  const embedding = state.embedding!;
  return (
    <SettingsGroup title="Embedding model">
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5 py-3 text-xs">
        <dt className="text-muted-foreground">Model</dt>
        <dd className="truncate font-mono">{embedding.model}</dd>
        <dt className="text-muted-foreground">Provider</dt>
        <dd>
          {PROVIDER_LABEL[embedding.provider]} · {embedding.dimension} dimensions
        </dd>
        <dt className="text-muted-foreground">Text goes</dt>
        <dd>
          {embedding.local
            ? "Nowhere: it is embedded by the server on this device."
            : `To ${PROVIDER_LABEL[embedding.provider]} to be embedded. The index and search stay on this device.`}
        </dd>
        {state.remoteSync && (
          <>
            <dt className="text-muted-foreground">Sync</dt>
            <dd>Passages are also sent to your Qdrant collection.</dd>
          </>
        )}
      </dl>
    </SettingsGroup>
  );
}

export function KnowledgeSettings() {
  const settings = useSettings();
  const [state, setState] = useState<KnowledgeState | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState("");
  const [writing, setWriting] = useState(false);
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<KnowledgeHit[] | null>(null);

  useEffect(() => {
    let current = true;
    api.knowledgeState().then(
      (loaded) => current && setState(loaded),
      (reason: unknown) => current && setError(errorMessage(reason)),
    );
    return () => {
      current = false;
    };
  }, []);

  /** Run one action; a returned state replaces the page's, a failure is shown in place. */
  async function run(key: NonNullable<Busy>, action: () => Promise<KnowledgeState | null | void>) {
    setBusy(key);
    setError("");
    try {
      const next = await action();
      if (next) {
        setState(next);
        setHits(null);
      }
      return true;
    } catch (reason) {
      setError(errorMessage(reason));
      return false;
    } finally {
      setBusy(null);
    }
  }
  const change = (patch: Parameters<typeof updateSettings>[0]) =>
    void updateSettings(patch).catch((reason: unknown) => notify("error", errorMessage(reason)));

  const ready = state?.embedding != null;
  const documents = state?.documents ?? [];
  return (
    <div className="stagger space-y-6 pb-4">
      <section aria-label="Knowledge base" className="prime-hero">
        <div className="flex items-center gap-4">
          <span
            aria-hidden
            className="grid size-12 shrink-0 place-items-center rounded-xl border bg-background/70 settings-heading-icon"
          >
            <Books className="size-6" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h3 className="text-base font-semibold tracking-tight">Knowledge base</h3>
              <Status state={state} enabled={settings.knowledgeBaseEnabled} />
            </div>
            <p className="mt-0.5 text-xs text-muted-foreground">
              {state
                ? `${count(documents.length, "document")} · ${count(state.passages, "passage")} indexed on this device`
                : "A local vector index of your own notes and documents."}
            </p>
          </div>
        </div>
        <div className="mt-3 border-t pt-1">
          <Field
            id="knowledge-enabled"
            label="Use in Personal chats"
            hint="Prime can search your documents when a question may be answered by them, and names the ones it used. Coding and temporary chats never see them."
            control={
              <Switch
                id="knowledge-enabled"
                checked={settings.knowledgeBaseEnabled}
                onCheckedChange={(value) => change({ knowledgeBaseEnabled: value })}
              />
            }
          />
        </div>
      </section>

      {error && (
        <p role="alert" className="px-1 text-xs text-destructive">
          {error}
        </p>
      )}

      {state?.needsEmbeddingModel ? (
        <SettingsGroup title="Embedding model">
          <p className="py-3 text-xs text-muted-foreground">
            This data profile's vector store was set up without an embedding model, so documents
            cannot be indexed here.
          </p>
        </SettingsGroup>
      ) : ready ? (
        <Model state={state} />
      ) : (
        state && (
          <Setup
            busy={busy}
            onSubmit={(setup) => void run("setup", () => api.knowledgeConfigure(setup))}
          />
        )
      )}

      <SettingsGroup
        title="Documents"
        description="Text, source, Word, Excel and PDF files, or notes you write here. Each is split into passages of a few paragraphs."
        aside={
          <div className="flex gap-1.5">
            <Button
              variant="outline"
              size="sm"
              className="h-7 px-2.5 text-xs"
              disabled={!ready || busy !== null}
              onClick={() => void run("file", api.knowledgeAddFile)}
            >
              {busy === "file" && <Loader className="animate-spin" />} Add file…
            </Button>
            <Button
              variant="outline"
              size="sm"
              className="h-7 px-2.5 text-xs"
              disabled={!ready || busy !== null || writing}
              onClick={() => setWriting(true)}
            >
              Write a note
            </Button>
          </div>
        }
      >
        {writing && (
          <form
            aria-label="New note"
            className="animate-fade space-y-2 py-3"
            onSubmit={(event: FormEvent) => {
              event.preventDefault();
              void run("note", () => api.knowledgeAddNote(title, text)).then((saved) => {
                if (!saved) return;
                setWriting(false);
                setTitle("");
                setText("");
              });
            }}
          >
            <label className="block space-y-1 text-xs font-medium">
              <span>Note title</span>
              <Input
                placeholder="For example: brewing notes"
                autoFocus
                maxLength={200}
                value={title}
                onChange={(event) => setTitle(event.target.value)}
                className="h-8 text-sm"
              />
            </label>
            <label className="block space-y-1 text-xs font-medium">
              <span>Note text</span>
              <Textarea
                placeholder="What should your assistant know?"
                value={text}
                onChange={(event) => setText(event.target.value)}
                className="max-h-64 min-h-24 text-sm"
              />
            </label>
            <div className="flex gap-2">
              <Button
                type="submit"
                size="sm"
                disabled={busy !== null || !title.trim() || !text.trim()}
              >
                {busy === "note" && <Loader className="animate-spin" />} Add to knowledge base
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={busy === "note"}
                onClick={() => setWriting(false)}
              >
                Cancel
              </Button>
            </div>
          </form>
        )}
        {documents.length === 0 && !writing ? (
          <p className="py-6 text-center text-xs text-muted-foreground">
            {ready
              ? "Nothing here yet. Add a file or write a note to get started."
              : "Choose an embedding model above, then add your first document."}
          </p>
        ) : (
          documents.length > 0 && (
            <ul aria-label="Indexed documents" className="divide-y">
              {documents.map((document) => {
                const Icon = document.origin === "note" ? Note : FileText;
                return (
                  <li key={document.id} className="flex items-center gap-3 py-2.5">
                    <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-sm">{document.title}</p>
                      <p className="text-caption text-muted-foreground tabular-nums">
                        {count(document.passages, "passage")} · {size(document.bytes)} ·{" "}
                        {new Date(document.createdAt).toLocaleDateString()}
                      </p>
                    </div>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="size-8 text-muted-foreground hover:text-destructive"
                      aria-label={`Remove ${document.title}`}
                      disabled={busy !== null}
                      onClick={() =>
                        void run(`remove:${document.id}`, () => api.knowledgeRemove(document.id))
                      }
                    >
                      {busy === `remove:${document.id}` ? (
                        <Loader className="animate-spin" />
                      ) : (
                        <Trash />
                      )}
                    </Button>
                  </li>
                );
              })}
            </ul>
          )
        )}
      </SettingsGroup>

      <SettingsGroup title="Retrieval">
        <Field
          id="knowledge-results"
          label="Passages per search"
          hint="More passages give Prime more to work with and use more of the model's context."
        >
          <select
            id="knowledge-results"
            className="settings-select max-w-36"
            value={settings.knowledgeBaseResults}
            onChange={(event) => change({ knowledgeBaseResults: Number(event.target.value) })}
          >
            {Array.from({ length: 10 }, (_, index) => index + 1).map((count) => (
              <option key={count} value={count}>
                {count} {count === 1 ? "passage" : "passages"}
              </option>
            ))}
          </select>
        </Field>
        <Field
          id="knowledge-query"
          label="Try a search"
          hint="See exactly what Prime would get back for a question."
        >
          <form
            className="flex gap-2"
            onSubmit={(event: FormEvent) => {
              event.preventDefault();
              void run("search", async () => setHits(await api.knowledgeSearch(query)));
            }}
          >
            <Input
              id="knowledge-query"
              placeholder="Ask something your documents answer"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              className="h-8 flex-1 text-sm"
            />
            <Button
              type="submit"
              variant="outline"
              size="sm"
              disabled={busy !== null || !query.trim() || documents.length === 0}
            >
              {busy === "search" && <Loader className="animate-spin" />} Search
            </Button>
          </form>
          {hits && (
            <ol aria-label="Search results" className="animate-fade space-y-2 pt-1">
              {hits.length === 0 && (
                <li className="text-xs text-muted-foreground">No passage matched.</li>
              )}
              {hits.map((hit) => (
                <li
                  key={`${hit.documentId}:${hit.passage}`}
                  className="rounded-lg border bg-background/60 px-3 py-2"
                >
                  <div className="flex items-baseline justify-between gap-3 text-caption">
                    <span className="truncate font-medium">
                      {hit.title} · passage {hit.passage}
                    </span>
                    <span className="shrink-0 text-muted-foreground tabular-nums">
                      {Math.round(Math.max(hit.score ?? 0, 0) * 100)}% match
                    </span>
                  </div>
                  <p className="mt-1 line-clamp-4 text-xs whitespace-pre-wrap text-muted-foreground">
                    {hit.text}
                  </p>
                </li>
              ))}
            </ol>
          )}
        </Field>
      </SettingsGroup>
    </div>
  );
}
