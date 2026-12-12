// Desktop acceptance of the Helios harness engine (the default engine) against a release build,
// with a scripted local OpenAI-compatible model (no keys or network needed). It checks that the
// harness is the default, that the shipped runtime passed its integrity check, that a gated tool
// call made by the harness waits for Helios's exact approval, that a rejection reaches the model
// without the file leaving the machine, that a streamed answer renders, that Stop disconnects the
// sidecar from its provider, and that every run is audited as a harness run.
//
// Usage: pnpm tauri build, then pnpm e2e:harness [--keep-evidence] [--download-latest]
// HELIOS_AI_E2E_APPROVAL_HOLD_MS sets how long the approval waits before the rejection (soak runs).
import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";

import { Checks, openDesktopSession, sleep, until } from "./desktop-session.mjs";

const KEY = "PUBLIC-E2E-LOCAL-PROVIDER-KEY";
const SECRET = "SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST";
const MODEL = "e2e-local-model";
const hold = Number(process.env.HELIOS_AI_E2E_APPROVAL_HOLD_MS ?? 20_000);
const downloadLatest = process.argv.includes("--download-latest");
if (!(hold >= 0 && hold < 280_000))
  throw new Error("The approval hold must stay below five minutes");
const evidence = process.argv.includes("--keep-evidence")
  ? resolve("e2e/logs/harness-acceptance")
  : undefined;

// A scripted model: asks for the sensitive file, then answers after the tool result.
const requests = [];
let cancelledStreamClosed = false;
const textOf = (content) =>
  typeof content === "string"
    ? content
    : Array.isArray(content)
      ? content.map((part) => part?.text ?? "").join("")
      : "";
