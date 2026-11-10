import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { PUBLIC_FIXTURE_KEY } from "./mock-provider";

export const PRIVATE_PREFERENCE = "PERSONAL_ONLY_E2E_PREF: prefer chamomile after dinner";
export async function primeProvider() {
  const requests: { prompt: string; body: string; toolResult: string }[] = [];
  const server = createServer((request, response) => {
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
    if (request.url !== "/v1/chat/completions") {
      response.writeHead(404).end();
      return;
    }
    let body = "";
    request.setEncoding("utf8");
    request.on("data", (part: string) => {
      body += part;
    });
    request.on("end", () => {
      const payload = JSON.parse(body) as { messages: { role: string; content: unknown }[] };
      const index = payload.messages.findLastIndex((message) => message.role === "user");
      const prompt = JSON.stringify(payload.messages[index]?.content);
      const toolResult = payload.messages
        .slice(index + 1)
        .filter((message) => message.role === "tool")
        .map((message) => JSON.stringify(message.content))
        .join("\n");
      requests.push({ prompt, body, toolResult });
      const chunk = (delta: object, finish: string | null = null) =>
        `data: ${JSON.stringify({ id: "owned-prime", object: "chat.completion.chunk", created: 1, model: "e2e-local-model", choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`;
      response.writeHead(200, { "Content-Type": "text/event-stream" });
      if (prompt.includes("CODING_EDIT_TEST") && !toolResult) {
        const code =
          "from pathlib import Path\nPath('execution-stage.txt').write_text('cell started')\nassert not Path('uncommitted-secret.txt').exists()\nPath('value.py').write_text('def answer():\\n    return 42\\n')\nPath('execution-stage.txt').write_text('awaiting shell')\nresult = await bash('python -I -B test_value.py')\nPath('execution-stage.txt').write_text('shell returned: ' + str(result.exit_code))\nassert result.exit_code == 0, result.output\nprint(result.output)";
        response.write(
          chunk({
            role: "assistant",
            tool_calls: [
              {
                index: 0,
                id: "owned-coding-cell",
                type: "function",
                function: { name: "python_repl", arguments: JSON.stringify({ code, timeout: 60 }) },
              },
            ],
          }),
        );
        response.write(chunk({}, "tool_calls"));
      } else if (prompt.includes("CANCEL_DESCENDANTS") && !toolResult) {
        const code =
          "import os, json, subprocess, time\nfrom pathlib import Path\nchild = subprocess.Popen([os.environ['PRIME_AGENT_BASH_SHELL'], '-NoProfile', '-NonInteractive', '-Command', 'Start-Sleep -Seconds 120'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\nPath('owned-pids.json').write_text(json.dumps([os.getpid(), child.pid]))\ntime.sleep(120)";
        response.write(
          chunk({
            role: "assistant",
            tool_calls: [
              {
                index: 0,
                id: "owned-cancel-cell",
                type: "function",
                function: { name: "python_repl", arguments: JSON.stringify({ code, timeout: 60 }) },
              },
            ],
          }),
        );
        response.write(chunk({}, "tool_calls"));
      } else {
        const text = prompt.includes("CODING_EDIT_TEST")
          ? "CODING_DONE"
          : prompt.includes("RECALL_PERSONAL")
            ? body.includes(PRIVATE_PREFERENCE)
              ? "PERSONAL_RECALL_OK"
              : "PERSONAL_RECALL_MISSING"
            : prompt.includes("RECALL_CODING")
              ? body.includes(PRIVATE_PREFERENCE)
                ? "PROFILE_LEAK"
                : "CODING_ISOLATION_OK"
              : prompt.includes("UNSAVED_E2E")
                ? "UNSAVED_E2E authoritative answer"
                : "PRIME_NATIVE_OK";
        response.write(chunk({ role: "assistant", content: text }));
        response.write(chunk({}, "stop"));
      }
      response.end("data: [DONE]\n\n");
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return {
    endpoint: `http://127.0.0.1:${(server.address() as AddressInfo).port}/v1`,
    requests,
    async close() {
      server.closeAllConnections();
      await new Promise<void>((done, reject) =>
        server.close((error) => (error ? reject(error) : done())),
      );
    },
  };
}
