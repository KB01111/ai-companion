import type { ProviderId, ProviderStatus } from "@/bindings";
import { Store, useStore } from "@/lib/store";
import { api, errorMessage } from "@/lib/tauri";

/** Which providers exist and whether a key is stored for each (never the key itself). */
export const providersStore = new Store<readonly ProviderStatus[]>([]);
export const providerMetadataRevision = new Store(0);
const providerLoadState = new Store<{ loading: boolean; error: string | null }>({
  loading: true,
  error: null,
});
let generation = 0;

export async function refreshProviders(): Promise<readonly ProviderStatus[]> {
  const token = ++generation;
  providerLoadState.set({ loading: true, error: null });
  try {
    const list = await api.listProviders();
    if (token === generation) {
      providersStore.set(list);
      providerLoadState.set({ loading: false, error: null });
    }
    return providersStore.get();
  } catch (error) {
    if (token === generation) providerLoadState.set({ loading: false, error: errorMessage(error) });
    throw error;
  }
}

export function useProviders(): readonly ProviderStatus[] {
  return useStore(providersStore);
}
export function useProviderLoadState() {
  return useStore(providerLoadState);
}

export function providerLabel(id: string | null | undefined): string {
  return providersStore.get().find((p) => p.id === id)?.label ?? (id ? String(id) : "No provider");
}

export const PROVIDER_ORDER: readonly ProviderId[] = [
  "openai",
  "anthropic",
  "openrouter",
  "opencodego",
  "commandcode",
  "accounts",
  "localai",
];
