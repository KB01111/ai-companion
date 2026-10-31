/**
 * End-to-end tests of the real, built desktop app through WebDriver.
 *
 * The `external` provider drives the app with `tauri-driver` and Microsoft Edge WebDriver, so the
 * app needs no test hooks and the release build can be tested as shipped. Each run uses its own
 * data folder (AI_COMPANION_DATA_DIR), so tests never touch the real user's conversations or
 * settings. Close any running AI Companion first: the app allows a single instance.
 *
 *   pnpm tauri build --no-bundle   (or a full `pnpm tauri build`)
 *   pnpm e2e
 */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = resolve(import.meta.dirname, "../src-tauri/target/release/ai-companion.exe");

// This file is evaluated by the launcher and again by every worker. The launcher creates the
// folder and passes it on through the environment, so there is exactly one, and only the process
// that created it removes it (and only if it is really one of ours).
const created = process.env.AI_COMPANION_E2E_DIR === undefined;
const dataDir =
  process.env.AI_COMPANION_E2E_DIR ?? mkdtempSync(join(tmpdir(), "ai-companion-e2e-"));
process.env.AI_COMPANION_E2E_DIR = dataDir;
// The service starts the app with the environment of this process.
process.env.AI_COMPANION_DATA_DIR = dataDir;

export const config = {
  runner: "local",
  specs: ["./specs/**/*.spec.ts"],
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
  capabilities: [{ browserName: "tauri", "tauri:options": { application: binary } }],
  logLevel: "warn",
  outputDir: resolve(import.meta.dirname, "logs"),
  waitforTimeout: 15_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 1,
  // The profile is throwaway: remove it, and everything the app wrote, when the run ends.
  onComplete: () => {
    if (created && dataDir.startsWith(join(tmpdir(), "ai-companion-e2e-"))) {
      rmSync(dataDir, { recursive: true, force: true });
    }
  },
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: { ui: "bdd", timeout: 90_000 },
};
