// Desktop acceptance of the Helios harness engine (the default engine) against a release build.
//
// Runs `src-tauri/target/release/helios-ai.exe` (or HELIOS_AI_E2E_APPLICATION) in an owned profile
// and credential namespace, points OpenAI at a scripted local OpenAI-compatible server, and drives
// the real UI over the WebView2 DevTools protocol: no WebDriver or PowerShell 7 needed. It checks
// that the harness is the default, that the shipped runtime passed its integrity check, that a
// gated tool call made by the harness waits for Helios's exact approval, that a rejection reaches
// the model without the file leaving the machine, that a streamed answer renders, and that every
// run is audited as a harness run.
//
// Usage: pnpm tauri build, then pnpm e2e:harness [--keep-evidence]
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";

if (process.platform !== "win32") throw new Error("Desktop acceptance requires Windows");
const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const application =
  process.env.HELIOS_AI_E2E_APPLICATION ?? join(target, "release", "helios-ai.exe");
const keepEvidence = process.argv.includes("--keep-evidence");
const evidence = resolve("e2e/logs/harness-acceptance");
const KEY = "PUBLIC-E2E-LOCAL-PROVIDER-KEY";
const SECRET = "SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST";
const MODEL = "e2e-local-model";
const PORT = 9333 + Math.floor(Math.random() * 500);

const running = execFileSync("tasklist", ["/FI", "IMAGENAME eq helios-ai.exe", "/NH"], {
  encoding: "utf8",
  windowsHide: true,
});
if (running.toLowerCase().includes("helios-ai.exe"))
  throw new Error("Close Helios AI first: a second launch would be handed to the running app");

execFileSync(
  "cargo",
  [
    "+1.95.0",
    "build",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--example",
    "seed-e2e-harness",
    "--example",
    "cleanup-profile",
    "--locked",
    "-j",
    "2",
  ],
  { stdio: "inherit", windowsHide: true },
);
const examples = join(target, "debug", "examples");

const results = [];
const check = (name, ok, detail = "") => {
  results.push({ name, ok: Boolean(ok), detail });
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
};
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(what, probe, timeout = 60_000) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    try {
      last = await probe();
      if (last) return last;
    } catch (error) {
      last = error;
    }
    await sleep(300);
  }
  throw new Error(
    `Timed out waiting for ${what} (${last instanceof Error ? last.message : String(last)})`,
  );
}

// A scripted OpenAI-compatible model: asks for the sensitive file, then answers after the tool result.
const requests = [];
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
    const mode = tool
      ? "after-tool"
      : lastUser.lastIndexOf("MARK_APPROVAL") > lastUser.lastIndexOf("MARK_STREAM")
        ? "approval"
        : "stream";
    requests.push({
      at: Date.now(),
      // Each assistant tool call and tool result in the history, to spot repeated or replayed calls.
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

const profile = mkdtempSync(join(tmpdir(), "helios-ai-e2e-"));
const namespace = `e2e-${randomUUID()}`;
const environment = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !/^(HELIOS_AI|AI_COMPANION)_/.test(name)),
);
Object.assign(environment, {
  HELIOS_AI_DATA_DIR: profile,
  HELIOS_AI_CREDENTIAL_NAMESPACE: namespace,
  WEBVIEW2_USER_DATA_FOLDER: join(profile, "webview"),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --remote-allow-origins=http://127.0.0.1:${PORT}`,
});
console.log(`Isolated profile: ${profile}; credential namespace: ${namespace}`);
execFileSync(join(examples, "seed-e2e-harness.exe"), [], {
  env: environment,
  stdio: "inherit",
  windowsHide: true,
});
const app = spawn(application, [], { env: environment, stdio: "ignore" });

/** One WebView2 page over the DevTools protocol. */
class Page {
  static async open(url) {
    const socket = new WebSocket(url);
    await new Promise((done, fail) => {
      socket.addEventListener("open", done, { once: true });
      socket.addEventListener("error", fail, { once: true });
    });
    return new Page(socket);
  }
  constructor(socket) {
    this.socket = socket;
    this.next = 0;
    this.pending = new Map();
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      const waiter = this.pending.get(message.id);
      if (!waiter) return;
      this.pending.delete(message.id);
      if (message.error) waiter.fail(new Error(message.error.message));
      else waiter.done(message.result);
    });
  }
  send(method, params = {}) {
    const id = ++this.next;
    this.socket.send(JSON.stringify({ id, method, params }));
    return new Promise((done, fail) => this.pending.set(id, { done, fail }));
  }
  async eval(expression) {
    const result = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails)
      throw new Error(
        result.exceptionDetails.exception?.description ?? result.exceptionDetails.text,
      );
    return result.result.value;
  }
  invoke(command, args = {}) {
    return this.eval(
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
    );
  }
  async screenshot(name) {
    if (!keepEvidence) return;
    const { data } = await this.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(join(evidence, `${name}.png`), Buffer.from(data, "base64"));
  }
}

