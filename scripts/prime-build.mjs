import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { primePreviewConfig } from "./prime-preview-config.mjs";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export function needsPrimeAssets(args, platform = process.platform) {
  return (
    platform === "win32" &&
    ["dev", "build", "bundle"].includes(args[0]) &&
    !args.some((arg) => ["--help", "-h", "--version", "-V"].includes(arg))
  );
}

export function configuredPrimeRuntime(args) {
  const roots = new Set();
  for (let index = 1; index < args.length; index++) {
    let value;
    if (args[index] === "--config" || args[index] === "-c") value = args[++index];
    else if (args[index].startsWith("--config=")) value = args[index].slice(9);
    if (!value) continue;
    // Generated installer/release overrides are JSON. Other Tauri configuration
    // formats remain the CLI's responsibility and can use the explicit build root.
    if (!value.trimStart().startsWith("{") && !value.endsWith(".json")) continue;
    const config = JSON.parse(
      (value.trimStart().startsWith("{") ? value : readFileSync(resolve(value), "utf8")).replace(
        /^\uFEFF/,
        "",
      ),
    );
    const resources = config.bundle?.resources;
    if (!resources || Array.isArray(resources)) continue;
    for (const [source, destination] of Object.entries(resources)) {
      if (destination.replaceAll("\\", "/").replace(/\/+$/, "") !== "prime-runtime") continue;
      if (!isAbsolute(source))
        throw new Error("Prime resource overrides require an absolute package directory");
      roots.add(resolve(source));
    }
  }
  if (roots.size > 1) throw new Error("Conflicting Prime resource package directories");
  return [...roots][0];
}

export function verifyBuildPython(root, lock) {
  if (!isAbsolute(root) || lstatSync(root).isSymbolicLink())
    throw new Error("Build Python requires an ordinary absolute directory");
  for (const [name, expected] of Object.entries(lock.files)) {
    if (name.includes("/") || name === "bootstrap.py") continue;
    if (!name || /[\\:]/.test(name) || name === "." || name === "..")
      throw new Error("Unsafe build Python member");
    const path = join(root, name);
    const stat = lstatSync(path);
    if (
      !stat.isFile() ||
      stat.isSymbolicLink() ||
      stat.nlink !== 1 ||
      stat.size !== expected.size ||
      createHash("sha256").update(readFileSync(path)).digest("hex") !== expected.sha256
    )
      throw new Error("Changed pinned build Python: " + name);
  }
  if (!lock.files["python.exe"]) throw new Error("Build Python interpreter pin is missing");
  return join(root, "python.exe");
}

// The probe writes manifest.json only after every locked file is copied, so it marks a complete
// runtime. A bare, partial or interrupted folder (for example one restored from a build cache) is
// prepared again, not verified as-is.
export function primeProbeNeeded(core) {
  return !existsSync(join(core, "manifest.json"));
}

export function primeBuildConfig(runtimeRoot = process.env.HELIOS_PRIME_BUILD_RUNTIME) {
  if (runtimeRoot) return primePreviewConfig(runtimeRoot);
  const target = join(repository, "src-tauri/target");
  const manifest = readFileSync(join(repository, "src-tauri/prime-runtime.lock.json"));
  const identity = createHash("sha256").update(manifest).digest("hex");
  // WiX reads nested resource files through legacy Windows paths. Verify the complete manifest in
  // primePreviewConfig while keeping its cache directory name short enough for installer builds.
  const prepared = join(target, "prime-" + identity.slice(0, 16));
  if (!existsSync(prepared)) {
    const core = join(target, "prime-compatibility/runtime");
    if (primeProbeNeeded(core)) {
      execFileSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-NonInteractive",
          "-File",
          join(repository, "scripts/prepare-prime-probe.ps1"),
        ],
        { cwd: repository, stdio: "inherit", windowsHide: true },
      );
    }
    const lock = JSON.parse(
      readFileSync(join(repository, "src-tauri/analysis-runtime.lock.json"), "utf8"),
    );
    const python = verifyBuildPython(core, lock);
    // Assemble official inputs and reviewed overlays against compiled authority;
    // native compiler caches and adjacent build receipts are never inputs.
    execFileSync(
      python,
      [
        "-I",
        "-B",
        join(repository, "tools/prime-compatibility/assemble_distribution.py"),
        "--output",
        prepared,
      ],
      { cwd: repository, stdio: "inherit", windowsHide: true },
    );
  }
  return primePreviewConfig(prepared);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const output = resolve(process.argv[2] || join(repository, "src-tauri/target/prime-build.json"));
  const config = primeBuildConfig();
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, JSON.stringify(config, null, 2) + "\n");
  console.log("Verified Prime build configuration: " + output);
}
