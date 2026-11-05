import { test } from "node:test";
import assert from "node:assert/strict";
import { descendants, desktopBusy } from "./owned-processes.mjs";
test("desktop launch refuses any existing app or desktop driver", () => {
  for (const name of [
    "helios-ai.exe",
    "ai-companion.exe",
    "tauri-driver.exe",
    "msedgedriver.exe",
  ]) {
    assert.equal(desktopBusy([{ name }]), true);
  }
  assert.equal(desktopBusy([{ name: "notepad.exe" }]), false);
});
test("ownership includes grandchildren and rejects PID reuse and unrelated processes", () => {
  const tracked = new Map();
  const app = { pid: 4, parent: 3, started: "app" };
  const driver = { pid: 3, parent: 2, started: "driver" };
  const stranger = { pid: 8, parent: 1, started: "other" };
  assert.deepEqual(descendants([app, driver, stranger], 2, tracked), [app, driver]);
  assert.deepEqual(
    descendants([{ ...app, parent: 1, started: "reused" }, stranger], 2, tracked),
    [],
  );
  assert.deepEqual(
    descendants(
      [
        { ...driver, parent: 1, started: "reused-driver" },
        { pid: 9, parent: 3, started: "foreign-child" },
      ],
      2,
      tracked,
    ),
    [],
  );
});
