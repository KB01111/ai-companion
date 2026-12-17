import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  useAuiState: vi.fn(),
  testProvider: vi.fn(),
  saveApiKey: vi.fn(),
  listModels: vi.fn(),
  setConversationModel: vi.fn(),
  updateSettings: vi.fn(),
  listProviders: vi.fn(),
  accountProxyStatus: vi.fn(),
  accountProxyAction: vi.fn(),
  localAiStatus: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({ useAuiState: h.useAuiState }));
vi.mock("@/lib/tauri", () => ({ api: h, errorMessage: (e: unknown) => String(e) }));
import { ProviderSettings } from "./ProviderSettings";
import { providerMetadataRevision, refreshProviders } from "./providers-store";
import { settingsStore, DEFAULT_SETTINGS } from "./settings-store";

const openai = {
  id: "openai",
  label: "OpenAI",
  hasKey: false,
  endpoint: "https://api.openai.com/v1",
  defaultEndpoint: "https://api.openai.com/v1",
  customEndpoint: false,
};
const anthropic = {
  id: "anthropic",
  label: "Anthropic",
  hasKey: true,
  endpoint: "https://api.anthropic.com/v1",
  defaultEndpoint: "https://api.anthropic.com/v1",
  customEndpoint: false,
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function openProvider(label: string) {
  await userEvent.click(screen.getByRole("button", { name: new RegExp(`^${label}`) }));
}

const PICKER_TRIGGER = /^(Choose a model|Change model)$/;

/** The picker is a popover in a portal, so it is found by its slot rather than by role. */
async function openPicker(trigger = screen.getByRole("button", { name: PICKER_TRIGGER })) {
  await userEvent.click(trigger);
  return waitFor(() => {
    const node = document.querySelector<HTMLElement>('[data-slot="popover-content"]');
    if (!node) throw new Error("the model picker did not open");
    return within(node);
  });
}

beforeEach(async () => {
  Object.values(h).forEach((fn) => fn.mockReset());
  h.listProviders.mockResolvedValue([openai, anthropic]);
  h.accountProxyStatus.mockResolvedValue({ supported: false });
  h.localAiStatus.mockResolvedValue({ supported: false });
  h.testProvider.mockResolvedValue("Connected");
  h.saveApiKey.mockResolvedValue(undefined);
  h.setConversationModel.mockResolvedValue({ id: "conversation" });
  h.listModels.mockImplementation((provider: string) =>
    Promise.resolve(
      provider === "anthropic"
        ? [
            { id: "claude-sonnet-4", name: "Claude Sonnet 4", contextWindow: 200000 },
            { id: "claude-haiku-3", name: "Claude Haiku 3", contextWindow: null },
          ]
        : [{ id: "gpt-5", name: "GPT-5", contextWindow: 400000 }],
    ),
  );
  h.updateSettings.mockImplementation((patch: object) =>
    Promise.resolve({ ...DEFAULT_SETTINGS, ...patch }),
  );
  settingsStore.set(DEFAULT_SETTINGS);
  await refreshProviders();
});

it("keeps each provider closed until it is opened, one at a time", async () => {
  render(<ProviderSettings />);
  expect(screen.queryByLabelText("OpenAI API key")).not.toBeInTheDocument();
  await openProvider("OpenAI");
  expect(screen.getByLabelText("OpenAI API key")).toBeInTheDocument();
  await openProvider("Anthropic");
  expect(screen.queryByLabelText("OpenAI API key")).not.toBeInTheDocument();
  expect(screen.getByLabelText("Anthropic API key")).toBeInTheDocument();
});

it("stores a key only after the provider accepts it, then offers its models", async () => {
  render(<ProviderSettings />);
  await openProvider("OpenAI");
  await userEvent.type(screen.getByLabelText("OpenAI API key"), "new-secret");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(h.saveApiKey).toHaveBeenCalledWith("openai", "new-secret"));
  expect(h.testProvider).toHaveBeenCalledWith("openai", "new-secret");
  expect(h.testProvider.mock.invocationCallOrder[0]).toBeLessThan(
    h.saveApiKey.mock.invocationCallOrder[0]!,
  );
  expect(screen.getByLabelText("OpenAI API key")).toHaveValue("");
});

it("does not save a rejected key or list its models", async () => {
  h.testProvider.mockRejectedValue(new Error("Unauthorized"));
  render(<ProviderSettings />);
  await openProvider("OpenAI");
  await userEvent.type(screen.getByLabelText("OpenAI API key"), "bad-secret");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByRole("alert");
  expect(h.saveApiKey).not.toHaveBeenCalled();
  expect(h.listModels).not.toHaveBeenCalled();
});

