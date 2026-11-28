import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({
  start: vi.fn().mockResolvedValue("session"),
  control: vi.fn().mockResolvedValue(undefined),
  image: vi.fn().mockResolvedValue("image-job"),
  gallery: vi.fn().mockResolvedValue([]),
  page: vi.fn().mockResolvedValue({ items: [], nextCursor: null }),
  sessions: vi.fn().mockResolvedValue([]),
  profile: vi.fn().mockResolvedValue({ openaiKeySet: true }),
  text: vi.fn(),
  listen: vi.fn().mockResolvedValue(() => {}),
  jobs: vi.fn().mockResolvedValue([]),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threadListItem: () => ({ getState: () => ({ remoteId: "chat" }) }),
    composer: () => ({ getState: () => ({ text: "A blue lake" }), setText: mocks.text }),
  }),
  useAuiState: (fn: (s: unknown) => unknown) => fn({ threadListItem: { remoteId: "chat" } }),
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    startVoice: mocks.start,
    voiceControl: mocks.control,
    imageAction: mocks.image,
    imageGallery: mocks.gallery,
    artifactPage: mocks.page,
    listVoiceSessions: mocks.sessions,
    getCapabilityProfile: mocks.profile,
    listAudioDevices: vi.fn().mockResolvedValue([]),
    listCapabilityJobs: mocks.jobs,
  },
  errorMessage: String,
}));
vi.mock("@/bindings", () => ({
  events: { voiceChanged: () => ({ listen: mocks.listen }) },
}));
vi.mock("@/features/window-controls/window-role", () => ({ nativeEventWindow: () => ({}) }));
import { MediaControls } from "./MediaControls";
beforeEach(() => {
  vi.clearAllMocks();
  mocks.sessions.mockResolvedValue([]);
  mocks.jobs.mockResolvedValue([]);
  mocks.profile.mockResolvedValue({ openaiKeySet: true });
  mocks.page.mockResolvedValue({ items: [], nextCursor: null });
});
it("loads image gallery through bounded artifact pages", async () => {
  mocks.page
    .mockResolvedValueOnce({ items: [], nextCursor: "older" })
    .mockResolvedValue({ items: [], nextCursor: null });
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Images" }));
  const more = await screen.findByRole("button", { name: "Load more images" });
  expect(mocks.page).toHaveBeenCalledWith("chat", null, true);
  fireEvent.click(more);
  await waitFor(() => expect(mocks.page).toHaveBeenLastCalledWith("chat", "older", true));
});
it("starts explicit dictation with raw recording opt-in and native lifecycle configuration", async () => {
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Voice and dictation" }));
  expect(screen.getByText(/Raw microphone recordings are discarded/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Start dictation" }));
  await waitFor(() =>
    expect(mocks.start).toHaveBeenCalledWith(
      "chat",
      expect.objectContaining({ mode: "dictation", saveRecording: false, stopOnHide: true }),
      expect.any(Function),
    ),
  );
});
it("observes another window's voice owner and offers working mute interrupt stop controls", async () => {
  mocks.sessions.mockResolvedValue([
    {
      id: "session",
      conversationId: "chat",
      mode: "conversation",
      phase: "recording",
      muted: false,
      ownerWindow: "companion",
      revision: 1,
      transcript: null,
    },
  ]);
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Voice and dictation" }));
  await screen.findByRole("button", { name: "Finish utterance" });
  fireEvent.click(screen.getByRole("button", { name: "Mute microphone" }));
  fireEvent.click(screen.getByRole("button", { name: "Interrupt voice" }));
  fireEvent.click(screen.getByRole("button", { name: "Stop voice" }));
  await waitFor(() =>
    expect(mocks.control.mock.calls.map((c) => c[1])).toEqual(["mute", "interrupt", "stop"]),
  );
});
it("starts image generation with explicit quality and size independently of chat tools", async () => {
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Images" }));
  fireEvent.change(screen.getByLabelText("Image quality"), { target: { value: "xhigh" } });
  await waitFor(() => expect(screen.getByRole("button", { name: "Generate image" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Generate image" }));
  await waitFor(() =>
    expect(mocks.image).toHaveBeenCalledWith(
      "chat",
      expect.objectContaining({
        prompt: "A blue lake",
        quality: "xhigh",
        size: "1024x1024",
        referenceIds: [],
      }),
    ),
  );
});
it("disables only missing OpenAI media actions with actionable setup guidance", async () => {
  mocks.profile.mockResolvedValue({ openaiKeySet: false });
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Voice and dictation" }));
  await screen.findByText(/Set up OpenAI in Settings/);
  expect(screen.getByRole("button", { name: "Start dictation" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Start voice conversation" })).toBeDisabled();
  expect(mocks.start).not.toHaveBeenCalled();
});
it("restores persisted dictation and inserts it into the composer only on request", async () => {
  mocks.jobs.mockResolvedValue([
    {
      id: "saved",
      conversationId: "chat",
      result: { type: "dictation", text: "Persisted transcript", recording: null },
    },
  ]);
  render(<MediaControls />);
  fireEvent.click(screen.getByRole("button", { name: "Voice and dictation" }));
  const use = await screen.findByRole("button", { name: "Use saved dictation" });
  expect(mocks.text).not.toHaveBeenCalled();
  fireEvent.click(use);
  expect(mocks.text).toHaveBeenCalledWith("Persisted transcript");
});
