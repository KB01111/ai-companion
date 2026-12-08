import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
const list = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({
  api: { listProviders: list },
  errorMessage: (e: Error) => e.message,
}));
vi.mock("@/features/window-controls/window-state", () => ({
  openSettings: vi.fn(),
  useWindowVisible: () => false,
}));
import { refreshProviders } from "@/features/settings/providers-store";
import { Welcome } from "./Welcome";
it("offers retry after provider loading fails instead of treating the failure as an empty account", async () => {
  list.mockRejectedValueOnce(new Error("Provider list unavailable")).mockResolvedValue([]);
  await refreshProviders().catch(() => undefined);
  render(<Welcome />);
  expect(screen.getByRole("alert")).toHaveTextContent("Provider list unavailable");
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("button", { name: "Add an API key" })).toBeInTheDocument();
});