it("lists models from every connected provider and applies the chosen one", async () => {
  render(<ProviderSettings />);
  const picker = await openPicker();
  expect(await picker.findByText("Claude Sonnet 4")).toBeInTheDocument();
  expect(picker.getByText("200k context")).toBeInTheDocument();
  await userEvent.click(picker.getByText("Claude Sonnet 4"));
  await waitFor(() =>
    expect(h.updateSettings).toHaveBeenCalledWith({
      defaultProvider: "anthropic",
      defaultModel: "claude-sonnet-4",
    }),
  );
  expect(h.setConversationModel).not.toHaveBeenCalled();
});

it("updates the persisted open conversation and the defaults when choosing a model", async () => {
  h.useAuiState.mockImplementation((select) =>
    select({ threadListItem: { remoteId: "conversation" } }),
  );
  h.setConversationModel.mockResolvedValue({
    id: "conversation",
    provider: "anthropic",
    model: "claude-sonnet-4",
  });
  render(<ProviderSettings />);
  const picker = await openPicker();
  await userEvent.click(await picker.findByText("Claude Sonnet 4"));
  expect(h.setConversationModel).toHaveBeenCalledWith(
    "conversation",
    "anthropic",
    "claude-sonnet-4",
    { temperature: null, maxOutputTokens: null, contextWindow: null },
  );
  await waitFor(() =>
    expect(h.updateSettings).toHaveBeenCalledWith({
      defaultProvider: "anthropic",
      defaultModel: "claude-sonnet-4",
    }),
  );
  await waitFor(() => expect(screen.queryByRole("combobox")).not.toBeInTheDocument());
});

it.each([undefined, "existing-chat"])(
  "rejects an overlong model ID (open chat: %s)",
  async (id) => {
    h.useAuiState.mockReturnValue(id);
    const longId = "m".repeat(201);
    h.listModels.mockResolvedValue([{ id: longId, name: "Overlong model", contextWindow: null }]);
    render(<ProviderSettings />);
    const picker = await openPicker();
    await userEvent.click(await picker.findByText("Overlong model"));
    expect(await picker.findByRole("alert")).toHaveTextContent("1–200 printable characters");
    expect(h.updateSettings).not.toHaveBeenCalled();
    expect(h.setConversationModel).not.toHaveBeenCalled();
  },
);

it("does not dismiss a reopened picker when an earlier choice finishes saving", async () => {
  const saved = deferred<typeof DEFAULT_SETTINGS>();
  h.updateSettings.mockReturnValue(saved.promise);
  render(<ProviderSettings />);
  const first = await openPicker();
  await userEvent.click(await first.findByText("Claude Sonnet 4"));
  expect(h.updateSettings).toHaveBeenCalledTimes(1);
  await userEvent.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("combobox")).not.toBeInTheDocument());
  const reopened = await openPicker();
  await act(async () =>
    saved.resolve({
      ...DEFAULT_SETTINGS,
      defaultProvider: "anthropic",
      defaultModel: "claude-sonnet-4",
    }),
  );
  expect(reopened.getByRole("combobox")).toBeInTheDocument();
});

it("focuses search when available and the selected provider control when it is not", async () => {
  render(<ProviderSettings />);
  const picker = await openPicker();
  expect(picker.getByRole("combobox")).toHaveFocus();
  await userEvent.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: PICKER_TRIGGER })).toHaveFocus();
  // With no connected providers, the provider control is the only useful focus target.
  h.listProviders.mockResolvedValue([{ ...openai, hasKey: false }]);
  await act(async () => refreshProviders());
  const keyless = await openPicker();
  expect(keyless.getByRole("button", { name: "All providers" })).toHaveFocus();
});

it("routes Add a key from a provider row picker to the selected provider row", async () => {
  render(<ProviderSettings />);
  await openProvider("Anthropic");
  const row = within(screen.getByRole("region", { name: "Anthropic" }));
  const picker = await openPicker(row.getByRole("button", { name: "Choose a model" }));
  await userEvent.click(picker.getByRole("button", { name: "OpenAI" }));
  await userEvent.click(picker.getByRole("button", { name: "Add a key" }));
  expect(screen.getByLabelText("OpenAI API key")).toBeVisible();
});

