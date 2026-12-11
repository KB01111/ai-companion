import { execFileSync } from "node:child_process";
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  applyVersion,
  bumpVersion,
  compareVersions,
  formatVersion,
  parseVersion,
  readVersions,
  resolveTargetVersion,
} from "./bump-version.mjs";

const repoRoot = fileURLToPath(new URL("../", import.meta.url));

test("parseVersion and formatVersion round-trip strict X.Y.Z versions", () => {
  assert.deepEqual(parseVersion("0.3.8"), { major: 0, minor: 3, patch: 8 });
  assert.deepEqual(parseVersion("10.20.30"), { major: 10, minor: 20, patch: 30 });
  assert.equal(formatVersion({ major: 1, minor: 2, patch: 3 }), "1.2.3");
  assert.equal(formatVersion(parseVersion("0.0.0")), "0.0.0");
});

test("parseVersion rejects anything that is not strict X.Y.Z", () => {
  for (const invalid of [
    "1.2",
    "v1.2.3",
    "1.2.3.4",
    "1.2.x",
    "-1.2.3",
    "1.-2.3",
    "",
    " 1.2.3",
    "01.2.3",
    "1.2.3-beta",
  ]) {
    assert.throws(() => parseVersion(invalid), /Invalid version/, invalid);
  }
  assert.throws(() => parseVersion(123), /Invalid version/);
  assert.throws(() => parseVersion(null), /Invalid version/);
});

test("bumpVersion bumps patch, minor and major", () => {
  assert.equal(bumpVersion("0.3.8", "patch"), "0.3.9");
  assert.equal(bumpVersion("0.3.8", "minor"), "0.4.0");
  assert.equal(bumpVersion("0.3.8", "major"), "1.0.0");
  assert.equal(bumpVersion("1.9.9", "minor"), "1.10.0");
  assert.throws(() => bumpVersion("0.3.8", "none"), /Invalid bump kind/);
  assert.throws(() => bumpVersion("not-a-version", "patch"), /Invalid version/);
});

test("compareVersions orders versions", () => {
  assert.equal(compareVersions("0.3.8", "0.3.8"), 0);
  assert.equal(compareVersions("0.3.9", "0.3.8"), 1);
  assert.equal(compareVersions("0.3.8", "0.3.9"), -1);
  assert.equal(compareVersions("1.0.0", "0.9.9"), 1);
  assert.equal(compareVersions("0.4.0", "0.3.99"), 1);
  assert.equal(compareVersions({ major: 0, minor: 3, patch: 8 }, "0.3.8"), 0);
});

test("resolveTargetVersion in auto mode follows the latest tag", () => {
  // File matches the tag: a merge must patch-bump and change the files.
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: "0.3.8",
      mode: "auto",
      kind: "patch",
    }),
    { version: "0.3.9", changed: true },
  );
  // The PR already bumped above the tag: use its version as-is.
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.4.0",
      latestTagVersion: "0.3.8",
      mode: "auto",
      kind: "patch",
    }),
    { version: "0.4.0", changed: false },
  );
  // Files behind the tag: bump the tag's patch version.
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.7",
      latestTagVersion: "0.3.8",
      mode: "auto",
      kind: "patch",
    }),
    { version: "0.3.9", changed: true },
  );
  // No tag yet: bump the files' patch version.
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: null,
      mode: "auto",
      kind: "patch",
    }),
    { version: "0.3.9", changed: true },
  );
});

test("resolveTargetVersion in manual mode bumps the higher of files and tag", () => {
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: "0.3.8",
      mode: "manual",
      kind: "minor",
    }),
    { version: "0.4.0", changed: true },
  );
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: "0.3.8",
      mode: "manual",
      kind: "major",
    }),
    { version: "1.0.0", changed: true },
  );
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: "0.4.2",
      mode: "manual",
      kind: "patch",
    }),
    { version: "0.4.3", changed: true },
  );
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "2.0.0",
      latestTagVersion: "0.3.8",
      mode: "manual",
      kind: "patch",
    }),
    { version: "2.0.1", changed: true },
  );
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: null,
      mode: "manual",
      kind: "patch",
    }),
    { version: "0.3.9", changed: true },
  );
  assert.deepEqual(
    resolveTargetVersion({
      fileVersion: "0.3.8",
      latestTagVersion: "0.3.8",
      mode: "manual",
      kind: "none",
    }),
    { version: "0.3.8", changed: false },
  );
});

test("the repository version files all agree on a strict semver version", () => {
  const versions = readVersions(repoRoot);
  assert.equal(versions.agreed, true);
  // No hardcoded current version: whatever it is, it must be strict X.Y.Z.
  assert.deepEqual(parseVersion(versions.packageJson), parseVersion(versions.packageJson));
  assert.equal(formatVersion(parseVersion(versions.packageJson)), versions.packageJson);
});

