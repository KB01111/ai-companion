import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  getAppInfo: vi.fn(),
  startVoice: vi.fn(),
  getSettings: vi.fn(),
  channels: [] as Array<{ onmessage?: (event: unknown) => void }>,
}));

vi.mock("@/bindings", () => ({
  commands: {
    getAppInfo: () => h.getAppInfo(),
    startVoice: (conversationId: string, options: unknown, channel: unknown) =>
      h.startVoice(conversationId, options, channel),
    getSettings: () => h.getSettings(),
  },
}));

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class MockChannel {
    onmessage?: (event: unknown) => void;
    constructor() {
      h.channels.push(this);
    }
  },
}));

import { api, errorMessage, hasNativeBackend } from "./tauri";

beforeEach(() => {
  h.getAppInfo.mockReset();
  h.startVoice.mockReset();
  h.getSettings.mockReset();
  h.channels.length = 0;
});

afterEach(() => {
  delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
});

describe("tauri IPC facade", () => {
  it("detects whether the Tauri native bridge is injected", () => {
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    expect(hasNativeBackend()).toBe(false);
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    expect(hasNativeBackend()).toBe(true);
  });

  it("unwraps ok command results", async () => {
    h.getAppInfo.mockResolvedValue({ status: "ok", data: { version: "0.3.8" } });
    await expect(api.getAppInfo()).resolves.toEqual({ version: "0.3.8" });
  });

  it("converts command errors into CommandFailure carrying the backend code", async () => {
    h.getAppInfo.mockResolvedValue({
      status: "error",
      error: { code: "notConfigured", message: "missing key" },
    });
    await expect(api.getAppInfo()).rejects.toMatchObject({
      name: "CommandFailure",
      code: "notConfigured",
      message: "missing key",
    });
  });

  it("wraps IPC transport rejections as unknown CommandFailure", async () => {
    h.getAppInfo.mockRejectedValue(new Error("bridge disconnected"));
    await expect(api.getAppInfo()).rejects.toMatchObject({
      name: "CommandFailure",
      code: "unknown",
      message: "bridge disconnected",
    });

    h.getAppInfo.mockRejectedValue("plain string failure");
    await expect(api.getAppInfo()).rejects.toMatchObject({
      name: "CommandFailure",
      code: "unknown",
      message: "plain string failure",
    });
  });

  it("wires a Channel callback for startVoice and forwards events", async () => {
    h.startVoice.mockResolvedValue({ status: "ok", data: { id: "voice-1" } });
    const received: unknown[] = [];
    const session = await api.startVoice(
      "conv-1",
      {
        mode: "dictation",
        device: null,
        saveRecording: false,
        stopOnHide: true,
        messageId: null,
        frontendTools: [],
        context: [],
      },
      (event) => received.push(event),
    );
    expect(session).toEqual({ id: "voice-1" });
    expect(h.channels).toHaveLength(1);
    expect(h.startVoice).toHaveBeenCalledWith("conv-1", expect.anything(), h.channels[0]);
    h.channels[0]!.onmessage?.({ type: "voice.delta" });
    expect(received).toEqual([{ type: "voice.delta" }]);
  });

  it("formats unknown thrown values cleanly via errorMessage", () => {
    expect(errorMessage(new Error("boom"))).toBe("boom");
    expect(errorMessage("raw")).toBe("raw");
    expect(errorMessage(42)).toBe("42");
  });
});
