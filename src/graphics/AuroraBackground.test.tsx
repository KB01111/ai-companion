import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { visibilityStore } from "@/features/window-controls/window-state";

import { AuroraBackground } from "./AuroraBackground";
import { graphicsStatusStore, initialGraphicsStatus } from "./status";

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  visibilityStore.set(true);
  graphicsStatusStore.set(initialGraphicsStatus);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  Reflect.deleteProperty(navigator, "gpu");
});

const blobs = (root: HTMLElement) => root.querySelectorAll(".blur-3xl");

describe("AuroraBackground", () => {
  it("shows the CSS gradient, animated, when WebGPU is unavailable", async () => {
    const { container } = render(<AuroraBackground />);
    await waitFor(() => expect(graphicsStatusStore.get().mode).toBe("css-fallback"));
    expect(blobs(container)).toHaveLength(2);
    expect(container.querySelector("canvas")).toBeNull();
    expect(container.innerHTML).toContain("animate-[drift_");
    expect(graphicsStatusStore.get().failure).toBeTruthy();
  });

  it("stops animating the fallback while the window is hidden", async () => {
    const { container } = render(<AuroraBackground />);
    await waitFor(() => expect(graphicsStatusStore.get().mode).toBe("css-fallback"));
    act(() => visibilityStore.set(false));
    expect(blobs(container)).toHaveLength(2);
    expect(container.innerHTML).not.toContain("animate-[drift_");
  });

  it("shows a still backdrop and starts no renderer when effects are switched off", () => {
    settingsStore.set({ ...DEFAULT_SETTINGS, graphicsEnabled: false });
    const { container } = render(<AuroraBackground />);
    expect(graphicsStatusStore.get()).toMatchObject({ mode: "off", fps: 0 });
    expect(blobs(container)).toHaveLength(2);
    expect(container.innerHTML).not.toContain("animate-[drift_");
    expect(container.querySelector("canvas")).toBeNull();
  });

  it("is hidden from assistive technology and never takes pointer input", () => {
    const { container } = render(<AuroraBackground />);
    const root = container.firstElementChild as HTMLElement;
    expect(root).toHaveAttribute("aria-hidden", "true");
    expect(root.className).toContain("pointer-events-none");
  });

  it("removes its renderer when unmounted", async () => {
    const { unmount, container } = render(<AuroraBackground />);
    await waitFor(() => expect(graphicsStatusStore.get().mode).toBe("css-fallback"));
    unmount();
    expect(container.querySelector("canvas")).toBeNull();
  });
});