function fixtureFiles(version) {
  const v = (template) => template.replaceAll("0.3.8", version);
  return {
    // CRLF line endings on purpose: applyVersion must preserve them.
    "package.json": v(
      '{\r\n  "name": "helios-ai",\r\n  "version": "0.3.8",\r\n  "dependencies": { "decoy": "9.9.9" }\r\n}\r\n',
    ),
    "src-tauri/tauri.conf.json": v(
      '{\n  "productName": "Helios AI",\n  "version": "0.3.8",\n  "nested": { "version": "9.9.9" }\n}\n',
    ),
    "src-tauri/Cargo.toml": v(
      '[workspace]\nversion = "9.9.9"\n\n[package]\nname = "helios-ai"\nversion = "0.3.8"\ndescription = "decoy stays"\n\n[dependencies]\ndecoy = { version = "1.2.3" }\n',
    ),
    "src-tauri/Cargo.lock": v(
      '# This file is automatically @generated by Cargo.\nversion = 4\n\n[[package]]\nname = "decoy"\nversion = "9.9.9"\n\n[[package]]\nname = "helios-ai"\nversion = "0.3.8"\ndependencies = [\n "decoy",\n]\n\n[[package]]\nname = "after"\nversion = "8.8.8"\n',
    ),
  };
}

function writeVersionFiles(root, version) {
  const files = fixtureFiles(version);
  for (const [relative, text] of Object.entries(files)) {
    const path = join(root, relative);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text, "utf8");
  }
  return files;
}

function writeFixture() {
  const root = mkdtempSync(join(tmpdir(), "helios-bump-version-"));
  return { root, files: writeVersionFiles(root, "0.3.8") };
}

test("applyVersion changes only the anchored version lines and preserves CRLF", () => {
  const { root, files } = writeFixture();
  applyVersion(root, "0.3.9");

  const expected = {
    "package.json": files["package.json"].replace('"version": "0.3.8"', '"version": "0.3.9"'),
    "src-tauri/tauri.conf.json": files["src-tauri/tauri.conf.json"].replace(
      '"version": "0.3.8"',
      '"version": "0.3.9"',
    ),
    "src-tauri/Cargo.toml": files["src-tauri/Cargo.toml"].replace(
      'version = "0.3.8"',
      'version = "0.3.9"',
    ),
    "src-tauri/Cargo.lock": files["src-tauri/Cargo.lock"].replace(
      'name = "helios-ai"\nversion = "0.3.8"',
      'name = "helios-ai"\nversion = "0.3.9"',
    ),
  };
  for (const [relative, text] of Object.entries(expected)) {
    assert.equal(readFileSync(join(root, relative), "utf8"), text, relative);
  }
  // Decoys in other sections/stanzas are untouched, and CRLF survives.
  assert.ok(readFileSync(join(root, "package.json"), "utf8").includes("\r\n"));
  const versions = readVersions(root);
  assert.equal(versions.agreed, true);
  assert.equal(versions.cargoLock, "0.3.9");
  assert.equal(versions.cargoToml, "0.3.9");
});

test("applyVersion ignores decoy version keys before the top-level one", () => {
  const { root } = writeFixture();
  // A nested "version" and a "version" inside a string, both BEFORE the
  // top-level key: only the top-level one may change.
  writeFileSync(
    join(root, "package.json"),
    '{\r\n  "name": "helios-ai",\r\n  "meta": { "version": "9.9.9" },\r\n  "note": "see \\"version\\": \\"8.8.8\\" here",\r\n  "version": "0.3.8"\r\n}\r\n',
    "utf8",
  );
  writeFileSync(
    join(root, "src-tauri/tauri.conf.json"),
    '{\n  "nested": { "version": "9.9.9" },\n  "note": "see \\"version\\": \\"8.8.8\\" here",\n  "version": "0.3.8"\n}\n',
    "utf8",
  );
  applyVersion(root, "0.3.9");
  const pkg = readFileSync(join(root, "package.json"), "utf8");
  assert.ok(pkg.includes('"meta": { "version": "9.9.9" }'));
  assert.ok(pkg.includes('\\"version\\": \\"8.8.8\\"'));
  assert.ok(pkg.includes('"version": "0.3.9"'));
  const conf = readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8");
  assert.ok(conf.includes('"nested": { "version": "9.9.9" }'));
  assert.ok(conf.includes('"version": "0.3.9"'));
  assert.equal(readVersions(root).agreed, true);
});

test("readVersions reports disagreement instead of hiding it", () => {
  const { root } = writeFixture();
  writeFileSync(
    join(root, "src-tauri/Cargo.toml"),
    readFileSync(join(root, "src-tauri/Cargo.toml"), "utf8").replace(
      'version = "0.3.8"',
      'version = "0.3.7"',
    ),
    "utf8",
  );
  const versions = readVersions(root);
  assert.equal(versions.agreed, false);
  assert.equal(versions.cargoToml, "0.3.7");
  assert.equal(versions.packageJson, "0.3.8");
});

// --- CLI resolve integration tests in hermetic temp git repositories ---

