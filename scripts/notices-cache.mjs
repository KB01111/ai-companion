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
const NOTICE_FILE_PATTERN = /^(licen[cs]e|copying|notice|copyright|authors)([._-]|$)/i;
const NOTICE_TEXT_DIRECTORIES = new Set(["LICENSES", "licenses"]);
const SKIP_DIRECTORIES = new Set([".git", "node_modules", "target"]);
const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/**
 * The files whose contents can change the generated notices: every top-level file, every crate
 * manifest (licence, authors and repository are read from `cargo metadata`) and the licence texts
 * the generator reads. Walking only these keeps the hash cheap on the vendored workspace.
 */
function noticeInputFiles(root, directory) {
  const files = [];
  const walk = (path, relative, topLevel, insideTextDirectory) => {
    for (const entry of readdirSync(join(root, path), { withFileTypes: true })) {
      const entryPath = `${path}/${entry.name}`;
      const entryRelative = `${relative}/${entry.name}`;
      if (entry.isDirectory()) {
        if (SKIP_DIRECTORIES.has(entry.name)) continue;
        walk(
          entryPath,
          entryRelative,
          false,
          insideTextDirectory || NOTICE_TEXT_DIRECTORIES.has(entry.name),
        );
        continue;
      }
      if (
        topLevel ||
        insideTextDirectory ||
        entry.name === "Cargo.toml" ||
        NOTICE_FILE_PATTERN.test(entry.name)
      ) {
        files.push(entryRelative);
      }
    }
  };
  walk(directory, directory, true, false);
  return files;
}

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
    const files = noticeInputFiles(root, directory).sort(compare);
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