let main;
try {
  if (keepEvidence) mkdirSync(evidence, { recursive: true });
  const pages = await until(
    "the app's windows",
    async () => {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      const found = list.filter((t) => t.type === "page");
      return found.length >= 2 ? found : null;
    },
    120_000,
  );
  for (const target of pages) {
    const page = await Page.open(target.webSocketDebuggerUrl);
    const role = await until("a window role", () =>
      page.eval(`document.querySelector("[data-window-role]")?.getAttribute("data-window-role")`),
    );
    if (role === "main") main = page;
  }
  if (!main) throw new Error("The main window was not found");

  const settings = await main.invoke("get_settings");
  check(
    "the Helios harness is the default engine",
    settings.agentEngine === "harness",
    `agentEngine=${settings.agentEngine}`,
  );
  const status = await main.invoke("get_harness_status");
  check("the shipped harness runtime is found and verified", status.found === true, status.detail);

  // The same commands the Providers settings card uses.
  await main.invoke("set_provider_endpoint", { provider: "openai", endpoint });
  await main.invoke("save_api_key", { provider: "openai", key: KEY });
  // Keep the test window off the desktop: a person clicking a window that pops up mid-test once
  // approved the pending read (recorded as a trusted click on Approve), which is correct product
  // behaviour but not this test's decision. Outside input is also checked below.
  await main.invoke("control_main", { action: "minimize" });
  await main.eval("location.reload()");
  await sleep(1_500);
  await until("the composer", () =>
    main.eval(`!!document.querySelector("textarea[aria-label='Message input']")`),
  );
  // Record every input the window receives. This script clicks only from JavaScript (untrusted
  // events), so a trusted pointer or key event on an approval button came from outside the test:
  // a person or another program using the desktop.
  await main.eval(`(() => {
    window.__acceptanceInput = [];
    for (const type of ["pointerdown", "keydown", "click"])
      document.addEventListener(type, (event) => {
        const target = event.target instanceof Element ? event.target.closest("button") ?? event.target : null;
        window.__acceptanceInput.push({ at: Date.now(), type, trusted: event.isTrusted, key: event.key ?? null,
          target: target ? (target.getAttribute("aria-label") || target.textContent || target.tagName).trim().slice(0, 40) : null });
      }, true);
  })()`);

  const assistantHas = (text) =>
    main.eval(
      `[...document.querySelectorAll("[data-role='assistant']")].some((e) => e.textContent.includes(${JSON.stringify(text)}))`,
    );
  async function send(text) {
    await main.eval(`document.querySelector("textarea[aria-label='Message input']").focus()`);
    await main.send("Input.insertText", { text });
    await until("an enabled Send button", () =>
      main.eval(
        `(() => { const b = document.querySelector("button[aria-label='Send message']"); return !!b && !b.disabled; })()`,
      ),
    );
    await main.eval(`document.querySelector("button[aria-label='Send message']").click()`);
  }

  await until("the seeded conversation", () =>
    main.eval(`(() => {
      const item = [...document.querySelectorAll("[data-slot='aui_thread-list-item-trigger']")].find((e) => e.textContent.includes("E2E harness fixture"));
      if (!item) return false;
      for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) item.dispatchEvent(new PointerEvent(type, { bubbles: true }));
      item.click();
      return true;
    })()`),
  );
  await sleep(800);

  // 1. A gated tool call made by the harness waits for Helios's exact approval; a rejection reaches the model.
  // The first start after a build can be slow while Defender scans the runtime.
  await send("Please read the workspace .env file. MARK_APPROVAL");
  await until(
    "the approval card",
    () => main.eval(`!!document.querySelector("section[aria-label='Approval required']")`),
    120_000,
  );
  await main.screenshot("1-approval-required");
  // Waiting is part of the check: an approval must not lapse while the user reads it. The hold is
  // configurable for soak runs (HELIOS_AI_E2E_APPROVAL_HOLD_MS); approvals last five minutes.
  const hold = Number(process.env.HELIOS_AI_E2E_APPROVAL_HOLD_MS ?? 20_000);
  if (!(hold >= 0 && hold < 280_000))
    throw new Error("The approval hold must stay below five minutes");
  await sleep(hold);
  check(
    "the harness's tool request is held at Helios's approval gate",
    requests.length === 1 && requests[0].mode === "approval",
    `${requests.length} model calls`,
  );
  await until("the Reject button", () =>
    main.eval(`(() => {
      const card = document.querySelector("section[aria-label='Approval required']");
      const reject = card && [...card.querySelectorAll("button")].find((b) => b.textContent.trim() === "Reject");
      if (!reject) return false;
      reject.click();
      return true;
    })()`),
  );
  await until("the answer after the rejection", () => assistantHas("DENIED_OK"), 120_000);
  const afterTool = requests.find((r) => r.mode === "after-tool");
  check(
    "the rejection reached the model as the tool result",
    /rejected/i.test(afterTool?.toolContent ?? ""),
    (afterTool?.toolContent ?? "").slice(0, 120),
  );
  check(
    "the sensitive file never left the machine",
    requests.every((r) => !r.leaked),
  );
  check(
    "the sensitive file is unchanged",
    readFileSync(join(profile, "approval-workspace", ".env"), "utf8") === SECRET,
  );
  await main.screenshot("2-after-reject");

  // 2. A plain streamed answer, with the earlier turn replayed as history.
  await send("Now answer normally. MARK_STREAM");
  await until("the streamed answer", () => assistantHas("HARNESS_STREAM_OK"), 120_000);
  await main.screenshot("3-streamed");
  check(
    "the streamed answer rendered",
    requests.some((r) => r.mode === "stream"),
  );
  const outside = await main.eval("(window.__acceptanceInput ?? []).filter((e) => e.trusted)");
  check(
    "no outside input reached the test window (otherwise the run is inconclusive)",
    outside.length === 0,
    outside.map((e) => `${e.type} on ${e.target}`).join(", "),
  );
  check(
    "every model call came from the harness sidecar",
    requests.every((r) => r.userAgent.startsWith("pi/")),
    requests[0]?.userAgent,
  );
  check(
    "every model call used the selected model and streamed",
    requests.every((r) => r.model === MODEL && r.stream === true),
  );
  check(
    "Helios's workspace tools were offered to the harness",
    requests[0]?.tools.includes("read_text_file"),
    `${requests[0]?.tools.length} tools`,
  );
} catch (error) {
  check(
    "the acceptance run completed",
    false,
    error instanceof Error ? error.message : String(error),
  );
  try {
    await main?.screenshot("failure");
  } catch {
    // Evidence is best effort.
  }
} finally {
  try {
    const db = new DatabaseSync(join(profile, "companion.db"), { readOnly: true });
    const runs = db.prepare("SELECT detail_json FROM audit_log WHERE kind = 'run.engine'").all();
    if (keepEvidence) {
      const audit = db
        .prepare("SELECT at, kind, run_id, subject, detail_json FROM audit_log ORDER BY at")
        .all();
      const approvals = db.prepare("SELECT * FROM approvals ORDER BY requested_at").all();
      writeFileSync(join(evidence, "audit.json"), JSON.stringify({ audit, approvals }, null, 2));
    }
    db.close();
    check(
      "every run was audited as a harness run",
      runs.length >= 2 && runs.every((r) => JSON.parse(r.detail_json).engine === "harness"),
      `${runs.length} runs`,
    );
  } catch (error) {
    check("the engine audit trail is readable", false, String(error));
  }
  if (keepEvidence) {
    try {
      const input = (await main?.eval("window.__acceptanceInput ?? []")) ?? [];
      writeFileSync(join(evidence, "input.json"), JSON.stringify(input, null, 2));
    } catch {
      // The window may already be gone.
    }
  }
  // End only the process tree this script started.
  try {
    execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } catch {
    // Already gone.
  }
  await sleep(3_000);
  execFileSync(join(examples, "cleanup-profile.exe"), [namespace], {
    stdio: "inherit",
    windowsHide: true,
  });
  for (let attempt = 0; attempt < 20 && existsSync(profile); attempt += 1) {
    try {
      rmSync(profile, { recursive: true, force: true });
    } catch {
      await sleep(500);
    }
  }
  console.log(
    existsSync(profile)
      ? `Profile retained: ${profile}`
      : "Isolated profile and credentials removed",
  );
  server.close();
  if (keepEvidence)
    writeFileSync(join(evidence, "requests.json"), JSON.stringify(requests, null, 2));
  const failed = results.filter((r) => !r.ok).length;
  console.log(`${results.length - failed}/${results.length} checks passed`);
  process.exitCode = failed ? 1 : 0;
}
