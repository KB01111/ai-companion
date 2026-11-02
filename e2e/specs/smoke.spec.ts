import { $, $$, browser, expect } from "@wdio/globals";
import { execFile } from "node:child_process";
import { resolve } from "node:path";
import { readFile } from "node:fs/promises";
import { mockProvider, PUBLIC_FIXTURE_KEY } from "../mock-provider";

async function showExistingPanel() {
  const binary = resolve(
    process.env.CARGO_TARGET_DIR ?? "src-tauri/target",
    "release/ai-companion.exe",
  );
  await new Promise<void>((done, reject) =>
    execFile(binary, [], { env: process.env, windowsHide: true, timeout: 15_000 }, (error) =>
      error ? reject(new Error("owned single-instance show failed", { cause: error })) : done(),
    ),
  );
  await browser.waitUntil(
    async () =>
      (await browser.execute(() => document.documentElement.dataset.windowVisible)) === "true",
  );
  expect(await browser.getWindowHandles()).toHaveLength(1);
}

/**
 * A first run of the real app: it starts, shows the chat panel, opens Settings, and reports a
 * missing provider clearly instead of failing silently. Needs no network and no API key.
 */
describe("AI Companion (first run)", () => {
  before(async () => {
    // Before every command the service otherwise asks a test plugin, which this app deliberately
    // does not contain, which window is active, and waits for an answer that never comes.
    // Selecting the (only) window explicitly turns that off for the session.
    const [handle] = await browser.getWindowHandles();
    await browser.switchToWindow(handle!);
  });

  it("starts and shows the chat panel", async () => {
    await $("textarea[aria-label='Message input']").waitForDisplayed();
    await expect(browser).toHaveTitle("AI Companion");
    await expect($("textarea[aria-label='Message input']")).toHaveAttribute(
      "placeholder",
      "Send a message...",
    );
    await expect($("button[aria-label='Add Attachment']")).not.toExist();
    await expect($("input[type='file']")).not.toExist();
  });

  it("tells the user to choose a model before the first message can be sent", async () => {
    const input = $("textarea[aria-label='Message input']");
    await input.click();
    await input.addValue("hello");
    await $("button[aria-label='Send message']").click();

    // The backend validation answer is shown in the persistent chat thread.
    const reply = $("[data-role='assistant']");
    await reply.waitForDisplayed({ timeout: 20_000 });
    await expect(reply).toHaveText(expect.stringContaining("Choose a"));
  });

  it("opens Settings on the Commands tab and explicitly reports sandbox availability", async () => {
    await $("button=Settings").click();
    const dialog = await $("[role='dialog']");
    await dialog.waitForDisplayed();
    await dialog.$("[role='tab']=Commands").click();
    await expect(dialog).toHaveText(expect.stringContaining("Allow sandboxed commands"));
    await expect(dialog).toHaveText(expect.stringContaining("Process container"));
    await expect(dialog.$("p[role='status']")).toHaveText(
      expect.stringMatching(/can propose commands|not available on this computer/),
    );
  });

  it("shows update and recovery controls without mutating the profile or OS settings", async () => {
    const dialog = await $("[role='dialog']");
    await dialog.$("[role='tab']=About").click();
    await expect(dialog.$("button=Check for updates")).toBeDisplayed();
    await expect(dialog.$("section[aria-label='Data and recovery']")).toBeDisplayed();
    await expect(dialog.$("button=Back up data")).toBeDisplayed();
    await expect(dialog.$("button=Restore backup…")).toBeDisplayed();
  });

  it("keeps a real streamed reply and draft across native hide/show, cancels and restores saved text", async () => {
    const fixture = await mockProvider();
    try {
      const dialog = $("[role='dialog']");
      await dialog.$("[role='tab']=Providers").click();
      let card = dialog.$("section[aria-label='OpenAI']");
      await card.$("summary").click();
      await card.$("input[aria-label='OpenAI endpoint']").setValue(fixture.endpoint);
      await card.$("details").$("button=Save").click();
      await expect($("span=Endpoint saved.")).toExist();
      card = dialog.$("section[aria-label='OpenAI']");
      await card.$("input[aria-label='OpenAI API key']").setValue(PUBLIC_FIXTURE_KEY);
      await card.$("button=Save").click();
      await expect(card).toHaveText(expect.stringContaining("Key saved"));
      await browser.keys("Escape");
      await $("button=New conversation").click();
      await $("button[aria-label^='Model:']").click();
      await $("[cmdk-item]=e2e-local-model").click();
      const input = $("textarea[aria-label='Message input']");
      await input.setValue("stream for hide and cancellation qualification");
      await $("button[aria-label='Send message']").click();
      const reply = $("[data-role='assistant']");
      await expect(reply).toHaveText(expect.stringContaining("STREAM_ALPHA"));
      await input.setValue("draft survives native hide");
      await $("button=Hide (keeps running in the tray)").click();
      await browser.waitUntil(
        async () =>
          (await browser.execute(() => document.documentElement.dataset.windowVisible)) === "false",
      );
      const hiddenAt = fixture.state().chunks;
      await browser.waitUntil(() => fixture.state().chunks >= hiddenAt + 2);
      await showExistingPanel();
      await expect(input).toHaveValue("draft survives native hide");
      await expect(reply).toHaveText(expect.stringContaining(`tick-${hiddenAt + 1}`));
      await $("button[aria-label='Stop generating']").click();
      await browser.waitUntil(() => fixture.state().cancelled);
      await expect($("button[aria-label='Stop generating']")).not.toExist();
      expect(fixture.state().authenticated).toBe(true);
      expect(fixture.state().requests).toBe(1);
      const saved = await reply.getText();
      await browser.refresh();
      await expect($("[data-role='assistant']")).toHaveText(saved);
    } finally {
      await fixture.close();
    }
  });

  it("retains a sensitive-read approval across native hide/show and denies without disclosure", async () => {
    const fixture = await mockProvider("approval");
    try {
      await new Promise<void>((done, reject) =>
        execFile(
          "cargo",
          ["run", "--quiet", "--example", "seed-e2e-approval"],
          { cwd: resolve("src-tauri"), env: process.env, windowsHide: true, timeout: 60_000 },
          (error) =>
            error
              ? reject(new Error("owned approval fixture seeding failed", { cause: error }))
              : done(),
        ),
      );
      await browser.refresh();
      await $("button=Settings").click();
      const dialog = $("[role='dialog']");
      await dialog.$("[role='tab']=Providers").click();
      const card = dialog.$("section[aria-label='OpenAI']");
      await card.$("summary").click();
      await card.$("input[aria-label='OpenAI endpoint']").setValue(fixture.endpoint);
      await card.$("details").$("button=Save").click();
      await expect($("span=Endpoint saved.")).toExist();
      await browser.keys("Escape");
      await $("button=Conversations").click();
      await $("[data-slot='aui_thread-list-item-trigger']=E2E approval fixture").click();
      const input = $("textarea[aria-label='Message input']");
      await input.setValue("request the owned sensitive read approval");
      await $("button[aria-label='Send message']").click();
      const approval = $("section[aria-label='Approval required']");
      await expect(approval).toBeDisplayed();
      await expect(approval).toHaveText(expect.stringContaining(".env"));
      expect(fixture.state().requests).toBe(1);
      await $("button=Hide (keeps running in the tray)").click();
      await browser.waitUntil(
        async () =>
          (await browser.execute(() => document.documentElement.dataset.windowVisible)) === "false",
      );
      await showExistingPanel();
      await expect(approval).toBeDisplayed();
      await expect($$("section[aria-label='Approval required']")).toBeElementsArrayOfSize(1);
      expect(fixture.state().requests).toBe(1);
      await approval.$("button=Reject").click();
      await expect($("[data-role='assistant']")).toHaveText(expect.stringContaining("DENIED_OK"));
      expect(fixture.state().requests).toBe(2);
      expect(fixture.state().denied).toBe(true);
      expect(fixture.state().leaked).toBe(false);
      expect(
        await readFile(
          resolve(process.env.AI_COMPANION_DATA_DIR!, "approval-workspace/.env"),
          "utf8",
        ),
      ).toBe("SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST");
    } finally {
      await fixture.close();
    }
  });
});
