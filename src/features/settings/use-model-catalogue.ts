import { useCallback, useEffect, useRef, useState } from "react";

import type { ModelInfo, ProviderId } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";

interface ProviderModels {
  models: readonly ModelInfo[];
  loading: boolean;
  error?: string;
}

type ModelCatalogue = Partial<Record<string, ProviderModels>>;

/**
 * The model list of every provider in `ids`, fetched in parallel while `open`. Each provider keeps
 * its own state, so one unreachable service never blanks the others. A provider with no entry yet
 * is still loading; a list already fetched is reused until `refresh` bypasses the backend's cache.
 */
export function useModelCatalogue(ids: readonly ProviderId[], open: boolean) {
  const [catalogue, setCatalogue] = useState<ModelCatalogue>({});
  const inFlight = useRef(new Set<string>());
  const key = ids.join(",");

  const load = useCallback(async (id: string, refresh: boolean) => {
    if (inFlight.current.has(id)) return;
    inFlight.current.add(id);
    try {
      const models = await api.listModels(id as ProviderId, refresh);
      setCatalogue((prev) => ({ ...prev, [id]: { models, loading: false } }));
    } catch (error) {
      setCatalogue((prev) => ({
        ...prev,
        [id]: { models: [], loading: false, error: errorMessage(error) },
      }));
    } finally {
      inFlight.current.delete(id);
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    for (const id of key.split(",")) if (id && catalogue[id] === undefined) void load(id, false);
  }, [open, key, catalogue, load]);

  const refresh = useCallback(() => {
    for (const id of key.split(",")) {
      if (!id) continue;
      setCatalogue((prev) => ({
        ...prev,
        [id]: { models: prev[id]?.models ?? [], loading: true },
      }));
      void load(id, true);
    }
  }, [key, load]);

  const retry = useCallback((id: ProviderId) => void load(id, true), [load]);

  return { catalogue, refresh, retry };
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
