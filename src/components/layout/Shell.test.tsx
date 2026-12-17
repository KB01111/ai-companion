import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import {
  DEFAULT_SETTINGS,
  settingsStore,
  updateSettings,
} from "@/features/settings/settings-store";
import { AssistantRuntimeProvider, useLocalRuntime } from "@assistant-ui/react";
import { settingsDialogStore } from "@/features/window-controls/window-state";
import { api } from "@/lib/tauri";
import { windowRole } from "@/features/window-controls/window-role";

vi.mock("@/features/window-controls/window-role", () => ({
  windowRole: vi.fn(() => "main"),
  nativeEventWindow: () => ({}),
}));
vi.mock("@/runtime/CapabilityJobs", () => ({ CapabilityJobs: () => null }));
vi.mock("@/features/schedules/ScheduledWork", () => ({ ScheduledWork: () => null }));

vi.mock("@/components/chat/CompanionThread", () => ({
  CompanionThread: () => (
    <textarea className="aui-composer-input" aria-label="draft" defaultValue="keep me" />
  ),
}));
vi.mock("@/graphics/AuroraBackground", () => ({ AuroraBackground: () => null }));
vi.mock("./Titlebar", () => ({
  Titlebar: ({ onToggleHistory }: { onToggleHistory: () => void }) => (
    <button onClick={onToggleHistory}>Toggle navigation</button>
  ),
}));
vi.mock("@/features/notices/NoticeHost", () => ({ NoticeHost: () => null }));
vi.mock("@/features/settings/SettingsDialog", () => ({ SettingsDialog: () => null }));
import { CompanionDot } from "./CompanionDot";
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
  vi.restoreAllMocks();
  vi.mocked(windowRole).mockReturnValue("main");
  settingsStore.set(DEFAULT_SETTINGS);
  settingsDialogStore.set({ open: false, section: "general" });
  vi.spyOn(api, "updateSettings").mockImplementation(async (patch) => ({
    ...settingsStore.get(),
    sidebarCollapsed: patch.sidebarCollapsed ?? settingsStore.get().sidebarCollapsed,
  }));
});
it("focuses the visible drawer search in a narrow main window with the sidebar still mounted", async () => {
  const media = vi.spyOn(window, "matchMedia").mockReturnValue({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  } as unknown as MediaQueryList);
  const { container } = render(<Harness />);
  const sidebar = container.querySelector("[data-sidebar-collapsed]")!;
  const hiddenSearch = sidebar.querySelector("input")!;
  // The real stylesheet hides this wrapper below 960 px; jsdom does not evaluate Tailwind media rules.
  (sidebar as HTMLElement).style.display = "none";
  const draft = screen.getByLabelText("draft");
  draft.focus();
  fireEvent.keyDown(draft, { key: "k", ctrlKey: true });
  const drawer = await screen.findByRole("dialog");
  const visibleSearch = within(drawer).getByRole("searchbox", { name: "Search threads" });
  await waitFor(() => expect(visibleSearch).toHaveFocus());
  expect(hiddenSearch).not.toHaveFocus();
  expect(screen.getByLabelText("draft")).toBe(draft);
  media.mockRestore();
});
it("collapses the main sidebar and focuses search or composer without replacing the draft", async () => {
  const media = vi.spyOn(window, "matchMedia").mockReturnValue({
    matches: true,
    addEventListener: () => {},
    removeEventListener: () => {},
  } as unknown as MediaQueryList);
  const { container } = render(<Harness />);
  const draft = screen.getByLabelText("draft");
  fireEvent.keyDown(document.body, { key: "b", ctrlKey: true });
  expect(container.querySelector("[data-sidebar-collapsed]")).toHaveAttribute(
    "data-sidebar-collapsed",
    "true",
  );
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await waitFor(() => expect(settingsStore.get().sidebarCollapsed).toBe(true));
  expect(screen.getByLabelText("draft")).toBe(draft);
  expect(draft).toHaveValue("keep me");
  fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Collapse sidebar" })).toHaveAttribute(
      "aria-expanded",
      "true",
    ),
  );
  await waitFor(() =>
    expect(container.querySelector('[data-slot="aui_thread-list-search"] input')).toHaveFocus(),
  );
  fireEvent.keyDown(document.body, { key: "l", ctrlKey: true });
  await waitFor(() => expect(draft).toHaveFocus());
  media.mockRestore();
});
it("restores the collapsed preference on mount and saves header and titlebar toggles", async () => {
  vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
  settingsStore.set({ ...DEFAULT_SETTINGS, sidebarCollapsed: true });
  const { unmount } = render(<Harness />);
  fireEvent.click(screen.getByRole("button", { name: "Expand sidebar" }));
  await waitFor(() => expect(settingsStore.get().sidebarCollapsed).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Toggle navigation" }));
  await waitFor(() => expect(settingsStore.get().sidebarCollapsed).toBe(true));
  unmount();
  render(<Harness />);
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Connect a provider" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open companion" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(settingsDialogStore.get().open).toBe(true);
});
it.each(["the search icon", "Ctrl+K"])(
  "waits for a queued expansion before focusing search from %s",
  async (trigger) => {
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
    settingsStore.set({ ...DEFAULT_SETTINGS, sidebarCollapsed: true });
    let finishSave!: () => void;
    vi.mocked(api.updateSettings).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishSave = () => resolve(settingsStore.get());
        }),
    );
    // Use the real settings queue; only the native save is held open.
    const saving = updateSettings({ theme: "light" });
    const { container } = render(<Harness />);
    const sidebar = container.querySelector("[data-sidebar-collapsed]")!;
    const search = sidebar.querySelector<HTMLInputElement>(
      '[data-slot="aui_thread-list-search"] input',
    )!;
    const focus = vi.spyOn(search, "focus");
    if (trigger === "the search icon") {
      fireEvent.click(screen.getByRole("button", { name: "Search conversations" }));
    } else {
      fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
    }
    await act(async () => {
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    });
    const earlyFocusAttempts = focus.mock.calls.length;
    expect(sidebar).toHaveAttribute("data-sidebar-collapsed", "true");
    await act(async () => {
      finishSave();
      await saving;
    });
    await waitFor(() => expect(sidebar).toHaveAttribute("data-sidebar-collapsed", "false"));
    expect(earlyFocusAttempts).toBe(0);
    await waitFor(() => expect(search).toHaveFocus());
    expect(screen.getByLabelText("draft")).toHaveValue("keep me");
  },
);
it.each(["main", "companion"] as const)(
  "keeps Ctrl+B opening the drawer in a narrow %s window",
  async (role) => {
    vi.mocked(windowRole).mockReturnValue(role);
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: false } as MediaQueryList);
    settingsStore.set({ ...DEFAULT_SETTINGS, sidebarCollapsed: true });
    render(<Harness />);
    fireEvent.keyDown(document.body, { key: "b", ctrlKey: true });
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(settingsStore.get().sidebarCollapsed).toBe(true);
    expect(api.updateSettings).not.toHaveBeenCalled();
  },
);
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

