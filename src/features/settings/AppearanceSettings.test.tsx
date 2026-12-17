import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type * as SettingsStore from "./settings-store";

/*
 * The preset chooser: every accent, the saved one marked, and choosing one saves it. Clean is the
 * preset fresh settings start on; the older presets stay right there beside it.
 */

const updateSettings = vi.fn();
vi.mock("@/lib/tauri", () => ({
  api: {
    getSettings: async () => ({}),
    updateSettings: (patch: unknown) => updateSettings(patch),
  },
  errorMessage: (e: Error) => e.message,
}));
// Save through a spy, keeping the real store that the component reads.
vi.mock("./settings-store", async (importOriginal) => {
  const actual = await importOriginal<typeof SettingsStore>();
  return { ...actual, updateSettings: (patch: unknown) => updateSettings(patch) };
});
// The chooser is what this file covers; the background controls have their own tests.
vi.mock("./GraphicsSettings", () => ({ GraphicsSettings: () => null }));

import { AppearanceSettings } from "./AppearanceSettings";
import { DEFAULT_SETTINGS, settingsStore } from "./settings-store";

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  updateSettings.mockReset().mockResolvedValue({});
});

/** A preset card, by its accessible name (the theme buttons are radios too). */
const card = (name: string) => screen.getByRole("radio", { name });

const presets = () =>
  screen.getAllByRole("radio").filter((el) => el.closest(".look-grid") !== null);

it("lists every preset, with the saved one chosen", () => {
  render(<AppearanceSettings />);
  const names = presets().map((el) => el.getAttribute("aria-label"));
  expect(names).toEqual(["Clean", "Midnight", "Aurora", "Ember", "Forest", "Rose", "Graphite"]);
  expect(card("Clean")).toHaveAttribute("aria-checked", "true");
  expect(card("Midnight")).toHaveAttribute("aria-checked", "false");
});

it("keeps one tab stop: the chosen card, as a radio group has", () => {
  settingsStore.set({ ...DEFAULT_SETTINGS, accent: "ember" });
  render(<AppearanceSettings />);
  expect(card("Ember")).toHaveAttribute("tabindex", "0");
  expect(card("Clean")).toHaveAttribute("tabindex", "-1");
});

it("saves the preset that is clicked", async () => {
  render(<AppearanceSettings />);
  await userEvent.click(card("Graphite"));
  expect(updateSettings).toHaveBeenCalledWith({ accent: "graphite" });
});

it("moves the choice with the arrow keys and wraps at the ends", async () => {
  settingsStore.set({ ...DEFAULT_SETTINGS, accent: "graphite" });
  render(<AppearanceSettings />);
  // Graphite is last, so the next step wraps to Clean, and the focus follows the choice.
  card("Graphite").focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(updateSettings).toHaveBeenCalledWith({ accent: "clean" });
  expect(card("Clean")).toHaveFocus();
});

it("paints each preview from that preset's own tokens", () => {
  render(<AppearanceSettings />);
  const midnight = card("Midnight");
  expect(within(midnight).getByText("Near-black navy, vivid blue")).toBeInTheDocument();
  expect(midnight.querySelector('[data-accent="midnight"]')).not.toBeNull();
});