const server = createServer((request, response) => {
  if (request.headers.authorization !== `Bearer ${KEY}`) return response.writeHead(401).end();
  if (request.url === "/v1/models") {
    response.setHeader("Content-Type", "application/json");
    return response.end(
      JSON.stringify({
        object: "list",
        data: [{ id: MODEL, object: "model", created: 1, owned_by: "local" }],
      }),
    );
  }
  if (request.url !== "/v1/chat/completions" || request.method !== "POST")
    return response.writeHead(404).end();
  let body = "";
  request.setEncoding("utf8");
  request.on("data", (part) => (body += part));
  request.on("end", () => {
    const payload = JSON.parse(body);
    const messages = payload.messages ?? [];
    const lastUser = textOf([...messages].reverse().find((m) => m.role === "user")?.content);
    const tool = messages.find((m) => m.role === "tool");
    const markers = [
      ["approval", lastUser.lastIndexOf("MARK_APPROVAL")],
      ["stream", lastUser.lastIndexOf("MARK_STREAM")],
      ["cancel", lastUser.lastIndexOf("MARK_CANCEL")],
    ].sort((a, b) => b[1] - a[1]);
    const mode = tool ? "after-tool" : markers[0][1] >= 0 ? markers[0][0] : "stream";
    requests.push({
      at: Date.now(),
      transcript: messages.map((m) => ({
        role: m.role,
        toolCalls: (m.tool_calls ?? []).map((c) => `${c.id}:${c.function?.name}`),
        toolCallId: m.tool_call_id,
        text: textOf(m.content).slice(0, 160),
      })),
      userAgent: request.headers["user-agent"] ?? "",
      model: payload.model,
      stream: payload.stream,
      tools: (payload.tools ?? []).map((t) => t.function?.name),
      mode,
      toolContent: tool ? textOf(tool.content) : undefined,
      leaked: body.includes(SECRET),
    });
    response.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache" });
    const chunk = (delta, finish_reason = null) =>
      `data: ${JSON.stringify({ id: "chatcmpl-harness", object: "chat.completion.chunk", created: 1, model: MODEL, choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
    if (mode === "cancel") {
      response.once("close", () => {
        cancelledStreamClosed = !response.writableEnded;
      });
      response.write(chunk({ role: "assistant", content: "HARNESS_CANCEL_PARTIAL" }));
      return;
    }
    if (mode === "approval") {
      response.write(chunk({ role: "assistant", content: null }));
      response.write(
        chunk({
          tool_calls: [
            {
              index: 0,
              id: "call_env",
              type: "function",
              function: { name: "read_text_file", arguments: JSON.stringify({ path: ".env" }) },
            },
          ],
        }),
      );
      response.write(chunk({}, "tool_calls"));
    } else if (mode === "after-tool") {
      response.write(chunk({ role: "assistant", content: "DENIED_OK the read was refused." }));
      response.write(chunk({}, "stop"));
    } else {
      response.write(chunk({ role: "assistant", content: "HARNESS_STREAM_OK " }));
      response.write(chunk({ content: "streamed through the Helios harness." }));
      response.write(chunk({}, "stop"));
    }
    response.end("data: [DONE]\n\n");
  });
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const endpoint = `http://127.0.0.1:${server.address().port}/v1`;

const checks = new Checks();
const session = await openDesktopSession({ seed: "seed-e2e-harness", evidence });
try {
  const settings = await session.invoke("get_settings");
  checks.check(
    "the Helios harness is the default engine",
    settings.agentEngine === "harness",
    `agentEngine=${settings.agentEngine}`,
  );
  const status = await session.invoke("get_harness_status");
  checks.check(
    "the shipped harness runtime is found and verified",
    status.found === true && status.source === "bundled",
    status.detail,
  );
  if (downloadLatest) {
    await session.invoke("install_harness_runtime", { force: false });
    let progress = "";
    const installed = await until(
      "the GitHub harness build to finish",
      async () => {
        const state = await session.invoke("get_harness_install_state");
        if (["done", "failed", "cancelled"].includes(state.phase)) return state;
        if (state.message !== progress) {
          progress = state.message;
          console.log(`Harness installer ${state.phase} — ${progress}`);
        }
        return null;
      },
      420_000,
    );
    if (installed.phase !== "done") throw new Error(installed.error ?? installed.message);
    const active = await session.invoke("get_harness_status");
    if (active.source !== "downloaded" || active.commit !== installed.commit) {
      throw new Error(`The downloaded harness is not active: ${active.detail}`);
    }
    checks.check("the downloaded harness is verified and active", active.found, active.commit);
  }

  // The same commands the Providers settings card uses.
  await session.invoke("set_provider_endpoint", { provider: "openai", endpoint });
  await session.invoke("save_api_key", { provider: "openai", key: KEY });
  await session.prepare();
  await session.selectConversation("E2E harness fixture");

  // 1. A gated tool call made by the harness waits for Helios's exact approval; a rejection reaches
  // the model. The first start after a build can be slow while Defender scans the runtime.
  await session.send("Please read the workspace .env file. MARK_APPROVAL");
  await until("the approval card", session.approvalShown, 120_000);
  await session.screenshot("1-approval-required");
  // Waiting is part of the check: an approval must not lapse while the user reads it.
  await sleep(hold);
  checks.check(
    "the harness's tool request is held at Helios's approval gate",
    requests.length === 1 && requests[0].mode === "approval",
    `${requests.length} model calls`,
  );
  await session.reject();
  await until("the answer after the rejection", () => session.assistantHas("DENIED_OK"), 120_000);
  const afterTool = requests.find((r) => r.mode === "after-tool");
  checks.check(
    "the rejection reached the model as the tool result",
    /rejected/i.test(afterTool?.toolContent ?? ""),
    (afterTool?.toolContent ?? "").slice(0, 120),
  );
  checks.check(
    "the sensitive file never left the machine",
    requests.every((r) => !r.leaked),
  );
  checks.check(
    "the sensitive file is unchanged",
    readFileSync(join(session.profile, "approval-workspace", ".env"), "utf8") === SECRET,
  );
  await session.screenshot("2-after-reject");

  // 2. A plain streamed answer, with the earlier turn replayed as history.
  await session.send("Now answer normally. MARK_STREAM");
  await until("the streamed answer", () => session.assistantHas("HARNESS_STREAM_OK"), 120_000);
  await session.screenshot("3-streamed");
  checks.check(
    "the streamed answer rendered",
    requests.some((r) => r.mode === "stream"),
  );

  await until("the completed stream", async () => !(await session.running()));
  await session.send("Open a stream and wait. MARK_CANCEL");
  await until(
    "the partial answer before Stop",
    () => session.assistantHas("HARNESS_CANCEL_PARTIAL"),
    120_000,
  );
  await session.stop();
  await until("the cancelled model connection to close", () => cancelledStreamClosed);
  await until("the app to finish cancelling", async () => !(await session.running()));
  checks.check("Stop disconnected the harness from its provider", cancelledStreamClosed);
  checks.check(
    "the cancelled answer retained its partial text",
    await session.assistantHas("HARNESS_CANCEL_PARTIAL"),
  );
  const outside = await session.outsideInput();
  checks.check(
    "no outside input reached the test window (otherwise the run is inconclusive)",
    outside.length === 0,
    outside.map((e) => `${e.type} on ${e.target}`).join(", "),
  );
  checks.check(
    "every model call came from the harness sidecar",
    requests.every((r) => r.userAgent.startsWith("pi/")),
    requests[0]?.userAgent,
  );
  checks.check(
    "every model call used the selected model and streamed",
    requests.every((r) => r.model === MODEL && r.stream === true),
  );
  checks.check(
    "Helios's workspace tools were offered to the harness",
    requests[0]?.tools.includes("read_text_file"),
    `${requests[0]?.tools.length} tools`,
  );
  const runs = session.query("SELECT detail_json FROM audit_log WHERE kind = 'run.engine'");
  checks.check(
    "every run was audited as a harness run",
    runs.length >= 3 && runs.every((r) => JSON.parse(r.detail_json).engine === "harness"),
    `${runs.length} runs`,
  );
} catch (error) {
  checks.check(
    "the acceptance run completed",
    false,
    error instanceof Error ? error.message : String(error),
  );
  await session.screenshot("failure").catch(() => {});
} finally {
  await session.close();
  server.closeAllConnections();
  server.close();
  if (evidence) writeFileSync(join(evidence, "requests.json"), JSON.stringify(requests, null, 2));
  checks.finish();
}
