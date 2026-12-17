import { $, $$, browser, expect } from "@wdio/globals";
import { execFile, execFileSync } from "node:child_process";
import { resolve, join } from "node:path";
import { mkdir, readFile, writeFile, access } from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import { mockProvider, PUBLIC_FIXTURE_KEY } from "../mock-provider";
import { closeEmulation, reducedMotion, viewport } from "../emulation";
import { waitForDesktopWindows } from "../desktop-windows";

let handles: Map<string, string>;
const input = () => $("textarea[aria-label='Message input']");
const reply = () => $("[data-role='assistant']");
const settings = () => $("section[aria-label='Settings']");
const binary = process.env.HELIOS_AI_E2E_APPLICATION!;
const images = resolve(
  process.env.HELIOS_AI_E2E_IMAGES ??
    join(process.env.CARGO_TARGET_DIR ?? "src-tauri/target", "desktop-e2e-evidence"),
);

async function select(role: "main" | "companion") {
  await browser.switchToWindow(handles.get(role)!);
  await expect($(`[data-window-role='${role}']`)).toExist();
}
async function visible(value: boolean) {
  await browser.waitUntil(
    async () =>
      (await browser.execute(() => document.documentElement.dataset.windowVisible)) ===
      String(value),
  );
}
// WebView2 can keep document.visibilityState visible after the host HWND is hidden.
// With the workspace closed, the visible window changes from the companion to
// Tauri's single-instance message window when the user hides the pill.
function companionIsVisible() {
  const title = execFileSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      "$app = Get-Process -Name helios-ai | Where-Object { $_.Path -eq $env:HELIOS_AI_E2E_APPLICATION }; if (@($app).Count -ne 1) { exit 1 }; $app.MainWindowTitle",
    ],
    { windowsHide: true, encoding: "utf8", timeout: 10000 },
  );
  return /^Helios AI.*companion$/i.test(title.trim());
}
async function activate(args: string[] = []) {
  await new Promise<void>((done, reject) =>
    execFile(binary, args, { env: process.env, windowsHide: true, timeout: 15_000 }, (error) =>
      error ? reject(new Error("owned activation failed", { cause: error })) : done(),
    ),
  );
}
async function capture(name: string) {
  await mkdir(images, { recursive: true });
  await browser.saveScreenshot(join(images, `${name}.png`));
}
async function assistantContains(text: string, interval?: number) {
  await browser.waitUntil(
    async () =>
      browser.execute(
        (expected) =>
          [...document.querySelectorAll("[data-role='assistant']")].some((element) =>
            element.textContent?.includes(expected),
          ),
        text,
      ),
    { interval },
  );
}
async function openSettings() {
  // Sidebar actions are icon-only: their names are aria-labels (tooltips), not visible text.
  for (const button of await $$("button[aria-label='Settings']")) {
    if (await button.isDisplayed()) {
      await button.click();
      break;
    }
  }
  await settings().waitForDisplayed();
}
async function configure(endpoint: string, key = false) {
  await select("main");
  await openSettings();
  await settings().$("[role='tab']=Providers").click();
  let card = settings().$("section[aria-label='OpenAI']");
  // A provider row is an accordion: opening it reveals its key, endpoint and Save buttons.
  await card.$("button[aria-expanded]").click();
  // The row has several <details> and two Save buttons (endpoint and key); name each exactly.
  await card.$("summary=Advanced: endpoint").click();
  await card.$("input[aria-label='OpenAI endpoint']").setValue(endpoint);
  await card.$("input[aria-label='OpenAI endpoint'] + button").click();
  await expect($("span=Endpoint saved.")).toExist();
  if (key) {
    card = settings().$("section[aria-label='OpenAI']");
    await card.$("input[aria-label='OpenAI API key']").setValue(PUBLIC_FIXTURE_KEY);
    await card.$("div:has(> div > input[aria-label='OpenAI API key'])").$("button=Save").click();
    await expect(card).toHaveText(expect.stringContaining("Key saved"));
  }
  await $("button=Back to chat").click();
}
async function chooseModel() {
  await $("button[aria-label^='Model:']").click();
  await $("[cmdk-item]=e2e-local-model").click();
}
async function stop() {
  const observer = $("button[aria-label='Stop responding']");
  if (await observer.isExisting()) await observer.click();
  else await $("button[aria-label='Stop generating']").click();
}

