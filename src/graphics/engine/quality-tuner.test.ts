import { describe, expect, it } from "vitest";

import { QUALITY_LEVELS, QualityTuner } from "./quality-tuner";

/** Feed `windows` full measurement windows of constant tick interval. */
function feed(tuner: QualityTuner, tickMs: number, windows: number): void {
  for (let i = 0; i < windows * 90; i++) tuner.record(tickMs);
}

describe("QualityTuner", () => {
  it("stays at full quality while pacing matches the display", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 20);
    expect(tuner.level).toBe(0);
    expect(tuner.current).toEqual(QUALITY_LEVELS[0]);
  });

  it("does not treat a slower display than the target as overload", () => {
    // Asking for 144 FPS on a 60 Hz panel: ticks are steady at 16.7 ms, which is just the display.
    const tuner = new QualityTuner();
    feed(tuner, 16.7, 30);
    expect(tuner.level).toBe(0);
  });

  it("steps down when tick pacing slips well past the established baseline", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3); // establishes a 120 Hz baseline
    feed(tuner, 20, 2); // sustained slip (about 50 Hz)
    expect(tuner.level).toBe(1);
    expect(tuner.current.scale).toBeLessThan(1);
  });

  it("does not react to a single bad window", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    feed(tuner, 20, 1);
    feed(tuner, 8.33, 3);
    expect(tuner.level).toBe(0);
  });

  it("keeps stepping down to the cheapest level and no further", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    feed(tuner, 40, 30);
    expect(tuner.level).toBe(QUALITY_LEVELS.length - 1);
    expect(tuner.current.octaves).toBeLessThan(QUALITY_LEVELS[0]!.octaves);
  });

  it("uses the idle display probe, not the first loaded window, as the baseline", () => {
    const tuner = new QualityTuner();
    // The engine measured 240 Hz before the shader started. The renderer then holds ~60 FPS from
    // its very first frame (a slow laptop at full quality), which is exactly the case that used
    // to look "healthy": the first window became the baseline and quality never dropped.
    tuner.setDisplayInterval(1000 / 240);
    feed(tuner, 16.7, 1);
    expect(tuner.level).toBe(1);
    feed(tuner, 16.7, 1);
    expect(tuner.level).toBe(2);
  });

  it("steps down at once when a slow start is far below the display rate", () => {
    const tuner = new QualityTuner();
    tuner.setDisplayInterval(1000 / 240);
    feed(tuner, 16.7, 1); // 60 FPS on a 240 Hz panel is a 4x slip
    expect(tuner.level).toBe(1);
  });

  it("still does not treat a slower display than the target as overload", () => {
    const tuner = new QualityTuner();
    tuner.setDisplayInterval(1000 / 240); // measured on the fast panel
    tuner.reset(); // then moved to a 60 Hz panel, which re-measures from the new cadence
    feed(tuner, 16.7, 30);
    expect(tuner.level).toBe(0);
  });

  it("ignores invalid display probes", () => {
    const tuner = new QualityTuner();
    for (const bad of [Number.NaN, 0, -1, 0.5, 500, Infinity]) tuner.setDisplayInterval(bad);
    feed(tuner, 8.33, 20);
    expect(tuner.level).toBe(0);
  });

  it("recovers one step after a long healthy stretch", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    feed(tuner, 20, 2);
    expect(tuner.level).toBe(1);
    feed(tuner, 8.33, 13);
    expect(tuner.level).toBe(0);
  });

  it("waits longer before retrying after a recovery that did not hold", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    feed(tuner, 20, 2);
    feed(tuner, 8.33, 12); // recovers
    expect(tuner.level).toBe(0);
    feed(tuner, 20, 2); // slips again straight away
    expect(tuner.level).toBe(1);
    feed(tuner, 8.33, 13); // the original wait is no longer enough
    expect(tuner.level).toBe(1);
    feed(tuner, 8.33, 13);
    expect(tuner.level).toBe(0);
  });

  it("rebaselines after reset so a slower display is not mistaken for overload", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3); // 120 Hz display
    tuner.reset(); // window moved to a 60 Hz display
    feed(tuner, 16.7, 20);
    expect(tuner.level).toBe(0);
  });

  it("keeps the current level across a reset", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    feed(tuner, 20, 2);
    expect(tuner.level).toBe(1);
    tuner.reset();
    expect(tuner.level).toBe(1);
  });

  it("ignores pauses and invalid intervals", () => {
    const tuner = new QualityTuner();
    feed(tuner, 8.33, 3);
    for (let i = 0; i < 90 * 5; i++) tuner.record(5000);
    tuner.record(NaN);
    tuner.record(-1);
    expect(tuner.level).toBe(0);
  });
});
