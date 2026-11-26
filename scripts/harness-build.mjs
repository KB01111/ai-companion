import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");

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

/** Build the harness (`services/harness/dist`) if it is missing. Enough for `tauri dev`, which runs from the checkout. */
export function ensureHarnessBuilt({ root = repository, run = execFileSync } = {}) {
  const harness = join(root, "services", "harness");
  if (existsSync(join(harness, "dist", "sidecar.js"))) return harness;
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
  // Exactly the locked production dependencies; no install scripts run.
  npm(["ci", "--omit=dev", "--ignore-scripts"], stage, run);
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
