import type { AgentHarness } from "@/bindings";
import { Store, useStore } from "@/lib/store";
import { streamRun } from "@/runtime/rust-run";

import type { HarnessResolution, HarnessTransport } from "./types";

/** The Rust "rig" runtime: the reference transport and the fallback for every other harness. */
export const rigTransport: HarnessTransport = {
  id: "rig",
  label: "Rig (Rust)",
  capabilities: { durable: false, inWebview: false },
  run: (request, signal) => streamRun(request, signal),
};

const transports = new Store<ReadonlyMap<AgentHarness, HarnessTransport>>(
  new Map([[rigTransport.id, rigTransport]]),
);

/** Add or replace a harness. A new agent runtime only needs to call this once at startup. */
export function registerHarness(transport: HarnessTransport): () => void {
  // The rig runtime is the fallback for every other harness, so nothing may replace it.
  if (transport.id === rigTransport.id)
    throw new Error("The rig harness is built in and cannot be replaced.");
  transports.update((all) => new Map(all).set(transport.id, transport));
  return () => {
    transports.update((all) => {
      if (all.get(transport.id) !== transport) return all;
      const next = new Map(all);
      next.delete(transport.id);
      return next;
    });
  };
}

export function registeredHarnesses(): HarnessTransport[] {
  return [...transports.get().values()];
}

export function useRegisteredHarnesses(): ReadonlyMap<AgentHarness, HarnessTransport> {
  return useStore(transports);
}

/**
 * The transport for the user's chosen harness. A harness that is selectable but not registered
 * yet resolves to the Rust rig runtime, so a run is never lost to a missing integration.
 */
export function resolveHarness(requested: AgentHarness): HarnessResolution {
  const found = transports.get().get(requested);
  return found
    ? { transport: found, requested, fellBack: false }
    : { transport: rigTransport, requested, fellBack: true };
}
