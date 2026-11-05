import { Channel } from "@tauri-apps/api/core";

import type { AgentEvent } from "@/bindings";
import { api } from "@/lib/tauri";
import { streamRun } from "@/runtime/rust-run";

import type { HarnessTransport } from "../types";
import type { PiRuntime, PiRuntimeOptions } from "./pi-runtime";

/** One owner per Pi database: IndexedDB state is only safe with a single writer. */
const PI_LOCK_NAME = "helios-pi-durable";
const PI_DATABASE = "helios-pi-durable";

export interface PiTransportDeps {
  /** Resolve a release function if this page now owns Pi's database, or null if another window does. */
  acquireLock: () => Promise<(() => void) | null>;
  openStorage: () => Promise<PiRuntimeOptions["storage"]>;
  api: PiRuntimeOptions["api"];
  headlessChannel: PiRuntimeOptions["headlessChannel"];
}

/** Hold the Web Lock for the lifetime of the page, or report that another window has it. */
function acquireWebLock(): Promise<(() => void) | null> {
  const locks = typeof navigator === "undefined" ? undefined : navigator.locks;
  if (!locks) return Promise.resolve(null);
  return new Promise<(() => void) | null>((resolve) => {
    locks
      .request(PI_LOCK_NAME, { ifAvailable: true }, (lock) => {
        if (!lock) {
          resolve(null);
          return undefined;
        }
        // Held until released, or until the page goes away.
        return new Promise<void>((release) => resolve(() => release()));
      })
      .catch(() => resolve(null));
  });
}

const productionDeps: PiTransportDeps = {
  acquireLock: acquireWebLock,
  openStorage: async () => {
    const { IndexedDbStorage } = await import("@earendil-works/pi-durable/storage/indexeddb");
    return IndexedDbStorage.open(PI_DATABASE);
  },
  api,
  headlessChannel: () => {
    const channel = new Channel<AgentEvent>();
    channel.onmessage = () => undefined;
    return channel;
  },
};

export interface PiHarness {
  transport: HarnessTransport;
  /** Continue runs a previous process left unfinished. Resolves to how many were resumed. */
  recover(): Promise<number>;
  /** Close Pi's storage and release it. For tests. */
  dispose(): Promise<void>;
}

/**
 * The Pi Durable harness. The runtime is opened lazily, once, by whichever window first needs it
 * and wins the lock. A window that cannot own Pi's database (another window drives it) runs on
 * the Rust rig runtime instead, so a run is never lost to contention.
 */
export function createPiHarness(deps: PiTransportDeps = productionDeps): PiHarness {
  let runtime: Promise<PiRuntime | null> | undefined;
  const open = (): Promise<PiRuntime | null> =>
    (runtime ??= (async () => {
      let release: (() => void) | null = null;
      try {
        release = await deps.acquireLock();
        if (!release) return null;
        // Loaded on first use: Pi is a sizeable dependency that most startups never need.
        const { PiRuntime: Runtime } = await import("./pi-runtime");
        return await Runtime.open({
          api: deps.api,
          storage: await deps.openStorage(),
          headlessChannel: deps.headlessChannel,
        });
      } catch (error) {
        // Never keep other windows from using Pi because this one could not start it.
        release?.();
        console.warn("Pi Durable is unavailable; runs use the Rust runtime", error);
        return null;
      }
    })());

  const transport: HarnessTransport = {
    id: "piDurable",
    label: "Pi Durable",
    capabilities: { durable: true, inWebview: true },
    run: (request, signal) =>
      streamRun(request, signal, async (channel) => {
        const pi = await open();
        if (!pi) return deps.api.startRun(request, channel);
        return pi.begin(request, channel, signal);
      }),
  };

  return {
    transport,
    recover: async () => (await open())?.recover() ?? 0,
    dispose: async () => {
      const pi = await runtime;
      await pi?.close();
    },
  };
}
