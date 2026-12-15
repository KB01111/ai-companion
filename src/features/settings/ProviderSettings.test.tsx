import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  testProvider: vi.fn(),
  saveApiKey: vi.fn(),
  listModels: vi.fn(),
  setConversationModel: vi.fn(),
  updateSettings: vi.fn(),
  listProviders: vi.fn(),
  accountProxyStatus: vi.fn(),
  localAiStatus: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({ useAuiState: () => undefined }));
vi.mock("@/lib/tauri", () => ({ api: h, errorMessage: (e: unknown) => String(e) }));
import { ProviderSettings } from "./ProviderSettings";
import { refreshProviders } from "./providers-store";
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

async function openProvider(label: string) {
  await userEvent.click(screen.getByRole("button", { name: new RegExp(`^${label}`) }));
}

const PICKER_TRIGGER = /^(Choose a model|Change model)$/;

/** The picker is a popover in a portal, so it is found by its slot rather than by role. */
async function openPicker() {
  await userEvent.click(screen.getByRole("button", { name: PICKER_TRIGGER }));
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
});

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
