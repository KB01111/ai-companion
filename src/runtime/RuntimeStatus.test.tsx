import { render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
vi.mock("@assistant-ui/react", () => ({
  useAuiState: (select: (state: unknown) => unknown) =>
    select({ threadListItem: { remoteId: "c" } }),
}));
import { runtimeProgress } from "./context-notices";
import { RuntimeStatus } from "./RuntimeStatus";

afterEach(() => runtimeProgress.set({}));

it("shows the current conversation's runtime and bounded child progress", () => {
  runtimeProgress.set({
    c: {
      engine: "prime",
      profileId: "coding",
      phase: "running",
      subagents: [
        {
          id: "one",
          parentId: null,
          name: "Tests",
          status: "running",
          note: "Checking the build",
          durationMs: null,
        },
        {
          id: "two",
          parentId: "one",
          name: "Review",
          status: "completed",
          note: null,
          durationMs: 2300,
        },
      ],
    },
    other: {
      engine: "prime",
      profileId: "personal",
      phase: "running",
      subagents: [
        {
          id: "private",
          parentId: null,
          name: "Private task",
          status: "running",
          note: "Private note",
          durationMs: null,
        },
      ],
    },
  });
  render(<RuntimeStatus />);
  expect(screen.getByRole("status")).toHaveTextContent("Prime · Coding · Working");
  expect(screen.getByRole("list", { name: "Subagents" })).toHaveTextContent(
    "Tests: Working — Checking the build",
  );
  expect(screen.getByRole("list")).toHaveTextContent("Review: Finished (2.3s)");
  expect(screen.queryByText(/Private/)).not.toBeInTheDocument();
});

it("keeps an unsaved answer distinct from a completed task", () => {
  runtimeProgress.set({
    c: { engine: "prime", profileId: "personal", phase: "unsaved", subagents: [] },
  });
  render(<RuntimeStatus />);
  expect(screen.getByRole("status")).toHaveTextContent("Prime · Personal · Answer not saved");
  expect(screen.queryByRole("list")).not.toBeInTheDocument();
});
