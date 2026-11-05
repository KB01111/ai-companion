import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export function releaseConfig(
  env,
  service = JSON.parse(
    readFileSync(new URL("../src-tauri/update-service.json", import.meta.url), "utf8"),
  ),
) {
  const configuredKey = JSON.parse(
    readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
  ).plugins.updater.pubkey;
  const {
    UPDATER_PUBLIC_KEY: suppliedKey,
    WINDOWS_CERTIFICATE_THUMBPRINT: certificateThumbprint,
    WINDOWS_TIMESTAMP_URL: timestampUrl,
  } = env;
  const pubkey = suppliedKey || configuredKey;
  if (
    !/^[A-Fa-f0-9]{40}$/.test(certificateThumbprint ?? "") ||
    !/^https?:\/\/[^\s]+$/.test(timestampUrl ?? "")
  ) {
    throw new Error(
      "Release requires an Authenticode signing thumbprint and HTTP(S) RFC3161 timestamp URL",
    );
  }
  const text = Buffer.from(pubkey ?? "", "base64").toString("utf8");
  const packet = Buffer.from(text.split(/\r?\n/)[1] ?? "", "base64");
  if (
    !text.startsWith("untrusted comment:") ||
    packet.length !== 42 ||
    packet.subarray(0, 2).toString() !== "Ed"
  ) {
    throw new Error("Release requires a configured Tauri updater public key");
  }
  if (pubkey !== configuredKey) {
    throw new Error("Release public key must match the updater key configured in the app");
  }
  let gateway;
  try {
    gateway = new URL(service.gatewayUrl);
  } catch {
    throw new Error("Signed releases require a configured private update gateway");
  }
  if (
    gateway.protocol !== "https:" ||
    gateway.username ||
    gateway.password ||
    gateway.search ||
    gateway.hash ||
    gateway.pathname !== "/" ||
    !/^\d+-[A-Za-z0-9_-]+\.apps\.googleusercontent\.com$/.test(service.googleClientId ?? "")
  ) {
    throw new Error(
      "Signed releases require a secure update gateway and valid Google desktop client ID",
    );
  }
  return {
    bundle: {
      createUpdaterArtifacts: true,
      resources: {
        "../THIRD-PARTY-NOTICES.txt": "THIRD-PARTY-NOTICES.txt",
        "copilot-key/generated/": "CopilotKey/",
      },
      windows: {
        certificateThumbprint,
        timestampUrl,
        tsp: true,
        digestAlgorithm: "sha256",
        wix: {
          fragmentPaths: ["copilot-key/installer.wxs"],
          componentGroupRefs: ["CopilotKeyRegistration"],
        },
      },
    },
    plugins: {
      updater: {
        pubkey,
        requireSignedVersion: true,
        endpoints: [new URL("/updates/latest.json", gateway).href],
      },
    },
  };
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY)
    throw new Error("Missing updater signing private key");
  writeFileSync(process.argv[2], JSON.stringify(releaseConfig(process.env), null, 2));
}
