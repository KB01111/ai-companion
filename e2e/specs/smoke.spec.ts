import { $, browser, expect } from "@wdio/globals";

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

  it("opens Settings on the Commands tab and shows the sandbox is available", async () => {
    await $("button=Settings").click();
    const dialog = await $("[role='dialog']");
    await dialog.waitForDisplayed();
    await dialog.$("[role='tab']=Commands").click();
    await expect(dialog).toHaveText(expect.stringContaining("Allow sandboxed commands"));
    await expect(dialog).toHaveText(expect.stringContaining("Process container"));
  });
});
