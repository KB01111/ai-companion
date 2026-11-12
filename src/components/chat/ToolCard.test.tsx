import { render as renderTesting, screen } from "@testing-library/react";
import { AssistantRuntimeProvider, ThreadPrimitive, useLocalRuntime } from "@assistant-ui/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { writePreview } from "../../../tests/fixtures";

vi.mock("@/lib/tauri", () => ({ api: { resolveApproval: vi.fn() }, errorMessage: String }));

import { awaitApproval, markFailed, toolLiveStore } from "@/runtime/approvals-store";

import { ToolCard } from "./ToolCard";
import { summarize, toolLabel } from "./tool-labels";

type Props = ComponentProps<typeof ToolCard>;
const messageId = "tool-message";
function ToolMessage({ children }: { children: ReactNode }) {
  const runtime = useLocalRuntime(
    { run: vi.fn() },
    {
      initialMessages: [
        { id: messageId, role: "assistant", content: [{ type: "text", text: "Tool transcript" }] },
      ],
    },
  );
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Messages components={{ Message: () => children }} />
    </AssistantRuntimeProvider>
  );
}
const render = (children: ReactNode) => renderTesting(<ToolMessage>{children}</ToolMessage>);
it("shows readable persisted research sources without expanding raw JSON", () => {
  render(
    <ToolCard
      {...props({
        toolName: "tavily_search",
        result: {
          sources: [
            {
              url: "https://example.com/source",
              title: "Evidence source",
              excerpt: "Bounded evidence",
              retrievedAt: 1762185000000,
            },
          ],
        },
      })}
    />,
  );
  expect(screen.getByRole("button", { name: "Evidence source" })).toBeInTheDocument();
  expect(screen.getByText("Bounded evidence")).toBeInTheDocument();
  expect(document.querySelector("img")).toBeNull();
});
const props = (over: Partial<Props>): Props =>
  ({
    type: "tool-call",
    toolCallId: "c1",
    toolName: "read_text_file",
    args: { path: "a.txt" },
    argsText: '{"path":"a.txt"}',
    status: { type: "complete" },
    addResult: vi.fn(),
    resume: vi.fn(),
    ...over,
  }) as unknown as Props;

beforeEach(() => toolLiveStore.set({}));

describe("ToolCard", () => {
  it("shows a pending tool call as work in progress", () => {
    render(<ToolCard {...props({ result: undefined })} />);
    expect(screen.getByText("Read file…")).toBeInTheDocument();
    expect(screen.getByText("Read file…")).toHaveClass("motion-reduce:animate-none");
  });

  it("summarises a finished call in one line and expands to the arguments and result", async () => {
    render(<ToolCard {...props({ result: { path: "a.txt", bytes: 3, truncated: false } })} />);
    expect(screen.getByText("Read a.txt")).toBeInTheDocument();
    expect(screen.queryByText("Arguments")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button"));
    expect(screen.getByText("Arguments")).toBeInTheDocument();
    expect(screen.getByText("Result")).toBeInTheDocument();
    expect(screen.getByText(/"bytes": 3/)).toBeInTheDocument();
  });

  it("turns into the approval card while the backend waits for the user", () => {
    awaitApproval(
      {
        toolCallId: "c1",
        approvalId: "ap",
        paramsHash: "h",
        preview: writePreview,
        expiresAt: Date.now() + 60_000,
      },
      messageId,
    );
    render(<ToolCard {...props({ toolName: "write_text_file", result: undefined })} />);
    expect(screen.getByRole("region", { name: "Approval required" })).toBeInTheDocument();
    expect(screen.queryByText("Write file…")).not.toBeInTheDocument();
  });

  it.each([
    ["rejected", "You rejected this action"],
    ["expired", "Approval expired"],
    ["denied", "Not allowed"],
    ["cancelled", "Cancelled"],
    ["error", "Failed"],
  ] as const)("explains a %s call", (kind, heading) => {
    markFailed({ toolCallId: "c1", kind, message: "the reason" }, messageId);
    render(
      <ToolCard
        {...props({ toolName: "write_text_file", result: { error: "the reason" }, isError: true })}
      />,
    );
    expect(screen.getByText(new RegExp(heading))).toBeInTheDocument();
  });

  it("includes the reason for a denied or failed call, but not for a plain rejection", () => {
    markFailed({ toolCallId: "c1", kind: "denied", message: "outside the workspace" }, messageId);
    const { unmount } = render(
      <ToolCard {...props({ result: { error: "outside the workspace" }, isError: true })} />,
    );
    expect(screen.getByText(/outside the workspace/)).toBeInTheDocument();
    unmount();
    markFailed(
      { toolCallId: "c1", kind: "rejected", message: "The user rejected this action." },
      messageId,
    );
    render(<ToolCard {...props({ result: { error: "x" }, isError: true })} />);
    expect(screen.queryByText(/The user rejected this action\./)).not.toBeInTheDocument();
  });
});

describe("labels and summaries", () => {
  it("names tools in plain language", () => {
    expect(toolLabel("list_directory")).toBe("List folder");
    expect(toolLabel("write_text_file")).toBe("Write file");
    expect(toolLabel("app_set_theme")).toBe("App action");
    expect(toolLabel("run_sandboxed_command")).toBe("Run command");
    expect(toolLabel("some_plugin_tool")).toBe("some plugin tool");
  });

  it("summarises results", () => {
    expect(summarize("list_directory", {}, { path: "docs", entries: [1, 2, 3] })).toBe(
      "Listed 3 items in docs",
    );
    expect(summarize("list_directory", {}, { path: ".", entries: [1] })).toBe("Listed 1 item in .");
    expect(summarize("read_text_file", {}, { path: "a", truncated: true })).toBe(
      "Read a (truncated)",
    );
    expect(summarize("write_text_file", {}, { path: "n.txt", created: true })).toBe(
      "Created n.txt",
    );
    expect(summarize("write_text_file", {}, { path: "n.txt", created: false })).toBe(
      "Updated n.txt",
    );
    expect(summarize("app_set_theme", {}, {})).toBe("Done: app action");
    expect(summarize("anything_else", {}, {})).toBe("Completed");
  });
});
