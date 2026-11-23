import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const NOTICES_CACHE_FILE = ".notices-cache.json";
export const NOTICES_OUTPUT_FILE = "THIRD-PARTY-NOTICES.txt";

const INPUT_FILES = [
  "pnpm-lock.yaml",
  "src-tauri/Cargo.lock",
  "src-tauri/Cargo.toml",
  "scripts/generate-notices.mjs",
  "scripts/notice-cache.mjs",
  "scripts/notices-cache.mjs",
];
const INPUT_DIRECTORIES = ["scripts/notice-sources", "src-tauri/vendor/prime"];
const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

export function parseNoticesArgs(argv) {
  const flags = { release: false, force: false };
  for (const flag of argv) {
    if (flag === "--release") flags.release = true;
    else if (flag === "--force") flags.force = true;
    else throw new Error(`Unknown notices flag: ${flag}`);
  }
  return flags;
}

export function noticesInputHash(root) {
  const hash = createHash("sha256");
  const file = (path) => {
    hash.update(`${path}\0`);
    hash.update(readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n"));
  };
  for (const path of INPUT_FILES) file(path);
  for (const directory of INPUT_DIRECTORIES) {
    if (!existsSync(join(root, directory))) continue;
    const files = readdirSync(join(root, directory), { withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => `${directory}/${entry.name}`)
      .sort(compare);
    for (const path of files) file(path);
  }
  return hash.digest("hex");
}

function readNoticesCache(path) {
  if (!existsSync(path)) return null;
  try {
    const cache = JSON.parse(readFileSync(path, "utf8"));
    return typeof cache?.inputSha256 === "string" && typeof cache?.outputSha256 === "string"
      ? cache
      : null;
  } catch {
    return null;
  }
}

function writeNoticesCache(path, cache) {
  writeFileSync(path, `${JSON.stringify(cache, null, 2)}\n`);
}

export function runNoticesGeneration({ root, release, force, generate, log = console.log }) {
  const inputHash = noticesInputHash(root);
  if (!release) {
    const cache = readNoticesCache(join(root, NOTICES_CACHE_FILE));
    const output = existsSync(join(root, NOTICES_OUTPUT_FILE))
      ? readFileSync(join(root, NOTICES_OUTPUT_FILE))
      : null;
    if (
      !force &&
      output &&
      cache?.inputSha256 === inputHash &&
      cache.outputSha256 === sha256(output)
    ) {
      log("notices unchanged (cached)");
      return { skipped: true };
    }
  }
  const { output, dependencyCount } = generate();
  writeFileSync(join(root, NOTICES_OUTPUT_FILE), output);
  if (!release) {
    writeNoticesCache(join(root, NOTICES_CACHE_FILE), {
      inputSha256: inputHash,
      outputSha256: sha256(Buffer.from(output, "utf8")),
    });
  }
  log(
    `Generated notices for ${dependencyCount} dependencies with licence texts. Use --release to require complete upstream provenance.`,
  );
  return { skipped: false };
}