it("labels identical model results by provider", async () => {
  h.listProviders.mockResolvedValue([{ ...openai, hasKey: true }, anthropic]);
  await refreshProviders();
  h.listModels.mockResolvedValue([{ id: "shared", name: "Shared model", contextWindow: 100000 }]);
  render(<ProviderSettings />);
  const picker = await openPicker();
  for (const name of ["OpenAI", "Anthropic"]) {
    const group = await picker.findByRole("group", { name });
    expect(within(group).getByText("Shared model")).toBeVisible();
  }
});

it("keeps provider failures and retries visible while models are filtered", async () => {
  const retry = deferred<never>();
  h.listProviders.mockResolvedValue([{ ...openai, hasKey: true }, anthropic]);
  await refreshProviders();
  h.listModels.mockImplementation((id, force) =>
    id === "openai"
      ? force
        ? retry.promise
        : Promise.reject(new Error("Could not connect"))
      : Promise.resolve([
          { id: "sonnet", name: "Claude Sonnet", contextWindow: null },
          { id: "haiku", name: "Claude Haiku", contextWindow: null },
        ]),
  );
  render(<ProviderSettings />);
  const picker = await openPicker();
  await picker.findByText("Claude Haiku");
  await userEvent.type(picker.getByRole("combobox"), "sonnet");
  expect(picker.getByText("Claude Sonnet")).toBeVisible();
  expect(picker.queryByText("Claude Haiku")).not.toBeInTheDocument();
  expect(picker.getByRole("alert")).toHaveTextContent("OpenAI: Error: Could not connect");
  await userEvent.click(picker.getByRole("button", { name: "Retry OpenAI" }));
  expect(picker.getByText("Loading models…")).toBeVisible();
  expect(picker.queryByRole("alert")).not.toBeInTheDocument();
  await act(async () => retry.reject(new Error("Still offline")));
  expect(picker.getByRole("alert")).toHaveTextContent("OpenAI: Error: Still offline");
  expect(picker.getByRole("button", { name: "Retry OpenAI" })).toBeVisible();
});

it("queues refresh during the shared initial load and updates the header context", async () => {
  const initial = deferred<object[]>();
  const refreshed = deferred<object[]>();
  h.listModels.mockReturnValueOnce(initial.promise).mockReturnValueOnce(refreshed.promise);
  settingsStore.set({ ...DEFAULT_SETTINGS, defaultProvider: "anthropic", defaultModel: "sonnet" });
  render(<ProviderSettings />);
  const picker = await openPicker();
  await userEvent.click(picker.getByRole("button", { name: "Refresh" }));
  await userEvent.click(picker.getByRole("button", { name: "Refresh" }));
  expect(h.listModels.mock.calls).toEqual([["anthropic", false]]);
  await act(async () => initial.resolve([{ id: "sonnet", contextWindow: 100000 }]));
  expect(h.listModels.mock.calls).toEqual([
    ["anthropic", false],
    ["anthropic", true],
  ]);
  expect(picker.getByText("Loading models…")).toBeVisible();
  expect(screen.queryByText("100k context")).not.toBeInTheDocument();
  await act(async () => refreshed.resolve([{ id: "sonnet", contextWindow: 200000 }]));
  expect(screen.getAllByText("200k context")).toHaveLength(2);
  await userEvent.keyboard("{Escape}");
  h.listModels.mockResolvedValueOnce([{ id: "sonnet", contextWindow: 300000 }]);
  act(() => providerMetadataRevision.update((revision) => revision + 1));
  expect(await screen.findByText("300k context")).toBeVisible();
  expect(h.listModels).toHaveBeenLastCalledWith("anthropic", true);
});

it.each([
  { code: "provider", message: "Model or endpoint not found", allowed: true },
  {
    code: "auth",
    message: "The provider rejected the API key: Model or endpoint not found",
    allowed: false,
  },
])(
  "offers explicit unverified save only for an unsupported check: $code",
  async ({ code, message, allowed }) => {
    h.listProviders.mockResolvedValue([
      { ...openai, endpoint: "http://localhost:8888/v1", customEndpoint: true },
    ]);
    await refreshProviders();
    h.testProvider.mockRejectedValue(Object.assign(new Error(message), { code }));
    render(<ProviderSettings />);
    await openProvider("OpenAI");
    await userEvent.type(screen.getByLabelText("OpenAI API key"), "custom-key");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByRole("alert");
    expect(h.saveApiKey).not.toHaveBeenCalled();
    const save = screen.queryByRole("button", { name: "Save without verification" });
    if (allowed) {
      await userEvent.click(save!);
      expect(h.saveApiKey).toHaveBeenCalledWith("openai", "custom-key");
    } else {
      expect(save).not.toBeInTheDocument();
    }
  },
);

