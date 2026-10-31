import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

export function cachedNoticeTexts(key, directory, release = false) {
  const sources = JSON.parse(readFileSync(join(directory, "sources.json"), "utf8"));
  const entry = sources[key];
  assert(entry?.files?.length, `Unresolved required notice: ${key}`);
  assert(
    !release || !entry.unresolvedProvenance,
    `Public release notice gate: ${key}: ${entry.versionAssociationLimitation}`,
  );
  return entry.files.map(({ file, url, sha256, noticeHeaderOnly }) => {
    assert(/^[a-f0-9]{64}\.txt$/.test(file), `Invalid cached notice filename: ${key}`);
    const bytes = readFileSync(join(directory, file));
    assert.equal(
      createHash("sha256").update(bytes).digest("hex"),
      sha256,
      `Changed cached notice: ${key}`,
    );
    const fullText = bytes.toString("utf8").trim();
    const text = noticeHeaderOnly ? fullText.match(/^\/\*[\s\S]*?\*\//)?.[0] : fullText;
    assert(text?.length > 100, `Empty required notice: ${key}`);
    return {
      file: `upstream notice (${url})`,
      text: [
        `Revision authority: ${entry.revisionAuthority}`,
        entry.versionAssociationLimitation
          ? `VERSION ASSOCIATION LIMITATION: ${entry.versionAssociationLimitation}`
          : "",
        text.replace(/\r\n/g, "\n").replace(/[\t ]+$/gm, ""),
      ]
        .filter(Boolean)
        .join("\n\n"),
    };
  });
}
