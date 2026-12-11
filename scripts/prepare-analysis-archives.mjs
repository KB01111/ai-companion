import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdir, open, readFile, rename, rm, stat } from "node:fs/promises";
import { join, resolve } from "node:path";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";

const allowedHosts = new Set(["www.python.org", "files.pythonhosted.org"]);

async function matchesArchive(file, archive) {
  try {
    if ((await stat(file)).size !== archive.size) return false;
  } catch (error) {
    if (error.code === "ENOENT") return false;
    throw error;
  }
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest("hex") === archive.sha256;
}

async function prepareArchive(directory, archive) {
  const url = new URL(archive.url);
  if (
    url.protocol !== "https:" ||
    !allowedHosts.has(url.hostname) ||
    !/^[a-zA-Z0-9][a-zA-Z0-9_.-]*\.(?:whl|zip)$/.test(archive.name)
  ) {
    throw new Error(`Unexpected source or filename for ${archive.name}`);
  }
  const file = join(directory, archive.name);
  if (await matchesArchive(file, archive)) return;

  const response = await fetch(url, { redirect: "error", signal: AbortSignal.timeout(120_000) });
  if (!response.ok || !response.body)
    throw new Error(`${archive.name} returned HTTP ${response.status}`);

  const temporary = `${file}.${process.pid}.tmp`;
  const output = await open(temporary, "wx");
  let bytes = 0;
  try {
    await pipeline(
      Readable.fromWeb(response.body),
      new Transform({
        transform(chunk, _encoding, callback) {
          bytes += chunk.length;
          if (bytes > archive.size)
            return callback(new Error(`${archive.name} exceeds its locked size`));
          callback(null, chunk);
        },
      }),
      output.createWriteStream(),
    );
    if (!(await matchesArchive(temporary, archive))) {
      throw new Error(`${archive.name} does not match the locked size and SHA-256`);
    }
    await rename(temporary, file);
  } finally {
    await rm(temporary, { force: true });
  }
}

const [output] = process.argv.slice(2);
if (!output)
  throw new Error("Usage: node scripts/prepare-analysis-archives.mjs <owned-archive-directory>");
const directory = resolve(output);
const lock = new URL("../src-tauri/analysis-runtime.lock.json", import.meta.url);
const { archives } = JSON.parse(await readFile(lock, "utf8"));
await mkdir(directory, { recursive: true });
for (let index = 0; index < archives.length; index += 3) {
  await Promise.all(
    archives.slice(index, index + 3).map((archive) => prepareArchive(directory, archive)),
  );
}
console.log(`Verified ${archives.length} analysis archives in ${directory}`);