it("searches the whole list and narrows to one provider", async () => {
  h.listProviders.mockResolvedValue([{ ...openai, hasKey: true }, anthropic]);
  await refreshProviders();
  render(<ProviderSettings />);
  const picker = await openPicker();
  await picker.findByText("GPT-5");
  await userEvent.type(picker.getByRole("combobox"), "haiku");
  expect(await picker.findByText("Claude Haiku 3")).toBeInTheDocument();
  expect(picker.queryByText("GPT-5")).not.toBeInTheDocument();
  await userEvent.clear(picker.getByRole("combobox"));
  await userEvent.click(picker.getByRole("button", { name: "OpenAI" }));
  expect(await picker.findByText("GPT-5")).toBeInTheDocument();
  expect(picker.queryByText("Claude Sonnet 4")).not.toBeInTheDocument();
});

it("sends a keyless provider straight to the row that fixes it", async () => {
  render(<ProviderSettings />);
  const picker = await openPicker();
  await userEvent.click(picker.getByRole("button", { name: "OpenAI" }));
  expect(await picker.findByText(/OpenAI has no key yet/)).toBeInTheDocument();
  await userEvent.click(picker.getByRole("button", { name: "Add a key" }));
  expect(await screen.findByLabelText("OpenAI API key")).toBeInTheDocument();
});

it("uses a typed model id the provider does not list", async () => {
  render(<ProviderSettings />);
  const picker = await openPicker();
  await picker.findByText("Claude Sonnet 4");
  await userEvent.type(picker.getByRole("combobox"), "local-model-v2");
  await userEvent.click(await picker.findByText(/Use “local-model-v2”/));
  await waitFor(() =>
    expect(h.updateSettings).toHaveBeenCalledWith({
      defaultProvider: "anthropic",
      defaultModel: "local-model-v2",
    }),
  );
});

it("explains the accounts provider as a local server with a client key, and its account risk", async () => {
  h.listProviders.mockResolvedValue([
    {
      id: "accounts",
      label: "Accounts",
      hasKey: false,
      endpoint: "http://127.0.0.1:8317/v1",
      defaultEndpoint: "http://127.0.0.1:8317/v1",
      customEndpoint: false,
    },
  ]);
  await refreshProviders();
  render(<ProviderSettings />);
  await openProvider("Accounts");
  expect(screen.getByText(/ChatGPT, Claude, Grok or Meta AI sign-in/)).toBeInTheDocument();
  expect(screen.getByText(/an account can be limited or closed/)).toBeInTheDocument();
  await userEvent.type(screen.getByLabelText("Accounts client key"), "local-client-key");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(h.saveApiKey).toHaveBeenCalledWith("accounts", "local-client-key"));
});

it("retains a managed sign-in failure after the Accounts row is closed", async () => {
  const signIn = deferred<never>();
  h.listProviders.mockResolvedValue([{ ...openai, id: "accounts", label: "Accounts" }]);
  h.accountProxyStatus.mockResolvedValue({
    supported: true,
    installed: true,
    configured: true,
    running: true,
    signedIn: [],
  });
  h.accountProxyAction.mockReturnValue(signIn.promise);
  await refreshProviders();
  render(<ProviderSettings />);
  await openProvider("Accounts");
  await userEvent.click(await screen.findByRole("button", { name: "Sign in to ChatGPT" }));
  await openProvider("Accounts");
  await act(async () => signIn.reject(new Error("Sign-in expired")));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  await openProvider("Accounts");
  expect(screen.getByRole("alert")).toHaveTextContent("Sign-in expired");
});

it("explains the local AI as a model on this PC, with a way to use another server instead", async () => {
  h.listProviders.mockResolvedValue([
    {
      id: "localai",
      label: "Local AI",
      hasKey: false,
      endpoint: "http://127.0.0.1:8321/v1",
      defaultEndpoint: "http://127.0.0.1:8321/v1",
      customEndpoint: false,
    },
  ]);
  await refreshProviders();
  render(<ProviderSettings />);
  await openProvider("Local AI");
  expect(screen.getByText(/Run an open model on this PC with no account/)).toBeInTheDocument();
  expect(screen.getByText("Use Unsloth Studio or another server instead")).toBeInTheDocument();
  expect(screen.getByPlaceholderText("Filled in by Set up for me")).toBeInTheDocument();
  await userEvent.type(screen.getByLabelText("Local AI client key"), "studio-key");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(h.saveApiKey).toHaveBeenCalledWith("localai", "studio-key"));
});
