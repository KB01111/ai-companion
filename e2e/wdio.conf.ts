/**
 * End-to-end tests of the real, built desktop app through WebDriver.
 *
 * The `external` provider drives the app with `tauri-driver` and Microsoft Edge WebDriver, so the
 * app needs no test hooks and the release build can be tested as shipped. Each run uses its own
 * data folder (HELIOS_AI_DATA_DIR), so tests never touch the real user's conversations or
 * settings. Close any running Helios AI first: the app allows a single instance.
 *
 *   pnpm tauri build --no-bundle   (or a full `pnpm tauri build`)
 *   pnpm e2e
 */
import { isAbsolute, join, resolve } from "node:path";

const binary = resolve(
  process.env.HELIOS_AI_E2E_APPLICATION ??
    join(
      process.env.CARGO_TARGET_DIR ?? join(import.meta.dirname, "../src-tauri/target"),
      process.env.HELIOS_AI_E2E_BUILD_PROFILE === "debug"
        ? "debug/helios-ai.exe"
        : "release/helios-ai.exe",
    ),
);

// This file is evaluated by the launcher and again by every worker. The launcher creates the
// folder and passes it on through the environment, so there is exactly one, and only the process
// that created it removes it (and only if it is really one of ours).
if (
  !process.env.HELIOS_AI_E2E_DIR ||
  !isAbsolute(process.env.HELIOS_AI_E2E_DIR) ||
  process.env.HELIOS_AI_DATA_DIR !== process.env.HELIOS_AI_E2E_DIR ||
  process.env.WEBVIEW2_USER_DATA_FOLDER !== join(process.env.HELIOS_AI_E2E_DIR, "webview") ||
  (process.env.HELIOS_AI_CREDENTIAL_NAMESPACE?.length ?? 0) > 80 ||
  !/^e2e-[a-zA-Z0-9-]+$/.test(process.env.HELIOS_AI_CREDENTIAL_NAMESPACE ?? "")
) {
  throw new Error("Use pnpm e2e: the owned launcher must isolate data and credentials");
}

export const config = {
  runner: "local",
  specs: [
    process.env.HELIOS_AI_E2E_PRIME === "1" ? "./specs/prime.spec.ts" : "./specs/smoke.spec.ts",
  ],
  maxInstances: 1,
  services: [
    [
      "@wdio/tauri-service",
      {
        appBinaryPath: binary,
        driverProvider: "external",
        autoInstallTauriDriver: false,
        autoDownloadEdgeDriver: true,
        captureBackendLogs: true,
        captureFrontendLogs: true,
      },
    ],
  ],
  capabilities: [
    {
      browserName: "tauri",
      "tauri:options": {
        application: binary,
        args: ["--autostart"],
        // tauri-driver maps this into ms:edgeOptions. EdgeDriver otherwise
        // replaces WEBVIEW2_USER_DATA_FOLDER with its own temporary directory.
        webviewOptions: { userDataFolder: process.env.WEBVIEW2_USER_DATA_FOLDER },
      },
    },
  ],
  logLevel: "info",
  outputDir: resolve(import.meta.dirname, "logs"),
  waitforTimeout: 15_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 1,
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: {
    ui: "bdd",
    timeout:
      process.env.HELIOS_AI_E2E_PRIME === "1" || process.env.HELIOS_AI_NATIVE_ACCEPTANCE === "1"
        ? 1_200_000
        : 90_000,
    bail: true,
  },
};
