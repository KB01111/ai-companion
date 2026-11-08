import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { AgentProfile, TransferReview } from "@/bindings";
import { MemoryTransfers } from "./MemoryTransfers";

const profile: AgentProfile = {
  id: "personal",
  name: "Personal",
  instructions: "",
  tools: null,
  approvalMode: "review-each-action",
  provider: null,
  model: null,
  remoteEmbeddingsEnabled: false,
  syncEnabled: false,
  revision: 4,
};
const review: TransferReview = {
  profileId: "personal",
  profileRevision: 4,
  kind: "embedding",
  enabled: true,
  destination: JSON.stringify({
    provider: "openai",
    model: "reviewed-embedding",
    endpoint: "https://embedding.example/v1",
  }),
  destinationHash: "destination",
  reviewHash: "exact-review",
  records: [
    {
      id: "m",
      revision: 7,
      body: "Reviewed personal preference",
      scope: "profile",
      scopeId: null,
      status: "approved",
      profileId: "personal",
      projectId: null,
      workspaceId: null,
      kind: "preference",
      sourceIds: [],
      sourceConversationId: "source",
      sourceMessageId: null,
      remoteEmbeddingEligible: false,
      syncEligible: false,
    },
  ],
};

it("shows records and destination before submitting the exact reviewed grant", async () => {
  const preview = vi.fn().mockResolvedValue(review),
    apply = vi.fn().mockResolvedValue({});
  render(<MemoryTransfers profile={profile} busy={false} preview={preview} apply={apply} />);
  fireEvent.click(screen.getByRole("button", { name: "Review remote embeddings" }));
  expect(await screen.findByText("Reviewed personal preference")).toBeInTheDocument();
  expect(screen.getByText("https://embedding.example/v1")).toBeInTheDocument();
  expect(apply).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Enable reviewed records" }));
  await waitFor(() =>
    expect(apply).toHaveBeenCalledWith({
      type: "applyMemoryTransfer",
      kind: "embedding",
      enabled: true,
      expectedProfileRevision: 4,
      reviewHash: "exact-review",
    }),
  );
});
it("keeps a stale-review failure visible and lets the user refresh before retrying", async () => {
  const preview = vi.fn().mockResolvedValue(review),
    apply = vi.fn().mockRejectedValue(new Error("Memory changed; refresh the review"));
  render(<MemoryTransfers profile={profile} busy={false} preview={preview} apply={apply} />);
  fireEvent.click(screen.getByRole("button", { name: "Review remote embeddings" }));
  fireEvent.click(await screen.findByRole("button", { name: "Enable reviewed records" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Memory changed; refresh the review");
  fireEvent.click(screen.getByRole("button", { name: "Refresh review" }));
  await waitFor(() => expect(preview).toHaveBeenCalledTimes(2));
  expect(preview).toHaveBeenLastCalledWith("embedding", true);
});
it("reviews synchronization separately and refuses a mismatched profile response", async () => {
  const preview = vi.fn().mockResolvedValue({ ...review, kind: "sync", profileId: "coding" }),
    apply = vi.fn();
  render(<MemoryTransfers profile={profile} busy={false} preview={preview} apply={apply} />);
  fireEvent.click(screen.getByRole("button", { name: "Review Qdrant sync" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("different profile settings");
  expect(preview).toHaveBeenCalledWith("sync", true);
  expect(apply).not.toHaveBeenCalled();
});
