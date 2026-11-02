import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const togglePresentation = vi.hoisted(() => vi.fn());
vi.mock("@/features/window-controls/window-state", () => ({
  togglePresentation,
  toggleAlwaysOnTop: vi.fn(),
  openSettings: vi.fn(),
}));
import { Titlebar } from "./Titlebar";
it("exposes native drag regions on title chrome and keeps every chat control available in panel mode", () => {
  render(
    <Titlebar
      title="My chat"
      expanded={false}
      onToggleHistory={() => {}}
      onNewConversation={() => {}}
    />,
  );
  expect(screen.getByRole("banner")).toHaveAttribute("data-tauri-drag-region");
  expect(screen.getByText("My chat")).toHaveAttribute("data-tauri-drag-region");
  // Tauri's native bootstrap owns double-click maximize; React must not also switch modes.
  fireEvent.doubleClick(screen.getByText("My chat"));
  expect(togglePresentation).not.toHaveBeenCalled();
  for (const name of ["Conversations", "New conversation", "Settings", "Larger view"])
    expect(screen.getByRole("button", { name })).toBeInTheDocument();
});
