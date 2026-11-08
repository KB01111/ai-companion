import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { primePreviewConfig } from "./prime-preview-config.mjs";

export const QUALIFICATION_NAME = "Helios Prime Qualification";

export function qualifiedInstallerTemplates(nsis, wix) {
  const identity = '!define INSTALLIDENTITY "AI Companion"';
  if (nsis.split(identity).length !== 2 || !wix.includes('Name="AI Companion"'))
    throw new Error("Installer compatibility identities changed; review qualification isolation");
  return {
    nsis: nsis.replace(identity, `!define INSTALLIDENTITY "${QUALIFICATION_NAME}"`),
    wix: wix.replaceAll("AI Companion", QUALIFICATION_NAME),
  };
}

function prepare(runtimeRoot, version) {
  if (!["0.2.3", "0.2.4"].includes(version))
    throw new Error("Qualification uses only its initial and upgrade fixture versions");
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const output = join(root, "src-tauri/target/prime-install-qualification");
  const config = primePreviewConfig(runtimeRoot);
  const templates = qualifiedInstallerTemplates(
    readFileSync(join(root, "src-tauri/installers/installer.nsi"), "utf8"),
    readFileSync(join(root, "src-tauri/installers/main.wxs"), "utf8"),
  );
  mkdirSync(output, { recursive: true });
  const nsis = join(output, "installer.nsi");
  const wix = join(output, "main.wxs");
  writeFileSync(nsis, templates.nsis);
  writeFileSync(wix, templates.wix);
  Object.assign(config, {
    identifier: "dev.aicompanion.primequalification",
    productName: QUALIFICATION_NAME,
    version,
  });
  Object.assign(config.bundle, {
    targets: ["msi", "nsis"],
    windows: {
      nsis: { template: nsis },
      wix: { template: wix, upgradeCode: "6f1c6284-3f8c-4ab2-a2c8-1c451a9ea45e" },
    },
  });
  // Exercise removal of a formerly shipped resource during the upgrade.
  if (version === "0.2.3") {
    const retired = join(output, "qualification-retired.txt");
    writeFileSync(retired, "Owned installer upgrade fixture; absent from the next package.\n");
    config.bundle.resources[retired.replaceAll("\\", "/")] = "qualification-retired.txt";
  }
  const path = join(output, `config-${version}.json`);
  writeFileSync(path, JSON.stringify(config, null, 2) + "\n");
  console.log(path);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const [, , runtimeRoot, version] = process.argv;
  if (!runtimeRoot || !version)
    throw new Error(
      "Usage: node scripts/prime-install-qualification.mjs ABSOLUTE_RUNTIME_ROOT VERSION",
    );
  prepare(runtimeRoot, version);
}
