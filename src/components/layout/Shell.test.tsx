import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { AssistantRuntimeProvider, useLocalRuntime } from "@assistant-ui/react";
import { settingsDialogStore } from "@/features/window-controls/window-state";

vi.mock("@/components/chat/CompanionThread", () => ({
  CompanionThread: () => <textarea aria-label="draft" defaultValue="keep me" />,
}));
vi.mock("@/graphics/AuroraBackground", () => ({ AuroraBackground: () => null }));
vi.mock("./Titlebar", () => ({ Titlebar: () => null }));
vi.mock("@/features/conversations/ConversationDrawer", () => ({ ConversationDrawer: () => null }));
vi.mock("@/features/notices/NoticeHost", () => ({ NoticeHost: () => null }));
vi.mock("@/features/settings/SettingsDialog", () => ({ SettingsDialog: () => null }));
import { Shell } from "./Shell";
function Harness() {
  const runtime = useLocalRuntime({ run: vi.fn() });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <Shell />
    </AssistantRuntimeProvider>
  );
}

beforeEach(() => {
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: false, section: "general" });
});
it("opens directly into chat and preserves the composer node when expanding and returning", () => {
  render(<Harness />);
  const draft = screen.getByLabelText("draft");
  act(() => settingsStore.set({ ...settingsStore.get(), presentation: "expanded" }));
  expect(screen.getByLabelText("draft")).toBe(draft);
  act(() => settingsStore.set(DEFAULT_SETTINGS));
  expect(screen.getByLabelText("draft")).toBe(draft);
  expect(draft).toHaveValue("keep me");
  act(() => settingsDialogStore.set({ open: true, section: "general" }));
  expect(screen.getByLabelText("draft")).toBe(draft);
  expect(screen.queryByRole("textbox", { name: "draft" })).not.toBeInTheDocument();
  act(() => settingsDialogStore.set({ open: false, section: "general" }));
  expect(screen.getByRole("textbox", { name: "draft" })).toBe(draft);
  expect(draft).toHaveValue("keep me");
});
