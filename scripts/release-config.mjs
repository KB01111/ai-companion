import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export function releaseConfig(env) {
  const {
    UPDATER_PUBLIC_KEY: pubkey,
    WINDOWS_CERTIFICATE_THUMBPRINT: certificateThumbprint,
    WINDOWS_TIMESTAMP_URL: timestampUrl,
  } = env;
  if (
    !/^[A-Fa-f0-9]{40}$/.test(certificateThumbprint ?? "") ||
    !timestampUrl?.startsWith("https://")
  ) {
    throw new Error(
      "Release requires a real Authenticode signing thumbprint and HTTPS timestamp URL",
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
  return {
    bundle: {
      createUpdaterArtifacts: true,
      resources: ["../THIRD-PARTY-NOTICES.txt"],
      windows: { certificateThumbprint, timestampUrl, digestAlgorithm: "sha256" },
    },
    plugins: {
      updater: {
        pubkey,
        requireSignedVersion: true,
        endpoints: ["https://github.com/KB01111/ai-companion/releases/latest/download/latest.json"],
      },
    },
  };
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY)
    throw new Error("Missing updater signing private key");
  writeFileSync(process.argv[2], JSON.stringify(releaseConfig(process.env), null, 2));
}
