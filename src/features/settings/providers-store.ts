import type { ProviderId, ProviderStatus } from "@/bindings";
import { Store, useStore } from "@/lib/store";
import { api } from "@/lib/tauri";

/** Which providers exist and whether a key is stored for each (never the key itself). */
export const providersStore = new Store<readonly ProviderStatus[]>([]);

export async function refreshProviders(): Promise<readonly ProviderStatus[]> {
  const list = await api.listProviders();
  providersStore.set(list);
  return list;
}

export function useProviders(): readonly ProviderStatus[] {
  return useStore(providersStore);
}

export function providerLabel(id: string | null | undefined): string {
  return providersStore.get().find((p) => p.id === id)?.label ?? (id ? String(id) : "No provider");
}

export const PROVIDER_ORDER: readonly ProviderId[] = ["openai", "anthropic", "openrouter"];
