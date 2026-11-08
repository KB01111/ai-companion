import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, writeFileSync, rmSync, linkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { primePreviewConfig } from "./prime-preview-config.mjs";

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "helios-prime-package-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(join(root, "python.exe"), "trusted");
  const manifest = {
    primeRevision: "74591cddef28d11249c3171112114fc4755375d7",
    pythonVersion: "3.13.17",
    files: {
      "python.exe": { size: 7, sha256: createHash("sha256").update("trusted").digest("hex") },
    },
  };
  return { root, manifest };
}

test("preview packages use verified directory mapping and opt-in feature", (t) => {
  const { root, manifest } = fixture(t);
  const config = primePreviewConfig(root, manifest);
  assert.deepEqual(config.build.features, ["prime-runtime-preview"]);
  assert.equal(Object.values(config.bundle.resources)[0], "prime-runtime/");
});

test("preview refuses changed, additional, missing and hardlinked package files", (t) => {
  const { root, manifest } = fixture(t);
  writeFileSync(join(root, "python.exe"), "changed");
  assert.throws(() => primePreviewConfig(root, manifest), /Changed.*bytes/);
  writeFileSync(join(root, "python.exe"), "trusted");
  writeFileSync(join(root, "startup.pth"), "injection");
  assert.throws(() => primePreviewConfig(root, manifest), /Unexpected/);
  rmSync(join(root, "startup.pth"));
  linkSync(join(root, "python.exe"), join(root, "alias"));
  assert.throws(() => primePreviewConfig(root, manifest), /Unexpected/);
  rmSync(join(root, "alias"));
  rmSync(join(root, "python.exe"));
  assert.throws(() => primePreviewConfig(root, manifest), /Missing/);
});

test("preview refuses escaping and case-aliased manifest entries", (t) => {
  const { root, manifest } = fixture(t);
  for (const name of ["../outside", "/absolute", "C:/drive", "sub\\file", "PYTHON.EXE"]) {
    assert.throws(
      () =>
        primePreviewConfig(root, {
          ...manifest,
          files: { ...manifest.files, [name]: manifest.files["python.exe"] },
        }),
      /Unsafe/,
    );
  }
});
