import { render, screen } from "@testing-library/react";
import { AssistantRuntimeProvider, ThreadPrimitive, useLocalRuntime } from "@assistant-ui/react";
import type { ComponentProps } from "react";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/lib/tauri", () => ({ api: { resolveApproval: vi.fn() }, errorMessage: String }));

import { ToolGroup } from "./ToolGroup";

type Group = ComponentProps<typeof ToolGroup>["group"];

const group = (status: "running" | "complete") =>
  ({
    indices: [0, 1],
    status: { type: status },
    counts: { requiresAction: 0 },
  }) as unknown as Group;

function Harness({ status, pending }: { status: "running" | "complete"; pending: boolean }) {
  const runtime = useLocalRuntime(
    { run: vi.fn() },
    {
      initialMessages: [
        {
          id: "m1",
          role: "assistant",
          content: [
            {
              type: "tool-call",
              toolCallId: "c1",
              toolName: "tavily_search",
              args: { query: "tauri updater" },
              argsText: "{}",
              result: { sources: [] },
            },
            {
              type: "tool-call",
              toolCallId: "c2",
              toolName: "read_text_file",
              args: { path: "docs/notes.md" },
              argsText: "{}",
              ...(pending ? {} : { result: { path: "docs/notes.md" } }),
            },
          ],
        },
      ],
    },
  );
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Messages
        components={{ Message: () => <ToolGroup group={group(status)}>rows</ToolGroup> }}
      />
    </AssistantRuntimeProvider>
  );
}

describe("ToolGroup", () => {
  it("names the call in flight and what it is acting on", () => {
    const { container } = render(<Harness status="running" pending />);
    expect(screen.getByText("Reading a file")).toBeInTheDocument();
    expect(screen.getByText("docs/notes.md")).toBeInTheDocument();
    expect(container.querySelector('svg[data-activity="read"]')).not.toBeNull();
  });

  it("falls back to the count while running between calls", () => {
    render(<Harness status="running" pending={false} />);
    expect(screen.getByText("2 tool calls")).toBeInTheDocument();
  });

  it("neither claims nor fails a settled call that has no result", () => {
    // Saved history drops a null result, so this is also what a quiet success looks like.
    render(<Harness status="complete" pending />);
    expect(screen.getByText("Searched the web")).toBeInTheDocument();
    expect(screen.queryByText(/not completed/)).not.toBeInTheDocument();
  });

  it("says what the calls did once the group has finished", () => {
    const { container } = render(<Harness status="complete" pending={false} />);
    expect(screen.getByText("Searched the web, read 1 file")).toBeInTheDocument();
    expect(container.querySelector("svg[data-activity]")).toBeNull();
  });
});
