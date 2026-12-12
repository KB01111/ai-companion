import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ProviderStatus } from "@/bindings";

import { conversation } from "../../../tests/fixtures";

const h = vi.hoisted(() => {
  // What the mocked assistant-ui hooks report; tests change it.
  const aui: { remoteId: string | undefined; hasMessages: boolean } = {
    remoteId: "conv1",
    hasMessages: false,
  };
  return {
    aui,
    api: {
      listModels: vi.fn(),
      setConversationModel: vi.fn(),
      updateSettings: vi.fn(),
      getSettings: vi.fn(),
      listProviders: vi.fn(),
      setPresentation: vi.fn(),
      editContext: vi.fn(),
      getConversation: vi.fn(),
    },
  };
});
vi.mock("@/bindings", () => ({ events: {} }));
vi.mock("@/lib/tauri", () => ({
  api: h.api,
  errorMessage: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threadListItem: () => ({ initialize: async () => ({ remoteId: "initialized-draft" }) }),
  }),
  useAuiState: (select: (s: unknown) => unknown) =>
    select({
      threadListItem: { remoteId: h.aui.remoteId },
      thread: { messages: h.aui.hasMessages ? [{}] : [] },
    }),
}));

import { conversationStore, putConversation } from "@/features/conversations/conversation-store";
import { providersStore } from "@/features/settings/providers-store";
import { DEFAULT_SETTINGS, settingsStore } from "@/features/settings/settings-store";
import { settingsDialogStore } from "@/features/window-controls/window-state";

import { ModelSelector } from "./ModelSelector";
import { setModelPickerOpen } from "./picker-state";

const provider = (id: ProviderStatus["id"], hasKey: boolean): ProviderStatus => ({
  id,
  label: {
    openai: "OpenAI",
    anthropic: "Anthropic",
    openrouter: "OpenRouter",
    opencodego: "OpenCode Go",
    commandcode: "Command Code",
    accounts: "Accounts",
    localai: "Local AI",
  }[id],
  hasKey,
  endpoint: "https://example.test/v1",
  defaultEndpoint: "https://example.test/v1",
  customEndpoint: false,
});

beforeEach(() => {
  h.aui.remoteId = "conv1";
  h.aui.hasMessages = false;
  Object.values(h.api).forEach((f) => f.mockReset());
  // Opening the picker refreshes the provider list; it must answer like the real backend does.
  h.api.listProviders.mockImplementation(() => Promise.resolve(providersStore.get()));
  h.api.listModels.mockResolvedValue([
    { id: "gpt-test", name: null, contextWindow: null },
    { id: "gpt-other", name: "Other GPT", contextWindow: 128000 },
  ]);
  h.api.setConversationModel.mockImplementation((id: string, p: string, m: string) =>
    Promise.resolve(conversation({ id, provider: p, model: m })),
  );
  h.api.getSettings.mockResolvedValue({});
  h.api.updateSettings.mockImplementation((patch: object) =>
    Promise.resolve({ ...settingsStore.get(), ...patch }),
  );
  settingsStore.set(DEFAULT_SETTINGS);
  conversationStore.set({});
  putConversation(conversation({ id: "conv1", provider: "openai", model: "gpt-test" }));
  providersStore.set([
    provider("openai", true),
    provider("anthropic", false),
    provider("openrouter", false),
  ]);
  settingsDialogStore.set({ open: false, section: "general" });
  setModelPickerOpen(false); // module state: one test must not leave the picker open for the next
});

async function openPicker() {
  await userEvent.click(screen.getByRole("button", { name: /Model: .*Change model/ }));
}

