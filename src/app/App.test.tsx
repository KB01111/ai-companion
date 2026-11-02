import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import type { Navigate } from "@/bindings";
import { useWindowEvents } from "@/features/window-controls/window-state";

import { conversation } from "../../tests/fixtures";

const { api, native } = vi.hoisted(() => ({
  api: {
    appReady: vi.fn(),
    setNavigationReady: vi.fn(),
    getSettings: vi.fn(),
    listProviders: vi.fn(),
    listConversations: vi.fn(),
    getConversation: vi.fn(),
    listUnsavedRuns: vi.fn(),
    hideCompanion: vi.fn(),
    controlMain: vi.fn(),
  },
  native: { present: true, role: "main" },
}));
const windowEvents = vi.hoisted(() => {
  const handlers: Record<string, (event: { payload: unknown }) => void> = {};
  const listen = (name: string) => (handler: (event: { payload: unknown }) => void) => {
    const install = () => {
      handlers[name] = handler;
      return () => delete handlers[name];
    };
    return windowEvents.registration
      ? windowEvents.registration.then(install)
      : Promise.resolve(install());
  };
  return {
    handlers,
    registration: undefined as Promise<void> | undefined,
    events: {
      visibilityChanged: () => ({ listen: listen("visibility") }),
      presentationChanged: () => ({ listen: listen("presentation") }),
      navigate: () => ({ listen: listen("navigate") }),
    },
  };
});
vi.mock("@/bindings", () => ({ events: windowEvents.events }));
vi.mock("@/lib/tauri", () => ({
  api,
  hasNativeBackend: () => native.present,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@/features/window-controls/window-role", () => ({
  windowRole: () => native.role,
  conversationSelectionKey: () =>
    native.role === "main" ? "lastMainConversationId" : "lastCompanionConversationId",
  nativeEventWindow: () => ({ label: native.role }),
}));

const runtimeProps = vi.fn();
vi.mock("@/runtime/assistant-runtime", () => ({
  AssistantRuntime: (props: { threadId: string | undefined; children: React.ReactNode }) => {
    runtimeProps(props.threadId);
    return <div data-testid="runtime">{props.children}</div>;
  },
}));

const crash = { on: false };
vi.mock("./Companion", () => ({
  Companion: () => {
    if (crash.on) throw new Error("boom in the window");
    const [destination, setDestination] = useState<Navigate>();
    useWindowEvents({ onNavigate: setDestination });
    return (
      <div data-testid="companion">{destination ? JSON.stringify(destination) : "companion"}</div>
    );
  },
}));

import { conversationStore } from "@/features/conversations/conversation-store";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";

import { App } from "./App";

beforeEach(() => {
  native.present = true;
  native.role = "main";
  crash.on = false;
  Object.values(api).forEach((f) => f.mockReset());
  api.appReady.mockResolvedValue(undefined);
  api.setNavigationReady.mockResolvedValue(undefined);
  windowEvents.registration = undefined;
  api.getSettings.mockResolvedValue({});
  api.listProviders.mockResolvedValue([]);
  api.listConversations.mockResolvedValue([]);
  api.getConversation.mockRejectedValue({ code: "not_found" });
  api.listUnsavedRuns.mockResolvedValue([]);
  runtimeProps.mockReset();
  settingsStore.set(DEFAULT_SETTINGS);
  conversationStore.set({});
  document.documentElement.className = "";
});

