import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { releaseConfig } from "./release-config.mjs";
const configuredKey = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
).plugins.updater.pubkey;
const service = {
  gatewayUrl: "https://helios-updates.example.com",
  googleClientId: "123-example.apps.googleusercontent.com",
};
const configuredRelease = (env) => releaseConfig(env, service);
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
test("release config uses the private gateway and separate Authenticode identity", () => {
  const pubkey = configuredKey;
  const result = configuredRelease({
    UPDATER_PUBLIC_KEY: pubkey,
    WINDOWS_CERTIFICATE_THUMBPRINT: "A".repeat(40),
    WINDOWS_TIMESTAMP_URL: "https://timestamp.example.com",
  });
  assert.equal(result.plugins.updater.pubkey, pubkey);
  assert.deepEqual(result.plugins.updater.endpoints, [
    "https://helios-updates.example.com/updates/latest.json",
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
  assert.equal(configuredRelease(identity).plugins.updater.pubkey, configuredKey);
  assert.equal(
    configuredRelease({ ...identity, WINDOWS_TIMESTAMP_URL: "http://timestamp.digicert.com" })
      .bundle.windows.timestampUrl,
    "http://timestamp.digicert.com",
  );
  const packet = Buffer.concat([Buffer.from("Ed"), Buffer.alloc(40, 1)]).toString("base64");
  const otherKey = Buffer.from(`untrusted comment: public key\n${packet}\n`).toString("base64");
  assert.throws(() => configuredRelease({ ...identity, UPDATER_PUBLIC_KEY: otherKey }), /match/i);
});

test("signed releases refuse missing or unsafe private update configuration", () => {
  const identity = {
    WINDOWS_CERTIFICATE_THUMBPRINT: "A".repeat(40),
    WINDOWS_TIMESTAMP_URL: "http://timestamp.digicert.com",
  };
  for (const config of [
    {},
    { ...service, gatewayUrl: "http://updates.example.com" },
    { ...service, gatewayUrl: "https://user:secret@updates.example.com" },
    { ...service, googleClientId: "placeholder" },
  ]) {
    assert.throws(() => releaseConfig(identity, config), /update|Google|gateway/i);
  }
});
