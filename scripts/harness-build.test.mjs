import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  ensureHarnessBuilt,
  harnessBuildConfig,
  harnessResourceConfig,
  needsHarnessRuntime,
  RUNTIME_DIGEST_ENV,
  RUNTIME_MANIFEST,
  runtimeDigest,
  runtimeManifest,
  stageHarnessRuntime,
} from "./harness-build.mjs";

function fakeRepository() {
  const root = mkdtempSync(join(tmpdir(), "helios-harness-build-test-"));
  const harness = join(root, "services", "harness");
  mkdirSync(join(harness, "dist"), { recursive: true });
  mkdirSync(join(harness, "skills", "triage"), { recursive: true });
  writeFileSync(join(harness, "skills", "triage", "SKILL.md"), "# skill");
  writeFileSync(join(harness, "package.json"), JSON.stringify({ name: "h", version: "1.2.3" }));
  writeFileSync(join(harness, "package-lock.json"), "{}");
  writeFileSync(join(harness, "dist", "sidecar.js"), "// sidecar");
  writeFileSync(join(root, "fake-node"), "node binary");
  return { root, harness };
}

test("every Windows desktop build path stages the harness, while help and other platforms do not", () => {
  for (const command of ["dev", "build", "bundle"]) {
    assert.equal(needsHarnessRuntime([command], "win32"), true);
    assert.equal(needsHarnessRuntime([command, "--help"], "win32"), false);
    assert.equal(needsHarnessRuntime([command], "linux"), false);
  }
  assert.equal(needsHarnessRuntime(["info"], "win32"), false);
});

test("the resource mapping ships the stage as harness-runtime", () => {
  const config = harnessResourceConfig("C:\\work\\stage");
  const [[source, destination]] = Object.entries(config.bundle.resources);
  assert.match(source, /\/stage\/$/);
  assert.ok(!source.includes("\\"));
  assert.equal(destination, "harness-runtime/");
});

