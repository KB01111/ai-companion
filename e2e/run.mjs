// This launcher owns the profile, credential namespace and exact process identities for one run.
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { lstatSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compatibleEnvironment } from "../scripts/environment.mjs";
import { descendants, desktopBusy } from "../scripts/owned-processes.mjs";
import { primePreviewConfig } from "../scripts/prime-preview-config.mjs";
import { managedDesktopEnvironment } from "../scripts/desktop-environment.mjs";

if (process.platform !== "win32") throw new Error("Release desktop E2E requires Windows");
const environment = compatibleEnvironment(process.env);
const nativeOnly = process.argv.includes("--native");
const prime = process.argv.includes("--prime");
const installerAcceptance = process.env.HELIOS_AI_E2E_INSTALLER_ACCEPTANCE === "1";
if (installerAcceptance && (!prime || nativeOnly || !process.env.HELIOS_AI_E2E_APPLICATION))
  throw new Error("Installer acceptance requires an explicit installed Prime application");
const buildProfile = process.argv.includes("--debug") ? "debug" : "release";
const builtBinary = resolve(
  process.env.CARGO_TARGET_DIR ?? "src-tauri/target",
  buildProfile,
  "helios-ai.exe",
);
const application = environment.HELIOS_AI_E2E_APPLICATION;
if (application && !isAbsolute(application)) throw new Error("E2E application must be absolute");
const binary = realpathSync(application || builtBinary);
if (
  basename(binary).toLowerCase() !== "helios-ai.exe" ||
  lstatSync(application || builtBinary).isSymbolicLink() ||
  !lstatSync(binary).isFile()
)
  throw new Error("E2E requires an ordinary Helios application executable");
if (process.argv.slice(2).some((arg) => !["--native", "--prime", "--debug"].includes(arg)))
  throw new Error("Unknown E2E launcher argument");
function inventory(webviewFolder) {
  const ownedView = webviewFolder
    ? `($_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -and $_.CommandLine.Contains('${webviewFolder.replaceAll("'", "''")}'))`
    : "$false";
  return JSON.parse(
    execFileSync(
      "pwsh.exe",
      [
        "-NoProfile",
        "-Command",
        `$ErrorActionPreference='Stop'; @(Get-CimInstance Win32_Process | ForEach-Object { @{pid=$_.ProcessId;parent=$_.ParentProcessId;started=$_.CreationDate.ToUniversalTime().ToString('o');name=$_.Name;ownedView=${ownedView}} }) | ConvertTo-Json -Compress`,
      ],
      { encoding: "utf8", windowsHide: true },
    ),
  );
}
if (desktopBusy(inventory())) {
  throw new Error(
    "Close Helios AI and desktop test drivers before E2E; single-instance redirection is unsafe",
  );
}
// Build helpers before starting the desktop session; live Cargo compilation can outlast a
// WebDriver command timeout after a formatter or another build touches the Rust sources.
execFileSync(
  "cargo",
  [
    "+1.95.0",
    "build",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--example",
    "cleanup-profile",
    "--example",
    "seed-e2e-approval",
    "--example",
    "seed-e2e-prime",
    "--locked",
    "--offline",
    "-j",
    "1",
  ],
  { stdio: "inherit", windowsHide: true },
);
if (desktopBusy(inventory()))
  throw new Error(
    "Helios AI or a desktop driver started while preparing E2E; refusing shared-instance activation",
  );
