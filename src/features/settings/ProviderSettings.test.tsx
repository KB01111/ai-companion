import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({
  testProvider: vi.fn(),
  saveApiKey: vi.fn(),
  listModels: vi.fn(),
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
const provider = {
  id: "openai",
  label: "OpenAI",
  hasKey: false,
  endpoint: "https://api.openai.com/v1",
  defaultEndpoint: "https://api.openai.com/v1",
  customEndpoint: false,
};
beforeEach(async () => {
  Object.values(h).forEach((fn) => fn.mockReset());
  h.listProviders.mockResolvedValue([provider]);
  h.accountProxyStatus.mockResolvedValue({ supported: false });
  h.localAiStatus.mockResolvedValue({ supported: false });
  h.testProvider.mockResolvedValue("Connected");
  h.saveApiKey.mockResolvedValue(undefined);
  h.listModels.mockResolvedValue([
    { id: "chosen-model", name: "Chosen model", contextWindow: null },
  ]);
  h.updateSettings.mockResolvedValue({
    ...DEFAULT_SETTINGS,
    defaultProvider: "openai",
    defaultModel: "chosen-model",
  });
  settingsStore.set(DEFAULT_SETTINGS);
  await refreshProviders();
});
it("guides a new key through testing, secure save and choosing a default chat model", async () => {
  render(<ProviderSettings />);
  await userEvent.type(screen.getByLabelText("OpenAI API key"), "new-secret");
  await userEvent.click(screen.getByRole("button", { name: "Test and choose model" }));
  await screen.findByLabelText("OpenAI chat model");
  expect(h.testProvider).toHaveBeenCalledWith("openai", "new-secret");
  expect(h.saveApiKey).toHaveBeenCalledWith("openai", "new-secret");
  expect(h.testProvider.mock.invocationCallOrder[0]).toBeLessThan(
    h.saveApiKey.mock.invocationCallOrder[0]!,
  );
  await userEvent.selectOptions(screen.getByLabelText("OpenAI chat model"), "chosen-model");
  await userEvent.click(screen.getByRole("button", { name: "Use model" }));
  await waitFor(() => expect(settingsStore.get().defaultModel).toBe("chosen-model"));
  expect(screen.getByLabelText("OpenAI API key")).toHaveValue("");
});
it("does not save or discover models after a failed connectivity test", async () => {
  h.testProvider.mockRejectedValue(new Error("Unauthorized"));
  render(<ProviderSettings />);
  await userEvent.type(screen.getByLabelText("OpenAI API key"), "bad-secret");
  await userEvent.click(screen.getByRole("button", { name: "Test and choose model" }));
  await screen.findByRole("alert");
  expect(h.saveApiKey).not.toHaveBeenCalled();
  expect(h.listModels).not.toHaveBeenCalled();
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
  expect(screen.getByText(/ChatGPT, Claude, Grok or Meta AI sign-in/)).toBeInTheDocument();
  expect(screen.getByText(/an account can be limited or closed/)).toBeInTheDocument();
  await userEvent.type(screen.getByLabelText("Accounts client key"), "local-client-key");
  await userEvent.click(screen.getByRole("button", { name: "Test and choose model" }));
  await screen.findByLabelText("Accounts chat model");
  expect(h.testProvider).toHaveBeenCalledWith("accounts", "local-client-key");
  expect(h.saveApiKey).toHaveBeenCalledWith("accounts", "local-client-key");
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
  expect(screen.getByText(/Run an open model on this PC with no account/)).toBeInTheDocument();
  expect(screen.getByText("Use Unsloth Studio or another server instead")).toBeInTheDocument();
  expect(screen.getByPlaceholderText("Filled in by Set up for me")).toBeInTheDocument();
  await userEvent.type(screen.getByLabelText("Local AI client key"), "studio-key");
  await userEvent.click(screen.getByRole("button", { name: "Test and choose model" }));
  await screen.findByLabelText("Local AI chat model");
  expect(h.testProvider).toHaveBeenCalledWith("localai", "studio-key");
  expect(h.saveApiKey).toHaveBeenCalledWith("localai", "studio-key");
});
