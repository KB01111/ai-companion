import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { harnessBuildConfig, needsHarnessRuntime } from "./harness-build.mjs";
import { configuredPrimeRuntime, needsPrimeAssets, primeBuildConfig } from "./prime-build.mjs";

const args = process.argv.slice(2);
if (needsPrimeAssets(args)) {
  const config = primeBuildConfig(configuredPrimeRuntime(args));
  // Apply the verified resource mapping before caller-specific installer or
  // signing configuration. The native runtime independently checks its bytes.
  args.splice(1, 0, "--config", JSON.stringify(config));
}
if (needsHarnessRuntime(args)) {
  // `dev` runs the sidecar from the checkout; `build`/`bundle` ship a staged, self-contained runtime.
  const config = harnessBuildConfig(args[0]);
  if (config) args.splice(1, 0, "--config", JSON.stringify(config));
}
const cli = join(dirname(fileURLToPath(import.meta.resolve("@tauri-apps/cli"))), "tauri.js");
const child = spawn(process.execPath, [cli, ...args], { stdio: "inherit", windowsHide: true });
child.once("error", (error) => {
  throw error;
});
child.once("exit", (code) => {
  process.exitCode = code ?? 1;
});
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => child.kill(signal));
}