describe("ModelSelector", () => {
  it("requires an explicit custom endpoint audio contract declaration", async () => {
    providersStore.set([{ ...provider("openai", true), customEndpoint: true }]);
    h.api.editContext.mockResolvedValue({});
    h.api.getConversation.mockResolvedValue(
      conversation({ id: "conv1", provider: "openai", model: "gpt-test" }),
    );
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("button", { name: /Parameters/ }));
    expect(h.api.editContext).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Declare compatible native audio" }));
    await waitFor(() =>
      expect(h.api.editContext).toHaveBeenCalledWith("conv1", {
        type: "declareNativeAudio",
        enabled: true,
      }),
    );
  });
  it("saves the conversation context window override", async () => {
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("button", { name: /Parameters/ }));
    const input = screen.getByLabelText("Context window tokens");
    await userEvent.type(input, "8192");
    await userEvent.tab();
    expect(h.api.setConversationModel).toHaveBeenCalledWith(
      "conv1",
      "openai",
      "gpt-test",
      expect.objectContaining({ contextWindow: 8192 }),
    );
  });
  it("shows the model the conversation uses by a readable name, with the id and provider on hover", () => {
    render(<ModelSelector />);
    const trigger = screen.getByRole("button", { name: "Model: gpt-test. Change model" });
    expect(trigger).toHaveTextContent("GPT-test");
    expect(trigger).toHaveAttribute("title", "gpt-test · OpenAI");
  });

  it("asks the user to choose when nothing is configured", () => {
    conversationStore.set({});
    render(<ModelSelector />);
    expect(
      screen.getByRole("button", { name: "Model: Choose a model. Change model" }),
    ).toBeInTheDocument();
  });

  it("falls back to the default model before a conversation exists", () => {
    h.aui.remoteId = undefined;
    settingsStore.set({
      ...DEFAULT_SETTINGS,
      defaultProvider: "anthropic",
      defaultModel: "claude-test",
    });
    render(<ModelSelector />);
    expect(screen.getByRole("button", { name: /Model: claude-test/ })).toBeInTheDocument();
  });

  it("lists the provider's models, using display names where the provider has them", async () => {
    render(<ModelSelector />);
    await openPicker();
    expect(await screen.findByRole("option", { name: /gpt-test/ })).toBeInTheDocument();
    const other = screen.getByRole("option", { name: /Other GPT/ });
    expect(other).toHaveTextContent("gpt-other");
    expect(h.api.listModels).toHaveBeenCalledWith("openai", false);
    expect(screen.getByText("2 models")).toBeInTheDocument();
  });

  it("switches the conversation to the chosen model and remembers it as the default", async () => {
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(await screen.findByRole("option", { name: /Other GPT/ }));
    await waitFor(() =>
      expect(h.api.setConversationModel).toHaveBeenCalledWith("conv1", "openai", "gpt-other", {
        temperature: null,
        maxOutputTokens: null,
        contextWindow: null,
      }),
    );
    await waitFor(() => expect(conversationStore.get()["conv1"]?.model).toBe("gpt-other"));
    expect(h.api.getSettings).toHaveBeenCalled();
  });

  it.each([
    ["openai", "gpt-other", /Other GPT/, null],
    ["anthropic", "gpt-test", /^gpt-test$/, null],
    ["openai", "gpt-test", /^gpt-test$/, 128000],
  ] as const)(
    "scopes the context override to model identity: %s %s",
    async (nextProvider, nextModel, option, expected) => {
      putConversation(
        conversation({
          id: "conv1",
          provider: "openai",
          model: "gpt-test",
          modelSettings: { temperature: 0.5, maxOutputTokens: 512, contextWindow: 128000 },
        }),
      );
      providersStore.set([provider("openai", true), provider("anthropic", true)]);
      render(<ModelSelector />);
      await openPicker();
      if (nextProvider === "anthropic")
        await userEvent.click(screen.getByRole("tab", { name: /Anthropic/ }));
      await userEvent.click(await screen.findByRole("option", { name: option }));
      await waitFor(() =>
        expect(h.api.setConversationModel).toHaveBeenCalledWith("conv1", nextProvider, nextModel, {
          temperature: 0.5,
          maxOutputTokens: 512,
          contextWindow: expected,
        }),
      );
    },
  );

  it("lets the user type a model id the provider did not list", async () => {
    render(<ModelSelector />);
    await openPicker();
    await userEvent.type(
      await screen.findByPlaceholderText(/Search or type a model id/),
      "my-new-model",
    );
    await userEvent.click(await screen.findByRole("option", { name: /^Use .*my-new-model/ }));
    await waitFor(() =>
      expect(h.api.setConversationModel).toHaveBeenCalledWith(
        "conv1",
        "openai",
        "my-new-model",
        expect.anything(),
      ),
    );
  });

  it("initializes the draft before saving its explicit model choice", async () => {
    h.aui.remoteId = undefined;
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(await screen.findByRole("option", { name: /gpt-test/ }));
    await waitFor(() =>
      expect(h.api.setConversationModel).toHaveBeenCalledWith(
        "initialized-draft",
        "openai",
        "gpt-test",
        expect.anything(),
      ),
    );
    expect(h.api.updateSettings).not.toHaveBeenCalled();
  });

  it("points to Settings instead of listing models when the provider has no key", async () => {
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("tab", { name: /Anthropic/ }));
    expect(screen.getByText(/Add an API key for Anthropic/)).toBeInTheDocument();
    expect(h.api.listModels).not.toHaveBeenCalledWith("anthropic", expect.anything());
    await userEvent.click(screen.getByRole("button", { name: /Add API key/ }));
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "providers" });
  });

  it("shows why the model list could not be loaded", async () => {
    h.api.listModels.mockRejectedValue(new Error("The provider rejected the API key."));
    render(<ModelSelector />);
    await openPicker();
    expect(await screen.findByText("The provider rejected the API key.")).toBeInTheDocument();
  });

  it("shows which providers have a key", async () => {
    render(<ModelSelector />);
    await openPicker();
    const tabs = within(screen.getByRole("tablist", { name: "Provider" }));
    expect(tabs.getByRole("tab", { name: /OpenAI/ })).toContainElement(
      screen.getAllByLabelText("key saved")[0]!,
    );
    // Anthropic, OpenRouter, OpenCode Go, Command Code, and the accounts and local AI providers,
    // which have a tab even before they are set up.
    expect(screen.getAllByLabelText("no key")).toHaveLength(6);
  });

  it("offers to connect accounts instead of asking for an API key", async () => {
    providersStore.set([provider("openai", true), provider("accounts", false)]);
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("tab", { name: /Accounts/ }));
    expect(screen.getByText(/ChatGPT, Claude, Grok or Meta AI sign-in/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Connect accounts" })).toBeInTheDocument();
    expect(h.api.listModels).not.toHaveBeenCalledWith("accounts", expect.anything());
  });

  it("offers to set up the local AI instead of asking for an API key", async () => {
    providersStore.set([provider("openai", true), provider("localai", false)]);
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("tab", { name: /Local AI/ }));
    expect(screen.getByText(/Run an open model on this PC/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Set up local AI" }));
    expect(settingsDialogStore.get()).toEqual({ open: true, section: "providers" });
    expect(h.api.listModels).not.toHaveBeenCalledWith("localai", expect.anything());
  });

  it("warns that switching provider mid-conversation affects only later messages", async () => {
    h.aui.hasMessages = true;
    providersStore.set([
      provider("openai", true),
      provider("anthropic", true),
      provider("openrouter", false),
    ]);
    render(<ModelSelector />);
    await openPicker();
    await userEvent.click(screen.getByRole("tab", { name: /Anthropic/ }));
    expect(await screen.findByText(/already has messages/)).toHaveTextContent(/next/i);
  });
});