it("opens recent chats from the pill without replacing the current draft", async () => {
  vi.mocked(windowRole).mockReturnValue("companion");
  const show = vi.spyOn(api, "showCompanion").mockResolvedValue(undefined);
  const hide = vi.spyOn(api, "hidePill").mockResolvedValue(undefined);
  const view = render(
    <>
      <CompanionDot />
      <Harness />
    </>,
  );
  const draft = screen.getByLabelText("draft");
  fireEvent.click(screen.getByRole("button", { name: "Hide pill" }));
  expect(hide).toHaveBeenCalledOnce();
  expect(show).not.toHaveBeenCalled();
  expect(api.updateSettings).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Open chat" }));
  expect(show).toHaveBeenCalledOnce();
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Recent chats" }));
  expect(await screen.findByRole("dialog")).toBeInTheDocument();
  expect(show).toHaveBeenCalledTimes(2);
  expect(draft).toHaveValue("keep me");
  view.unmount();
  render(<Harness />);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("expands from the previous pill bounds on a monitor left of the primary display", () => {
  const size = (x: number, y: number, width: number, height: number) => {
    vi.stubGlobal("screenX", x);
    vi.stubGlobal("screenY", y);
    vi.stubGlobal("innerWidth", width);
    vi.stubGlobal("innerHeight", height);
  };
  try {
    size(-164, 1116, 144, 48);
    vi.spyOn(window, "matchMedia").mockReturnValue({
      get matches() {
        return window.innerWidth <= 180;
      },
    } as MediaQueryList);
    const view = render(<CompanionDot />);
    const root = document.documentElement;
    expect(root.dataset.companionDocked).toBe("true");
    size(-440, 564, 420, 600);
    fireEvent(window, new Event("resize"));
    expect(root.dataset.companionOpening).toBe("pill");
    expect(root.style.getPropertyValue("--opening-inset")).toBe("552px 0px 0px 276px");
    view.unmount();
    expect(root.dataset.companionOpening).toBeUndefined();
  } finally {
    vi.unstubAllGlobals();
  }
});
