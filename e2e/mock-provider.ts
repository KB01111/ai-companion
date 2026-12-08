import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

export const PUBLIC_FIXTURE_KEY = "PUBLIC-E2E-LOCAL-PROVIDER-KEY";

/** OpenAI chat wire format shared with src-tauri/tests/runtime.rs and Rig0.44 wire/chat. */
export async function mockProvider(mode: "stream" | "approval" = "stream") {
  let chunks = 0;
  let cancelled = false;
  let authenticated = false;
  let requests = 0;
  let leaked = false;
  let denied = false;
  const modelRequests: number[] = [];
  const streams: { chunks: number; cancelled: boolean; firstChunkAt: number }[] = [];
  const server = createServer((request, response) => {
    const isModelRequest = request.url === "/v1/chat/completions" && request.method === "POST";
    if (isModelRequest) modelRequests.push(Date.now());
    if (request.headers.authorization !== `Bearer ${PUBLIC_FIXTURE_KEY}`) {
      response.writeHead(401).end();
      return;
    }
    if (request.url === "/v1/models") {
      response.setHeader("Content-Type", "application/json");
      response.end(
        JSON.stringify({
          object: "list",
          data: [{ id: "e2e-local-model", object: "model", created: 1, owned_by: "local" }],
        }),
      );
      return;
    }
    if (!isModelRequest) {
      response.writeHead(404).end();
      return;
    }
    let body = "";
    request.setEncoding("utf8");
    request.on("data", (part: string) => {
      body += part;
    });
    request.on("end", () => {
      const payload = JSON.parse(body) as {
        model?: string;
        stream?: boolean;
        messages?: { role?: string; content?: unknown }[];
      };
      if (payload.model !== "e2e-local-model" || payload.stream !== true) {
        response.writeHead(400).end();
        return;
      }
      authenticated = true;
      requests += 1;
      leaked ||= body.includes("SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST");
      response.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache" });
      const chunk = (delta: object, finish_reason: string | null = null) =>
        `data: ${JSON.stringify({ id: "chatcmpl-e2e", object: "chat.completion.chunk", created: 1, model: "e2e-local-model", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
      if (mode === "approval") {
        const tool = payload.messages?.find((message) => message.role === "tool");
        if (tool) {
          denied = /denied|reject/i.test(JSON.stringify(tool.content));
          response.write(chunk({ role: "assistant", content: "DENIED_OK" }));
          response.write(chunk({}, "stop"));
        } else {
          response.write(chunk({ role: "assistant", content: null }));
          response.write(
            chunk({
              tool_calls: [
                {
                  index: 0,
                  id: "e2e-sensitive-read",
                  type: "function",
                  function: { name: "read_text_file", arguments: JSON.stringify({ path: ".env" }) },
                },
              ],
            }),
          );
          response.write(chunk({}, "tool_calls"));
        }
        response.end("data: [DONE]\n\n");
        return;
      }
      const stream = { chunks: 0, cancelled: false, firstChunkAt: Date.now() };
      streams.push(stream);
      response.write(
        chunk({
          role: "assistant",
          content:
            "STREAM_ALPHA\n\nA local streamed response keeps both windows in sync.\n\n```ts\nconst message = 'Shared history, independent drafts';\n```\n\n",
        }),
      );
      const timer = setInterval(() => {
        chunks += 1;
        stream.chunks += 1;
        response.write(chunk({ content: `tick-${stream.chunks} ` }));
        if (stream.chunks >= 600) {
          clearInterval(timer);
          response.write(chunk({}, "stop"));
          response.end("data: [DONE]\n\n");
        }
      }, 250);
      response.on("close", () => {
        clearInterval(timer);
        cancelled = !response.writableEnded;
        stream.cancelled = cancelled;
      });
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const endpoint = `http://127.0.0.1:${(server.address() as AddressInfo).port}/v1`;
  return {
    endpoint,
    state: () => ({
      chunks,
      cancelled,
      authenticated,
      requests,
      leaked,
      denied,
      streams,
      modelRequests,
    }),
    close: async () => {
      server.closeAllConnections();
      await new Promise<void>((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve())),
      );
    },
  };
}
