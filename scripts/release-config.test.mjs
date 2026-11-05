import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { releaseConfig } from "./release-config.mjs";
const configuredKey = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
).plugins.updater.pubkey;
test("release configuration refuses missing signing identity and fake updater keys", () => {
  assert.throws(() => releaseConfig({}), /signing/i);
  assert.throws(
    () =>
      releaseConfig({
        UPDATER_PUBLIC_KEY: "placeholder",
        WINDOWS_CERTIFICATE_THUMBPRINT: "A".repeat(40),
        WINDOWS_TIMESTAMP_URL: "https://timestamp.example.com",
      }),
    /public key/i,
  );
});
test("release config keeps the stable endpoint and separate Authenticode identity", () => {
  const pubkey = configuredKey;
  const result = releaseConfig({
    UPDATER_PUBLIC_KEY: pubkey,
    WINDOWS_CERTIFICATE_THUMBPRINT: "A".repeat(40),
    WINDOWS_TIMESTAMP_URL: "https://timestamp.example.com",
  });
  assert.equal(result.plugins.updater.pubkey, pubkey);
  assert.deepEqual(result.plugins.updater.endpoints, [
    "https://github.com/KB01111/ai-companion/releases/latest/download/latest.json",
  ]);
  assert.equal(result.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(result.bundle.resources, {
    "../THIRD-PARTY-NOTICES.txt": "THIRD-PARTY-NOTICES.txt",
    "copilot-key/generated/": "CopilotKey/",
  });
  assert.equal(result.plugins.updater.requireSignedVersion, true);
  assert.equal(result.bundle.windows.certificateThumbprint, "A".repeat(40));
  assert.equal(result.bundle.windows.tsp, true);
});

test("release config uses the installed updater key and rejects an accidental key change", () => {
  const identity = {
    WINDOWS_CERTIFICATE_THUMBPRINT: "A".repeat(40),
    WINDOWS_TIMESTAMP_URL: "https://timestamp.example.com",
  };
  assert.equal(releaseConfig(identity).plugins.updater.pubkey, configuredKey);
  assert.equal(
    releaseConfig({ ...identity, WINDOWS_TIMESTAMP_URL: "http://timestamp.digicert.com" }).bundle
      .windows.timestampUrl,
    "http://timestamp.digicert.com",
  );
  const packet = Buffer.concat([Buffer.from("Ed"), Buffer.alloc(40, 1)]).toString("base64");
  const otherKey = Buffer.from(`untrusted comment: public key\n${packet}\n`).toString("base64");
  assert.throws(() => releaseConfig({ ...identity, UPDATER_PUBLIC_KEY: otherKey }), /match/i);
});
