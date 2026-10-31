import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
const { check } = vi.hoisted(() => ({ check: vi.fn() }));
vi.mock("@/lib/tauri", () => ({
  api: { getAppInfo: () => Promise.resolve({ version: "1" }), checkForUpdates: check },
  errorMessage: (e: Error) => e.message,
}));
vi.mock("./DataSettings", () => ({ DataSettings: () => null }));
import { AboutSettings } from "./AboutSettings";
it("checks separately, requires confirmation, and allows retry after an install failure", async () => {
  check.mockResolvedValue({ available: true, version: "2", message: "Available" });
  render(<AboutSettings />);
  await userEvent.click(screen.getByRole("button", { name: /check for updates/i }));
  expect(check).toHaveBeenLastCalledWith(false);
  await userEvent.click(await screen.findByRole("button", { name: /install update/i }));
  expect(check).toHaveBeenCalledTimes(1);
  check.mockRejectedValueOnce(new Error("Download interrupted"));
  await userEvent.click(screen.getByRole("button", { name: /confirm installation/i }));
  expect(check).toHaveBeenLastCalledWith(true);
  expect(await screen.findByRole("button", { name: /install update/i })).toBeEnabled();
});