describe("Helios AI (two persistent native windows)", () => {
  let fixture: Awaited<ReturnType<typeof mockProvider>>;
  before(async () => {
    fixture = await mockProvider();
    // Explicit handles avoid the service's automatic active-window IPC (no test plugin ships).
    handles = await waitForDesktopWindows();
    await select("main");
  });
  after(async () => {
    closeEmulation();
    await fixture?.close();
  });

  it("keeps primary and secondary autostart quiet and ordinary reopen reveals main only", async () => {
    await visible(false);
    await activate(["--autostart"]);
    await visible(false);
    await select("companion");
    await visible(false);
    await activate();
    await select("main");
    await visible(true);
    await input().waitForDisplayed();
    await expect(browser).toHaveTitle("Helios AI");
    await expect($("button[aria-label='Add Attachment']")).not.toExist();
    await expect($("input[type='file']")).not.toExist();
    await capture("main-empty");
    await select("companion");
    await visible(false);
    await select("main");
  });

  it("fills the native frame through maximize/restore, Escape and independent closing", async () => {
    const size = await browser.execute(() => [innerWidth, innerHeight]);
    await $("button=Maximize").click();
    await $("button=Restore").waitForDisplayed();
    await browser.waitUntil(async () => (await browser.execute(() => innerWidth)) > size[0]!);
    await capture("main-maximized");
    await $("button=Restore").click();
    await $("button=Maximize").waitForDisplayed();
    await browser.waitUntil(
      async () =>
        JSON.stringify(await browser.execute(() => [innerWidth, innerHeight])) ===
        JSON.stringify(size),
    );
    await browser.keys("Escape");
    await visible(true);
    await $("button=Minimize").click();
    await visible(false);
    await activate();
    await visible(true);
    await $("button[aria-label='Open companion']").click();
    await select("companion");
    await visible(true);
    const expand = $("button.companion-bar-expand[aria-label='Expand companion']");
    await expand.waitForDisplayed();
    const send = $("button[aria-label='Send message']");
    await expect(send).not.toBeDisplayed();
    await capture("companion-quick-ask");
    await input().setValue("Quick question");
    await expect(send).toBeDisplayed();
    // Generate a real input event so the controlled draft clears in WebView2.
    await input().click();
    await browser.keys(["Control", "a"]);
    await browser.keys("Backspace");
    await expect(input()).toHaveValue("");
    await expect(send).not.toBeDisplayed();
    const compactHeight = await browser.execute(() => innerHeight);
    await expand.click();
    await $("button[aria-label='Companion options']").click();
    const options = $("[role='dialog'][aria-label='Companion options']");
    await expect(options.$("button=Restore compact companion")).toBeDisplayed();
    await browser.keys("Escape");
    await browser.waitUntil(async () => (await browser.execute(() => innerHeight)) > compactHeight);
    await select("main");
    await $("button=Close window").click();
    await visible(false);
    await select("companion");
    await visible(true);
    await $("button[aria-label='Collapse to the pill (Esc)']").click();
    await visible(false);
    const pill = $("button[aria-label='Recent chats']");
    await pill.waitForDisplayed();
    await capture("companion-pill");
    await pill.click();
    await visible(true);
    await $("[role='dialog']").waitForDisplayed();
    await browser.keys("Escape");
    // The drawer owns Escape until the exit animation unmounts its dialog.
    await $("[role='dialog']").waitForExist({ reverse: true });
    await expect(input()).toBeFocused();
    await visible(true);
    await browser.keys("Escape");
    await visible(false);
    await $("button[aria-label='Hide pill']").waitForDisplayed();
    expect(companionIsVisible()).toBe(true);
    await $("button[aria-label='Hide pill']").click();
    await browser.waitUntil(() => !companionIsVisible());
    await activate();
    await select("main");
    await visible(true);
    await select("companion");
    await visible(false);
    await select("main");
  });

  it("shows configuration guidance and real settings/data controls", async () => {
    await input().setValue("hello");
    await $("button[aria-label='Send message']").click();
    await browser.waitUntil(async () =>
      browser.execute(
        () =>
          document.querySelector("[data-role='assistant']")?.textContent?.includes("Choose a") ??
          false,
      ),
    );
    await openSettings();
    await settings().$("[role='tab']=Commands").click();
    await expect(settings()).toHaveText(expect.stringContaining("Process container"));
    await expect(settings().$("p[role='status']")).toHaveText(
      expect.stringMatching(/can propose commands|not available on this computer/),
    );
    await settings().$("[role='tab']=About").click();
    await expect(settings().$("button=Check for updates")).toBeDisplayed();
    await settings().$("[role='tab']=Data").click();
    await expect(settings().$("button=Back up data")).toBeDisplayed();
    await expect(settings().$("button=Restore backup…")).toBeDisplayed();
    await $("button=Back to chat").click();
    await configure(fixture.endpoint, true);
  });

  it("keeps independent drafts through settings at 760px, focus restoration and unsent handoff", async () => {
    await $("button=New conversation").click();
    await input().setValue("MAIN_DRAFT survives settings and companion handoff");
    await viewport("main", 760, 700);
    expect(await browser.execute(() => window.innerWidth)).toBe(760);
    await openSettings();
    await expect($("button=Back to chat")).toBeFocused();
    await settings().$("[role='tab']=Appearance").click();
    await settings().$("[role='radio']=Dark").click();
    await capture("main-settings-dark-760");
    await browser.keys("Escape");
    await expect(input()).toBeFocused();
    await expect(input()).toHaveValue("MAIN_DRAFT survives settings and companion handoff");
    await openSettings();
    await $("button=Back to chat").click();
    await expect(input()).toBeFocused();
    await viewport("main");
    await $("button[aria-label='Open companion']").click();
    await select("companion");
    await visible(true);
    await input().setValue("COMPANION_DRAFT stays independent");
    await $("button=Open in app").click();
    await select("main");
    await expect(input()).toHaveValue("MAIN_DRAFT survives settings and companion handoff");
    await select("companion");
    await expect(input()).toHaveValue("COMPANION_DRAFT stays independent");
    await capture("companion-empty-dark");
  });

  it("attaches main during a companion stream without duplicate requests and stops from the passive window", async () => {
    await chooseModel();
    await input().setValue("stream for dual-window handoff qualification");
    const sendAt = Date.now();
    let companionAt: number | undefined;
    try {
      await $("button[aria-label='Send message']").click();
      await assistantContains("STREAM_ALPHA", 100);
      companionAt = Date.now();
    } finally {
      const { streams, modelRequests } = fixture.state();
      const ms = (at?: number) => (at === undefined ? "unobserved" : `${at - sendAt} ms`);
      let engineAt: number | undefined;
      try {
        const db = new DatabaseSync(join(process.env.HELIOS_AI_E2E_DIR!, "companion.db"), {
          readOnly: true,
        });
        try {
          const engine = db
            .prepare(
              "SELECT at FROM audit_log WHERE kind = 'run.engine' AND at >= ? ORDER BY at LIMIT 1",
            )
            .get(sendAt);
          if (typeof engine?.at === "number") engineAt = engine.at;
        } finally {
          db.close();
        }
      } catch (error) {
        console.warn("Could not read the engine audit timestamp", error);
      }
      process.stdout.write(
        `First response from Send: engine=${ms(engineAt)}, model request=${ms(modelRequests[0])}, first chunk=${ms(streams[0]?.firstChunkAt)}, Companion rendered=${ms(companionAt)}\n`,
      );
    }
    await input().setValue("COMPANION_STREAM_DRAFT");
    await $("button=Open in app").click();
    await select("main");
    await assistantContains("STREAM_ALPHA");
    await expect(input()).toHaveValue("");
    await $("button=New conversation").click();
    await expect(input()).toHaveValue("MAIN_DRAFT survives settings and companion handoff");
    await select("companion");
    await $("button=Open in app").click();
    await select("main");
    await assistantContains("STREAM_ALPHA");
    await expect($("button[aria-label='Send message']")).toBeDisabled();
    await expect($("button[aria-label='Stop responding']")).toBeDisplayed();
    await input().setValue("MAIN_OBSERVER_DRAFT");
    await input().click();
    await browser.keys("Enter");
    await expect(input()).toHaveValue("MAIN_OBSERVER_DRAFT");
    expect(fixture.state().requests).toBe(1);
    const chunks = fixture.state().streams[0]!.chunks;
    await browser.waitUntil(() => fixture.state().streams[0]!.chunks >= chunks + 2);
    await expect(reply()).toHaveText(expect.stringContaining(`tick-${chunks + 1}`));
    await capture("main-passive-stream-dark");
    await select("companion");
    await expect(input()).toHaveValue("COMPANION_STREAM_DRAFT");
    await $("button[aria-label='Collapse to the pill (Esc)']").click();
    await visible(false);
    await select("main");
    await assistantContains("STREAM_ALPHA");
    const passiveStop = $("button[aria-label='Stop responding']");
    await expect(passiveStop).toBeDisplayed();
    await browser.execute(() => {
      document.querySelector("button[aria-label='Stop responding']")?.addEventListener(
        "click",
        () => {
          document.documentElement.dataset.e2ePassiveStopClicked = "true";
        },
        { once: true },
      );
    });
    try {
      await passiveStop.click();
      await browser.waitUntil(() => fixture.state().streams[0]!.cancelled);
    } catch (error) {
      const db = new DatabaseSync(join(process.env.HELIOS_AI_E2E_DIR!, "companion.db"), {
        readOnly: true,
      });
      try {
        const messages = db
          .prepare(
            "SELECT conversation_id, status, stop_reason FROM messages WHERE role = 'assistant' ORDER BY created_at DESC LIMIT 2",
          )
          .all();
        const clicked = await browser.execute(
          () => document.documentElement.dataset.e2ePassiveStopClicked,
        );
        const ipc = await browser.execute(async () => {
          const native = (
            window as typeof window & {
              __TAURI_INTERNALS__: { invoke: (command: string) => Promise<unknown> };
            }
          ).__TAURI_INTERNALS__;
          return Promise.race([
            native.invoke("get_settings").then(() => "responsive", String),
            new Promise((resolve) => setTimeout(() => resolve("timed out"), 2000)),
          ]);
        });
        console.error("Passive Stop evidence", { clicked, ipc, messages, state: fixture.state() });
        await capture("passive-stop-failed");
      } finally {
        db.close();
      }
      throw error;
    }
    await expect($("button[aria-label='Stop responding']")).not.toExist();
    await select("companion");
    await expect($("button[aria-label='Stop generating']")).not.toExist();
    await select("main");
    await browser.refresh();
    await assistantContains("STREAM_ALPHA");
    const saved = await reply().getText();
    await browser.refresh();
    await expect(reply()).toHaveText(saved);
    expect(fixture.state().requests).toBe(1);
    expect(fixture.state().modelRequests).toHaveLength(1);
    expect(fixture.state().authenticated).toBe(true);
  });

  it("runs distinct conversations concurrently and keeps shared light theme and history", async () => {
    await $("button=New conversation").click();
    await chooseModel();
    await input().setValue("main concurrent stream");
    await $("button[aria-label='Send message']").click();
    await assistantContains("STREAM_ALPHA");
    await $("button[aria-label='Open companion']").click();
    await select("companion");
    await $("button=New conversation").click();
    await chooseModel();
    await input().setValue("companion concurrent stream");
    await $("button[aria-label='Send message']").click();
    await assistantContains("STREAM_ALPHA");
    await browser.waitUntil(() => fixture.state().requests === 3);
    expect(fixture.state().streams[1]!.cancelled).toBe(false);
    expect(fixture.state().streams[2]!.cancelled).toBe(false);
    await input().setValue("independent concurrent draft");
    await capture("companion-stream-dark");
    await stop();
    await browser.waitUntil(() => fixture.state().streams[2]!.cancelled);
    await select("main");
    await expect($("button[aria-label='Stop generating']")).toBeDisplayed();
    await stop();
    await browser.waitUntil(() => fixture.state().streams[1]!.cancelled);
    await openSettings();
    await settings().$("[role='tab']=Appearance").click();
    await settings().$("[role='radio']=Light").click();
    await capture("main-settings-light");
    await $("button=Back to chat").click();
    await capture("main-populated-light");
    await viewport("main", 760, 700);
    await capture("main-chat-light-760");
    await viewport("main");
    await select("companion");
    await browser.waitUntil(
      async () =>
        (await browser.execute(() => document.documentElement.classList.contains("dark"))) ===
        false,
    );
    await expect(input()).toHaveValue("independent concurrent draft");
    await capture("companion-populated-light");
    await viewport("companion", 320, 600);
    await $("button=Conversations").click();
    await expect($("[role='dialog']")).toBeDisplayed();
    await expect($("[role='dialog'] input[aria-label='Search threads']")).toBeDisplayed();
    await capture("companion-history-light-320");
    await browser.keys("Escape");
    await visible(true);
    await expect($("button=Conversations")).toBeFocused();
    await capture("companion-chat-light-320");
    await viewport("companion");
  });

  it("shares a retained sensitive-read approval and rejects it without disclosure", async () => {
    const approvalFixture = await mockProvider("approval");
    try {
      await new Promise<void>((done, reject) =>
        execFile(
          resolve(
            process.env.CARGO_TARGET_DIR ?? "src-tauri/target",
            "debug/examples/seed-e2e-approval.exe",
          ),
          [],
          { env: process.env, windowsHide: true, timeout: 15_000 },
          (error) =>
            error ? reject(new Error("owned fixture seeding failed", { cause: error })) : done(),
        ),
      );
      await configure(approvalFixture.endpoint);
      await browser.refresh();
      await $("[data-slot='aui_thread-list-item-trigger']=E2E approval fixture").click();
      await input().setValue("request the owned sensitive read approval");
      await $("button[aria-label='Send message']").click();
      await expect($("section[aria-label='Approval required']")).toBeDisplayed();
      await $("button[aria-label='Open companion']").click();
      await select("companion");
      await $("button=Conversations").click();
      await $("[role='dialog']")
        .$("[data-slot='aui_thread-list-item-trigger']=E2E approval fixture")
        .click();
      const approval = $("section[aria-label='Approval required']");
      await expect(approval).toBeDisplayed();
      await expect($$("section[aria-label='Approval required']")).toBeElementsArrayOfSize(1);
      expect(approvalFixture.state().requests).toBe(1);
      await capture("companion-approval-light");
      await approval.$("button=Reject").click();
      await assistantContains("DENIED_OK");
      await select("main");
      await assistantContains("DENIED_OK");
      expect(approvalFixture.state().requests).toBe(2);
      expect(approvalFixture.state().denied).toBe(true);
      expect(approvalFixture.state().leaked).toBe(false);
      expect(
        await readFile(resolve(process.env.HELIOS_AI_DATA_DIR!, "approval-workspace/.env"), "utf8"),
      ).toBe("SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST");
    } finally {
      await approvalFixture.close();
    }
  });

  it("honors reduced motion through owned WebView2 media emulation", async () => {
    try {
      await reducedMotion(true);
      await select("main");
      expect(
        await browser.execute(() => matchMedia("(prefers-reduced-motion: reduce)").matches),
      ).toBe(true);
      expect(
        await browser.execute(() =>
          getComputedStyle(document.documentElement).getPropertyValue("--duration-base").trim(),
        ),
      ).toMatch(/^0(?:ms|s)$/);
      await capture("main-reduced-motion");
      await select("companion");
      expect(
        await browser.execute(() => matchMedia("(prefers-reduced-motion: reduce)").matches),
      ).toBe(true);
    } finally {
      await reducedMotion(false);
    }
  });

  it("retains the owned session for optional native tray/hotkey acceptance", async function () {
    if (process.env.HELIOS_AI_NATIVE_ACCEPTANCE !== "1") return;
    this.timeout(1_200_000);
    await select("main");
    await openSettings();
    await settings().$("[role='tab']=General").click();
    const profile = process.env.HELIOS_AI_E2E_DIR!;
    await writeFile(
      join(profile, "native-ready.json"),
      JSON.stringify({ profile, binary, handles: Object.fromEntries(handles) }),
    );
    console.warn(`Native acceptance ready: ${profile}`);
    await browser.waitUntil(
      async () => {
        try {
          await access(join(profile, "native-done"));
          return true;
        } catch {
          return false;
        }
      },
      { timeout: 1_100_000, interval: 1000 },
    );
  });
});
