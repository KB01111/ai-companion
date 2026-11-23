import { render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { createRequire } from "node:module";
import { dirname } from "node:path";
import type * as Katex from "katex";
import type * as RehypeSanitize from "rehype-sanitize";
import { useMemo } from "react";
import {
  AssistantRuntimeProvider,
  useExternalStoreRuntime,
  ThreadPrimitive,
  MessagePrimitive,
  useLocalRuntime,
  type ThreadMessageLike,
} from "@assistant-ui/react";
import { MarkdownText } from "./markdown-text";

// Spy on the sanitize step — one invocation is one full parse of one message. The wrapper
// delegates to the real sanitizer, so the pipeline (sanitize → highlight → katex) is unchanged.
const sanitized = vi.hoisted(() => ({ texts: [] as string[] }));
vi.mock("rehype-sanitize", async (importOriginal) => {
  const actual = await importOriginal<typeof RehypeSanitize>();
  const real = actual.default;
  const readText = (node: unknown, into: string[]): void => {
    if (typeof node !== "object" || node === null) return;
    const n = node as { value?: unknown; children?: unknown };
    if (typeof n.value === "string") into.push(n.value);
    if (Array.isArray(n.children)) for (const child of n.children) readText(child, into);
  };
  return {
    ...actual,
    default: (options: unknown) => {
      const transform = real(options as Parameters<typeof real>[0]);
      return (tree: Parameters<typeof transform>[0]) => {
        const texts: string[] = [];
        readText(tree, texts);
        sanitized.texts.push(texts.join(" "));
        return transform(tree);
      };
    },
  };
});
function Harness({ text }: { text: string }) {
  const runtime = useLocalRuntime(
    { run: async function* () {} },
    { initialMessages: [{ role: "assistant", content: [{ type: "text", text }] }] },
  );
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Messages>
        {() => (
          <MessagePrimitive.Root>
            <MessagePrimitive.Parts components={{ Text: MarkdownText }} />
          </MessagePrimitive.Root>
        )}
      </ThreadPrimitive.Messages>
    </AssistantRuntimeProvider>
  );
}
it("renders highlighted code and accessible math while blocking raw HTML and trusted TeX commands", async () => {
  const { container } = render(
    <Harness
      text={
        "```javascript\nconst count = 1;\n```\n\n$x^2$\n\n$\\href{javascript:alert(1)}{bad}$\n\n<img src=x onerror=alert(1)><script>alert(1)</script>"
      }
    />,
  );
  await waitFor(() => expect(container.querySelector(".hljs-keyword")).toHaveTextContent("const"));
  expect(container.querySelector(".katex math")).not.toBeNull();
  expect(container.querySelector("script,img,[onerror],a[href^='javascript:']")).toBeNull();
});

it("the actual rehype renderer refuses inherited trusted rendering options", () => {
  const require = createRequire(import.meta.url);
  const renderer = require(
    require.resolve("katex", { paths: [dirname(require.resolve("rehype-katex"))] }),
  ) as typeof Katex;
  Object.defineProperty(Object.prototype, "trust", {
    configurable: true,
    writable: true,
    value: true,
  });
  let html: string;
  try {
    html = renderer.renderToString(
      "\\href{javascript:alert(1)}{bad}\\includegraphics{https://invalid.example/image.png}",
      { throwOnError: false },
    );
  } finally {
    Reflect.deleteProperty(Object.prototype, "trust");
  }
  expect(html).not.toContain('href="javascript:');
  expect(html).not.toContain("<img");
});

// A settled message and a streaming one, exactly as the passive view builds them: the settled
// message object keeps its identity while the streaming one is replaced on every token batch.
function StreamingHarness({
  settledText,
  streamingText,
}: {
  settledText: string;
  streamingText: string;
}) {
  const settled = useMemo<ThreadMessageLike>(
    () => ({ id: "settled", role: "assistant", content: [{ type: "text", text: settledText }] }),
    [settledText],
  );
  const messages = useMemo<readonly ThreadMessageLike[]>(
    () => [
      settled,
      {
        id: "streaming",
        role: "assistant",
        content: [{ type: "text", text: streamingText }],
        status: { type: "running" },
      },
    ],
    [settled, streamingText],
  );
  const runtime = useExternalStoreRuntime({
    messages,
    convertMessage: (message) => message,
    isRunning: true,
    isDisabled: true,
    onNew: async () => {},
    unstable_persistsHistory: true,
  });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Messages>
        {() => (
          <MessagePrimitive.Root>
            <MessagePrimitive.Parts components={{ Text: MarkdownText }} />
          </MessagePrimitive.Root>
        )}
      </ThreadPrimitive.Messages>
    </AssistantRuntimeProvider>
  );
}

it("does not re-parse a settled message while another one streams token batches", async () => {
  // The smooth text reveal paces itself on animation frames, which jsdom does not provide.
  vi.stubGlobal(
    "requestAnimationFrame",
    (cb: FrameRequestCallback) => setTimeout(() => cb(performance.now()), 16) as unknown as number,
  );
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  try {
    sanitized.texts.length = 0;
    const settledText = "Settled answer that must stay cached.";
    const { rerender } = render(
      <StreamingHarness settledText={settledText} streamingText="Streaming answer" />,
    );
    await waitFor(() => expect(screen.getByText(/Streaming answer/)).toBeInTheDocument());
    for (const text of ["Streaming answer grows", "Streaming answer grows again"]) {
      rerender(<StreamingHarness settledText={settledText} streamingText={text} />);
      await waitFor(() => expect(screen.getByText(new RegExp(text))).toBeInTheDocument());
    }
    const settledParses = sanitized.texts.filter((text) =>
      text.includes("must stay cached"),
    ).length;
    const streamingParses = sanitized.texts.filter(
      (text) => !text.includes("must stay cached"),
    ).length;
    // The settled message is parsed (and therefore sanitized) exactly once, no matter how
    // many token batches the newer message streams after it.
    expect(settledParses).toBe(1);
    expect(streamingParses).toBeGreaterThan(1);
  } finally {
    vi.unstubAllGlobals();
  }
});
