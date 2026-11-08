import { $, $$, browser, expect } from "@wdio/globals";
import { execFile } from "node:child_process";
import { readFile, readdir, mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { PUBLIC_FIXTURE_KEY } from "../mock-provider";
import { PRIVATE_PREFERENCE, primeProvider } from "../prime-provider";

const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const binary =
  process.env.HELIOS_AI_E2E_APPLICATION ??
  join(
    target,
    process.env.HELIOS_AI_E2E_BUILD_PROFILE === "debug" ? "debug" : "release",
    "helios-ai.exe",
  );
const profile = process.env.HELIOS_AI_DATA_DIR!;
const screenshots = resolve("src-tauri/target/prime-desktop-evidence");
const input = () => $("textarea[aria-label='Message input']");
const handles = new Map<string, string>();
type DesktopIdentity = { pid: number; started: string };
const psLiteral = (value: string) => "'" + value.replaceAll("'", "''") + "'";
async function exec(file: string, args: string[]) {
  return new Promise<string>((done, reject) =>
    execFile(
      file,
      args,
      { env: process.env, windowsHide: true, timeout: 30_000 },
      (error, stdout, stderr) =>
        error
          ? reject(
              new Error(
                `Owned acceptance helper failed: ${(stderr || error.message).slice(0, 8192)}`,
                {
                  cause: error,
                },
              ),
            )
          : done(stdout),
    ),
  );
}
async function helper(action: string) {
  return exec(join(target, "debug/examples/seed-e2e-prime.exe"), [action]);
}
function ownedDesktopQuery() {
  return `$ErrorActionPreference='Stop';
    $hosts=@(Get-CimInstance Win32_Process -Filter "Name = 'helios-ai.exe'" |
      Where-Object { $_.ExecutablePath -eq ${psLiteral(binary)} });
    if ($hosts.Count -ne 1) { throw 'Expected one owned desktop process' };
    $entry=$hosts[0];
    $views=@(Get-CimInstance Win32_Process -Filter ('ParentProcessId = '+$entry.ProcessId) |
      Where-Object { $_.Name -eq 'msedgewebview2.exe' -and
        $_.CommandLine.Contains(${psLiteral(join(profile, "webview"))}) });
    if ($views.Count -ne 1) { throw 'Desktop WebView does not own the isolated storage folder' };`;
}
async function desktopIdentity(): Promise<DesktopIdentity> {
  const identity = JSON.parse(
    await exec("powershell.exe", [
      "-NoProfile",
      "-Command",
      ownedDesktopQuery() +
        "[pscustomobject]@{pid=$entry.ProcessId;started=$entry.CreationDate.ToUniversalTime().ToString('o')} | ConvertTo-Json -Compress",
    ]),
  ) as DesktopIdentity;
  expect(Number.isSafeInteger(identity.pid) && identity.pid > 0).toBe(true);
  expect(identity.started).toMatch(/^\d{4}-\d{2}-\d{2}T[\d:.]+Z$/);
  return identity;
}
async function restartApp() {
  const previous = await desktopIdentity();
  // Closing a WebDriver session leaves this tray app running. Interrupt the
  // idle, owned process to test actual restart recovery after memory approval.
  await exec("powershell.exe", [
    "-NoProfile",
    "-Command",
    ownedDesktopQuery() +
      `if ($entry.ProcessId -ne ${previous.pid} -or
        $entry.CreationDate.ToUniversalTime().ToString('o') -ne ${psLiteral(previous.started)}) {
        throw 'Desktop process identity changed before restart'
      };
      $owned=[Diagnostics.Process]::GetProcessById($entry.ProcessId);
      $owned.Kill();
      if (-not $owned.WaitForExit(25000)) { throw 'Owned desktop did not exit' };`,
  ]);
  await browser.reloadSession();
  await windows();
  expect(await desktopIdentity()).not.toEqual(previous);
}
async function windows() {
  handles.clear();
  await browser.waitUntil(async () => (await browser.getWindowHandles()).length === 2, {
    timeout: 30_000,
    timeoutMsg: "Both native window WebViews must be available",
  });
  for (const handle of await browser.getWindowHandles()) {
    await browser.switchToWindow(handle);
    await browser.waitUntil(async () =>
      Boolean(
        await browser.execute(() =>
          document.querySelector("[data-window-role]")?.getAttribute("data-window-role"),
        ),
      ),
    );
    handles.set(
      await browser.execute(() =>
        document.querySelector("[data-window-role]")!.getAttribute("data-window-role")!,
      ),
      handle,
    );
  }
  expect([...handles.keys()].sort()).toEqual(["companion", "main"]);
  await browser.switchToWindow(handles.get("main")!);
  await exec(binary, []);
}
async function chat(title: string) {
  await $("[data-slot='aui_thread-list-item-trigger']=" + title).click();
  await input().waitForDisplayed();
}
async function send(text: string) {
  await input().setValue(text);
  await $("button[aria-label='Send message']").click();
}
async function openSettings() {
  for (const button of await $$("button=Settings")) {
    if (await button.isDisplayed()) {
      await button.click();
      await $("section[aria-label='Settings']").waitForDisplayed();
      return;
    }
  }
  throw new Error("No visible Settings button");
}
async function answer(text: string) {
  await browser.waitUntil(
    async () =>
      browser.execute(
        (expected) =>
          [...document.querySelectorAll("[data-role='assistant']")].some((element) =>
            element.textContent?.includes(expected),
          ),
        text,
      ),
    { timeout: 120_000 },
  );
}
async function finished() {
  await browser.waitUntil(
    async () => (await $("section[aria-label='Agent progress']").getText()).includes("Finished"),
    { timeout: 120_000 },
  );
}
async function context() {
  await $("button[aria-label='Chat context']").click();
  return $("[role='dialog']");
}
async function closeContext() {
  await $("[role='dialog'] [data-slot='dialog-close']").click();
}
async function snapshot(name: string) {
  await mkdir(screenshots, { recursive: true });
  await browser.saveScreenshot(join(screenshots, name + ".png"));
}
async function privateFile(name: string) {
  for (const workspace of await readdir(join(profile, "coding-workspaces"))) {
    const path = join(profile, "coding-workspaces", workspace, "checkout", name);
    try {
      return { path, body: await readFile(path, "utf8") };
    } catch {
      /* A retained or preparing workspace has no such file. */
    }
  }
  return undefined;
}

describe("Prime native acceptance in an isolated Windows profile", () => {
  let fixture: Awaited<ReturnType<typeof primeProvider>>;
  before(async () => {
    fixture = await primeProvider();
    await windows();
    expect(await readdir(profile)).toContain("webview");
    await desktopIdentity();
    expect(
      (
        await exec("powershell.exe", [
          "-NoProfile",
          "-Command",
          "@(Get-Command python.exe,git.exe -CommandType Application -ErrorAction SilentlyContinue).Count",
        ])
      ).trim(),
    ).toBe("0");
    await openSettings();
    const settings = $("section[aria-label='Settings']");
    await settings.$("[role='tab']=Providers").click();
    let card = settings.$("section[aria-label='OpenAI']");
    await card.$("summary").click();
    await card.$("input[aria-label='OpenAI endpoint']").setValue(fixture.endpoint);
    await card.$("details").$("button=Save").click();
    await expect($("span=Endpoint saved.")).toExist();
    card = settings.$("section[aria-label='OpenAI']");
    await card.$("input[aria-label='OpenAI API key']").setValue(PUBLIC_FIXTURE_KEY);
    await card.$("button=Save").click();
    await expect(card).toHaveText(expect.stringContaining("Key saved"));
    await $("button=Back to chat").click();
  });
  after(async () => {
    // Capture the observed UI before the owned launcher removes the test profile,
    // including when setup or an assertion fails before a milestone screenshot.
    try {
      await snapshot("last-observed");
      await writeFile(
        join(screenshots, "last-observed.txt"),
        await browser.execute(() => document.body.innerText.slice(0, 128 * 1024)),
        "utf8",
      );
      await writeFile(
        join(screenshots, "provider-results.json"),
        JSON.stringify(
          fixture.requests.map(({ prompt, toolResult }) => ({ prompt, toolResult })),
          null,
          2,
        ),
        "utf8",
      );
    } catch {
      // A lost WebDriver session must not mask the original test failure.
    }
    await fixture?.close();
  });

  it("persists an explicitly approved Personal preference across restart and excludes it from Coding", async () => {
    await chat("Prime Personal acceptance");
    await expect($("select[aria-label='Profile']")).toHaveValue("personal");
    let dialog = await context();
    await dialog.$("label*=New memory").$("textarea").setValue(PRIVATE_PREFERENCE);
    await dialog.$("label*=Memory scope").$("select").selectByAttribute("value", "global");
    await dialog.$("button=Propose memory").click();
    await dialog.$("button=Approve").click();
    await expect(dialog.$("[role='group'][aria-label^='Memory ']")).toHaveText(
      expect.stringContaining("approved"),
    );
    await closeContext();
    await restartApp();
    await chat("Prime Personal acceptance");
    await send("RECALL_PERSONAL: recall my approved preference");
    await answer("PERSONAL_RECALL_OK");
    await finished();
    await snapshot("personal-recall");
    await chat("Prime Coding acceptance");
    await expect($("select[aria-label='Profile']")).toHaveValue("coding");
    dialog = await context();
    await dialog.$("button=Prepare private checkout").click();
    await browser.waitUntil(async () => (await dialog.getText()).includes("Status: ready"), {
      timeout: 120_000,
    });
    await expect(dialog).toHaveText(expect.stringContaining("Base revision:"));
    await closeContext();
    await send("RECALL_CODING: use only this profile's approved context");
    await answer("CODING_ISOLATION_OK");
    await finished();
    expect(
      fixture.requests
        .filter((row) => row.prompt.includes("RECALL_CODING"))
        .every((row) => !row.body.includes(PRIVATE_PREFERENCE)),
    ).toBe(true);
    await $("button*=Open companion").click();
    await browser.switchToWindow(handles.get("companion")!);
    const companionProfile = () => $("select[aria-label='Profile']");
    await expect(companionProfile()).toHaveValue("personal");
    await companionProfile().selectByAttribute("value", "coding");
    await expect(companionProfile()).toHaveValue("coding");
    await companionProfile().selectByAttribute("value", "personal");
    await expect(companionProfile()).toHaveValue("personal");
    await snapshot("companion-profile-selector");
    await browser.switchToWindow(handles.get("main")!);
    await expect($("select[aria-label='Profile']")).toHaveValue("coding");
  });

  it("edits the private committed checkout, runs the actual test in MXC, reviews and explicitly applies the patch", async () => {
    await send("CODING_EDIT_TEST: change answer() to 42 and run test_value.py");
    await answer("CODING_DONE");
    await finished();
    expect(
      fixture.requests
        .filter((row) => row.prompt.includes("CODING_EDIT_TEST"))
        .map((row) => row.toolResult)
        .join("\n"),
    ).toContain("CONTAINED_TEST_PASS");
    const toolGroup = $("[data-slot='tool-group-root']");
    const toolGroupTrigger = toolGroup.$("[data-slot='tool-group-trigger']");
    if ((await toolGroupTrigger.getAttribute("aria-expanded")) !== "true")
      await toolGroupTrigger.click();
    const toolOutput = toolGroup.$("[data-slot='tool-group-content']");
    const toolCardTrigger = toolOutput.$("button[aria-expanded]");
    if ((await toolCardTrigger.getAttribute("aria-expanded")) !== "true")
      await toolCardTrigger.click();
    await expect(toolOutput).toHaveText(expect.stringContaining("CONTAINED_TEST_PASS"));
    await snapshot("coding-contained-test-result");
    expect(await readFile(join(profile, "coding-source/value.py"), "utf8")).toContain("return 41");
    const dialog = await context();
    await dialog.$("button=Review changed files").click();
    await expect(dialog.$("[aria-label='Exact patch review']")).toHaveText(
      expect.stringContaining("return 42"),
    );
    await snapshot("coding-reviewed-diff");
    await dialog.$("button=Apply reviewed patch to original repository").click();
    await browser.waitUntil(
      async () =>
        (await readFile(join(profile, "coding-source/value.py"), "utf8")).includes("return 42"),
      { timeout: 30_000 },
    );
    await closeContext();
  });

  it("stops the owned kernel and its shell descendants when the task is cancelled", async () => {
    await send("CANCEL_DESCENDANTS: start the owned cancellation fixture");
    await browser.waitUntil(async () => Boolean(await privateFile("owned-pids.json")), {
      timeout: 120_000,
    });
    const pids = JSON.parse((await privateFile("owned-pids.json"))!.body) as number[];
    expect(pids.length).toBe(2);
    expect(pids.every((pid) => Number.isSafeInteger(pid) && pid > 0)).toBe(true);
    const alive = JSON.parse(
      await exec("powershell.exe", [
        "-NoProfile",
        "-Command",
        `@(Get-Process -Id ${pids.join(",")} -ErrorAction Stop | ForEach-Object { $_.Path }) | ConvertTo-Json -Compress`,
      ]),
    ) as string[];
    expect(alive.length).toBe(2);
    expect(alive.every((path) => path.toLowerCase().includes("prime-runtime"))).toBe(true);
    await $("button[aria-label='Stop generating']").click();
    await browser.waitUntil(
      async () => {
        const output = await exec("powershell.exe", [
          "-NoProfile",
          "-Command",
          `@(Get-Process -Id ${pids.join(",")} -ErrorAction SilentlyContinue).Count`,
        ]);
        return output.trim() === "0";
      },
      { timeout: 30_000 },
    );
    await snapshot("cancelled-descendants");
  });

  it("keeps an injected failed save visibly unsaved and retries without replaying model or tool work", async () => {
    await chat("Prime Personal acceptance");
    await helper("fail-save");
    await send("UNSAVED_E2E: preserve this authoritative answer");
    await answer("UNSAVED_E2E authoritative answer");
    await $("button=Retry save").waitForDisplayed({ timeout: 30_000 });
    await snapshot("unsaved-answer");
    const requests = fixture.requests.length;
    await helper("allow-save");
    await $("button=Retry save").click();
    await browser.waitUntil(async () => !(await $("button=Retry save").isExisting()));
    await browser.waitUntil(
      async () =>
        !(await $("section[aria-label='Agent progress']").isExisting()) ||
        !(await $("section[aria-label='Agent progress']").getText()).includes("Answer not saved"),
    );
    expect(fixture.requests.length).toBe(requests);
    const runs = JSON.parse(await helper("inspect")) as {
      profile: string | null;
      checkpoint: string | null;
    }[];
    expect(runs.some((run) => run.profile === "coding" && run.checkpoint === "ready")).toBe(true);
    expect(runs.some((run) => run.profile === "personal" && run.checkpoint === "ready")).toBe(true);
  });
});
