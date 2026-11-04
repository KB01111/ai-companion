import { render, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { createRequire } from "node:module";
import { dirname } from "node:path";
import type * as Katex from "katex";
import {
  AssistantRuntimeProvider,
  useLocalRuntime,
  ThreadPrimitive,
  MessagePrimitive,
} from "@assistant-ui/react";
import { MarkdownText } from "./markdown-text";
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