test("staging copies the built sidecar, skills and node, then installs only production dependencies", () => {
  const { root } = fakeRepository();
  try {
    const calls = [];
    const stage = join(root, "stage");
    const staged = stageHarnessRuntime({
      root,
      stage,
      nodePath: join(root, "fake-node"),
      nodeVersion: "v24.0.0",
      run: (command, args, options) =>
        calls.push({
          command,
          args: args.filter((arg) => !arg.endsWith("npm-cli.js")),
          cwd: options.cwd,
        }),
    });
    assert.equal(staged, stage);
    assert.equal(readFileSync(join(stage, "dist", "sidecar.js"), "utf8"), "// sidecar");
    assert.equal(readFileSync(join(stage, "skills", "triage", "SKILL.md"), "utf8"), "# skill");
    assert.equal(
      readFileSync(join(stage, process.platform === "win32" ? "node.exe" : "node"), "utf8"),
      "node binary",
    );
    assert.deepEqual(JSON.parse(readFileSync(join(stage, "runtime.json"), "utf8")), {
      harness: "1.2.3",
      node: "v24.0.0",
    });
    // dist already existed and is newer than sources, so there is no build; the only command is the locked production install.
    assert.equal(calls.length, 1);
    assert.deepEqual(calls[0].args, ["ci", "--omit=dev", "--omit=optional", "--ignore-scripts"]);
    assert.equal(calls[0].cwd, stage);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("a stale dist build is rebuilt when src is newer, and old Node versions are rejected", () => {
  const { root, harness } = fakeRepository();
  try {
    mkdirSync(join(harness, "src"), { recursive: true });
    writeFileSync(join(harness, "src", "sidecar.ts"), "// newer");
    // Bump src mtime explicitly into the future relative to dist/sidecar.js.
    const future = new Date(Date.now() + 5_000);
    utimesSync(join(harness, "src", "sidecar.ts"), future, future);
    const calls = [];
    ensureHarnessBuilt({
      root,
      run: (_command, args) => calls.push(args.filter((arg) => !arg.endsWith("npm-cli.js"))),
    });
    assert.ok(calls.some((args) => args.join(" ") === "run build"));
    assert.throws(
      () =>
        stageHarnessRuntime({
          root,
          stage: join(root, "stage-old"),
          nodePath: join(root, "fake-node"),
          nodeVersion: "v20.11.0",
          run: () => {},
        }),
      /22\.19/,
    );
    assert.ok(future.getTime() > 0);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("a missing build is made with a locked, script-free install first", () => {
  const { root, harness } = fakeRepository();
  try {
    rmSync(join(harness, "dist"), { recursive: true });
    const calls = [];
    ensureHarnessBuilt({
      root,
      run: (_command, args) => calls.push(args.filter((arg) => !arg.endsWith("npm-cli.js"))),
    });
    assert.deepEqual(calls, [
      ["ci", "--ignore-scripts"],
      ["run", "build"],
    ]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("restaging replaces an earlier stage and dev needs no resource mapping", () => {
  const { root } = fakeRepository();
  try {
    const stage = join(root, "stage");
    mkdirSync(stage, { recursive: true });
    writeFileSync(join(stage, "stale.txt"), "old");
    const env = {};
    const options = { root, stage, nodePath: join(root, "fake-node"), run: () => {}, env };
    const config = harnessBuildConfig("build", options);
    assert.ok(!existsSync(join(stage, "stale.txt")));
    assert.equal(Object.values(config.bundle.resources)[0], "harness-runtime/");
    // The build compiles in the digest of exactly this stage's manifest.
    assert.equal(env[RUNTIME_DIGEST_ENV], runtimeDigest(stage));
    assert.match(env[RUNTIME_DIGEST_ENV], /^[0-9a-f]{64}$/);
    const devEnv = {};
    assert.equal(harnessBuildConfig("dev", { ...options, env: devEnv }), undefined);
    assert.deepEqual(devEnv, {});
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("the stage lists every shipped file with its size and hash and leaves no dot files", () => {
  const { root, harness } = fakeRepository();
  try {
    writeFileSync(join(harness, ".npmrc"), "ignore-scripts=true");
    const stage = join(root, "stage");
    stageHarnessRuntime({
      root,
      stage,
      nodePath: join(root, "fake-node"),
      nodeVersion: "v24.0.0",
      // Stand-in for `npm ci`: a dependency plus npm's own hidden metadata.
      run: (_command, _args, options) => {
        mkdirSync(join(options.cwd, "node_modules", "dep"), { recursive: true });
        writeFileSync(join(options.cwd, "node_modules", "dep", "index.js"), "module.exports = 1;");
        writeFileSync(join(options.cwd, "node_modules", ".package-lock.json"), "{}");
      },
    });
    assert.ok(!existsSync(join(stage, ".npmrc")));
    assert.ok(!existsSync(join(stage, "node_modules", ".package-lock.json")));
    const manifest = JSON.parse(readFileSync(join(stage, RUNTIME_MANIFEST), "utf8"));
    assert.equal(manifest.version, 1);
    const node = process.platform === "win32" ? "node.exe" : "node";
    assert.deepEqual(Object.keys(manifest.files).sort(), [
      "dist/sidecar.js",
      node,
      "node_modules/dep/index.js",
      "package-lock.json",
      "package.json",
      "runtime.json",
      "skills/triage/SKILL.md",
    ]);
    const sidecar = manifest.files["dist/sidecar.js"];
    assert.equal(sidecar.size, "// sidecar".length);
    assert.equal(sidecar.sha256, createHash("sha256").update("// sidecar").digest("hex"));
    // The manifest describes the tree exactly as it is on disk.
    assert.deepEqual(runtimeManifest(stage), manifest);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("a stage containing a link is refused", (t) => {
  const stage = mkdtempSync(join(tmpdir(), "helios-harness-link-test-"));
  try {
    writeFileSync(join(stage, "real.js"), "x");
    try {
      symlinkSync(join(stage, "real.js"), join(stage, "link.js"));
    } catch {
      t.skip("creating symbolic links needs Developer Mode or elevation here");
      return;
    }
    assert.throws(() => runtimeManifest(stage), /link/);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
});
