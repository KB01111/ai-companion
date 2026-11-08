import { createHash } from "node:crypto";
import { lstatSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const manifestPath = new URL("../src-tauri/prime-runtime.lock.json", import.meta.url);

// Build-time verification only. The native adapter independently verifies the
// compiled manifest and retains immutable file handles throughout execution.
export function primePreviewConfig(
  runtimeRoot,
  manifest = JSON.parse(readFileSync(manifestPath, "utf8")),
) {
  if (!isAbsolute(runtimeRoot) || lstatSync(runtimeRoot).isSymbolicLink()) {
    throw new Error("Prime preview requires an absolute, ordinary package directory");
  }
  const root = realpathSync(runtimeRoot);
  if (
    manifest.primeRevision !== "74591cddef28d11249c3171112114fc4755375d7" ||
    manifest.pythonVersion !== "3.13.17" ||
    !manifest.files ||
    Object.keys(manifest.files).length === 0
  ) {
    throw new Error("Incompatible compiled Prime manifest");
  }
  const expected = new Map();
  const folded = new Set();
  for (const [name, payload] of Object.entries(manifest.files)) {
    if (
      name
        .split("/")
        .some((part) => !part || part === "." || part === ".." || /[\\:]/.test(part)) ||
      folded.has(name.toUpperCase()) ||
      !Number.isSafeInteger(payload.size) ||
      payload.size < 0 ||
      payload.size > 64 * 1024 * 1024 ||
      !/^[a-f0-9]{64}$/.test(payload.sha256)
    ) {
      throw new Error("Unsafe or duplicate Prime manifest entry");
    }
    folded.add(name.toUpperCase());
    expected.set(name, payload);
  }
  const pending = [[root, ""]];
  while (pending.length) {
    const [directory, prefix] = pending.pop();
    for (const name of readdirSync(directory)) {
      const path = join(directory, name);
      const relative = prefix + name;
      const metadata = lstatSync(path);
      if (metadata.isSymbolicLink()) throw new Error("Linked Prime asset: " + relative);
      if (metadata.isDirectory()) {
        pending.push([path, relative + "/"]);
      } else {
        const payload = expected.get(relative);
        if (
          !metadata.isFile() ||
          metadata.nlink !== 1 ||
          !payload ||
          metadata.size !== payload.size
        ) {
          throw new Error("Unexpected or changed Prime asset: " + relative);
        }
        if (createHash("sha256").update(readFileSync(path)).digest("hex") !== payload.sha256) {
          throw new Error("Changed Prime asset bytes: " + relative);
        }
        expected.delete(relative);
      }
    }
  }
  if (expected.size)
    throw new Error("Missing Prime assets: " + [...expected.keys()].slice(0, 3).join(", "));
  return {
    build: { features: ["prime-runtime-preview"] },
    bundle: { resources: { [root.replaceAll("\\", "/") + "/"]: "prime-runtime/" } },
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const [, , output, runtimeRoot] = process.argv;
  if (!output || !runtimeRoot)
    throw new Error("Usage: node scripts/prime-preview-config.mjs OUTPUT ABSOLUTE_RUNTIME_ROOT");
  writeFileSync(output, JSON.stringify(primePreviewConfig(runtimeRoot), null, 2) + "\n");
  console.log("Prepared verified Prime preview bundle configuration");
}
