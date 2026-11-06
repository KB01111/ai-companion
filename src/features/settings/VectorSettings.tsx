import { useAui } from "@assistant-ui/react";
import { useEffect, useState } from "react";
import type { ProviderId, SearchHit, SyncStatus, VectorConfig } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { closeSettings } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";

/** A profile-wide library. Notes enter a chat only when the user selects a result. */
export function VectorSettings() {
  const aui = useAui();
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [provider, setProvider] = useState<ProviderId>("openai");
  const [model, setModel] = useState("text-embedding-3-small");
  const [dimension, setDimension] = useState(1536);
  const [endpoint, setEndpoint] = useState("");
  const [collection, setCollection] = useState("");
  const [key, setKey] = useState("");
  const [consent, setConsent] = useState(false);
  const [source, setSource] = useState("");
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [failed, setFailed] = useState(false);

  function applyStatus(next: SyncStatus) {
    setStatus(next);
    if (next.config) {
      setProvider(next.config.embedding?.provider ?? "openai");
      setModel(next.config.embedding?.model ?? "");
      setDimension(next.config.dimension);
      setEndpoint(next.config.remote?.endpoint ?? "");
      setCollection(next.config.remote?.collection ?? "");
    }
  }
  useEffect(() => {
    let disposed = false;
    void api
      .vectorSyncStatus()
      .then((next) => {
        if (!disposed) applyStatus(next);
      })
      .catch((error: unknown) => {
        if (!disposed) {
          setFailed(true);
          setMessage(errorMessage(error));
        }
      });
    return () => {
      disposed = true;
    };
  }, []);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setMessage("");
    setFailed(false);
    try {
      await action();
    } catch (error) {
      setFailed(true);
      setMessage(errorMessage(error));
    } finally {
      setBusy(false);
    }
  }
  const remoteSelected = Boolean(endpoint.trim() || collection.trim());
  const configurable = !status?.configured;
  const textSearch = Boolean(status?.config?.embedding);

  return (
    <section aria-label="Saved notes" className="space-y-4 border-t py-5 text-sm">
      <div className="space-y-1">
        <h3 className="font-medium">Saved notes</h3>
        <p className="text-xs text-muted-foreground">
          Search notes by meaning, then choose what to add to your current draft. This library is
          shared across your profile. Chats, project knowledge, and approved memories are not
          imported automatically.
        </p>
      </div>
      {status && (
        <fieldset disabled={busy} className="space-y-3">
          <legend className="sr-only">Saved note configuration</legend>
          {configurable ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-1">
                <Label htmlFor="vector-provider">Embedding provider</Label>
                <select
                  id="vector-provider"
                  className="h-9 w-full rounded-md border bg-background px-2 text-sm"
                  value={provider}
                  onChange={(e) => setProvider(e.target.value as ProviderId)}
                >
                  <option value="openai">OpenAI / local compatible server</option>
                  <option value="openrouter">OpenRouter</option>
                </select>
              </div>
              <div className="space-y-1">
                <Label htmlFor="vector-model">Embedding model</Label>
                <Input id="vector-model" value={model} onChange={(e) => setModel(e.target.value)} />
              </div>
              <div className="space-y-1">
                <Label htmlFor="vector-dimension">Vector dimensions</Label>
                <Input
                  id="vector-dimension"
                  type="number"
                  min={1}
                  max={65536}
                  value={dimension}
                  onChange={(e) => setDimension(Number(e.target.value))}
                />
              </div>
              <p className="self-center text-xs text-muted-foreground">
                Uses the endpoint and key in Providers. Model and dimensions are fixed after setup.
              </p>
            </div>
          ) : (
            <p className="text-xs text-muted-foreground">
              {status.config?.embedding ? `${provider} · ${model}` : "Precomputed vectors only"} ·{" "}
              {dimension} dimensions
            </p>
          )}
          <details className="space-y-3">
            <summary className="cursor-pointer text-xs font-medium">Optional cloud sync</summary>
            <p className="text-xs text-muted-foreground">
              Connecting uploads all saved notes, including notes saved earlier. An attached
              destination cannot be replaced. Deleting a note syncs its deletion; it does not erase
              remote history or backups.
            </p>
            <div className="space-y-1">
              <Label htmlFor="vector-endpoint">Qdrant HTTPS endpoint</Label>
              <Input
                id="vector-endpoint"
                placeholder="https://your-cluster.cloud.qdrant.io:6334"
                value={endpoint}
                disabled={Boolean(status.config?.remote)}
                onChange={(e) => {
                  setEndpoint(e.target.value);
                  setConsent(false);
                }}
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="vector-collection">Collection</Label>
              <Input
                id="vector-collection"
                value={collection}
                disabled={Boolean(status.config?.remote)}
                onChange={(e) => {
                  setCollection(e.target.value);
                  setConsent(false);
                }}
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="vector-key">Qdrant API key</Label>
              <Input
                id="vector-key"
                type="password"
                autoComplete="off"
                value={key}
                onChange={(e) => {
                  setKey(e.target.value);
                  setConsent(false);
                }}
              />
            </div>
            {remoteSelected && (
              <label className="flex items-start gap-2 text-xs">
                <input
                  type="checkbox"
                  checked={consent}
                  onChange={(e) => setConsent(e.target.checked)}
                />
                I agree to sync all saved notes to this destination.
              </label>
            )}
          </details>
          {(configurable || remoteSelected) && (
            <Button
              size="sm"
              variant="outline"
              disabled={
                remoteSelected
                  ? !consent || !endpoint.trim() || !collection.trim() || !key.trim()
                  : !model.trim() ||
                    !Number.isInteger(dimension) ||
                    dimension < 1 ||
                    dimension > 65536
              }
              onClick={() =>
                void run(async () => {
                  const config: VectorConfig = status.config ?? {
                    dimension,
                    distance: "cosine",
                    embedding: { provider, model: model.trim() },
                    remote: null,
                  };
                  applyStatus(
                    await api.vectorConfigure({
                      config: {
                        ...config,
                        remote: remoteSelected
                          ? { endpoint: endpoint.trim(), collection: collection.trim() }
                          : null,
                      },
                      remoteApiKey: remoteSelected ? key.trim() : null,
                    }),
                  );
                  setKey("");
                  setConsent(false);
                  setMessage("Saved note settings updated.");
                })
              }
            >
              {remoteSelected ? "Connect cloud sync" : "Set up saved notes"}
            </Button>
          )}
        </fieldset>
      )}
      {status?.configured && textSearch && (
        <>
          <p className="text-xs text-muted-foreground">
            Saving a note or searching sends its text to your configured embedding provider and may
            incur charges.
            {status.config?.remote && " Saved notes also sync to your Qdrant collection."}
          </p>
          <fieldset disabled={busy} className="space-y-2">
            <legend className="mb-2 text-xs font-medium">Save a note</legend>
            <Label htmlFor="vector-source">Source or title</Label>
            <Input
              id="vector-source"
              value={source}
              maxLength={4096}
              onChange={(e) => setSource(e.target.value)}
            />
            <Label htmlFor="vector-text">Note</Label>
            <Textarea id="vector-text" value={text} onChange={(e) => setText(e.target.value)} />
            <Button
              size="sm"
              variant="outline"
              disabled={!text.trim()}
              onClick={() =>
                void run(async () => {
                  await api.vectorUpsert({
                    id: crypto.randomUUID(),
                    text,
                    source: source.trim(),
                    vector: null,
                    updatedAtMs: null,
                    config: null,
                    remoteApiKey: null,
                  });
                  setText("");
                  setSource("");
                  setHits([]);
                  applyStatus(await api.vectorSyncStatus());
                  setMessage("Note saved.");
                })
              }
            >
              Save note
            </Button>
          </fieldset>
          <form
            className="space-y-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (busy || !query.trim()) return;
              void run(async () => {
                const results = await api.vectorSearch({ text: query, vector: null, limit: 10 });
                setHits(results);
                setMessage(
                  results.length
                    ? `${results.length} ${results.length === 1 ? "note" : "notes"} found.`
                    : "No saved notes found.",
                );
              });
            }}
          >
            <Label htmlFor="vector-query">Search saved notes</Label>
            <div className="flex gap-2">
              <Input
                id="vector-query"
                value={query}
                disabled={busy}
                onChange={(e) => setQuery(e.target.value)}
              />
              <Button type="submit" size="sm" disabled={busy || !query.trim()}>
                Search
              </Button>
            </div>
          </form>
          <ul className="divide-y">
            {hits.map((hit) => (
              <li key={hit.id} className="space-y-2 py-3">
                <p className="text-xs font-medium">{hit.source || "Saved note"}</p>
                <p className="max-h-40 overflow-y-auto whitespace-pre-wrap break-words text-xs text-muted-foreground">
                  {hit.text}
                </p>
                <div className="flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy}
                    onClick={() => {
                      const composer = aui.composer();
                      const draft = composer.getState().text;
                      composer.setText(
                        `${draft}${draft ? "\n\n" : ""}Reference note (${hit.source || "saved note"}):\n${hit.text}`,
                      );
                      closeSettings();
                    }}
                  >
                    Add to current draft
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() =>
                      void run(async () => {
                        await api.vectorDelete({ id: hit.id, updatedAtMs: null });
                        setHits((current) => current.filter((item) => item.id !== hit.id));
                        applyStatus(await api.vectorSyncStatus());
                        setMessage("Note deleted.");
                      })
                    }
                  >
                    Delete note
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        </>
      )}
      {status?.configured && (
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
          <span>
            {status.remoteEnabled
              ? "Cloud sync enabled"
              : status.config?.remote
                ? "Cloud sync paused"
                : "Local storage"}{" "}
            · {status.pending} pending changes
          </span>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            onClick={() => void run(async () => applyStatus(await api.vectorSyncStatus()))}
          >
            Refresh status
          </Button>
          {status.lastError && (
            <p role="status" className="w-full">
              {status.lastError}
            </p>
          )}
        </div>
      )}
      {busy && (
        <p role="status" className="text-xs text-muted-foreground">
          Working…
        </p>
      )}
      {message && (
        <p
          role={failed ? "alert" : "status"}
          className={failed ? "text-xs text-destructive" : "text-xs text-muted-foreground"}
        >
          {message}
        </p>
      )}
    </section>
  );
}
