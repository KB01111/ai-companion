// An owned desktop session of the release app for acceptance scripts (no WebDriver needed).
//
// Runs `src-tauri/target/release/helios-ai.exe` (or HELIOS_AI_E2E_APPLICATION) with its own data
// profile, credential namespace and WebView2 folder, and talks to its main window over the WebView2
// DevTools protocol. Clicks are sent from JavaScript, so they are untrusted events; every trusted
// (real) input the window receives is recorded, so a person using the desktop cannot silently
// decide anything for the test. `close()` ends only the process tree it started and removes the
// profile and the credentials it stored.
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

export async function until(what, probe, timeout = 60_000) {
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

/** Collects named checks and prints each as it is made. */
export class Checks {
  results = [];
  check(name, ok, detail = "") {
    this.results.push({ name, ok: Boolean(ok), detail });
    console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` (${detail})` : ""}`);
  }
  finish() {
    const failed = this.results.filter((r) => !r.ok).length;
    console.log(`${this.results.length - failed}/${this.results.length} checks passed`);
    process.exitCode = failed ? 1 : 0;
  }
}

/** One WebView2 page over the DevTools protocol. */
class Page {
  static async open(url) {
    const socket = new WebSocket(url);
    await new Promise((done, fail) => {
      const timer = setTimeout(() => {
        fail(new Error("Timed out connecting to the WebView"));
        socket.close();
      }, 3_000);
      socket.addEventListener(
        "open",
        () => {
          clearTimeout(timer);
          done();
        },
        { once: true },
      );
      socket.addEventListener(
        "error",
        () => {
          clearTimeout(timer);
          fail(new Error("WebView connection failed"));
        },
        { once: true },
      );
    });
    return new Page(socket);
  }
  constructor(socket) {
    this.socket = socket;
    this.next = 0;
    this.pending = new Map();
    socket.addEventListener("close", () => {
      for (const waiter of this.pending.values()) waiter.fail(new Error("WebView disconnected"));
      this.pending.clear();
    });
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      const waiter = this.pending.get(message.id);
      if (!waiter) return;
      this.pending.delete(message.id);
      if (message.error) waiter.fail(new Error(message.error.message));
      else waiter.done(message.result);
    });
  }
  send(method, params = {}, timeout) {
    const id = ++this.next;
    this.socket.send(JSON.stringify({ id, method, params }));
    let timer;
    return new Promise((done, fail) => {
      this.pending.set(id, { done, fail });
      if (timeout)
        timer = setTimeout(() => {
          this.pending.delete(id);
          fail(new Error(`WebView did not respond to ${method}`));
        }, timeout);
    }).finally(() => clearTimeout(timer));
  }
  async eval(expression, timeout) {
    const result = await this.send(
      "Runtime.evaluate",
      {
        expression,
        awaitPromise: true,
        returnByValue: true,
      },
      timeout,
    );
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
}

/**
 * Start the release app in an owned profile. `seed` names an example in src-tauri/examples that
 * prepares the profile before the app starts. `evidence`, when set, is a folder for screenshots and
 * the audit trail.
 */
export async function openDesktopSession({ seed, evidence } = {}) {
  if (process.platform !== "win32") throw new Error("Desktop acceptance requires Windows");
  const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
  const application =
    process.env.HELIOS_AI_E2E_APPLICATION ?? join(target, "release", "helios-ai.exe");
  const running = execFileSync("tasklist", ["/FI", "IMAGENAME eq helios-ai.exe", "/NH"], {
    encoding: "utf8",
    windowsHide: true,
  });
  if (running.toLowerCase().includes("helios-ai.exe"))
    throw new Error("Close Helios AI first: a second launch would be handed to the running app");
  const examples = ["cleanup-profile", ...(seed ? [seed] : [])];
  execFileSync(
    "cargo",
    [
      "+1.95.0",
      "build",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      ...examples.flatMap((name) => ["--example", name]),
      "--locked",
      "-j",
      "2",
    ],
    { stdio: "inherit", windowsHide: true },
  );
  const built = join(target, "debug", "examples");
  if (evidence) mkdirSync(evidence, { recursive: true });

  const port = 9333 + Math.floor(Math.random() * 500);
  const profile = mkdtempSync(join(tmpdir(), "helios-ai-e2e-"));
  const namespace = `e2e-${randomUUID()}`;
  // None of this script's own HELIOS_AI_* settings (including live keys) reach the app.
  const environment = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !/^(HELIOS_AI|AI_COMPANION)_/.test(name)),
  );
  Object.assign(environment, {
    HELIOS_AI_DATA_DIR: profile,
    HELIOS_AI_CREDENTIAL_NAMESPACE: namespace,
    WEBVIEW2_USER_DATA_FOLDER: join(profile, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-allow-origins=http://127.0.0.1:${port}`,
  });
  console.log(`Isolated profile: ${profile}; credential namespace: ${namespace}`);
  if (seed)
    execFileSync(join(built, `${seed}.exe`), [], {
      env: environment,
      stdio: "inherit",
      windowsHide: true,
    });
  const launch = () => spawn(application, [], { env: environment, stdio: "ignore" });
  let app = launch();
  let companion;
  let main;
  const session = {
    profile,
    get main() {
      return main;
    },
    get companion() {
      return companion;
    },
    async restart() {
      await main.eval(`void window.__TAURI_INTERNALS__.invoke("quit_app")`);
      await until("the app to quit", () => app.exitCode !== null, 30_000);
      app = launch();
      await attach();
    },
    invoke: (command, args) => main.invoke(command, args),
    eval: (expression) => main.eval(expression),

    /** Minimize the window, reload so settings changes apply, and start recording real input. */
    async prepare() {
      // A person clicking a window that pops up mid-test once approved a pending action for it.
      await main.invoke("control_main", { action: "minimize" });
      await main.eval("location.reload()");
      await sleep(1_500);
      await until("the composer", () =>
        main.eval(`!!document.querySelector("textarea[aria-label='Message input']")`),
      );
      await main.eval(`(() => {
        window.__acceptanceInput = [];
        for (const type of ["pointerdown", "keydown", "click"])
          document.addEventListener(type, (event) => {
            const target = event.target instanceof Element ? event.target.closest("button") ?? event.target : null;
            window.__acceptanceInput.push({ at: Date.now(), type, trusted: event.isTrusted, key: event.key ?? null,
              target: target ? (target.getAttribute("aria-label") || target.textContent || target.tagName).trim().slice(0, 40) : null });
          }, true);
      })()`);
    },

    async selectConversation(title) {
      await until(`the conversation "${title}"`, () =>
        main.eval(`(() => {
          const item = [...document.querySelectorAll("[data-slot='aui_thread-list-item-trigger']")].find((e) => e.textContent.includes(${JSON.stringify(title)}));
          if (!item) return false;
          for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) item.dispatchEvent(new PointerEvent(type, { bubbles: true }));
          item.click();
          return true;
        })()`),
      );
      await sleep(800);
    },

    async send(text) {
      await main.eval(`document.querySelector("textarea[aria-label='Message input']").focus()`);
      await main.send("Input.insertText", { text });
      await until("an enabled Send button", () =>
        main.eval(
          `(() => { const b = document.querySelector("button[aria-label='Send message']"); return !!b && !b.disabled; })()`,
        ),
      );
      await main.eval(`document.querySelector("button[aria-label='Send message']").click()`);
      await until("the submitted user message", () =>
        main.eval(`Array.from(document.querySelectorAll("[data-role='user']")).some(
          (message) => message.textContent.includes(${JSON.stringify(text)})
        )`),
      );
    },

    assistantHas: (text) =>
      main.eval(
        `[...document.querySelectorAll("[data-role='assistant']")].some((e) => e.textContent.includes(${JSON.stringify(text)}))`,
      ),

    approvalShown: () =>
      main.eval(`!!document.querySelector("section[aria-label='Approval required']")`),

    async reject() {
      await until("the Reject button", () =>
        main.eval(`(() => {
          const card = document.querySelector("section[aria-label='Approval required']");
          const reject = card && [...card.querySelectorAll("button")].find((b) => b.textContent.trim() === "Reject");
          if (!reject) return false;
          reject.click();
          return true;
        })()`),
      );
    },

    /** Whether a run is still going (its Stop button is shown). */
    running: () =>
      main.eval(
        `!!document.querySelector("button[aria-label='Stop generating'], button[aria-label='Stop responding']")`,
      ),

    async stop() {
      await until("the Stop button", () =>
        main.eval(`(() => {
          const button = document.querySelector("button[aria-label='Stop generating'], button[aria-label='Stop responding']");
          if (!button || button.disabled) return false;
          button.click();
          return true;
        })()`),
      );
    },

    outsideInput: () => main.eval("(window.__acceptanceInput ?? []).filter((e) => e.trusted)"),

    async screenshot(name) {
      if (!evidence) return;
      const { data } = await main.send("Page.captureScreenshot", { format: "png" });
      writeFileSync(join(evidence, `${name}.png`), Buffer.from(data, "base64"));
    },

    /** Read the app's own database (read-only) while it runs. */
    query(sql, ...params) {
      const db = new DatabaseSync(join(profile, "companion.db"), { readOnly: true });
      try {
        return db.prepare(sql).all(...params);
      } finally {
        db.close();
      }
    },

    async close() {
      if (evidence) {
        try {
          const audit = session.query(
            "SELECT at, kind, run_id, subject, detail_json FROM audit_log ORDER BY at",
          );
          const approvals = session.query("SELECT * FROM approvals ORDER BY requested_at");
          const input = (await main?.eval("window.__acceptanceInput ?? []")) ?? [];
          writeFileSync(
            join(evidence, "audit.json"),
            JSON.stringify({ audit, approvals, input }, null, 2),
          );
        } catch {
          // Evidence is best effort.
        }
      }
      // End only the process tree this session started.
      try {
        execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], {
          stdio: "ignore",
          windowsHide: true,
        });
      } catch {
        // Already gone.
      }
      await sleep(3_000);
      execFileSync(join(built, "cleanup-profile.exe"), [namespace], {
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
    },
  };

  async function attach() {
    main = undefined;
    companion = undefined;
    const connected = new Map();
    try {
      ({ main, companion } = await until(
        "both Helios window roles",
        async () => {
          const response = await fetch(`http://127.0.0.1:${port}/json/list`, {
            signal: AbortSignal.timeout(3_000),
          });
          const list = await response.json();
          const pages = list.filter(
            (target) => target.type === "page" && target.webSocketDebuggerUrl,
          );
          for (const [url, page] of connected) {
            if (
              page.socket.readyState !== WebSocket.OPEN ||
              !pages.some((p) => p.webSocketDebuggerUrl === url)
            ) {
              page.socket.close();
              connected.delete(url);
            }
          }
          const roles = {};
          await Promise.allSettled(
            pages.map(async ({ webSocketDebuggerUrl: url }) => {
              const endpoint = new URL(url);
              if (endpoint.origin !== `ws://127.0.0.1:${port}`) return;
              let page = connected.get(url);
              if (!page) {
                page = await Page.open(url);
                connected.set(url, page);
              }
              const role = await page.eval(
                `document.querySelector("[data-window-role]")?.getAttribute("data-window-role")`,
                3_000,
              );
              if (role === "main" || role === "companion") roles[role] = page;
            }),
          );
          return roles.main && roles.companion ? roles : null;
        },
        120_000,
      ));
    } finally {
      for (const page of connected.values()) {
        if (page !== main && page !== companion) page.socket.close();
      }
    }
  }

  try {
    await attach();
  } catch (error) {
    await session.close();
    throw error;
  }
  return session;
}