const scriptPath = fileURLToPath(new URL("./bump-version.mjs", import.meta.url));
const gitEnv = { ...process.env, GIT_CONFIG_NOSYSTEM: "1" };

function git(root, ...args) {
  return execFileSync("git", args, { cwd: root, encoding: "utf8", env: gitEnv }).trim();
}

function initRepo() {
  const root = mkdtempSync(join(tmpdir(), "helios-bump-version-git-"));
  git(root, "init", "-q");
  git(root, "config", "user.email", "bump-version-test@example.com");
  git(root, "config", "user.name", "bump-version-test");
  git(root, "config", "commit.gpgsign", "false");
  return root;
}

function commitAll(root, message) {
  git(root, "add", "-A");
  git(root, "commit", "-q", "-m", message);
  return git(root, "rev-parse", "HEAD");
}

function touch(root, name, content) {
  writeFileSync(join(root, name), content, "utf8");
}

function resolveCli(root, mode, kind) {
  const out = execFileSync(
    process.execPath,
    [scriptPath, "resolve", "--mode", mode, "--kind", kind],
    { cwd: root, encoding: "utf8", env: gitEnv },
  );
  return JSON.parse(out.trim().split(/\r?\n/).at(-1));
}

test("CLI resolve auto: files equal to the latest tag patch-bump on a new HEAD", () => {
  const root = initRepo();
  writeVersionFiles(root, "0.3.8");
  git(root, "tag", "v0.3.8", commitAll(root, "release 0.3.8"));
  touch(root, "change.txt", "next merge\n");
  const head = commitAll(root, "merge");
  const result = resolveCli(root, "auto", "patch");
  assert.equal(result.fileVersion, "0.3.8");
  assert.equal(result.latestTagVersion, "0.3.8");
  assert.equal(result.version, "0.3.9");
  assert.equal(result.changed, true);
  assert.equal(result.alreadyReleased, false);
  assert.equal(result.sha, head);
});

test("CLI resolve auto re-run: a self tag on the bot commit is already released", () => {
  const root = initRepo();
  writeVersionFiles(root, "0.3.8");
  const head = commitAll(root, "merge");
  touch(root, "change.txt", "bot bump\n");
  const bot = commitAll(root, "chore(release): v0.3.9");
  git(root, "tag", "v0.3.9", bot);
  git(root, "reset", "-q", "--hard", head);
  const result = resolveCli(root, "auto", "patch");
  assert.equal(result.version, "0.3.9");
  assert.equal(result.changed, false);
  assert.equal(result.alreadyReleased, true);
  assert.equal(result.sha, bot);
  // The only tag is a self tag, so it is excluded from latestTagVersion.
  assert.equal(result.latestTagVersion, null);
});

test("CLI resolve auto: a PR-bumped version is used as-is, and its re-run is already released", () => {
  const root = initRepo();
  writeVersionFiles(root, "0.3.8");
  git(root, "tag", "v0.3.8", commitAll(root, "release 0.3.8"));
  writeVersionFiles(root, "0.4.0");
  const head = commitAll(root, "merge with manual bump");
  const first = resolveCli(root, "auto", "patch");
  assert.equal(first.version, "0.4.0");
  assert.equal(first.changed, false);
  assert.equal(first.alreadyReleased, false);
  assert.equal(first.latestTagVersion, "0.3.8");
  assert.equal(first.sha, head);

  git(root, "tag", "v0.4.0", head);
  const rerun = resolveCli(root, "auto", "patch");
  assert.equal(rerun.version, "0.4.0");
  assert.equal(rerun.changed, false);
  assert.equal(rerun.alreadyReleased, true);
  assert.equal(rerun.sha, head);
  assert.equal(rerun.latestTagVersion, "0.3.8");
});

test("CLI resolve manual minor bumps the latest other tag, and its re-run is already released", () => {
  const root = initRepo();
  writeVersionFiles(root, "0.3.8");
  git(root, "tag", "v0.3.8", commitAll(root, "release 0.3.8"));
  touch(root, "change.txt", "ahead\n");
  git(root, "tag", "v0.3.9", commitAll(root, "tagged ahead of files"));
  touch(root, "change.txt", "head\n");
  const head = commitAll(root, "merge");
  const first = resolveCli(root, "manual", "minor");
  assert.equal(first.latestTagVersion, "0.3.9");
  assert.equal(first.version, "0.4.0");
  assert.equal(first.changed, true);
  assert.equal(first.alreadyReleased, false);
  assert.equal(first.sha, head);

  touch(root, "change.txt", "bot bump\n");
  const bot = commitAll(root, "chore(release): v0.4.0");
  git(root, "tag", "v0.4.0", bot);
  git(root, "reset", "-q", "--hard", head);
  const rerun = resolveCli(root, "manual", "minor");
  assert.equal(rerun.version, "0.4.0");
  assert.equal(rerun.changed, false);
  assert.equal(rerun.alreadyReleased, true);
  assert.equal(rerun.sha, bot);
  assert.equal(rerun.latestTagVersion, "0.3.9");
});
