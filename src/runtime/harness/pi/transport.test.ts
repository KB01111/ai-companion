import { MemoryStorage } from "@earendil-works/pi-durable";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentEvent, StartRunRequest } from "@/bindings";

import { event } from "../../../../tests/fixtures";

const h = vi.hoisted(() => {
  class FakeChannel {
    onmessage: (event: unknown) => void = () => undefined;
  }
  return { channels: [] as FakeChannel[], FakeChannel };
});

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class extends h.FakeChannel {
    constructor() {
      super();
      h.channels.push(this);
    }
  },
}));
vi.mock("@/lib/tauri", () => ({ api: {} }));

import { createPiHarness, type PiTransportDeps } from "./transport";

const request: StartRunRequest = {
  runId: "run1",
  conversationId: "conv1",
  userMessage: { id: "u1", parentId: null, text: "hi" },
  assistantMessageId: "a1",
};

const terminal = (): AgentEvent =>
  event({ type: "run.completed", parts: [], title: null, finishReason: "stop" }, 1);

function deps(overrides: Partial<PiTransportDeps> = {}) {
  const startRun = vi.fn((_request: StartRunRequest, _channel: unknown) => Promise.resolve());
  const startHarnessRun = vi.fn((_start: unknown, channel: { onmessage: (e: never) => void }) => {
    // Rust answers on the run's channel, then the harness ends the run.
    setTimeout(() => channel.onmessage(terminal() as never), 0);
    return Promise.resolve();
  });
  const api = {
    startRun,
    startHarnessRun,
    harnessRunInfo: vi.fn(() => Promise.resolve({ provider: "openai", model: "m", tools: [] })),
    harnessTurn: vi.fn(),
    harnessTool: vi.fn(),
    harnessFinish: vi.fn(() => Promise.resolve()),
    cancelRun: vi.fn(() => Promise.resolve()),
  };
  const all: PiTransportDeps = {
    acquireLock: () => Promise.resolve(() => undefined),
    openStorage: () => Promise.resolve(new MemoryStorage()),
    api,
    headlessChannel: () => ({ onmessage: () => undefined }),
    ...overrides,
  };
  return { all, api };
}

beforeEach(() => {
  h.channels.length = 0;
});

describe("Pi transport", () => {
  it("identifies as a durable in-webview harness", () => {
    const pi = createPiHarness(deps().all);
    expect(pi.transport).toMatchObject({
      id: "piDurable",
      capabilities: { durable: true, inWebview: true },
    });
  });

  it("starts the run on Rust as a harness run and streams Rust's events untouched", async () => {
    const { all, api } = deps();
    const pi = createPiHarness(all);
    const seen: string[] = [];
    for await (const e of pi.transport.run(request)) seen.push(e.payload.type);
    expect(seen).toEqual(["run.completed"]);
    expect(api.startHarnessRun).toHaveBeenCalledOnce();
    expect(api.startHarnessRun.mock.calls[0]![0]).toMatchObject({
      harness: "piDurable",
      request: { runId: "run1" },
    });
    expect(api.startRun).not.toHaveBeenCalled();
    await pi.dispose();
  });

  it("runs on the Rust rig runtime when another window owns Pi's database", async () => {
    const { all, api } = deps({ acquireLock: () => Promise.resolve(null) });
    api.startRun.mockImplementation((_r, channel) => {
      setTimeout(() => (channel as { onmessage: (e: unknown) => void }).onmessage(terminal()), 0);
      return Promise.resolve();
    });
    const pi = createPiHarness(all);
    for await (const e of pi.transport.run(request)) expect(e.payload.type).toBe("run.completed");
    expect(api.startRun).toHaveBeenCalledOnce();
    expect(api.startHarnessRun).not.toHaveBeenCalled();
    expect(await pi.recover()).toBe(0);
  });

  it("falls back to Rust rather than losing the run when Pi's storage cannot be opened", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const release = vi.fn();
    const { all, api } = deps({
      acquireLock: () => Promise.resolve(release),
      openStorage: () => Promise.reject(new Error("IndexedDB blocked")),
    });
    api.startRun.mockImplementation((_r, channel) => {
      setTimeout(() => (channel as { onmessage: (e: unknown) => void }).onmessage(terminal()), 0);
      return Promise.resolve();
    });
    const pi = createPiHarness(all);
    for await (const e of pi.transport.run(request)) expect(e.payload.type).toBe("run.completed");
    expect(api.startRun).toHaveBeenCalledOnce();
    expect(warn).toHaveBeenCalled();
    expect(release).toHaveBeenCalledOnce();
    warn.mockRestore();
  });
});
