import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import {
  AssistantRuntimeProvider,
  MessagePrimitive,
  ThreadPrimitive,
  useExternalStoreRuntime,
  type ThreadMessageLike,
} from "@assistant-ui/react";
import { useMemo } from "react";
import type * as Tauri from "@/lib/tauri";

import { openHttpUrl } from "@/lib/open-http-url";
import { MarkdownText } from "@/components/markdown-text";

const external = vi.hoisted(() => ({ opened: [] as string[] }));
vi.mock("@/lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof Tauri>()),
  api: { openExternal: async (url: string) => void external.opened.push(url) },
}));

afterEach(() => {
  external.opened.length = 0;
});

function Harness({ text, running = false }: { text: string; running?: boolean }) {
  const messages = useMemo<ThreadMessageLike[]>(
    () => [
      {
        id: "m1",
        role: "assistant",
        content: [{ type: "text", text }],
        status: running ? { type: "running" } : { type: "complete", reason: "stop" },
      },
    ],
    [text, running],
  );
  const runtime = useExternalStoreRuntime({
    messages,
    isRunning: running,
    convertMessage: (message) => message,
    onNew: async () => {},
  });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Root>
        <ThreadPrimitive.Messages>
          {() => (
            <MessagePrimitive.Root>
              <MessagePrimitive.Parts components={{ Text: MarkdownText }} />
            </MessagePrimitive.Root>
          )}
        </ThreadPrimitive.Messages>
      </ThreadPrimitive.Root>
    </AssistantRuntimeProvider>
  );
}

const program = [
  "Here is the result.",
  "",
  "```openui-lang",
  "root = Stack([card])",
  'card = Card("Build", [note, scores, open])',
  'note = Callout("success", "All tests passed.")',
  'scores = Row([Stat("Passed", 128), Stat("Failed", 0)])',
  'open = Button("Open docs", null, "https://example.com/docs")',
  "```",
].join("\n");

it("renders an openui-lang fence as library components, not source", async () => {
  render(<Harness text={program} />);
  expect(await screen.findByText("All tests passed.")).toBeInTheDocument();
  expect(screen.getByText("Passed")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open docs" })).toBeInTheDocument();
  expect(screen.queryByText(/root = Stack/)).not.toBeInTheDocument();
});

it("ignores synthetic clicks on model-authored buttons", async () => {
  const user = userEvent.setup();
  render(<Harness text={program} />);
  // jsdom cannot produce a trusted event, so a click is exactly what a script would send.
  await user.click(await screen.findByRole("button", { name: "Open docs" }));
  expect(external.opened).toEqual([]);
});

it("only ever opens plain http(s) links", () => {
  openHttpUrl("https://example.com/docs");
  openHttpUrl("javascript:alert(1)");
  openHttpUrl("file:///C:/Windows/win.ini");
  openHttpUrl("https://user:pass@example.com/");
  openHttpUrl(undefined);
  expect(external.opened).toEqual(["https://example.com/docs"]);
});

it("shows the source when a finished program has no usable root", async () => {
  render(<Harness text={["```openui-lang", 'Text("orphan")', "```"].join("\n")} />);
  expect(await screen.findByText(/Text\("orphan"\)/)).toBeInTheDocument();
});

it("leaves ordinary code fences alone", async () => {
  render(<Harness text={["```ts", "const a = 1;", "```"].join("\n")} />);
  expect(await screen.findByText(/const/)).toBeInTheDocument();
});
