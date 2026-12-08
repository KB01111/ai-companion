// Run against the release build with `node e2e/settings-late-save.mjs`.
import assert from "node:assert/strict";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { openDesktopSession, until } from "./desktop-session.mjs";

const session = await openDesktopSession();
const initial = { theme: "dark", accent: "midnight" };
const saved = { theme: "light", accent: "ember" };

const displayed = (page) =>
  page.eval(`({
  theme: document.documentElement.dataset.theme,
  accent: document.documentElement.dataset.accent,
})`);
const matches = (settings, expected) =>
  settings.theme === expected.theme && settings.accent === expected.accent;
const expectBoth = (label, expected) =>
  until(label, async () => {
    const windows = await Promise.all([displayed(session.main), displayed(session.companion)]);
    return windows.every((settings) => matches(settings, expected));
  });
const disk = () =>
  JSON.parse(
    session.query("SELECT value_json FROM settings WHERE key='appSettings'")[0].value_json,
  );
const appearance = `document.querySelector("section[aria-label='Settings']")`;

try {
  await session.invoke("update_settings", { patch: initial });
  await expectBoth("both windows to display the starting settings", initial);
  await until("the Settings button", () =>
    session.eval(`!!document.querySelector("button[aria-label='Settings']")`),
  );
  await session.eval(`document.querySelector("button[aria-label='Settings']").click()`);
  await until("the Appearance tab", () =>
    session.eval(`
    !![...(${appearance}?.querySelectorAll('[role=tab]') ?? [])].find(e => e.textContent.trim() === 'Appearance')
  `),
  );
  await session.eval(`
    [...${appearance}.querySelectorAll('[role=tab]')].find(e => e.textContent.trim() === 'Appearance')
      .dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }))
  `);
  await until("the light theme button", () =>
    session.eval(`
    !![...${appearance}.querySelectorAll('[role=radio]')].find(e => e.textContent.trim() === 'Light')
  `),
  );

  // Hold a real SQLite write lock. Shorten only the next frontend settings deadline so A
  // times out before SQLite's own busy timeout, without changing production code or the backend.
  const blocker = new DatabaseSync(join(session.profile, "companion.db"));
  try {
    blocker.exec("BEGIN IMMEDIATE");
    await session.eval(`(() => {
      const original = window.setTimeout;
      window.setTimeout = (callback, delay, ...args) => {
        if (delay !== 15000) return original(callback, delay, ...args);
        window.setTimeout = original;
        return original(callback, 250, ...args);
      };
      [...${appearance}.querySelectorAll('[role=radio]')].find(e => e.textContent.trim() === 'Light').click();
    })()`);
    await until(
      "A's timeout",
      () => session.eval(`document.body.textContent.includes('Settings update timed out.')`),
      2_500,
    );
    await session.eval(`${appearance}.querySelector("button[aria-label='Ember']").click()`);
    // B is now waiting behind A. How soon B's own change shows on screen is not asserted: the app
    // may have another settings write queued ahead of it, and that write shares the same lock. Keep
    // the lock well inside SQLite's 5 s busy timeout (storage/mod.rs), or A would fail in the
    // backend instead of being saved late.
    await new Promise((resolve) => setTimeout(resolve, 750));
    assert.ok(matches(disk(), initial), "neither write can commit while SQLite is locked");
  } finally {
    blocker.close();
  }

  await expectBoth("both windows to display the two committed changes", saved);
  assert.ok(matches(disk(), saved));
  console.log("PASS A timed out, B waited, and both windows received the two committed settings");
  await session.restart();
  await expectBoth("both windows to reload the committed settings after process restart", saved);
  console.log("PASS both windows displayed the committed theme and accent after process restart");
} finally {
  await session.close();
}
