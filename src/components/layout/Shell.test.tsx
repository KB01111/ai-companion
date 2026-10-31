import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";

vi.mock("@assistant-ui/react", () => ({ useAui: () => ({}), useAuiState: () => "Chat" }));
vi.mock("@/components/chat/CompanionThread", () => ({
  CompanionThread: () => <textarea aria-label="draft" defaultValue="keep me" />,
}));
vi.mock("@/graphics/AuroraBackground", () => ({ AuroraBackground: () => null }));
vi.mock("./Titlebar", () => ({ Titlebar: () => null }));
vi.mock("@/features/conversations/ConversationDrawer", () => ({ ConversationDrawer: () => null }));
vi.mock("@/features/notices/NoticeHost", () => ({ NoticeHost: () => null }));
vi.mock("@/features/settings/SettingsDialog", () => ({ SettingsDialog: () => null }));
import { Shell } from "./Shell";

beforeEach(() => settingsStore.set(DEFAULT_SETTINGS));
it("opens directly into chat and preserves the composer node when expanding and returning", () => {
  render(<Shell />);
  const draft = screen.getByLabelText("draft");
  act(() => settingsStore.set({ ...settingsStore.get(), presentation: "expanded" }));
  expect(screen.getByLabelText("draft")).toBe(draft);
  act(() => settingsStore.set(DEFAULT_SETTINGS));
  expect(screen.getByLabelText("draft")).toBe(draft);
  expect(draft).toHaveValue("keep me");
});
