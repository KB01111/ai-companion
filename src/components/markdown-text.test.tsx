import { render, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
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
