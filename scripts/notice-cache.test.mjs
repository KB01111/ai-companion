import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cachedNoticeTexts } from "./notice-cache.mjs";
import {
  NOTICES_CACHE_FILE,
  NOTICES_OUTPUT_FILE,
  noticesInputHash,
  parseNoticesArgs,
  runNoticesGeneration,
} from "./notices-cache.mjs";

test("missing required licence text refuses generation", () => {
  const directory = mkdtempSync(join(tmpdir(), "notice-cache-"));
  try {
    writeFileSync(join(directory, "sources.json"), "{}");
    assert.throws(
      () => cachedNoticeTexts("JavaScript/missing/1.0.0", directory),
      /Unresolved required notice/,
    );
  } finally {
    rmSync(directory, { recursive: true });
  }
});

test("cached release notices retain their provenance and refuse changed bytes", () => {
  const directory = mkdtempSync(join(tmpdir(), "notice-cache-"));
  try {
    const text = "An upstream copyright and complete permission notice. ".repeat(4);
    const sha256 = createHash("sha256").update(text).digest("hex");
    const file = `${sha256}.txt`;
    writeFileSync(join(directory, file), text);
    writeFileSync(
      join(directory, "sources.json"),
      JSON.stringify({
        "JavaScript/example/1.0.0": {
          revisionAuthority: "release manifest gitHead",
          files: [{ file, sha256, url: "https://example.test/revision/LICENSE" }],
        },
      }),
    );
    const notices = cachedNoticeTexts("JavaScript/example/1.0.0", directory);
    assert(notices[0].text.includes(text.trim()));
    assert(notices[0].text.includes("release manifest gitHead"));
    writeFileSync(join(directory, file), "tampered notice");
    assert.throws(
      () => cachedNoticeTexts("JavaScript/example/1.0.0", directory),
      /Changed cached notice/,
    );
  } finally {
    rmSync(directory, { recursive: true });
  }
});

test("release qualification refuses an unresolved upstream copyright or version association", () => {
  const directory = mkdtempSync(join(tmpdir(), "notice-cache-"));
  try {
    const text = "Authoritative permission text with explicitly unresolved attribution. ".repeat(3);
    const sha256 = createHash("sha256").update(text).digest("hex");
    const file = `${sha256}.txt`;
    writeFileSync(join(directory, file), text);
    writeFileSync(
      join(directory, "sources.json"),
      JSON.stringify({
        "JavaScript/example/1.0.0": {
          revisionAuthority: "exact source revision",
          unresolvedProvenance: true,
          versionAssociationLimitation: "Upstream copyright notice is missing",
          files: [{ file, sha256, url: "https://example.test/immutable/LICENSE" }],
        },
      }),
    );
    assert(
      cachedNoticeTexts("JavaScript/example/1.0.0", directory)[0].text.includes(
        "Upstream copyright notice is missing",
      ),
    );
    assert.throws(
      () => cachedNoticeTexts("JavaScript/example/1.0.0", directory, true),
      /Public release notice gate/,
    );
  } finally {
    rmSync(directory, { recursive: true });
  }
});

const NOTICE_INPUT_SEEDS = [
  "pnpm-lock.yaml",
  "src-tauri/Cargo.lock",
  "src-tauri/Cargo.toml",
  "scripts/generate-notices.mjs",
  "scripts/notice-cache.mjs",
  "scripts/notices-cache.mjs",
];

function createNoticesRoot() {
  const root = mkdtempSync(join(tmpdir(), "notices-cache-"));
  mkdirSync(join(root, "scripts/notice-sources"), { recursive: true });
  mkdirSync(join(root, "src-tauri/vendor/prime"), { recursive: true });
  for (const file of NOTICE_INPUT_SEEDS) writeFileSync(join(root, file), "seed\n");
  writeFileSync(join(root, "scripts/notice-sources/sources.json"), "{}\n");
  writeFileSync(join(root, "src-tauri/vendor/prime/LICENSE"), "prime licence\n");
  return root;
}

test("notices flags parse strictly", () => {
  assert.deepEqual(parseNoticesArgs([]), { release: false, force: false });
  assert.deepEqual(parseNoticesArgs(["--release"]), { release: true, force: false });
  assert.deepEqual(parseNoticesArgs(["--force"]), { release: false, force: true });
  assert.deepEqual(parseNoticesArgs(["--release", "--force"]), { release: true, force: true });
  assert.throws(() => parseNoticesArgs(["--relese"]), /Unknown notices flag/);
});

