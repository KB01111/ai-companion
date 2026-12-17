import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const mock = vi.hoisted(() => ({
  capture: vi.fn(),
  preview: vi.fn(),
  add: vi.fn(),
  notify: vi.fn(),
}));
vi.mock("@assistant-ui/react", () => ({
  useAui: () => ({
    threadListItem: () => ({ getState: () => ({ remoteId: "owned-chat" }) }),
    composer: () => ({ addAttachment: mock.add }),
  }),
}));
vi.mock("@/runtime/thread-owner", () => ({ resolveThreadOwner: async () => "owned-chat" }));
vi.mock("@/lib/tauri", () => ({
  api: { captureScreenshot: mock.capture, readAssetPreview: mock.preview },
  errorMessage: String,
}));
vi.mock("@/features/notices/notice-store", () => ({ notify: mock.notify }));
import { SnapshotToolbar } from "./SnapshotToolbar";

const asset = {
  id: "shot",
  conversationId: "owned-chat",
  filename: "Screenshot.png",
  mime: "image/png",
  size: 3,
  sha256: "hash",
  provenance: "screenshot",
};

it("switches modes as tabs and toggles options from a menu that opens from its trigger", () => {
  render(<SnapshotToolbar onClose={vi.fn()} onPortion={vi.fn()} />);
  const portion = screen.getByRole("tab", { name: "Selected Portion" });
  fireEvent.click(portion);
  expect(portion).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tab", { name: "Entire Screen" })).toHaveAttribute(
    "aria-selected",
    "false",
  );

  const options = screen.getByRole("button", { name: "Options" });
  fireEvent.click(options);
  expect(options).toHaveAttribute("aria-expanded", "true");
  const timer = screen.getByRole("menuitemcheckbox", { name: "3s timer" });
  fireEvent.click(timer);
  expect(timer).toHaveAttribute("aria-checked", "true");
  fireEvent.click(timer);
  fireEvent.click(screen.getByRole("tab", { name: "Entire Screen" }));
});

it("captures the screen into the composer, then says Snapped!", async () => {
  mock.capture.mockResolvedValue(asset);
  mock.preview.mockRejectedValue(new Error("no preview"));
  render(<SnapshotToolbar onClose={vi.fn()} onPortion={vi.fn()} />);
  fireEvent.click(screen.getByRole("button", { name: "Snap" }));
  await waitFor(() => expect(mock.add).toHaveBeenCalledOnce());
  expect(mock.capture).toHaveBeenCalledWith("owned-chat");
  expect(mock.add.mock.calls[0]?.[0]).toMatchObject({ id: "shot", name: "Screenshot.png" });
  await waitFor(() => expect(screen.getByRole("button", { name: /Snapped!/ })).toBeInTheDocument());
});

it("hands a portion capture to the picker instead of attaching it", async () => {
  mock.capture.mockResolvedValue(asset);
  mock.add.mockClear();
  const onPortion = vi.fn();
  render(<SnapshotToolbar onClose={vi.fn()} onPortion={onPortion} />);
  fireEvent.click(screen.getByRole("tab", { name: "Selected Portion" }));
  fireEvent.click(screen.getByRole("button", { name: "Snap" }));
  await waitFor(() => expect(onPortion).toHaveBeenCalledWith(asset));
  expect(mock.add).not.toHaveBeenCalled();
});
