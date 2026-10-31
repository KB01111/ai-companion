import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cachedNoticeTexts } from "./notice-cache.mjs";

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