test("the input hash tracks lockfiles, notice sources, generator scripts and vendored licences", () => {
  const root = createNoticesRoot();
  try {
    const before = noticesInputHash(root);
    assert.equal(noticesInputHash(root), before);
    appendFileSync(join(root, "pnpm-lock.yaml"), "changed\n");
    const lockfile = noticesInputHash(root);
    assert.notEqual(lockfile, before);
    for (const file of NOTICE_INPUT_SEEDS.slice(1)) appendFileSync(join(root, file), "changed\n");
    appendFileSync(join(root, "scripts/notice-sources/sources.json"), "changed\n");
    const tracked = noticesInputHash(root);
    assert.notEqual(tracked, lockfile);
    appendFileSync(join(root, "src-tauri/vendor/prime/LICENSE"), "changed\n");
    assert.notEqual(noticesInputHash(root), tracked);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("the input hash tracks nested vendored crate manifests", () => {
  const root = createNoticesRoot();
  try {
    const nested = join(root, "src-tauri/vendor/prime/crates/pa-core");
    mkdirSync(nested, { recursive: true });
    writeFileSync(join(nested, "Cargo.toml"), '[package]\nname = "pa-core"\nversion = "1.0.0"\n');
    const before = noticesInputHash(root);
    appendFileSync(join(nested, "Cargo.toml"), 'authors = ["Changed"]\n');
    assert.notEqual(
      noticesInputHash(root),
      before,
      "a nested crate manifest carries notice metadata and must invalidate the cache",
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("the input hash tolerates a missing vendored source directory", () => {
  const root = createNoticesRoot();
  try {
    rmSync(join(root, "src-tauri/vendor/prime"), { recursive: true });
    assert.match(noticesInputHash(root), /^[a-f0-9]{64}$/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("unchanged inputs and output skip regeneration with a cached line", () => {
  const root = createNoticesRoot();
  try {
    let generated = 0;
    const bundle = () => {
      generated += 1;
      return { output: "NOTICES\n", dependencyCount: 2 };
    };
    const lines = [];
    const log = (line) => lines.push(line);
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log }).skipped,
      false,
    );
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log }).skipped,
      true,
    );
    assert.equal(generated, 1);
    assert.equal(lines.at(-1), "notices unchanged (cached)");
    assert.equal(readFileSync(join(root, NOTICES_OUTPUT_FILE), "utf8"), "NOTICES\n");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("changed inputs regenerate and stay byte-identical to an uncached run", () => {
  const root = createNoticesRoot();
  try {
    const bundle = (output) => () => ({ output, dependencyCount: 1 });
    runNoticesGeneration({
      root,
      release: false,
      force: false,
      generate: bundle("NOTICES A\n"),
      log: () => {},
    });
    appendFileSync(join(root, "scripts/notice-sources/sources.json"), "changed\n");
    assert.equal(
      runNoticesGeneration({
        root,
        release: false,
        force: false,
        generate: bundle("NOTICES B\n"),
        log: () => {},
      }).skipped,
      false,
    );
    const regenerated = readFileSync(join(root, NOTICES_OUTPUT_FILE));
    assert.equal(regenerated.toString("utf8"), "NOTICES B\n");
    rmSync(join(root, NOTICES_CACHE_FILE));
    runNoticesGeneration({
      root,
      release: false,
      force: false,
      generate: bundle("NOTICES B\n"),
      log: () => {},
    });
    assert(readFileSync(join(root, NOTICES_OUTPUT_FILE)).equals(regenerated));
    assert.equal(
      runNoticesGeneration({
        root,
        release: false,
        force: false,
        generate: bundle("NOTICES B\n"),
        log: () => {},
      }).skipped,
      true,
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("release generation is never cached", () => {
  const root = createNoticesRoot();
  try {
    let generated = 0;
    const bundle = () => {
      generated += 1;
      return { output: `NOTICES ${generated}\n`, dependencyCount: 1 };
    };
    runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} });
    const cacheBefore = readFileSync(join(root, NOTICES_CACHE_FILE));
    assert.equal(
      runNoticesGeneration({ root, release: true, force: false, generate: bundle, log: () => {} })
        .skipped,
      false,
    );
    assert.equal(generated, 2);
    assert(readFileSync(join(root, NOTICES_CACHE_FILE)).equals(cacheBefore));
    rmSync(join(root, NOTICES_CACHE_FILE));
    runNoticesGeneration({ root, release: true, force: false, generate: bundle, log: () => {} });
    assert.equal(existsSync(join(root, NOTICES_CACHE_FILE)), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("--force bypasses a matching cache and refreshes it", () => {
  const root = createNoticesRoot();
  try {
    let generated = 0;
    const bundle = () => {
      generated += 1;
      return { output: `NOTICES ${generated}\n`, dependencyCount: 1 };
    };
    runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} });
    assert.equal(
      runNoticesGeneration({ root, release: false, force: true, generate: bundle, log: () => {} })
        .skipped,
      false,
    );
    assert.equal(generated, 2);
    assert.equal(readFileSync(join(root, NOTICES_OUTPUT_FILE), "utf8"), "NOTICES 2\n");
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} })
        .skipped,
      true,
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("a tampered or missing output file regenerates despite a matching input hash", () => {
  const root = createNoticesRoot();
  try {
    let generated = 0;
    const bundle = () => {
      generated += 1;
      return { output: "NOTICES\n", dependencyCount: 1 };
    };
    runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} });
    writeFileSync(join(root, NOTICES_OUTPUT_FILE), "tampered\n");
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} })
        .skipped,
      false,
    );
    rmSync(join(root, NOTICES_OUTPUT_FILE));
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} })
        .skipped,
      false,
    );
    assert.equal(generated, 3);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("an unreadable cache regenerates instead of failing", () => {
  const root = createNoticesRoot();
  try {
    const bundle = () => ({ output: "NOTICES\n", dependencyCount: 1 });
    runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} });
    writeFileSync(join(root, NOTICES_CACHE_FILE), "{ not json");
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} })
        .skipped,
      false,
    );
    assert.equal(
      runNoticesGeneration({ root, release: false, force: false, generate: bundle, log: () => {} })
        .skipped,
      true,
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
