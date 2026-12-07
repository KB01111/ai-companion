import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AppControls } from "@/copilot/InterfaceActions";

import { conversation } from "../../tests/fixtures";

const h = vi.hoisted(() => {
  const handlers: Record<string, (e: { payload: unknown }) => void> = {};
  const listen = (name: string) => (cb: (e: { payload: unknown }) => void) => {
    const install = () => {
      handlers[name] = cb;
      return () => delete handlers[name];
    };
    return h.registration ? h.registration.then(install) : Promise.resolve(install());
  };
  return {
    role: "companion",
    registration: undefined as Promise<void> | undefined,
    handlers,
    events: {
      visibilityChanged: () => ({ listen: listen("visibility") }),
      presentationChanged: () => ({ listen: listen("presentation") }),
      navigate: () => ({ listen: listen("navigate") }),
    },
    aui: { remoteId: "conv1", title: "Planning" },
    switchToNewThread: vi.fn(),
    switchToThread: vi.fn(),
    rename: vi.fn(),
    api: {
      hideCompanion: vi.fn(),
      showCompanion: vi.fn(),
      showMain: vi.fn(),
      setOverlayOpen: vi.fn(),
      setNavigationReady: vi.fn(),
      updateSettings: vi.fn(),
      setPresentation: vi.fn(),
    },
    interfaceProps: {
      current: undefined as
        | undefined
        | {
            controls: AppControls;
            facts: { description: string; value: string }[];
          },
    },
  };
});

