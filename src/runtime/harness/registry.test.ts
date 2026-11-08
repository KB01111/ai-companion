import { afterEach, describe, expect, it, vi } from "vitest";

import type { AgentEvent } from "@/bindings";

vi.mock("@/runtime/rust-run", () => ({ streamRun: vi.fn() }));

import { registerHarness, registeredHarnesses, resolveHarness, rigTransport } from "./registry";
import type { HarnessTransport } from "./types";
import { nativePrimeRuntime } from "@/runtime/native-runtime";

const pi: HarnessTransport = {
  id: "piDurable",
  label: "Pi Durable",
  capabilities: { durable: true, inWebview: true },
  run: () => (async function* (): AsyncGenerator<AgentEvent, void> {})(),
};

describe("harness registry", () => {
  const cleanups: (() => void)[] = [];
  afterEach(() => cleanups.splice(0).forEach((undo) => undo()));

  it("falls back to the Rust rig runtime for a harness with no transport yet", () => {
    const r = resolveHarness("piDurable");
    expect(r.transport).toBe(rigTransport);
    expect(r).toMatchObject({ requested: "piDurable", fellBack: true });
    expect(resolveHarness("rig").fellBack).toBe(false);
  });

  it("uses a registered harness and stops using it once unregistered", () => {
    cleanups.push(registerHarness(pi));
    expect(resolveHarness("piDurable")).toMatchObject({ transport: pi, fellBack: false });
    expect(registeredHarnesses().map((t) => t.id)).toEqual(["rig", "piDurable"]);
    cleanups.pop()?.();
    expect(resolveHarness("piDurable").fellBack).toBe(true);
  });

  it("never lets the rig runtime be unregistered", () => {
    expect(() => registerHarness({ ...rigTransport, label: "Impostor" })).toThrow(/built in/);
    expect(resolveHarness("rig")).toMatchObject({ transport: rigTransport, fellBack: false });
  });

  it("uses native Prime for both saved legacy choices without consulting their transports", () => {
    cleanups.push(registerHarness(pi));
    nativePrimeRuntime.set(true);
    try {
      expect(resolveHarness("piDurable")).toMatchObject({
        transport: { id: "prime", label: "Prime (Rust)" },
        fellBack: false,
      });
      expect(resolveHarness("rig").transport.id).toBe("prime");
      expect(registeredHarnesses().map((transport) => transport.id)).toEqual(["prime"]);
    } finally {
      nativePrimeRuntime.set(false);
    }
  });
});
