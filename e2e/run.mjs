// This launcher owns the profile, credential namespace and exact process identities for one run.
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compatibleEnvironment } from "../scripts/environment.mjs";
import { descendants, desktopBusy } from "../scripts/owned-processes.mjs";

if (process.platform !== "win32") throw new Error("Release desktop E2E requires Windows");
const environment = compatibleEnvironment(process.env);
const nativeOnly = process.argv.includes("--native");
if (process.argv.slice(2).some((arg) => arg !== "--native"))
  throw new Error("Unknown E2E launcher argument");
function inventory() {
  return JSON.parse(
    execFileSync(
      "pwsh.exe",
      [
        "-NoProfile",
        "-Command",
        "$ErrorActionPreference='Stop'; @(Get-CimInstance Win32_Process | ForEach-Object { @{pid=$_.ProcessId;parent=$_.ParentProcessId;started=$_.CreationDate.ToUniversalTime().ToString('o');name=$_.Name} }) | ConvertTo-Json -Compress",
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
    "build",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--example",
    "cleanup-profile",
    "--example",
    "seed-e2e-approval",
  ],
  { stdio: "inherit", windowsHide: true },
);
if (desktopBusy(inventory()))
  throw new Error(
    "Helios AI or a desktop driver started while preparing E2E; refusing shared-instance activation",
  );
const target = resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target");
const profile = mkdtempSync(join(tmpdir(), "helios-ai-e2e-"));
const namespace = `e2e-${randomUUID()}`;
process.stdout.write(`Isolated E2E profile: ${profile}; credential namespace: ${namespace}\n`);
const tracked = new Map();
const child = spawn(
  nativeOnly
    ? resolve(process.env.CARGO_TARGET_DIR ?? "src-tauri/target", "release/helios-ai.exe")
    : process.execPath,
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
    env: {
      ...compatibleEnvironment({
        ...environment,
        HELIOS_AI_E2E_DIR: profile,
        AI_COMPANION_E2E_DIR: profile,
        HELIOS_AI_DATA_DIR: profile,
        AI_COMPANION_DATA_DIR: profile,
        HELIOS_AI_CREDENTIAL_NAMESPACE: namespace,
        AI_COMPANION_CREDENTIAL_NAMESPACE: namespace,
      }),
    },
  },
);
if (nativeOnly)
  process.stdout.write(
    `Owned native acceptance app PID: ${child.pid}; quit through the tray when finished\n`,
  );
let samplingError;
const timer = setInterval(() => {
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
}, 500);
let exitCode;
try {
  exitCode = await new Promise((done, reject) => {
    child.once("exit", (code) => done(code ?? 1));
    child.once("error", reject);
  });
} finally {
  cleanup();
}
function cleanup() {
  clearInterval(timer);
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
  execFileSync(join(target, "debug/examples/cleanup-profile.exe"), [namespace], {
    stdio: "inherit",
    windowsHide: true,
  });
  rmSync(profile, { recursive: true });
  process.stdout.write(
    `Isolated E2E cleanup verified; namespace removed: ${namespace}; profile removed\n`,
  );
}
if (samplingError) throw samplingError;
process.exitCode = exitCode;
