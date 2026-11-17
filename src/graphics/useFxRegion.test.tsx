import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";

import { fxRegistry } from "./fx-regions";
import { graphicsStatusStore, initialGraphicsStatus } from "./status";
import { useFxRegion } from "./useFxRegion";

function Probe({ level, kind = "rim" }: { level: number; kind?: "rim" | "halo" | "orb" }) {
  const fx = useFxRegion<HTMLDivElement>({ kind, level });
  return <div data-testid="probe" {...fx} />;
}

const registered = () => fxRegistry.list().map(([, entry]) => entry);

beforeEach(() => {
  settingsStore.set({ ...DEFAULT_SETTINGS });
  graphicsStatusStore.set({ ...initialGraphicsStatus, mode: "webgpu-worker" });
});

afterEach(() => {
  fxRegistry.list().forEach(([id]) => fxRegistry.remove(id));
});

describe("useFxRegion", () => {
  it("registers the element with the overlay while the GPU path is active, with no CSS fallback", () => {
    const { getByTestId } = render(<Probe level={0.7} />);
    expect(registered()).toHaveLength(1);
    expect(registered()[0]).toMatchObject({
      kind: "rim",
      level: 0.7,
      element: getByTestId("probe"),
    });
    expect(getByTestId("probe")).not.toHaveAttribute("data-fx");
    // The GPU overlay owns the glow, so the element opts out of the CSS halo.
    expect(getByTestId("probe")).toHaveAttribute("data-gpu-fx", "on");
  });

  it("starts as a GPU element while the renderer is still starting up, so the CSS never flashes", () => {
    graphicsStatusStore.set({ ...initialGraphicsStatus, mode: "off" });
    const { getByTestId } = render(<Probe level={1} />);
    expect(getByTestId("probe")).not.toHaveAttribute("data-fx");
  });

  it("follows level and kind changes and releases the element on unmount", () => {
    const { rerender, unmount } = render(<Probe level={0.3} />);
    rerender(<Probe level={1} kind="halo" />);
    expect(registered()).toHaveLength(1);
    expect(registered()[0]).toMatchObject({ kind: "halo", level: 1 });
    unmount();
    expect(registered()).toHaveLength(0);
  });

  it("does not hold a region at strength zero", () => {
    const { rerender } = render(<Probe level={1} />);
    expect(registered()).toHaveLength(1);
    rerender(<Probe level={0} />);
    expect(registered()).toHaveLength(0);
    rerender(<Probe level={0.5} />);
    expect(registered()).toHaveLength(1);
  });

  it("asks CSS to draw an animated version when WebGPU has failed", () => {
    graphicsStatusStore.set({ ...initialGraphicsStatus, mode: "css-fallback" });
    const { getByTestId } = render(<Probe level={1} />);
    expect(registered()).toHaveLength(0);
    expect(getByTestId("probe")).toHaveAttribute("data-fx", "css");
    expect(getByTestId("probe")).toHaveAttribute("data-fx-kind", "rim");
    expect(getByTestId("probe")).toHaveAttribute("data-fx-level", "high");
  });

  it("asks CSS for a still version when interface effects are switched off", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, uiEffects: false });
    const { getByTestId } = render(<Probe level={0.3} />);
    expect(registered()).toHaveLength(0);
    expect(getByTestId("probe")).toHaveAttribute("data-fx", "static");
    expect(getByTestId("probe")).toHaveAttribute("data-fx-level", "low");
  });

  it("switches between GPU and CSS when the renderer fails after startup", () => {
    const { getByTestId } = render(<Probe level={1} />);
    expect(registered()).toHaveLength(1);
    expect(getByTestId("probe")).toHaveAttribute("data-gpu-fx", "on");
    act(() => graphicsStatusStore.set({ ...initialGraphicsStatus, mode: "css-fallback" }));
    expect(registered()).toHaveLength(0);
    expect(getByTestId("probe")).toHaveAttribute("data-fx", "css");
    // The CSS path draws the glow, so the GPU opt-out must be gone.
    expect(getByTestId("probe")).not.toHaveAttribute("data-gpu-fx");
  });

  it("does not wait for a GPU path under forced colours, where the renderer is deliberately off", () => {
    vi.spyOn(window, "matchMedia").mockImplementation(
      (query) =>
        ({
          matches: query.includes("forced-colors"),
          media: query,
          addEventListener() {},
          removeEventListener() {},
        }) as unknown as MediaQueryList,
    );
    graphicsStatusStore.set({ ...initialGraphicsStatus, mode: "off" });
    const { getByTestId } = render(<Probe level={1} />);
    expect(registered()).toHaveLength(0);
    expect(getByTestId("probe")).toHaveAttribute("data-fx", "static");
  });
});
