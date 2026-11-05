import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ContentData } from "./ContentData";
import type { AssetRef } from "@/bindings";
import { forgetTemporaryChat } from "@/runtime/temporary-lifecycle";

const native = vi.hoisted(() => ({
  readAsset: vi.fn(),
  readAssetPreview: vi.fn(),
  exportAsset: vi.fn(),
  readAssetContext: vi.fn(),
  editContext: vi.fn(),
  transcribeAttachment: vi.fn(),
}));
vi.mock("@/runtime/capability-jobs", () => ({ useCapabilityJobs: () => ({ jobs: [] }) }));
vi.mock("@/lib/tauri", () => ({ api: native, errorMessage: (e: Error) => e.message }));
const asset: AssetRef = {
  id: "asset",
  conversationId: "owner",
  projectId: null,
  sha256: "a".repeat(64),
  mime: "image/png",
  size: 900000,
  filename: "picture.png",
  provenance: "user",
};
afterEach(() => vi.clearAllMocks());
it("uploads imported local audio only after the disclosed explicit transcription action", async () => {
  native.readAsset.mockRejectedValue(new Error("fixture preview unavailable"));
  native.transcribeAttachment.mockResolvedValue("transcribe-job");
  render(
    <ContentData
      data={{ type: "asset", asset: { ...asset, mime: "audio/wav", filename: "local.wav" } }}
    />,
  );
  expect(native.transcribeAttachment).not.toHaveBeenCalled();
  expect(screen.getByText(/Uploads this audio to.*OpenAI.*gpt-transcribe/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Transcribe with OpenAI" }));
  await waitFor(() =>
    expect(native.transcribeAttachment).toHaveBeenCalledExactlyOnceWith("owner", "asset"),
  );
});
it("promotes a described owned attachment to the chat's project knowledge", async () => {
  native.readAssetPreview.mockRejectedValue(new Error("no preview"));
  native.editContext.mockResolvedValue({});
  render(<ContentData data={{ type: "asset", asset }} />);
  fireEvent.click(screen.getByRole("button", { name: "Add to project knowledge" }));
  await screen.findByRole("button", { name: "Added to project knowledge" });
  expect(native.editContext).toHaveBeenCalledWith("owner", {
    type: "addKnowledge",
    assetId: "asset",
  });
});
it("revokes temporary previews in both views on close while they remain mounted", async () => {
  native.readAssetPreview.mockResolvedValue([1, 2]);
  let n = 0;
  const revoke = vi.fn();
  vi.stubGlobal("URL", { createObjectURL: () => `blob:temporary-${++n}`, revokeObjectURL: revoke });
  const temporary = { ...asset, conversationId: "temporary-preview-close" };
  render(
    <>
      <ContentData data={{ type: "asset", asset: temporary }} />
      <ContentData data={{ type: "asset", asset: temporary }} />
    </>,
  );
  await waitFor(() => expect(screen.getAllByRole("img")).toHaveLength(2));
  act(() => forgetTemporaryChat(temporary.conversationId));
  expect(revoke).toHaveBeenCalledWith("blob:temporary-1");
  expect(revoke).toHaveBeenCalledWith("blob:temporary-2");
  expect(screen.queryByRole("img")).not.toBeInTheDocument();
  vi.unstubAllGlobals();
});
it("previews locally extracted document provenance through the owned context endpoint", async () => {
  native.readAssetContext.mockResolvedValue(
    "[Local document observation — source.docx]\nUseful local text",
  );
  render(
    <ContentData
      data={{
        type: "asset",
        asset: {
          ...asset,
          mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
          filename: "source.docx",
        },
      }}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Preview document context" }));
  expect(await screen.findByText(/Useful local text/)).toBeInTheDocument();
  expect(native.readAssetContext).toHaveBeenCalledWith("owner", "asset");
});
it("displays only the backend bounded thumbnail and releases its local URL", async () => {
  native.readAssetPreview.mockResolvedValue([1, 2]);
  const create = vi.fn(() => "blob:thumbnail"),
    revoke = vi.fn();
  vi.stubGlobal("URL", { createObjectURL: create, revokeObjectURL: revoke });
  const view = render(<ContentData data={{ type: "asset", asset }} />);
  await waitFor(() => expect(screen.getByRole("img")).toHaveAttribute("src", "blob:thumbnail"));
  expect(native.readAssetPreview).toHaveBeenCalledWith("owner", "asset");
  expect(native.readAsset).not.toHaveBeenCalled();
  view.unmount();
  expect(revoke).toHaveBeenCalledWith("blob:thumbnail");
  vi.unstubAllGlobals();
});
it("keeps saving available when an image is unsuitable for preview", async () => {
  native.readAssetPreview.mockRejectedValue(new Error("Image is too large to preview."));
  render(<ContentData data={{ type: "asset", asset }} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("too large");
  expect(screen.getByRole("button", { name: "Save file" })).toBeEnabled();
  expect(screen.queryByRole("img")).not.toBeInTheDocument();
});