describe("App boot", () => {
  it("bootstraps companion from its own last thread without taking main's selection", async () => {
    native.role = "companion";
    api.getSettings.mockResolvedValue({
      lastMainConversationId: "large",
      lastCompanionConversationId: "small",
    });
    api.getConversation.mockResolvedValue(conversation({ id: "small" }));
    render(<App />);
    await screen.findByTestId("companion");
    expect(api.getConversation).toHaveBeenCalledWith("small");
    expect(runtimeProps).toHaveBeenLastCalledWith("small");
    expect(settingsStore.get().lastMainConversationId).toBe("large");
  });

  it("does not migrate the legacy main thread into companion", async () => {
    native.role = "companion";
    api.getSettings.mockResolvedValue({ lastConversationId: "legacy" });
    render(<App />);
    await screen.findByTestId("companion");
    expect(api.getConversation).not.toHaveBeenCalled();
    expect(runtimeProps).toHaveBeenLastCalledWith(undefined);
  });
  it("shows the window once settings are loaded, and tells the backend the first frame is on screen", async () => {
    render(<App />);
    expect(await screen.findByTestId("companion")).toBeInTheDocument();
    await waitFor(() => expect(api.appReady).toHaveBeenCalledTimes(1));
  });

  it("continues the conversation that was open last time", async () => {
    api.getSettings.mockResolvedValue({ lastConversationId: "conv-7" });
    api.getConversation.mockResolvedValue(conversation({ id: "conv-7" }));
    render(<App />);
    await screen.findByTestId("companion");
    expect(runtimeProps).toHaveBeenLastCalledWith("conv-7");
    expect(conversationStore.get()["conv-7"]).toBeDefined();
    expect(api.listConversations).not.toHaveBeenCalled();
  });

  it("starts fresh when the remembered conversation no longer exists", async () => {
    api.getSettings.mockResolvedValue({ lastConversationId: "deleted" });
    api.listConversations.mockResolvedValue([conversation({ id: "other" })]);
    render(<App />);
    await screen.findByTestId("companion");
    expect(runtimeProps).toHaveBeenLastCalledWith(undefined);
  });

  it("does not turn database failures during last-thread lookup into an empty conversation", async () => {
    api.getSettings.mockResolvedValue({ lastConversationId: "older-than-first-page" });
    api.getConversation.mockRejectedValue(new Error("database damaged"));
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent("database damaged");
  });

  it("applies the saved theme", async () => {
    api.getSettings.mockResolvedValue({ theme: "light" });
    render(<App />);
    await screen.findByTestId("companion");
    await waitFor(() => expect(document.documentElement.dataset.theme).toBe("light"));
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("does not wait for the provider list to paint", async () => {
    api.listProviders.mockReturnValue(new Promise(() => undefined));
    render(<App />);
    expect(await screen.findByTestId("companion")).toBeInTheDocument();
  });
});

describe("App when startup fails", () => {
  it("shows startup failure without accepting navigation, then handles the queued destination after retry subscribes", async () => {
    let registered!: () => void;
    windowEvents.registration = new Promise<void>((resolve) => {
      registered = resolve;
    });
    api.getSettings.mockRejectedValueOnce(new Error("The database is locked."));
    api.setNavigationReady.mockImplementation((ready: boolean) => {
      if (ready)
        windowEvents.handlers["navigate"]!({
          payload: { target: "settings", section: "providers" },
        });
      return Promise.resolve();
    });
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent("The database is locked.");
    await waitFor(() => expect(api.appReady).toHaveBeenCalled());
    expect(api.setNavigationReady).not.toHaveBeenCalledWith(true);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByTestId("companion")).toHaveTextContent("companion");
    expect(api.setNavigationReady).not.toHaveBeenCalledWith(true);
    registered();
    await waitFor(() =>
      expect(screen.getByTestId("companion")).toHaveTextContent('"section":"providers"'),
    );
  });
  it("explains that the page needs the desktop app, and still reveals the window", async () => {
    native.present = false;
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/could not start/i);
    expect(alert).toHaveTextContent(/only works inside the AI Companion app/i);
    expect(api.getSettings).not.toHaveBeenCalled();
    await waitFor(() => expect(api.appReady).toHaveBeenCalled());
  });

  it("offers to try again and recovers when the backend answers", async () => {
    api.getSettings.mockRejectedValueOnce(new Error("The database is locked."));
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent("The database is locked.");

    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByTestId("companion")).toBeInTheDocument();
    expect(api.getSettings).toHaveBeenCalledTimes(2);
  });

  it("lets the user hide a window that cannot start", async () => {
    api.getSettings.mockRejectedValue(new Error("nope"));
    render(<App />);
    await userEvent.click(await screen.findByRole("button", { name: "Hide" }));
    expect(api.controlMain).toHaveBeenCalledWith("hide");
  });

  it("keeps a rendering crash inside the window instead of leaving it blank", async () => {
    crash.on = true;
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent("boom in the window");
    error.mockRestore();

    crash.on = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByTestId("companion")).toBeInTheDocument();
  });
});
