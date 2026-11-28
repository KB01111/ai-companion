import assert from "node:assert/strict";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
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
    const options = { root, stage, nodePath: join(root, "fake-node"), run: () => {} };
    const config = harnessBuildConfig("build", options);
    assert.ok(!existsSync(join(stage, "stale.txt")));
    assert.equal(Object.values(config.bundle.resources)[0], "harness-runtime/");
    assert.equal(harnessBuildConfig("dev", options), undefined);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
