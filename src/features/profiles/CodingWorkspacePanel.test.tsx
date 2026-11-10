import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { CodingWorkspaceState, PatchReview } from "@/bindings";
import { CodingWorkspaceReview } from "./CodingWorkspacePanel";

const state = {
  available: true,
  originalPath: "C:/project",
  currentId: "workspace",
  workspaces: [
    { id: "workspace", status: "ready", revision: 3, baseRevision: "a".repeat(40), fileCount: 2 },
  ],
} as CodingWorkspaceState;
const review = {
  checkoutId: "workspace",
  conversationId: "coding",
  workspaceRevision: 3,
  baseRevision: "a".repeat(40),
  originalRepository: "C:/project",
  reviewHash: "exact-review",
  files: [{ path: "test.txt", originalDiverged: true, diff: "-old\n+new\n" }],
} as PatchReview;

it("shows the committed base and requires an explicit exact review before applying", async () => {
  const prepare = vi.fn(),
    preview = vi.fn().mockResolvedValue(review),
    apply = vi.fn().mockResolvedValue("job");
  render(
    <CodingWorkspaceReview
      state={state}
      busy={false}
      prepare={prepare}
      preview={preview}
      apply={apply}
    />,
  );
  expect(screen.getByText("a".repeat(40))).toBeInTheDocument();
  expect(screen.getByText(/Uncommitted source changes are excluded/)).toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: "Apply reviewed patch to original repository" }),
  ).not.toBeInTheDocument();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Review changed files" }));
  expect(await screen.findByText("test.txt")).toBeInTheDocument();
  expect(screen.getByText(/Original file differs from the committed base/)).toBeInTheDocument();
  expect(screen.getByText("-old +new")).toBeInTheDocument();
  expect(apply).not.toHaveBeenCalled();
  await user.click(
    screen.getByRole("button", { name: "Apply reviewed patch to original repository" }),
  );
  expect(apply).toHaveBeenCalledWith(review);
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "Apply reviewed patch to original repository" }),
    ).not.toBeInTheDocument(),
  );
});

it("invalidates a rejected review and requires a fresh review after conflicts", async () => {
  const preview = vi.fn().mockResolvedValue(review),
    apply = vi.fn().mockRejectedValue(new Error("Original changed; refresh review"));
  render(
    <CodingWorkspaceReview
      state={state}
      busy={false}
      prepare={vi.fn()}
      preview={preview}
      apply={apply}
    />,
  );
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Review changed files" }));
  await user.click(
    await screen.findByRole("button", { name: "Apply reviewed patch to original repository" }),
  );
  expect(await screen.findByRole("alert")).toHaveTextContent("Original changed; refresh review");
  expect(
    screen.queryByRole("button", { name: "Apply reviewed patch to original repository" }),
  ).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Review changed files" }));
  expect(preview).toHaveBeenCalledTimes(2);
});

it("blocks changes while an operation owns the chat and shows interrupted work", () => {
  render(
    <CodingWorkspaceReview
      state={{
        ...state,
        currentId: null,
        workspaces: [
          { ...state.workspaces[0]!, status: "interrupted", error: "Preparation interrupted" },
        ],
      }}
      busy
      prepare={vi.fn()}
      preview={vi.fn()}
      apply={vi.fn()}
    />,
  );
  expect(screen.getByRole("button", { name: "Prepare private checkout" })).toBeDisabled();
  expect(screen.getByText("Preparation interrupted")).toBeInTheDocument();
});

it("allows read-only inspection of the current checkout that needs reconciliation", async () => {
  const preview = vi.fn().mockResolvedValue(review);
  render(
    <CodingWorkspaceReview
      state={{
        ...state,
        workspaces: [{ ...state.workspaces[0]!, status: "reconciliation", baselineHash: "sealed" }],
      }}
      busy={false}
      prepare={vi.fn()}
      preview={preview}
      apply={vi.fn()}
    />,
  );
  await userEvent.setup().click(screen.getByRole("button", { name: "Inspect retained checkout" }));
  expect(await screen.findByText("test.txt")).toBeInTheDocument();
  expect(preview).toHaveBeenCalledWith("workspace");
  expect(
    screen.queryByRole("button", { name: "Apply reviewed patch to original repository" }),
  ).not.toBeInTheDocument();
});

it("binds fresh preparation to the exact retained checkout revision", async () => {
  const prepare = vi.fn().mockResolvedValue("preparation-job");
  render(
    <CodingWorkspaceReview
      state={state}
      busy={false}
      prepare={prepare}
      preview={vi.fn()}
      apply={vi.fn()}
    />,
  );
  expect(screen.getByText(/changes stay available for inspection/)).toBeInTheDocument();
  expect(prepare).not.toHaveBeenCalled();
  await userEvent
    .setup()
    .click(screen.getByRole("button", { name: "Retain this work and prepare fresh checkout" }));
  expect(prepare).toHaveBeenCalledWith({ workspaceId: "workspace", expectedRevision: 3 });
});
