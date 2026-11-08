import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { qualifiedInstallerTemplates, QUALIFICATION_NAME } from "./prime-install-qualification.mjs";

test("qualification installers isolate the legacy registry and shortcut identities", () => {
  const nsis = readFileSync(
    new URL("../src-tauri/installers/installer.nsi", import.meta.url),
    "utf8",
  );
  const wix = readFileSync(new URL("../src-tauri/installers/main.wxs", import.meta.url), "utf8");
  const result = qualifiedInstallerTemplates(nsis, wix);
  assert.ok(result.nsis.includes(`!define INSTALLIDENTITY "${QUALIFICATION_NAME}"`));
  assert.ok(!result.nsis.includes('!define INSTALLIDENTITY "AI Companion"'));
  assert.ok(!result.wix.includes("AI Companion"));
  assert.equal(
    nsis,
    readFileSync(new URL("../src-tauri/installers/installer.nsi", import.meta.url), "utf8"),
  );
  assert.equal(
    wix,
    readFileSync(new URL("../src-tauri/installers/main.wxs", import.meta.url), "utf8"),
  );
});

test("qualification refuses a missing or duplicated installer identity seam", () => {
  const wix = '<Directory Name="AI Companion"/>';
  assert.throws(() => qualifiedInstallerTemplates("", wix), /identities changed/);
  assert.throws(
    () =>
      qualifiedInstallerTemplates(
        '!define INSTALLIDENTITY "AI Companion"\n!define INSTALLIDENTITY "AI Companion"',
        wix,
      ),
    /identities changed/,
  );
});
