import { $, $$, browser, expect } from "@wdio/globals";
import { execFile } from "node:child_process";
import { readFile, readdir, mkdir, writeFile, realpath } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { PUBLIC_FIXTURE_KEY } from "../mock-provider";
import { PRIVATE_PREFERENCE, primeProvider } from "../prime-provider";
import { waitForDesktopWindows } from "../desktop-windows";

const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const binary =
  process.env.HELIOS_AI_E2E_APPLICATION ??
  join(
    target,
    process.env.HELIOS_AI_E2E_BUILD_PROFILE === "debug" ? "debug" : "release",
    "helios-ai.exe",
  );
const profile = process.env.HELIOS_AI_DATA_DIR!;
const phase = process.env.HELIOS_AI_E2E_PHASE;
if (phase !== "prepare" && phase !== "verify" && phase !== "integrity")
  throw new Error("Prime acceptance requires the owned two-phase launcher");
const restartIdentity = join(profile, "restart-identity.json");
const screenshots = resolve("src-tauri/target/prime-desktop-evidence");
const input = () => $("textarea[aria-label='Message input']");
let handles: Map<string, string>;
const metrics: Record<string, unknown> = {};
let sentAt = 0;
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
function desktopProcessQuery() {
  return `$ErrorActionPreference='Stop';
    $hosts=@(Get-CimInstance Win32_Process -Filter "Name = 'helios-ai.exe'" |
      Where-Object { $_.ExecutablePath -eq ${psLiteral(binary)} });
    if ($hosts.Count -ne 1) { throw 'Expected one owned desktop process' };
    $entry=$hosts[0];`;
}
function ownedDesktopQuery() {
  return (
    desktopProcessQuery() +
    `
    $views=@(Get-CimInstance Win32_Process -Filter ('ParentProcessId = '+$entry.ProcessId) |
      Where-Object { $_.Name -eq 'msedgewebview2.exe' -and
        $_.CommandLine.Contains(${psLiteral(join(profile, "webview"))}) });
    if ($views.Count -ne 1) { throw 'Desktop WebView does not own the isolated storage folder' };`
  );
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
async function processSample() {
  return JSON.parse(
    await exec("powershell.exe", [
      "-NoProfile",
      "-Command",
      ownedDesktopQuery() +
        `$rows=@(Get-CimInstance Win32_Process);
        $ids=New-Object 'Collections.Generic.HashSet[uint32]';
        [void]$ids.Add($entry.ProcessId);
        do {
          $changed=$false;
          foreach ($row in $rows) {
            if ($ids.Contains($row.ParentProcessId) -and $ids.Add($row.ProcessId)) { $changed=$true }
          }
        } while ($changed);
        $processes=@($rows | Where-Object { $ids.Contains($_.ProcessId) } | ForEach-Object {
          $role='native';
          if ($_.Name -eq 'msedgewebview2.exe') {
            $role='browser';
            if ($_.CommandLine -match '--type=(renderer|gpu-process|utility|crashpad-handler)') { $role=$Matches[1] }
          };
          @{pid=$_.ProcessId;started=$_.CreationDate.ToUniversalTime().ToString('o');name=$_.Name;
            role=$role;
            cpuSeconds=([double]$_.KernelModeTime+[double]$_.UserModeTime)/10000000;
            workingSetBytes=[double]$_.WorkingSetSize}
        });
        $battery=@(Get-CimInstance -Namespace root/wmi -ClassName BatteryStatus -ErrorAction SilentlyContinue |
          Select-Object PowerOnline,Discharging,Charging,DischargeRate,RemainingCapacity,Voltage);
        @{at=[DateTime]::UtcNow.ToString('o');logicalProcessors=[Environment]::ProcessorCount;
          processes=$processes;battery=$battery} | ConvertTo-Json -Depth 4 -Compress`,
    ]),
  ) as unknown;
}
async function windows() {
  handles = await waitForDesktopWindows();
  await browser.switchToWindow(handles.get("main")!);
  await exec(binary, []);
}
async function chat(title: string) {
  await $("[data-slot='aui_thread-list-item-trigger']=" + title).click();
  await input().waitForDisplayed();
}
async function send(text: string) {
  sentAt = Date.now();
  await input().setValue(text);
  await $("button[aria-label='Send message']").click();
}
async function openSettings() {
  // Sidebar actions are icon-only: their names are aria-labels (tooltips), not visible text.
  for (const button of await $$("button[aria-label='Settings']")) {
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
  metrics[text] = { observedAnswerMs: Date.now() - sentAt };
}
async function finished() {
  let failure: string | null = null;
  await browser.waitUntil(
    async () => {
      const state = await $("section[aria-label='Agent progress']").getText();
      if (/Failed|Cancelled/.test(state)) {
        failure = (await $("body").getText()).slice(-16_384);
        return true;
      }
      return state.includes("Finished");
    },
    { timeout: 120_000 },
  );
  if (failure !== null) throw new Error(failure);
}

const contextDialog = () =>
  $(
    "//*[@role='dialog' and @data-state='open'][.//*[@data-slot='dialog-title' and .='Chat context']]",
  );

async function context() {
  // A temporary chat shows its context as an inline chip; otherwise it lives in the "+" menu.
  const chip = $("button[aria-label='Chat context']");
  if (await chip.isExisting()) await chip.click();
  else {
    await $("button[aria-label='Add files and tools']").click();
    await $("button=Chat context and memory").click();
  }
  return contextDialog();
}
async function closeContext() {
  await contextDialog().$("[data-slot='dialog-close']").click();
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
    const identity = await desktopIdentity();
    metrics.hostAgeAtUiReadyMs = Date.now() - Date.parse(identity.started);
    if (phase !== "prepare")
      expect(identity).not.toEqual(JSON.parse(await readFile(restartIdentity, "utf8")));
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
    // A provider row is an accordion: opening it reveals its key, endpoint and Save buttons.
    await card.$("button[aria-expanded]").click();
    // The row has several <details> and two Save buttons (endpoint and key); name each exactly.
    await card.$("summary=Advanced: endpoint").click();
    await card.$("input[aria-label='OpenAI endpoint']").setValue(fixture.endpoint);
    await card.$("input[aria-label='OpenAI endpoint'] + button").click();
    await expect($("span=Endpoint saved.")).toExist();
    card = settings.$("section[aria-label='OpenAI']");
    if (phase === "prepare") {
      await card.$("input[aria-label='OpenAI API key']").setValue(PUBLIC_FIXTURE_KEY);
      await card.$("div:has(> div > input[aria-label='OpenAI API key'])").$("button=Save").click();
      await expect(card).toHaveText(expect.stringContaining("Key saved"));
    }
    await $("button=Back to chat").click();
  });
  after(async () => {
    // Capture the observed UI before the owned launcher removes the test profile,
    // including when setup or an assertion fails before a milestone screenshot.
    try {
      if (phase === "verify") {
        metrics.finalProcesses = await processSample();
        metrics.executionStage = (await privateFile("execution-stage.txt"))?.body;
      }
      await snapshot(`last-observed-${phase}`);
      await writeFile(
        join(screenshots, `last-observed-${phase}.txt`),
        await browser.execute(() => document.body.innerText.slice(0, 128 * 1024)),
        "utf8",
      );
      await writeFile(
        join(screenshots, `provider-results-${phase}.json`),
        JSON.stringify(
          fixture.requests.map(({ prompt, toolResult }) => ({ prompt, toolResult })),
          null,
          2,
        ),
        "utf8",
      );
      await writeFile(
        join(screenshots, `runtime-metrics-${phase}.json`),
        JSON.stringify(metrics, null, 2),
        "utf8",
      );
    } catch {
      // A lost WebDriver session must not mask the original test failure.
    }
    await fixture?.close();
  });

  if (phase === "prepare") {
    it("approves a Personal preference before shutting down the first desktop process", async () => {
      await chat("Prime Personal acceptance");
      await expect($("select[aria-label='Profile']")).toHaveValue("personal");
      const dialog = await context();
      await dialog.$("label*=New memory").$("textarea").setValue(PRIVATE_PREFERENCE);
      await dialog.$("label*=Memory scope").$("select").selectByAttribute("value", "global");
      await dialog.$("button=Propose memory").click();
      await dialog.$("button=Approve").click();
      await expect(dialog.$("[role='group'][aria-label^='Memory ']")).toHaveText(
        expect.stringContaining("approved"),
      );
      await closeContext();
      await writeFile(restartIdentity, JSON.stringify(await desktopIdentity()), "utf8");
    });
    return;
  }

  if (phase === "integrity") {
    it("shows a setup error for damaged installed runtime assets without calling a model", async () => {
      const receipt = JSON.parse(
        (
          await readFile(join(target, "prime-install-qualification/installed-receipt.json"), "utf8")
        ).replace(/^\uFEFF/, ""),
      ) as { status: string; installRoot: string };
      expect(receipt.status).toBe("installed");
      expect(await realpath(receipt.installRoot)).toBe(await realpath(dirname(binary)));
      expect(dirname(await realpath(receipt.installRoot))).toBe(await realpath(target));
      expect(receipt.installRoot).toMatch(/[\\/]pqi-[0-9a-f]{8}$/);
      const license = join(receipt.installRoot, "prime-runtime/LICENSE.txt");
      const original = await readFile(license);
      await writeFile(join(profile, "runtime-license-recovery.txt"), original);
      try {
        await writeFile(
          license,
          Buffer.concat([original, Buffer.from("\nOwned integrity fixture\n")]),
        );
        await chat("Prime Personal acceptance");
        await send("DAMAGED_ASSET: this must stop at runtime setup");
        await browser.waitUntil(
          async () => (await $("body").getText()).includes("changed asset size: LICENSE.txt"),
          { timeout: 30_000, timeoutMsg: "Damaged assets must produce a visible setup error" },
        );
        expect(fixture.requests).toHaveLength(0);
        await snapshot("damaged-runtime-setup");
      } finally {
        await writeFile(license, original);
        expect(await readFile(license)).toEqual(original);
      }
    });
    return;
  }

  it("persists an explicitly approved Personal preference across restart and excludes it from Coding", async () => {
    await chat("Prime Personal acceptance");
    await send("RECALL_PERSONAL: recall my approved preference");
    await answer("PERSONAL_RECALL_OK");
    await finished();
    await snapshot("personal-recall");
    await chat("Prime Coding acceptance");
    await expect($("select[aria-label='Profile']")).toHaveValue("coding");
    const dialog = await context();
    await dialog.$("button=Prepare private checkout").click();
    let setupFailure: string | null = null;
    await browser.waitUntil(
      async () => {
        const failure = dialog.$("[role='alert']");
        if (await failure.isExisting()) {
          setupFailure = await failure.getText();
          return true;
        }
        return (await dialog.getText()).includes("Status: ready");
      },
      { timeout: 120_000 },
    );
    if (setupFailure !== null) throw new Error(setupFailure);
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
    await $("button[aria-label='Open companion']").click();
    await browser.switchToWindow(handles.get("companion")!);
    await browser.waitUntil(
      async () =>
        browser.execute(
          () =>
            document.documentElement.dataset.windowVisible === "true" &&
            !window.matchMedia("(max-width: 180px) and (max-height: 96px)").matches,
        ),
      { timeoutMsg: "Open companion must reveal the chat after restarting with a docked window" },
    );
    const companionProfile = () => $("select[aria-label='Profile']");
    const expand = $("button.companion-bar-expand[aria-label='Expand companion']");
    // A resumed Companion can already show a thread. Switching profiles can return it to the bar.
    const openProfileSelector = async () => {
      if (await expand.isDisplayed()) await expand.click();
      if (!(await companionProfile().isDisplayed())) await input().click();
      await expect(companionProfile()).toBeDisplayed();
    };
    await openProfileSelector();
    await expect(companionProfile()).toHaveValue("personal");
    await companionProfile().selectByAttribute("value", "coding");
    await expect(companionProfile()).toHaveValue("coding");
    await openProfileSelector();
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
    metrics.activeKernel = await processSample();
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

  it("measures idle processes with graphics and local vectors enabled without background model calls", async () => {
    const services = await browser.execute(async () => {
      const invoke = (
        window as unknown as {
          __TAURI_INTERNALS__: { invoke: (command: string, args?: object) => Promise<unknown> };
        }
      ).__TAURI_INTERNALS__.invoke;
      const settings = (await invoke("get_settings")) as {
        graphicsEnabled: boolean;
        uiEffects: boolean;
        graphicsProfile: string;
      };
      const id = "8907bef1-66c6-4c51-b01c-3ff2de233d68";
      await invoke("vector_upsert", {
        request: {
          id,
          text: "Owned local vector performance fixture",
          source: "desktop-acceptance",
          vector: [1, 0, 0],
          updatedAtMs: null,
          remoteApiKey: null,
          config: { dimension: 3, distance: "cosine", embedding: null, remote: null },
        },
      });
      const hits = (await invoke("vector_search", {
        request: { text: null, vector: [1, 0, 0], limit: 1 },
      })) as { id: string }[];
      return {
        settings,
        visibleDocument: document.visibilityState,
        vectorFixtureFound: hits.some((hit) => hit.id === id),
        vectors: await invoke("vector_sync_status"),
      };
    });
    expect(services.settings.graphicsEnabled).toBe(true);
    expect(services.settings.uiEffects).toBe(true);
    expect(services.vectorFixtureFound).toBe(true);
    const requests = fixture.requests.length;
    const before = await processSample();
    await browser.pause(10_000);
    const after = await processSample();
    expect(fixture.requests.length).toBe(requests);
    metrics.idle = { services, before, after };
  });
});
