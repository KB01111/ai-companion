import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { visibilityStore } from "@/features/window-controls/window-state";
import { GraphicsSettings } from "@/features/settings/GraphicsSettings";
import { api } from "@/lib/tauri";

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
  Reflect.deleteProperty(navigator, "getBattery");
  vi.restoreAllMocks();
});

const blobs = (root: HTMLElement) => root.querySelectorAll(".css-backdrop-field");

describe("AuroraBackground", () => {
  it("shows a static background instead of stale FPS when reduced motion stops animation", () => {
    graphicsStatusStore.set({
      ...initialGraphicsStatus,
      mode: "webgpu-worker",
      fps: 120,
      targetFps: 120,
    });
    render(<GraphicsSettings />);
    expect(screen.getByText("120.0 FPS (submitted)")).toBeInTheDocument();
    act(() => graphicsStatusStore.update((s) => ({ ...s, targetFps: 1 })));
    expect(screen.getByText("Static (reduced motion)")).toBeInTheDocument();
    expect(screen.queryByText("120.0 FPS (submitted)")).not.toBeInTheDocument();
  });

  it("applies each quality button immediately even when the battery is not charging", async () => {
    Object.defineProperty(navigator, "getBattery", {
      configurable: true,
      value: async () => Object.assign(new EventTarget(), { charging: false, level: 0.1 }),
    });
    vi.spyOn(api, "updateSettings").mockImplementation(async () => settingsStore.get());
    render(
      <>
        <AuroraBackground />
        <GraphicsSettings />
      </>,
    );
    // Let the battery API settle before selecting a profile.
    await act(async () => {});
    for (const [label, profile, fps] of [
      ["Ultra", "ultra", 240],
      ["High", "high", 120],
      ["Balanced", "balanced", 60],
      ["Eco", "eco", 30],
    ] as const) {
      const button = screen.getByRole("radio", { name: new RegExp(label) });
      fireEvent.click(button);
      await waitFor(() => {
        expect(button).toHaveAttribute("aria-checked", "true");
        expect(graphicsStatusStore.get()).toMatchObject({
          effectiveProfile: profile,
          targetFps: fps,
        });
      });
    }
  });

  it("applies the max frame rate chosen in the quality settings, and persists it", async () => {
    const update = vi
      .spyOn(api, "updateSettings")
      .mockImplementation(async (patch) => ({ ...settingsStore.get(), ...patch }) as never);
    render(
      <>
        <AuroraBackground />
        <GraphicsSettings />
      </>,
    );
    await waitFor(() => expect(graphicsStatusStore.get().targetFps).toBe(60)); // Auto = balanced
    fireEvent.change(screen.getByRole("combobox", { name: "Max frame rate" }), {
      target: { value: "144" },
    });
    await waitFor(() => expect(graphicsStatusStore.get().targetFps).toBe(144));
    expect(update).toHaveBeenCalledWith({ maxFps: 144 });
    expect(settingsStore.get().maxFps).toBe(144);
    // Back to Auto returns to the quality profile's own rate.
    fireEvent.change(screen.getByRole("combobox", { name: "Max frame rate" }), {
      target: { value: "0" },
    });
    await waitFor(() => expect(graphicsStatusStore.get().targetFps).toBe(60));
    fireEvent.change(screen.getByRole("combobox", { name: "Max frame rate" }), {
      target: { value: "custom" },
    });
    fireEvent.change(screen.getByRole("spinbutton", { name: /Custom limit/ }), {
      target: { value: "165" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(graphicsStatusStore.get().targetFps).toBe(165));
    expect(screen.getByRole("spinbutton", { name: /Custom limit/ })).toHaveValue(165);
  });

  it("drops to a low frame rate after inactivity and recovers on input", async () => {
    vi.useFakeTimers();
    try {
      settingsStore.set({ ...DEFAULT_SETTINGS, maxFps: 120 });
      render(<AuroraBackground />);
      expect(graphicsStatusStore.get().targetFps).toBe(120);
      act(() => void vi.advanceTimersByTime(31_000));
      expect(graphicsStatusStore.get().targetFps).toBe(15);
      act(() => void window.dispatchEvent(new Event("pointermove")));
      expect(graphicsStatusStore.get().targetFps).toBe(120);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the CSS gradient, animated, when WebGPU is unavailable", async () => {
    const { container } = render(<AuroraBackground />);
    await waitFor(() => expect(graphicsStatusStore.get().mode).toBe("css-fallback"));
    expect(blobs(container)).toHaveLength(2);
    expect(container.querySelector("canvas")).toBeNull();
    expect(container.innerHTML).toContain("animate-[drift_");
    expect(graphicsStatusStore.get().failure).toBeTruthy();
    act(() => settingsStore.update((s) => ({ ...s, auroraIntensity: 0.25 })));
    expect(container.querySelector(".css-backdrop")).toHaveStyle({ opacity: "0.25" });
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

  it("clears a stale auto-tuning level when effects are switched off", async () => {
    // Mount with effects on, let tuning raise the level, then switch effects off.
    render(<AuroraBackground />);
    await waitFor(() => expect(graphicsStatusStore.get().mode).toBe("css-fallback"));
    act(() => graphicsStatusStore.update((s) => ({ ...s, quality: 2 })));
    act(() => settingsStore.set({ ...DEFAULT_SETTINGS, graphicsEnabled: false }));
    expect(graphicsStatusStore.get()).toMatchObject({ mode: "off", quality: 0 });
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