const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
// Verify an installed payload too, before its managed Git is used to seed data.
if (prime) primePreviewConfig(join(dirname(binary), "prime-runtime"));
let desktopEnvironment = environment;
if (prime) {
  const windowsDirectory = process.env.SystemRoot;
  if (!windowsDirectory) throw new Error("Desktop acceptance requires the Windows directory");
  const driverBinary = execFileSync(
    join(windowsDirectory, "System32", "where.exe"),
    ["tauri-driver.exe"],
    { encoding: "utf8", windowsHide: true },
  )
    .trim()
    .split(/\r?\n/)[0];
  desktopEnvironment = managedDesktopEnvironment(
    environment,
    process.execPath,
    realpathSync(driverBinary),
    windowsDirectory,
  );
}
const profile = mkdtempSync(join(tmpdir(), "helios-ai-e2e-"));
const namespace = `e2e-${randomUUID()}`;
const isolatedEnvironment = compatibleEnvironment({
  ...desktopEnvironment,
  HELIOS_AI_E2E_DIR: profile,
  AI_COMPANION_E2E_DIR: profile,
  HELIOS_AI_DATA_DIR: profile,
  AI_COMPANION_DATA_DIR: profile,
  HELIOS_AI_CREDENTIAL_NAMESPACE: namespace,
  AI_COMPANION_CREDENTIAL_NAMESPACE: namespace,
  HELIOS_AI_E2E_BUILD_PROFILE: buildProfile,
  HELIOS_AI_E2E_APPLICATION: binary,
  HELIOS_AI_E2E_PRIME: prime ? "1" : "0",
  // WebView2's documented process override also isolates IndexedDB/localStorage.
  WEBVIEW2_USER_DATA_FOLDER: join(profile, "webview"),
});
if (prime) {
  try {
    execFileSync(join(target, "debug/examples/seed-e2e-prime.exe"), ["seed", dirname(binary)], {
      env: isolatedEnvironment,
      stdio: "inherit",
      windowsHide: true,
    });
  } catch (error) {
    // Seeding never stores a credential or starts the desktop app.
    removeOwnedProfile();
    throw error;
  }
}
process.stdout.write(`Isolated E2E profile: ${profile}; credential namespace: ${namespace}\n`);
const tracked = new Map();
let child;
let samplingError;
let timer;
let exitCode = 1;
try {
  const phases = prime && !nativeOnly ? ["prepare", "verify"] : ["single"];
  if (installerAcceptance) phases.push("integrity");
  for (const phase of phases) {
    process.stdout.write(`Desktop acceptance phase: ${phase}\n`);
    child = spawn(
      nativeOnly ? binary : process.execPath,
      nativeOnly
        ? []
        : [
            resolve(dirname(fileURLToPath(import.meta.resolve("@wdio/cli"))), "../bin/wdio.js"),
            "run",
            "e2e/wdio.conf.ts",
          ],
      {
        stdio: "inherit",
        windowsHide: true,
        env: { ...isolatedEnvironment, HELIOS_AI_E2E_PHASE: phase },
      },
    );
    if (nativeOnly)
      process.stdout.write(
        `Owned native acceptance app PID: ${child.pid}; quit through the tray when finished\n`,
      );
    // Whole-machine CIM inventory starts a host shell. Avoid continuously
    // loading the machine while measuring the app; ownership still fails closed.
    timer = setInterval(() => {
      try {
        const rows = inventory();
        if (nativeOnly) {
          const root = rows.find((row) => row.pid === child.pid);
          if (root && !tracked.has(root.pid)) tracked.set(root.pid, root.started);
        }
        descendants(rows, child.pid, tracked);
      } catch (error) {
        samplingError = error;
      }
    }, 2_000);
    exitCode = await new Promise((done, reject) => {
      child.once("exit", (code) => done(code ?? 1));
      child.once("error", reject);
    });
    clearInterval(timer);
    await stopOwnedDesktop();
    if (samplingError) throw samplingError;
    if (exitCode !== 0) break;
  }
} finally {
  clearInterval(timer);
  await stopOwnedDesktop();
  cleanup();
}
async function stopOwnedDesktop() {
  // Stop only our native root/descendants, with creation time rechecked in PowerShell.
  for (const p of descendants(inventory(), undefined, tracked).reverse()) {
    if (!/^(helios-ai|ai-companion|tauri-driver|msedgedriver)\.exe$/i.test(p.name)) continue;
    execFileSync(
      "pwsh.exe",
      [
        "-NoProfile",
        "-Command",
        `$p=Get-CimInstance Win32_Process -Filter 'ProcessId=${p.pid}'; if($p -and $p.CreationDate.ToUniversalTime().ToString('o') -eq '${p.started}') { Stop-Process -Id ${p.pid} -Force -ErrorAction Stop }`,
      ],
      { windowsHide: true },
    );
  }
  const remaining = descendants(inventory(), undefined, tracked).filter((p) =>
    /^(helios-ai|ai-companion|tauri-driver|msedgedriver)\.exe$/i.test(p.name),
  );
  if (remaining.length || desktopBusy(inventory()))
    throw new Error(
      "Desktop processes still running; retained isolated profile without touching unrelated processes",
    );
  const deadline = Date.now() + 25_000;
  while (
    inventory(join(profile, "webview")).some(
      (p) => p.ownedView || (p.name === "msedgewebview2.exe" && tracked.get(p.pid) === p.started),
    )
  ) {
    if (Date.now() >= deadline)
      throw new Error("Owned WebView2 processes did not exit; retained isolated profile");
    await new Promise((done) => setTimeout(done, 200));
  }
}
function cleanup() {
  // Retain the disposable profile (including diagnostic recovery bytes) if a
  // damaged-asset fixture could not restore the verified installation.
  if (prime) primePreviewConfig(join(dirname(binary), "prime-runtime"));
  execFileSync(join(target, "debug/examples/cleanup-profile.exe"), [namespace], {
    stdio: "inherit",
    windowsHide: true,
  });
  removeOwnedProfile();
  process.stdout.write(
    `Isolated E2E cleanup verified; namespace removed: ${namespace}; profile removed\n`,
  );
}
function removeOwnedProfile() {
  const ownedProfile = realpathSync(profile);
  if (
    lstatSync(profile).isSymbolicLink() ||
    dirname(ownedProfile) !== realpathSync(tmpdir()) ||
    !basename(ownedProfile).startsWith("helios-ai-e2e-")
  )
    throw new Error("Refusing cleanup outside the launcher's ordinary temporary profile");
  rmSync(ownedProfile, { recursive: true, maxRetries: 10, retryDelay: 200 });
}
if (samplingError) throw samplingError;
process.exitCode = exitCode;
