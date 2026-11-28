import { execFileSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const MIN_NODE = [22, 19, 0];

function parseNodeVersion(version) {
  const parts = String(version ?? "")
    .trim()
    .replace(/^v/, "")
    .split(".");
  if (parts.length < 3) return null;
  const nums = parts.slice(0, 3).map((part) => Number.parseInt(part.replace(/[^0-9].*$/, ""), 10));
  return nums.every(Number.isFinite) ? nums : null;
}

function assertSupportedNode(version) {
  const parsed = parseNodeVersion(version);
  const ok =
    parsed !== null &&
    (parsed[0] > MIN_NODE[0] ||
      (parsed[0] === MIN_NODE[0] &&
        (parsed[1] > MIN_NODE[1] || (parsed[1] === MIN_NODE[1] && parsed[2] >= MIN_NODE[2]))));
  if (!ok) {
    throw new Error(
      `Node.js ${MIN_NODE[0]}.${MIN_NODE[1]} or newer is required to stage the Helios harness (found ${version}).`,
    );
  }
}

function latestMtimeMs(dir) {
  if (!existsSync(dir)) return 0;
  let newest = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      newest = Math.max(newest, latestMtimeMs(full));
    } else if (entry.isFile()) {
      newest = Math.max(newest, statSync(full).mtimeMs);
    }
  }
  return newest;
}

function isBuildStale(harness) {
  const entry = join(harness, "dist", "sidecar.js");
  if (!existsSync(entry)) return true;
  const builtMs = statSync(entry).mtimeMs;
  const srcNewest = latestMtimeMs(join(harness, "src"));
  if (srcNewest > builtMs) return true;
  for (const manifest of ["package.json", "tsconfig.build.json"]) {
    const full = join(harness, manifest);
    if (existsSync(full) && statSync(full).mtimeMs > builtMs) return true;
  }
  return false;
}

/** The harness needs the same builds as the Prime assets: every Windows desktop build path. */
export function needsHarnessRuntime(args, platform = process.platform) {
  return (
    platform === "win32" &&
    ["dev", "build", "bundle"].includes(args[0]) &&
    !args.some((arg) => ["--help", "-h", "--version", "-V"].includes(arg))
  );
}

/** Tauri configuration that ships a staged runtime as `<resources>/harness-runtime`. */
export function harnessResourceConfig(stage) {
  return {
    bundle: { resources: { [resolve(stage).replaceAll("\\", "/") + "/"]: "harness-runtime/" } },
  };
}

/** npm's own CLI script, next to the Node that is running this build (the usual layout of a Node install). */
function npmCli() {
  const script = join(dirname(process.execPath), "node_modules", "npm", "bin", "npm-cli.js");
  return existsSync(script) ? script : undefined;
}

function npm(args, cwd, run) {
  const script = npmCli();
  if (script) {
    run(process.execPath, [script, ...args], { cwd, stdio: "inherit" });
    return;
  }
  // Unusual layouts: `npm` is a .cmd shim on Windows. The arguments are fixed strings, never user input.
  run(process.platform === "win32" ? "npm.cmd" : "npm", args, {
    cwd,
    stdio: "inherit",
    shell: process.platform === "win32",
  });
}

/** Build the harness (`services/harness/dist`) if it is missing or older than its sources. */
export function ensureHarnessBuilt({ root = repository, run = execFileSync } = {}) {
  const harness = join(root, "services", "harness");
  if (!isBuildStale(harness)) return harness;
  if (!existsSync(join(harness, "node_modules"))) npm(["ci", "--ignore-scripts"], harness, run);
  npm(["run", "build"], harness, run);
  return harness;
}

/**
 * Stage the self-contained harness runtime: the built sidecar, its production dependencies, the
 * skills catalogue and the Node.js that built it (so installs do not depend on the user's Node).
 * The result is the directory the installer ships as `harness-runtime`.
 */
export function stageHarnessRuntime({
  root = repository,
  stage = join(root, "src-tauri", "target", "harness-runtime"),
  nodePath = process.execPath,
  nodeVersion = process.version,
  run = execFileSync,
} = {}) {
  assertSupportedNode(nodeVersion);
  const harness = ensureHarnessBuilt({ root, run });
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(stage, { recursive: true });
  cpSync(join(harness, "dist"), join(stage, "dist"), { recursive: true });
  if (existsSync(join(harness, "skills"))) {
    cpSync(join(harness, "skills"), join(stage, "skills"), { recursive: true });
  } else {
    mkdirSync(join(stage, "skills"));
  }
  for (const file of ["package.json", "package-lock.json", ".npmrc"]) {
    if (existsSync(join(harness, file))) cpSync(join(harness, file), join(stage, file));
  }
  // Exactly the locked production dependencies (no optional heavy extras, no install scripts).
  npm(["ci", "--omit=dev", "--omit=optional", "--ignore-scripts"], stage, run);
  cpSync(nodePath, join(stage, process.platform === "win32" ? "node.exe" : "node"));
  const manifest = JSON.parse(readFileSync(join(harness, "package.json"), "utf8"));
  writeFileSync(
    join(stage, "runtime.json"),
    JSON.stringify({ harness: manifest.version, node: nodeVersion }, null, 2) + "\n",
  );
  return stage;
}

/**
 * The extra Tauri configuration for a desktop build, or `undefined` when none is needed.
 * `dev` runs the sidecar from the checkout; `build` and `bundle` ship a staged runtime.
 */
export function harnessBuildConfig(command, options = {}) {
  if (command === "dev") {
    ensureHarnessBuilt(options);
    return undefined;
  }
  return harnessResourceConfig(stageHarnessRuntime(options));
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const command = process.argv[2] ?? "build";
  if (command === "stage") console.log(stageHarnessRuntime());
  else if (command === "build") ensureHarnessBuilt();
  else throw new Error("Usage: node scripts/harness-build.mjs [build|stage]");
}
