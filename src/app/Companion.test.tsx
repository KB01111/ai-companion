import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AppControls } from "@/copilot/CopilotLayer";

import { conversation } from "../../tests/fixtures";

const h = vi.hoisted(() => {
  const handlers: Record<string, (e: { payload: unknown }) => void> = {};
  const listen = (name: string) => (cb: (e: { payload: unknown }) => void) => {
    handlers[name] = cb;
    return Promise.resolve(() => delete handlers[name]);
  };
  return {
    handlers,
    events: {
      visibilityChanged: { listen: listen("visibility") },
      presentationChanged: { listen: listen("presentation") },
      navigate: { listen: listen("navigate") },
    },
    aui: { remoteId: "conv1", title: "Planning" },
    switchToNewThread: vi.fn(),
    rename: vi.fn(),
    api: { hideCompanion: vi.fn(), updateSettings: vi.fn(), setPresentation: vi.fn() },
    copilotProps: {
      current: undefined as
        | undefined
        | {
            controls: AppControls;
            facts: { description: string; value: string }[];
            licenseKey: string;
          },
    },
  };
});

vi.mock("@/bindings", () => ({ events: h.events }));
vi.mock("@/lib/tauri", () => ({
  api: h.api,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threads: () => ({ switchToNewThread: h.switchToNewThread }),
    threadListItem: () => ({ rename: h.rename }),
  }),
  useAuiState: (select: (s: unknown) => unknown) =>
    select({ threadListItem: { remoteId: h.aui.remoteId, title: h.aui.title } }),
}));
vi.mock("@/components/layout/Shell", () => ({
  Shell: () => (
    <div>
      shell
      <textarea className="aui-composer-input" aria-label="composer" />
    </div>
  ),
}));
vi.mock("@/copilot/CopilotLayer", () => ({
  default: (props: NonNullable<typeof h.copilotProps.current>) => {
    h.copilotProps.current = props;
    return <div data-testid="copilot" />;
  },
}));

import { putConversation, conversationStore } from "@/features/conversations/conversation-store";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { noticeStore } from "@/features/notices/notice-store";
import { settingsDialogStore, visibilityStore } from "@/features/window-controls/window-state";

import { Companion } from "./Companion";

beforeEach(() => {
  h.aui.remoteId = "conv1";
  h.aui.title = "Planning";
  h.copilotProps.current = undefined;
  h.switchToNewThread.mockReset();
  h.rename.mockReset().mockResolvedValue(undefined);
  h.api.hideCompanion.mockReset();
  // Like the real command, answer with the full settings after applying the patch.
  h.api.updateSettings
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
  h.api.setPresentation.mockReset().mockResolvedValue(undefined);
  settingsStore.set({ ...DEFAULT_SETTINGS, presentation: "expanded", lastConversationId: "conv1" });
  conversationStore.set({});
  noticeStore.set([]);
  settingsDialogStore.set({ open: false, section: "general" });
  visibilityStore.set(true);
});
afterEach(() => vi.useRealTimers());

const press = (key: string, init: KeyboardEventInit = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  act(() => void window.dispatchEvent(event));
  return event;
};

describe("Companion window behaviour", () => {
  it("hides the window on Escape", () => {
    render(<Companion />);
    press("Escape");
    expect(h.api.hideCompanion).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape to an open dialog or menu instead of hiding the window underneath it", () => {
    render(<Companion />);
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    document.body.append(dialog);
    press("Escape");
    expect(h.api.hideCompanion).not.toHaveBeenCalled();
    dialog.remove();
    press("Escape");
    expect(h.api.hideCompanion).toHaveBeenCalledTimes(1);
  });

  it("ignores Escape that something else already handled, and other keys", () => {
    render(<Companion />);
    const handled = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    handled.preventDefault();
    act(() => void window.dispatchEvent(handled));
    press("Enter");
    expect(h.api.hideCompanion).not.toHaveBeenCalled();
  });

  it("puts the cursor in the composer when the window is shown", async () => {
    visibilityStore.set(false);
    render(<Companion />);
    const composer = screen.getByLabelText("composer");
    expect(composer).not.toHaveFocus();
    act(() => visibilityStore.set(true));
    await waitFor(() => expect(composer).toHaveFocus());
  });

  it("opens Settings and starts a new conversation when the tray asks", async () => {
    render(<Companion />);
    await waitFor(() => expect(h.handlers["navigate"]).toBeDefined());
    act(() => h.handlers["navigate"]!({ payload: { target: "settings" } }));
    expect(settingsDialogStore.get().open).toBe(true);
    act(() => h.handlers["navigate"]!({ payload: { target: "new-conversation" } }));
    expect(h.switchToNewThread).toHaveBeenCalledTimes(1);
  });

  it("follows the native window's visibility and mode", async () => {
    render(<Companion />);
    await waitFor(() => expect(h.handlers["visibility"]).toBeDefined());
    act(() => h.handlers["visibility"]!({ payload: { visible: false } }));
    expect(visibilityStore.get()).toBe(false);
    act(() => h.handlers["presentation"]!({ payload: { mode: "compact" } }));
    expect(settingsStore.get().presentation).toBe("compact");
  });

  it("remembers which conversation is open, once", async () => {
    h.aui.remoteId = "conv2";
    const { rerender } = render(<Companion />);
    await waitFor(() =>
      expect(h.api.updateSettings).toHaveBeenCalledWith({ lastConversationId: "conv2" }),
    );
    h.api.updateSettings.mockClear();
    settingsStore.set({ ...settingsStore.get(), lastConversationId: "conv2" });
    rerender(<Companion />);
    expect(h.api.updateSettings).not.toHaveBeenCalled();
  });
});

describe("CopilotKit layer", () => {
  async function mounted() {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    render(<Companion />);
    expect(screen.queryByTestId("copilot")).not.toBeInTheDocument(); // not needed to paint the composer
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    vi.useRealTimers();
    return screen.findByTestId("copilot");
  }

  it("loads after first paint", async () => {
    expect(await mounted()).toBeInTheDocument();
  });

  it("tells the assistant only facts about the app, as labelled values", async () => {
    putConversation(conversation({ id: "conv1", workspacePath: "C:\\Users\\me\\proj" }));
    settingsStore.set({
      ...DEFAULT_SETTINGS,
      theme: "light",
      presentation: "expanded",
      copilotkitLicenseKey: "ck_pub_1",
    });
    await mounted();
    const facts = Object.fromEntries(
      h.copilotProps.current!.facts.map((f) => [f.description, f.value]),
    );
    expect(Object.values(facts)).toEqual(["light", "expanded", "Planning", "yes"]);
    // The workspace path itself is not shared: only whether one is selected.
    expect(JSON.stringify(facts)).not.toContain("proj");
    expect(h.copilotProps.current!.licenseKey).toBe("ck_pub_1");
  });

  it("gives interface actions that really change the app", async () => {
    await mounted();
    const controls = h.copilotProps.current!.controls;
    await controls.setTheme("light");
    expect(h.api.updateSettings).toHaveBeenCalledWith({ theme: "light" });
    await controls.renameConversation("Renamed");
    expect(h.rename).toHaveBeenCalledWith("Renamed");
    controls.newConversation();
    expect(h.switchToNewThread).toHaveBeenCalled();
    await controls.setWindowMode("compact");
    expect(h.api.setPresentation).toHaveBeenCalledWith("compact");
  });

  it("opens only real settings sections, whatever the model asks for", async () => {
    await mounted();
    const { openSettings } = h.copilotProps.current!.controls;
    openSettings("providers");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "providers" });
    openSettings("../../admin");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "general" });
  });
});