vi.mock("@/bindings", () => ({ events: h.events }));
vi.mock("@/features/window-controls/window-role", () => ({
  windowRole: () => h.role,
  conversationSelectionKey: () =>
    h.role === "main" ? "lastMainConversationId" : "lastCompanionConversationId",
  nativeEventWindow: () => ({ label: h.role }),
}));
vi.mock("@/lib/tauri", () => ({
  api: h.api,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threads: () => ({ switchToNewThread: h.switchToNewThread, switchToThread: h.switchToThread }),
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
vi.mock("@/copilot/InterfaceActions", () => ({
  default: (props: NonNullable<typeof h.interfaceProps.current>) => {
    h.interfaceProps.current = props;
    return <div data-testid="interface-actions" />;
  },
}));

import { putConversation, conversationStore } from "@/features/conversations/conversation-store";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { noticeStore } from "@/features/notices/notice-store";
import { settingsDialogStore, visibilityStore } from "@/features/window-controls/window-state";

import { Companion } from "./Companion";

beforeEach(() => {
  h.role = "companion";
  h.registration = undefined;
  h.api.setNavigationReady.mockReset().mockResolvedValue(undefined);
  h.api.showMain.mockReset().mockResolvedValue(undefined);
  h.api.showCompanion.mockReset().mockResolvedValue(undefined);
  h.api.setOverlayOpen.mockReset().mockResolvedValue(undefined);
  h.switchToThread.mockReset();
  h.aui.remoteId = "conv1";
  h.aui.title = "Planning";
  h.interfaceProps.current = undefined;
  h.switchToNewThread.mockReset();
  h.rename.mockReset().mockResolvedValue(undefined);
  h.api.hideCompanion.mockReset();
  // Like the real command, answer with the full settings after applying the patch.
  h.api.updateSettings
    .mockReset()
    .mockImplementation((patch: object) => Promise.resolve({ ...settingsStore.get(), ...patch }));
  h.api.setPresentation.mockReset().mockResolvedValue(undefined);
  settingsStore.set({
    ...DEFAULT_SETTINGS,
    presentation: "expanded",
    lastCompanionConversationId: "conv1",
  });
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
  it("waits for listener registration before accepting queued navigation", async () => {
    let registered!: () => void;
    h.registration = new Promise<void>((resolve) => {
      registered = resolve;
    });
    render(<Companion />);
    expect(h.api.setNavigationReady).not.toHaveBeenCalledWith(true);
    await act(async () => registered());
    await waitFor(() => expect(h.api.setNavigationReady).toHaveBeenCalledWith(true));
    expect(h.handlers["navigate"]).toBeDefined();
  });

  it("does not accept navigation if delayed registration completes after unmount", async () => {
    let registered!: () => void;
    h.registration = new Promise<void>((resolve) => {
      registered = resolve;
    });
    const view = render(<Companion />);
    view.unmount();
    await act(async () => registered());
    expect(h.api.setNavigationReady).not.toHaveBeenCalledWith(true);
    expect(h.api.setNavigationReady).toHaveBeenCalledWith(false);
    expect(h.handlers["navigate"]).toBeUndefined();
  });
  it("leaves main visible on Escape and persists only main's selected conversation", async () => {
    h.role = "main";
    render(<Companion />);
    press("Escape");
    expect(h.api.hideCompanion).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(h.api.updateSettings).toHaveBeenCalledWith({ lastMainConversationId: "conv1" }),
    );
    expect(settingsStore.get().lastCompanionConversationId).toBe("conv1");
  });

  it("opens companion settings in main with the requested section", () => {
    render(<Companion />);
    h.interfaceProps.current!.controls.openSettings("providers");
    expect(h.api.showMain).toHaveBeenCalledWith({ target: "settings", section: "providers" });
    expect(settingsDialogStore.get().open).toBe(false);
  });

  it("selects the exact conversation sent to main", async () => {
    h.role = "main";
    render(<Companion />);
    await waitFor(() => expect(h.handlers["navigate"]).toBeDefined());
    act(() => h.handlers["navigate"]!({ payload: { target: "conversation", id: "conv7" } }));
    expect(h.switchToThread).toHaveBeenCalledWith("conv7");
  });
  it("hides the window on Escape", () => {
    render(<Companion />);
    press("Escape");
    expect(h.api.hideCompanion).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape to an open dialog or menu instead of hiding the window underneath it", async () => {
    render(<Companion />);
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    document.body.append(dialog);
    await waitFor(() => expect(h.api.setOverlayOpen).toHaveBeenCalledWith(true));
    press("Escape");
    expect(h.api.hideCompanion).not.toHaveBeenCalled();
    dialog.remove();
    await waitFor(() => expect(h.api.setOverlayOpen).toHaveBeenCalledWith(false));
    press("Escape");
    expect(h.api.hideCompanion).toHaveBeenCalledTimes(1);
  });

  it("ignores non-overlay text streaming mutations in the overlay observer", async () => {
    render(<Companion />);
    const spy = vi.spyOn(document, "querySelector");
    const stream = document.createElement("p");
    document.body.append(stream);
    stream.append(document.createTextNode("chunk 1"));
    stream.append(document.createTextNode("chunk 2"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(spy).not.toHaveBeenCalledWith(expect.stringContaining('role="dialog"'));
    stream.remove();
    spy.mockRestore();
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
    h.role = "main";
    render(<Companion />);
    await waitFor(() => expect(h.handlers["navigate"]).toBeDefined());
    act(() => h.handlers["navigate"]!({ payload: { target: "settings", section: "general" } }));
    expect(settingsDialogStore.get().open).toBe(true);
    act(() => h.handlers["navigate"]!({ payload: { target: "new-conversation" } }));
    expect(h.switchToNewThread).toHaveBeenCalledTimes(1);
  });

  it("follows the native window's visibility and mode", async () => {
    render(<Companion />);
    await waitFor(() => expect(h.handlers["visibility"]).toBeDefined());
    act(() => h.handlers["visibility"]!({ payload: { visible: false } }));
    expect(visibilityStore.get()).toBe(false);
    act(() => h.handlers["presentation"]!({ payload: { mode: "panel" } }));
    expect(settingsStore.get().presentation).toBe("panel");
  });

  it("refocuses when raised, while ordinary native visibility reconciliation preserves control focus", async () => {
    render(<Companion />);
    await waitFor(() => expect(h.handlers["visibility"]).toBeDefined());
    const other = document.createElement("button");
    document.body.append(other);
    other.focus();
    act(() => h.handlers["visibility"]!({ payload: { visible: true, focus_composer: false } }));
    expect(other).toHaveFocus();
    act(() => h.handlers["visibility"]!({ payload: { visible: true, focus_composer: true } }));
    expect(screen.getByLabelText("composer")).toHaveFocus();
    other.remove();
  });

  it("remembers which conversation is open, once", async () => {
    h.aui.remoteId = "conv2";
    const { rerender } = render(<Companion />);
    await waitFor(() =>
      expect(h.api.updateSettings).toHaveBeenCalledWith({ lastCompanionConversationId: "conv2" }),
    );
    h.api.updateSettings.mockClear();
    settingsStore.set({ ...settingsStore.get(), lastCompanionConversationId: "conv2" });
    rerender(<Companion />);
    expect(h.api.updateSettings).not.toHaveBeenCalled();
  });
});

describe("Local interface actions", () => {
  async function mounted() {
    render(<Companion />);
    expect(screen.getByTestId("interface-actions")).toBeInTheDocument();
    return screen.findByTestId("interface-actions");
  }

  it("registers on first mount", async () => {
    expect(await mounted()).toBeInTheDocument();
  });

  it("tells the assistant only facts about the app, as labelled values", async () => {
    putConversation(conversation({ id: "conv1", workspacePath: "C:\\Users\\me\\proj" }));
    settingsStore.set({
      ...DEFAULT_SETTINGS,
      theme: "light",
      presentation: "expanded",
    });
    await mounted();
    const facts = Object.fromEntries(
      h.interfaceProps.current!.facts.map((f) => [f.description, f.value]),
    );
    expect(Object.values(facts)).toEqual(["light", "companion", "Planning", "yes"]);
    // The workspace path itself is not shared: only whether one is selected.
    expect(JSON.stringify(facts)).not.toContain("proj");
  });

  it("gives interface actions that really change the app", async () => {
    await mounted();
    const controls = h.interfaceProps.current!.controls;
    await controls.setTheme("light");
    expect(h.api.updateSettings).toHaveBeenCalledWith({ theme: "light" });
    await controls.renameConversation("Renamed");
    expect(h.rename).toHaveBeenCalledWith("Renamed");
    controls.newConversation();
    expect(h.switchToNewThread).toHaveBeenCalled();
    await controls.setWindowMode("panel");
    expect(h.api.showCompanion).toHaveBeenCalled();
    await controls.setWindowMode("expanded");
    expect(h.api.showMain).toHaveBeenCalledWith({ target: "conversation", id: "conv1" });
  });

  it("opens only real settings sections, whatever the model asks for", async () => {
    h.role = "main";
    await mounted();
    const { openSettings } = h.interfaceProps.current!.controls;
    openSettings("providers");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "providers" });
    openSettings("../../admin");
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "general" });
  });
});
