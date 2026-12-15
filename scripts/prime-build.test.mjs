import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  configuredPrimeRuntime,
  needsPrimeAssets,
  primeProbeNeeded,
  verifyBuildPython,
} from "./prime-build.mjs";

test("every Windows desktop build path prepares assets, while help and other platforms stay read-only", () => {
  for (const command of ["dev", "build", "bundle"]) {
    assert.equal(needsPrimeAssets([command], "win32"), true);
    assert.equal(needsPrimeAssets([command, "--help"], "win32"), false);
    assert.equal(needsPrimeAssets([command], "linux"), false);
  }
  assert.equal(needsPrimeAssets(["info"], "win32"), false);
  assert.equal(needsPrimeAssets(["--version"], "win32"), false);
});

test("build preparation rejects a changed interpreter or library before executing Python", () => {
  const root = mkdtempSync(join(tmpdir(), "helios-prime-build-test-"));
  try {
    const files = {};
    for (const name of ["python.exe", "python313.zip"]) {
      const bytes = Buffer.from("locked " + name);
      writeFileSync(join(root, name), bytes);
      files[name] = {
        size: bytes.length,
        sha256: createHash("sha256").update(bytes).digest("hex"),
      };
    }
    assert.equal(verifyBuildPython(root, { files }), join(root, "python.exe"));
    writeFileSync(join(root, "python313.zip"), "tampered library");
    assert.throws(() => verifyBuildPython(root, { files }), /Changed pinned build Python/);
    assert.throws(
      () => verifyBuildPython(root, { files: { "../python.exe": files["python.exe"] } }),
      /interpreter pin/,
    );
  } finally {
    rmSync(root, { recursive: true });
  }
});

test("a probe runtime folder without its interpreter is prepared again instead of being verified", () => {
  const root = mkdtempSync(join(tmpdir(), "helios-prime-probe-test-"));
  try {
    // A folder left behind by an interrupted probe (python.exe may exist before manifest.json) or a
    // restored build cache is incomplete until the probe writes its final manifest.
    assert.equal(primeProbeNeeded(root), true);
    writeFileSync(join(root, "python.exe"), "interpreter");
    assert.equal(primeProbeNeeded(root), true);
    writeFileSync(join(root, "manifest.json"), "{}");
    assert.equal(primeProbeNeeded(root), false);
  } finally {
    rmSync(root, { recursive: true });
  }
});

test("explicit installer runtime mappings avoid duplicate resources and conflicting roots fail before build", () => {
  const root = join(tmpdir(), "qualified-prime-fixture");
  const config = (source) =>
    JSON.stringify({ bundle: { resources: { [source]: "prime-runtime/" } } });
  assert.equal(configuredPrimeRuntime(["build", "--config", config(root)]), root);
  assert.equal(configuredPrimeRuntime(["bundle", "--config=" + config(root)]), root);
  assert.equal(
    configuredPrimeRuntime(["build", "--config", '{"bundle":{"resources":{"notice":"notice"}}}']),
    undefined,
  );
  assert.throws(
    () =>
      configuredPrimeRuntime(["build", "-c", config(root), "--config", config(root + "-other")]),
    /Conflicting/,
  );
  assert.throws(
    () => configuredPrimeRuntime(["build", "-c", config("relative-runtime")]),
    /absolute/,
  );
});
