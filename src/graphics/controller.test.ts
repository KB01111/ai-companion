import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { GraphicsController } from "./controller";
import { fxRegistry } from "./fx-regions";
import { rendererConfig } from "./performance/profile";
import type { GraphicsStatus } from "./status";

const config = rendererConfig({
  profile: "balanced",
  intensity: 0.6,
  reducedMotion: false,
  light: false,
});

function setGpu(gpu: unknown) {
  Object.defineProperty(navigator, "gpu", { value: gpu, configurable: true });
}

function harness() {
  const container = document.createElement("div");
  document.body.append(container);
  const statuses: Partial<GraphicsStatus>[] = [];
  const controller = new GraphicsController(container, config, (patch) => statuses.push(patch));
  const last = () => Object.assign({}, ...statuses) as Partial<GraphicsStatus>;
  return { container, controller, statuses, last };
}

beforeEach(() => {
  // jsdom has no canvas implementation; it must not log a "not implemented" error per call.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  Reflect.deleteProperty(navigator, "gpu");
  document.body.replaceChildren();
});

describe("GraphicsController fallback", () => {
  it("falls back to the CSS background when WebGPU does not exist", async () => {
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({
      mode: "css-fallback",
      webgpuAvailable: false,
      fps: 0,
      frameMs: 0,
    });
    expect(last().failure).toMatch(/WebGPU is not available/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("falls back, and says why, when there is no GPU adapter", async () => {
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(null),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({ mode: "css-fallback" });
    expect(last().failure).toMatch(/No suitable GPU adapter/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("falls back when the canvas cannot create a WebGPU context", async () => {
    const device = {
      destroy: vi.fn(),
      lost: new Promise(() => undefined),
      addEventListener: vi.fn(),
    };
    const adapter = {
      requestDevice: vi.fn().mockResolvedValue(device),
      info: { description: "Test GPU" },
    };
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(adapter),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, container, last } = harness();
    await controller.start();
    expect(last()).toMatchObject({ mode: "css-fallback" });
    expect(last().failure).toMatch(/WebGPU context/);
    expect(container.querySelector("canvas")).toBeNull();
    controller.destroy();
  });

  it("reports that WebGPU is present when the failure is later in the pipeline", async () => {
    setGpu({
      requestAdapter: vi.fn().mockResolvedValue(null),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, statuses } = harness();
    await controller.start();
    expect(statuses.some((s) => s.webgpuAvailable === true)).toBe(true);
    controller.destroy();
  });

  it("can be destroyed before, during and after a failed start without throwing", async () => {
    const { controller } = harness();
    controller.destroy();
    await expect(controller.start()).resolves.toBeUndefined();
    expect(() => controller.destroy()).not.toThrow();
    expect(() => controller.setVisual("tool")).not.toThrow();
    expect(() => controller.setSuspended(true)).not.toThrow();
    expect(() => controller.setConfig(config)).not.toThrow();
  });

  it("reports nothing when a startup failure arrives after the controller was destroyed", async () => {
    let answer: (adapter: null) => void = () => {};
    setGpu({
      requestAdapter: vi.fn(() => new Promise((resolve) => (answer = resolve))),
      getPreferredCanvasFormat: () => "bgra8unorm",
    });
    const { controller, statuses } = harness();
    const started = controller.start();
    await vi.waitFor(() => expect(navigator.gpu.requestAdapter).toHaveBeenCalled());
    controller.destroy(); // a replacement controller now owns the status
    const before = statuses.length;
    answer(null); // the adapter request then fails
    await started;
    expect(statuses).toHaveLength(before);
    expect(statuses.some((s) => s.mode === "css-fallback")).toBe(false);
  });

  it("tracks suspension (the window is hidden) even with no renderer", async () => {
    const { controller, last } = harness();
    await controller.start();
    controller.setSuspended(true);
    expect(last().suspended).toBe(true);
    controller.setSuspended(false);
    expect(last().suspended).toBe(false);
    controller.destroy();
  });
});

describe("GraphicsController worker messages", () => {
  it.each(["constructor", "transfer", "postMessage"])(
    "falls back after a synchronous %s failure",
    async (stage) => {
      setGpu({ requestAdapter: vi.fn().mockResolvedValue(null) });
      const terminate = vi.fn();
      vi.stubGlobal(
        "Worker",
        class {
          constructor() {
            if (stage === "constructor") throw new Error("worker unavailable");
          }
          postMessage() {
            throw new Error("cannot clone");
          }
          terminate = terminate;
        },
      );
      vi.stubGlobal("OffscreenCanvas", class {});
      HTMLCanvasElement.prototype.transferControlToOffscreen = () => {
        if (stage === "transfer") throw new Error("cannot transfer");
        return {} as OffscreenCanvas;
      };
      const { controller, container, last } = harness();
      await expect(controller.start()).resolves.toBeUndefined();
      expect(last().mode).toBe("css-fallback");
      expect(container.querySelector("canvas")).toBeNull();
      if (stage === "postMessage") expect(terminate).toHaveBeenCalledOnce();
      controller.destroy();
    },
  );
  class FakeWorker {
    static last: FakeWorker | undefined;
    /** Answer `init` with `ready` right away; tests set this false to deliver it by hand. */
    static autoReady = true;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onerror: ((event: ErrorEvent) => void) | null = null;
    constructor() {
      FakeWorker.last = this;
    }
    postMessage(msg: { t: string }) {
      if (msg.t === "init" && FakeWorker.autoReady) {
        queueMicrotask(() => this.emit({ t: "ready", adapter: "fake" }));
      }
    }
    emit(data: unknown) {
      this.onmessage?.({ data } as MessageEvent);
    }
    terminate() {}
  }

  /** Installs the fake worker and returns the one created by the next `start()`. */
  function setup(autoReady = true) {
    FakeWorker.last = undefined;
    FakeWorker.autoReady = autoReady;
    setGpu({});
    vi.stubGlobal("Worker", FakeWorker);
    vi.stubGlobal("OffscreenCanvas", class {});
    HTMLCanvasElement.prototype.transferControlToOffscreen = () => ({}) as OffscreenCanvas;
    return () => {
      const worker = FakeWorker.last;
      if (!worker) throw new Error("start() did not create a worker");
      return worker;
    };
  }

  afterEach(() => {
    vi.unstubAllGlobals();
    Reflect.deleteProperty(HTMLCanvasElement.prototype, "transferControlToOffscreen");
  });

  it("forwards worker metrics, including the auto-tuning level, while running", async () => {
    const worker = setup();
    const { controller, last } = harness();
    await controller.start();
    worker().emit({ t: "metrics", metrics: { fps: 90, frameMs: 1, quality: 2 } });
    expect(last()).toMatchObject({ mode: "webgpu-worker", fps: 90, quality: 2 });
    controller.destroy();
  });

  it("ignores metrics still queued from the worker after destroy", async () => {
    const worker = setup();
    const { controller, statuses } = harness();
    await controller.start();
    const created = worker(); // proves this controller's own worker exists
    controller.destroy();
    const before = statuses.length;
    created.emit({ t: "metrics", metrics: { fps: 90, frameMs: 1, quality: 3 } });
    expect(statuses).toHaveLength(before);
  });

  it("settles a pending startup when destroyed before the worker answers", async () => {
    const worker = setup(false);
    const { controller, statuses } = harness();
    const started = controller.start();
    await vi.waitFor(() => worker());
    controller.destroy();
    // Resolves now, not after the 8 s start timeout, and a late "ready" changes nothing.
    await expect(started).resolves.toBeUndefined();
    const before = statuses.length;
    worker().emit({ t: "ready", adapter: "late" });
    expect(statuses).toHaveLength(before);
    expect(statuses.some((s) => s.mode === "webgpu-worker")).toBe(false);
  });
});

describe("GraphicsController overlay, pointer and regions", () => {
  let queued = new Map<number, FrameRequestCallback>();
  let frameId = 0;
  const flushFrames = () => {
    const callbacks = [...queued.values()];
    queued.clear();
    callbacks.forEach((cb) => cb(0));
  };
  class RecordingWorker {
    static last: RecordingWorker | undefined;
    messages: { t: string; [key: string]: unknown }[] = [];
    transfers: unknown[][] = [];
    onmessage: ((event: MessageEvent) => void) | null = null;
    onerror: ((event: ErrorEvent) => void) | null = null;
    constructor() {
      RecordingWorker.last = this;
    }
    postMessage(msg: { t: string }, transfer: unknown[] = []) {
      this.messages.push(msg);
      this.transfers.push(transfer);
      if (msg.t === "init") {
        queueMicrotask(() =>
          this.onmessage?.({ data: { t: "ready", adapter: "fake" } } as MessageEvent),
        );
      }
    }
    of(type: string) {
      return this.messages.filter((m) => m.t === type);
    }
    terminate() {}
  }

  beforeEach(() => {
    queued = new Map();
    frameId = 0;
    RecordingWorker.last = undefined;
    setGpu({});
    vi.stubGlobal("Worker", RecordingWorker);
    vi.stubGlobal("OffscreenCanvas", class {});
    HTMLCanvasElement.prototype.transferControlToOffscreen = () => ({}) as OffscreenCanvas;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      queued.set(++frameId, cb);
      return frameId;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => queued.delete(id));
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    Reflect.deleteProperty(HTMLCanvasElement.prototype, "transferControlToOffscreen");
    fxRegistry.list().forEach(([id]) => fxRegistry.remove(id));
  });

  function overlayHarness() {
    const container = document.createElement("div");
    const fxContainer = document.createElement("div");
    document.body.append(container, fxContainer);
    const controller = new GraphicsController(container, config, () => {}, fxContainer);
    const worker = () => {
      if (!RecordingWorker.last) throw new Error("no worker");
      return RecordingWorker.last;
    };
    return { container, fxContainer, controller, worker };
  }

  it("creates glyph and overlay canvases and transfers all three to the worker", async () => {
    const { container, fxContainer, controller, worker } = overlayHarness();
    await controller.start();
    expect(container.querySelectorAll("canvas")).toHaveLength(2);
    expect(fxContainer.querySelectorAll("canvas")).toHaveLength(1);
    const [init] = worker().of("init");
    expect(init?.fxCanvas).toBeDefined();
    expect(init?.glyphCanvas).toBeDefined();
    expect(worker().transfers[worker().messages.indexOf(init!)]).toHaveLength(3);
    controller.destroy();
    expect(fxContainer.querySelector("canvas")).toBeNull();
  });

  it("makes no overlay canvas when no overlay container is given", async () => {
    const { container, controller, worker } = harnessWorker();
    await controller.start();
    // The aurora and the glyph rain; no overlay.
    expect(container.querySelectorAll("canvas")).toHaveLength(2);
    expect(worker().of("init")[0]?.fxCanvas).toBeUndefined();
    controller.destroy();

    function harnessWorker() {
      const h = harness();
      return { ...h, worker: () => RecordingWorker.last! };
    }
  });

  it("sends the pointer position relative to the window, and clears it on leave", async () => {
    const { container, controller, worker } = overlayHarness();
    vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
    } as DOMRect);
    await controller.start();
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: 250, clientY: 400 }));
    flushFrames();
    expect(worker().of("pointer").at(-1)).toMatchObject({
      pointer: { x: 0.25, y: 0.8, active: true },
    });
    document.documentElement.dispatchEvent(new Event("pointerleave"));
    expect(worker().of("pointer").at(-1)).toMatchObject({ pointer: { active: false } });
    controller.destroy();
  });

  it("keeps tracking the pointer when it comes back after leaving", async () => {
    const { container, controller, worker } = overlayHarness();
    vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
    } as DOMRect);
    await controller.start();
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: 100, clientY: 100 }));
    document.documentElement.dispatchEvent(new Event("pointerleave"));
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: 500, clientY: 250 }));
    flushFrames();
    const last = worker().of("pointer").at(-1) as unknown as {
      pointer: { x: number; active: boolean };
    };
    expect(last.pointer).toMatchObject({ x: 0.5, active: true });
    controller.destroy();
  });

  it("measures the window at most once per frame while the pointer streams", async () => {
    const queued: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      queued.push(cb);
      return queued.length;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      queued[id - 1] = () => {};
    });
    const { container, controller, worker } = overlayHarness();
    const measure = vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
    } as DOMRect);
    await controller.start();
    queued.length = 0; // drop frames queued during startup
    measure.mockClear();
    for (let i = 1; i <= 20; i++) {
      window.dispatchEvent(new PointerEvent("pointermove", { clientX: i * 10, clientY: i * 5 }));
    }
    // A 1 kHz mouse must not force 20 layouts on the event path.
    expect(measure).not.toHaveBeenCalled();
    queued.forEach((cb) => cb(0));
    expect(measure).toHaveBeenCalledTimes(1);
    expect(worker().of("pointer").at(-1)).toMatchObject({
      pointer: { x: 0.2, y: 0.2, active: true },
    });
    controller.destroy();
  });

  it("does not let a queued pointer frame reactivate the pointer after it left", async () => {
    const queued: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      queued.push(cb);
      return queued.length;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      queued[id - 1] = () => {};
    });
    const { container, controller, worker } = overlayHarness();
    vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
    } as DOMRect);
    await controller.start();
    queued.length = 0; // drop frames queued during startup
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: 100, clientY: 100 }));
    document.documentElement.dispatchEvent(new Event("pointerleave"));
    queued.forEach((cb) => cb(0)); // the stale frame fires after the leave
    const pointers = worker().of("pointer") as unknown as { pointer: { active: boolean } }[];
    expect(pointers.at(-1)?.pointer.active).toBe(false);
    expect(pointers.some((m) => m.pointer.active)).toBe(false);
    controller.destroy();
  });

  it("forwards registered elements as regions and drops them when unregistered", async () => {
    const { controller, fxContainer, worker } = overlayHarness();
    vi.spyOn(fxContainer, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 800,
    } as DOMRect);
    await controller.start();
    const element = document.createElement("div");
    vi.spyOn(element, "getBoundingClientRect").mockReturnValue({
      left: 40,
      top: 60,
      width: 300,
      height: 50,
    } as DOMRect);
    document.body.append(element);
    const id = fxRegistry.add({ kind: "rim", element, level: 0.5 });
    flushFrames();
    const added = worker().of("regions").at(-1) as unknown as { regions: unknown[] };
    expect(added.regions).toMatchObject([
      { id, kind: "rim", x: 40, y: 60, width: 300, level: 0.5 },
    ]);
    fxRegistry.remove(id);
    flushFrames();
    const removed = worker().of("regions").at(-1) as unknown as { regions: unknown[] };
    expect(removed.regions).toHaveLength(0);
    controller.destroy();
  });

  it("tracks streaming position changes, coalesces updates and stops while hidden", async () => {
    const { controller, fxContainer, worker } = overlayHarness();
    vi.spyOn(fxContainer, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 800,
      height: 600,
    } as DOMRect);
    const element = document.createElement("span");
    document.body.append(element);
    let top = 100;
    vi.spyOn(element, "getBoundingClientRect").mockImplementation(
      () => ({ left: 10, top, width: 14, height: 14 }) as DOMRect,
    );
    const id = fxRegistry.add({ kind: "orb", element, level: 1 });
    await controller.start();
    flushFrames();
    expect(worker().of("regions").at(-1)).toMatchObject({ regions: [{ y: 100 }] });
    top = 200;
    element.textContent = "streaming";
    await Promise.resolve();
    flushFrames();
    expect(worker().of("regions").at(-1)).toMatchObject({ regions: [{ y: 200 }] });
    const sent = worker().of("regions").length;
    element.textContent = "unchanged geometry";
    await Promise.resolve();
    flushFrames();
    expect(worker().of("regions")).toHaveLength(sent);
    controller.setSuspended(true);
    top = 300;
    element.textContent = "hidden";
    await Promise.resolve();
    flushFrames();
    expect(worker().of("regions")).toHaveLength(sent);
    controller.setSuspended(false);
    flushFrames();
    expect(worker().of("regions").at(-1)).toMatchObject({ regions: [{ y: 300 }] });
    controller.destroy();
    fxRegistry.remove(id);
    expect(queued.size).toBe(0);
  });
});
