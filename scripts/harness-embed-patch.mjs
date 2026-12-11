// Regenerates `src-tauri/harness-embed/helios-embed.patch`: the small hooks the Helios embedding layer needs inside
// upstream files of KB01111/helios-piharness (see docs/harness-engine.md). The in-app "latest harness" installer applies
// this patch to the newest upstream sources, so it must describe exactly what `services/harness` carries.
//
//   node scripts/harness-embed-patch.mjs [upstream-commit]
//
// The base is the upstream commit `services/harness` was synced from (`src-tauri/harness-embed/upstream-commit.txt`).
// It also writes SHA-256 digests of the patch and of the hooked files to `src-tauri/harness-embed/checksums.json`, which
// a Rust test checks, so run this again after changing any hooked file.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const embed = join(repository, "src-tauri", "harness-embed");
const UPSTREAM = "https://github.com/KB01111/helios-piharness";

/** The upstream files the embedding layer hooks into. Keep in sync with the patch (a Rust test enforces it). */
export const HOOKED_FILES = [
  "src/index.ts",
  "src/contracts/harness-port.ts",
  "src/harness/conversation-svc.ts",
  "src/tools/subagent.tools.ts",
];

/** Digests are taken of LF text, so a checkout with CRLF line endings still matches. */
const digest = (text) => createHash("sha256").update(text.replaceAll("\r\n", "\n")).digest("hex");

const git = (cwd, ...args) =>
  execFileSync("git", ["-c", "core.autocrlf=false", "-c", "core.safecrlf=false", ...args], {
    cwd,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });

export function generateEmbedPatch(commit) {
  const work = mkdtempSync(join(tmpdir(), "helios-embed-"));
  try {
    git(work, "init", "--quiet");
    git(work, "fetch", "--quiet", "--depth", "1", UPSTREAM, commit);
    git(work, "checkout", "--quiet", "FETCH_HEAD");
    for (const file of HOOKED_FILES) {
      mkdirSync(dirname(join(work, file)), { recursive: true });
      copyFileSync(join(repository, "services", "harness", file), join(work, file));
    }
    const index = "src/index.ts";
    const diff = ["diff", "--no-color", "--ignore-space-at-eol"];
    // Keep the index's neighboring hooks separate so upstream code between them can coexist.
    return (
      git(work, ...diff, "--", ...HOOKED_FILES.filter((file) => file !== index)) +
      git(work, ...diff, "--unified=1", "--", index)
    );
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const commit = process.argv[2] ?? readFileSync(join(embed, "upstream-commit.txt"), "utf8").trim();
  if (!/^[0-9a-f]{40}$/.test(commit)) throw new Error(`Not a full commit: ${commit}`);
  const patch = generateEmbedPatch(commit).replaceAll("\r\n", "\n");
  if (!patch.trim())
    throw new Error("services/harness has no changes over upstream; nothing to write.");
  writeFileSync(join(embed, "helios-embed.patch"), patch);
  writeFileSync(join(embed, "upstream-commit.txt"), `${commit}\n`);
  const hooked = Object.fromEntries(
    HOOKED_FILES.map((file) => [
      file,
      digest(readFileSync(join(repository, "services", "harness", file), "utf8")),
    ]),
  );
  writeFileSync(
    join(embed, "checksums.json"),
    `${JSON.stringify({ patch: digest(patch), hooked }, null, 2)}\n`,
  );
  console.log(`Wrote src-tauri/harness-embed/helios-embed.patch against ${commit}`);
}
