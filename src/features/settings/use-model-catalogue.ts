import { useCallback, useEffect, useRef, useState } from "react";

import type { ModelInfo, ProviderId } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";

interface ProviderModels {
  models: readonly ModelInfo[];
  loading: boolean;
  error?: string;
}

export interface ModelCatalogueController {
  catalogue: Partial<Record<ProviderId, ProviderModels>>;
  load: (id: ProviderId, refresh?: boolean) => Promise<void>;
}

/** One list per provider, shared by the settings header and both picker entry points. */
export function useModelCatalogue(revision: number): ModelCatalogueController {
  const [catalogue, setCatalogue] = useState<ModelCatalogueController["catalogue"]>({});
  const requests = useRef(new Map<ProviderId, { pending: boolean; queued: boolean }>());
  const seenRevision = useRef(revision);

  const load = useCallback(async (id: ProviderId, refresh = false) => {
    const existing = requests.current.get(id);
    if (existing && !refresh) return;
    if (existing?.pending) {
      existing.queued = true;
      return;
    }

    const request = { pending: true, queued: false };
    requests.current.set(id, request);
    setCatalogue((prev) => ({
      ...prev,
      [id]: { models: prev[id]?.models ?? [], loading: true },
    }));
    do {
      request.queued = false;
      let result: ProviderModels;
      try {
        result = { models: await api.listModels(id, refresh), loading: false };
      } catch (error) {
        result = { models: [], loading: false, error: errorMessage(error) };
      }
      if (!request.queued) {
        request.pending = false;
        // A failed list is not cached: the next ordinary load tries again.
        if (result.error && requests.current.get(id) === request) requests.current.delete(id);
        setCatalogue((prev) => ({ ...prev, [id]: result }));
        return;
      }
      refresh = true;
    } while (request.queued);
  }, []);

  useEffect(() => {
    if (seenRevision.current === revision) return;
    seenRevision.current = revision;
    // The native provider change event covers endpoint edits, credential replacement and sign-in.
    for (const id of requests.current.keys()) void load(id, true);
  }, [load, revision]);

  return { catalogue, load };
}

/** "128k context", "1M context", or nothing when the provider did not say. */
export function formatContext(tokens: number | null | undefined): string | null {
  if (!tokens || tokens < 1) return null;
  if (tokens >= 1_000_000) {
    const millions = tokens / 1_000_000;
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1)}M context`;
  }
  if (tokens >= 1000) return `${Math.round(tokens / 1000)}k context`;
  return `${tokens} context`;
}
