import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FrameLoop } from "./frame-loop";

/**
 * A display with an exact refresh rate. (Vitest's fake rAF ticks every 16 ms regardless, which
 * cannot tell 60 Hz from 120 Hz; this drives requestAnimationFrame callbacks by hand.)
 */
function installDisplay(hz: number) {
  let now = 0;
  let nextId = 0;
  const pending = new Map<number, (t: number) => void>();
  vi.stubGlobal("requestAnimationFrame", (cb: (t: number) => void) => {
    pending.set(++nextId, cb);
    return nextId;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => pending.delete(id));
  vi.spyOn(performance, "now").mockImplementation(() => now);
  return {
    /** Advance by `n` display refreshes. */
    frames(n: number) {
      for (let i = 0; i < n; i++) {
        now += 1000 / hz;
        const due = [...pending.entries()];
        pending.clear();
        for (const [, cb] of due) cb(now);
      }
    },
    /** Skip time without any refresh (a frozen or backgrounded page). */
    freeze(ms: number) {
      now += ms;
    },
    get pendingFrames() {
      return pending.size;
    },
  };
}

beforeEach(() => vi.restoreAllMocks());

describe("FrameLoop tick feedback", () => {
  it("reports the display cadence on every tick, including frames skipped by the cap", () => {
    const display = installDisplay(120);
    const onTick = vi.fn();
    const loop = new FrameLoop(
      () => {},
      () => 30,
      onTick,
    );
    loop.start();
    display.frames(10);
    loop.stop();
    expect(onTick).toHaveBeenCalledTimes(9);
    for (const [ms] of onTick.mock.calls) expect(ms).toBeCloseTo(1000 / 120, 1);
  });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("FrameLoop", () => {
  it.each([
    [144, 60],
    [120, 90],
    [165, 144],
    [144, 30],
  ])("preserves a %i Hz display's remainder at a %i FPS cap", (hz, fps) => {
    const display = installDisplay(hz);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => fps);
    loop.start();
    display.frames(hz * 10);
    loop.stop();
    expect(Math.abs(tick.mock.calls.length - fps * 10)).toBeLessThanOrEqual(1);
    expect(tick.mock.calls.reduce((sum, [dt]) => sum + (dt as number), 0)).toBeCloseTo(10, 1);
  });
  it("caps the frame rate below the display rate", () => {
    const display = installDisplay(60);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => 30);
    loop.start();
    display.frames(120); // two seconds at 60 Hz
    loop.stop();
    expect(tick.mock.calls.length).toBe(60);
  });

  it("follows the display when the target is above its refresh rate", () => {
    const display = installDisplay(120);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => 240);
    loop.start();
    display.frames(120); // one second at 120 Hz
    loop.stop();
    expect(tick.mock.calls.length).toBe(120);
  });

  it("does not land on every other tick of a 60 Hz display when asked for 60 fps", () => {
    const display = installDisplay(60);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => 60);
    loop.start();
    display.frames(60);
    loop.stop();
    expect(tick.mock.calls.length).toBe(60);
  });

  it("reads the target on every frame, so a profile change applies immediately", () => {
    const display = installDisplay(60);
    let target = 60;
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => target);
    loop.start();
    display.frames(60);
    const atSixty = tick.mock.calls.length;
    target = 10;
    display.frames(60);
    loop.stop();
    expect(atSixty).toBe(60);
    expect(tick.mock.calls.length - atSixty).toBe(10);
  });

  it("passes the elapsed time in seconds, clamped so a long pause is not one giant step", () => {
    const display = installDisplay(60);
    const dts: number[] = [];
    const loop = new FrameLoop(
      (dt) => dts.push(dt),
      () => 60,
    );
    loop.start();
    display.frames(3);
    display.freeze(5_000); // the tab was frozen for five seconds
    display.frames(1);
    loop.stop();
    expect(dts[0]).toBeCloseTo(1 / 60, 3);
    expect(Math.max(...dts)).toBeLessThanOrEqual(0.1);
    expect(dts[dts.length - 1]).toBe(0.1);
  });

  it("stops completely: no frames after stop, nothing left scheduled, and start is idempotent", () => {
    const display = installDisplay(60);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => 60);
    loop.start();
    loop.start();
    expect(loop.isRunning).toBe(true);
    expect(display.pendingFrames).toBe(1);
    display.frames(30);
    loop.stop();
    expect(loop.isRunning).toBe(false);
    expect(display.pendingFrames).toBe(0);
    const after = tick.mock.calls.length;
    display.frames(60);
    expect(tick.mock.calls.length).toBe(after);
  });

  it("can be restarted after a stop (the window is shown again)", () => {
    const display = installDisplay(60);
    const tick = vi.fn();
    const loop = new FrameLoop(tick, () => 60);
    loop.start();
    loop.stop();
    loop.start();
    display.frames(30);
    loop.stop();
    expect(tick.mock.calls.length).toBe(30);
  });
});
