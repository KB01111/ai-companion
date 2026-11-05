import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const mock = vi.hoisted(() => ({
  research: vi.fn().mockResolvedValue("job"),
  capture: vi.fn(),
  add: vi.fn(),
  notify: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threadListItem: () => ({ getState: () => ({ remoteId: "owned-chat" }) }),
    composer: () => ({ getState: () => ({ text: "fixture topic" }), addAttachment: mock.add }),
  }),
}));
vi.mock("@/lib/tauri", () => ({
  api: { researchAction: mock.research, captureScreenshot: mock.capture },
  errorMessage: String,
}));
vi.mock("@/features/notices/notice-store", () => ({ notify: mock.notify }));
import { CapabilityActions } from "./CapabilityActions";
it("starts explicit research in the selected chat with editable input and remote-use disclosure", async () => {
  render(<CapabilityActions />);
  fireEvent.click(screen.getByRole("button", { name: "Research" }));
  expect(screen.getByText(/Tavily/)).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Search query or public URL"), {
    target: { value: "explicit topic" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Search web" }));
  await waitFor(() =>
    expect(mock.research).toHaveBeenCalledWith("owned-chat", "explicit topic", false),
  );
});
it("attaches an explicitly requested screenshot without sending the composer", async () => {
  const asset = {
    id: "shot",
    conversationId: "owned-chat",
    filename: "Screenshot.png",
    mime: "image/png",
    size: 3,
    sha256: "hash",
    projectId: null,
    provenance: "explicit-primary-display-screenshot",
  };
  mock.capture.mockResolvedValue(asset);
  render(<CapabilityActions />);
  fireEvent.click(screen.getByRole("button", { name: "Attach screenshot of primary display" }));
  await waitFor(() =>
    expect(mock.add).toHaveBeenCalledWith(expect.objectContaining({ id: "shot" })),
  );
});
