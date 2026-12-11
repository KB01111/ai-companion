import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

export const VERSION_FILES = [
  "package.json",
  "src-tauri/tauri.conf.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
];

const VERSION_PATTERN = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

export function parseVersion(version) {
  const match = typeof version === "string" ? VERSION_PATTERN.exec(version) : null;
  if (!match) {
    throw new Error(
      `Invalid version "${version}": expected strict X.Y.Z with non-negative integers`,
    );
  }
  return { major: Number(match[1]), minor: Number(match[2]), patch: Number(match[3]) };
}

function toParts(version) {
  if (typeof version === "string") return parseVersion(version);
  const { major, minor, patch } = version ?? {};
  for (const part of [major, minor, patch]) {
    if (!Number.isInteger(part) || part < 0) {
      throw new Error(`Invalid version parts: ${JSON.stringify(version)}`);
    }
  }
  return { major, minor, patch };
}

export function formatVersion(version) {
  const { major, minor, patch } = toParts(version);
  return `${major}.${minor}.${patch}`;
}

export function compareVersions(a, b) {
  const left = toParts(a);
  const right = toParts(b);
  for (const key of ["major", "minor", "patch"]) {
    if (left[key] !== right[key]) return left[key] < right[key] ? -1 : 1;
  }
  return 0;
}

export function bumpVersion(version, kind) {
  // Accept the parsed object form as well as the string form, re-parsing strings
  // through formatVersion so invalid input always throws from one place.
  const parts = toParts(version);
  if (kind === "patch") return formatVersion({ ...parts, patch: parts.patch + 1 });
  if (kind === "minor") return formatVersion({ ...parts, minor: parts.minor + 1, patch: 0 });
  if (kind === "major") return formatVersion({ major: parts.major + 1, minor: 0, patch: 0 });
  throw new Error(`Invalid bump kind "${kind}": expected patch, minor or major`);
}

export function resolveTargetVersion({ fileVersion, latestTagVersion, mode, kind }) {
  const file = formatVersion(parseVersion(fileVersion));
  const latest = latestTagVersion == null ? null : formatVersion(parseVersion(latestTagVersion));
  if (mode === "manual") {
    if (kind === "none") return { version: file, changed: false };
    if (!["patch", "minor", "major"].includes(kind)) {
      throw new Error(`Invalid bump kind "${kind}": expected patch, minor, major or none`);
    }
    const base = latest && compareVersions(latest, file) > 0 ? latest : file;
    return { version: bumpVersion(base, kind), changed: true };
  }
  if (mode === "auto") {
    if (latest && compareVersions(file, latest) > 0) return { version: file, changed: false };
    return { version: bumpVersion(latest ?? file, "patch"), changed: true };
  }
  throw new Error(`Invalid mode "${mode}": expected auto or manual`);
}

// Depth-aware top-level finder: a `"version"` key inside a nested object or
// inside a string that appears before the top-level key must never be mistaken
// for it. Scans the top-level object member by member, skipping values
// (strings with escapes, nested objects/arrays, literals) structurally.
function findJsonVersion(text, label) {
  let i = text.charCodeAt(0) === 0xfeff ? 1 : 0;
  const skipWs = () => {
    while (i < text.length && /\s/.test(text[i])) i += 1;
  };
  // Reads the string token at i; returns its decoded value and raw span.
  const readString = () => {
    i += 1; // opening quote
    const contentStart = i;
    let value = "";
    while (i < text.length) {
      const ch = text[i++];
      if (ch === '"') {
        return { value, contentStart, contentEnd: i - 1, end: i };
      }
      if (ch === "\\") {
        const esc = text[i++];
        if (esc === "u") {
          value += String.fromCharCode(parseInt(text.slice(i, i + 4), 16));
          i += 4;
        } else {
          value += { b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" }[esc] ?? esc;
        }
      } else {
        value += ch;
      }
    }
    throw new Error(`Unterminated string while finding ${label} version`);
  };
  const skipValue = () => {
    skipWs();
    const ch = text[i];
    if (ch === '"') {
      i = readString().end;
      return;
    }
    if (ch === "{" || ch === "[") {
      const close = ch === "{" ? "}" : "]";
      i += 1;
      skipWs();
      if (text[i] === close) {
        i += 1;
        return;
      }
      for (;;) {
        skipWs();
        if (ch === "{") {
          readString();
          skipWs();
          if (text[i] !== ":") throw new Error(`Malformed JSON while finding ${label} version`);
          i += 1;
        }
        skipValue();
        skipWs();
        if (text[i] === ",") {
          i += 1;
          continue;
        }
        if (text[i] === close) {
          i += 1;
          return;
        }
        throw new Error(`Malformed JSON while finding ${label} version`);
      }
    }
    // Number / true / false / null literal.
    while (i < text.length && !/[\s,\]}]/.test(text[i])) i += 1;
  };

  skipWs();
  if (text[i] !== "{") throw new Error(`Could not find top-level object in ${label}`);
  i += 1;
  skipWs();
  if (text[i] === "}") throw new Error(`Could not find "version" key in ${label}`);
  for (;;) {
    skipWs();
    if (text[i] !== '"') throw new Error(`Malformed JSON while finding ${label} version`);
    const key = readString();
    skipWs();
    if (text[i] !== ":") throw new Error(`Malformed JSON while finding ${label} version`);
    i += 1;
    skipWs();
    if (key.value === "version") {
      if (text[i] !== '"') throw new Error(`Top-level "version" in ${label} is not a string`);
      const value = readString();
      return { start: value.contentStart, end: value.contentEnd, version: value.value };
    }
    skipValue();
    skipWs();
    if (text[i] === ",") {
      i += 1;
      continue;
    }
    throw new Error(`Could not find "version" key in ${label}`);
  }
}

function findCargoTomlVersion(text) {
  const header = /\[package\][^\S\r\n]*(?:\r?\n|$)/.exec(text);
  if (!header) throw new Error("Could not find [package] section in Cargo.toml");
  const start = header.index + header[0].length;
  const rest = text.slice(start);
  const nextHeader = /^\[/m.exec(rest);
  const segment = nextHeader ? rest.slice(0, nextHeader.index) : rest;
  const line = /^\s*version\s*=\s*"([^"]+)"/dm.exec(segment);
  if (!line) throw new Error("Could not find version in [package] section of Cargo.toml");
  const [locationStart, locationEnd] = line.indices[1];
  return {
    start: start + locationStart,
    end: start + locationEnd,
    version: line[1],
  };
}

function findCargoLockVersion(text) {
  const stanzaPattern = /\[\[package\]\][^\S\r\n]*(?:\r?\n|$)/g;
  const headers = [...text.matchAll(stanzaPattern)];
  for (let i = 0; i < headers.length; i += 1) {
    const start = headers[i].index + headers[i][0].length;
    const end = i + 1 < headers.length ? headers[i + 1].index : text.length;
    const segment = text.slice(start, end);
    const name = /^\s*name\s*=\s*"helios-ai"[^\S\r\n]*(?:\r?\n|$)/m.exec(segment);
    if (!name) continue;
    const afterName = segment.slice(name.index + name[0].length);
    const line = /^\s*version\s*=\s*"([^"]+)"/dm.exec(afterName);
    if (!line) throw new Error('Could not find version after name = "helios-ai" in Cargo.lock');
    const absolute = start + name.index + name[0].length;
    const [locationStart, locationEnd] = line.indices[1];
    return {
      start: absolute + locationStart,
      end: absolute + locationEnd,
      version: line[1],
    };
  }
  throw new Error('Could not find [[package]] stanza for name = "helios-ai" in Cargo.lock');
}

function readText(root, relative) {
  return readFileSync(join(root, relative), "utf8");
}

export function readVersions(root) {
  const packageJson = JSON.parse(readText(root, "package.json")).version;
  const tauriConf = JSON.parse(readText(root, "src-tauri/tauri.conf.json")).version;
  const cargoToml = findCargoTomlVersion(readText(root, "src-tauri/Cargo.toml")).version;
  const cargoLock = findCargoLockVersion(readText(root, "src-tauri/Cargo.lock")).version;
  const versions = { packageJson, tauriConf, cargoToml, cargoLock };
  for (const [label, version] of Object.entries(versions)) {
    // Throws listing the offending file when a value is not strict X.Y.Z.
    try {
      parseVersion(version);
    } catch {
      throw new Error(`Invalid version in ${label}: ${JSON.stringify(version)}`);
    }
  }
  const values = Object.values(versions);
  return { ...versions, agreed: values.every((version) => version === values[0]) };
}

const FINDERS = {
  "package.json": (text) => findJsonVersion(text, "package.json"),
  "src-tauri/tauri.conf.json": (text) => findJsonVersion(text, "tauri.conf.json"),
  "src-tauri/Cargo.toml": findCargoTomlVersion,
  "src-tauri/Cargo.lock": findCargoLockVersion,
};

export function applyVersion(root, version) {
  const target = formatVersion(parseVersion(version));
  // Compute every edit before writing anything, so a bad file cannot leave a
  // half-bumped tree. Only the version substring itself is replaced, which
  // preserves all other bytes and line endings.
  const edits = VERSION_FILES.map((relative) => {
    const text = readText(root, relative);
    const location = FINDERS[relative](text);
    return {
      relative,
      path: join(root, relative),
      text: text.slice(0, location.start) + target + text.slice(location.end),
    };
  });
  // Verify every edited text in memory before writing anything: JSON files
  // must parse with the top-level version at the target, and each Cargo
  // file's anchored finder must return the target. Any mismatch aborts
  // without touching the tree.
  for (const edit of edits) {
    let verified;
    if (edit.relative.endsWith(".json")) {
      try {
        verified = JSON.parse(edit.text).version;
      } catch {
        throw new Error(`Edited ${edit.relative} does not parse as JSON; refusing to write`);
      }
    } else {
      verified = FINDERS[edit.relative](edit.text).version;
    }
    if (verified !== target) {
      throw new Error(
        `Edited ${edit.relative} verifies as ${JSON.stringify(verified)}, expected ${target}; refusing to write`,
      );
    }
  }
  for (const edit of edits) writeFileSync(edit.path, edit.text, "utf8");
  return target;
}

// --- CLI (git access lives here so the exported helpers stay pure) ---

function git(args, cwd) {
  // Probing for a tag that may not exist yet should not spray git's errors.
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  }).trim();
}

function tryGit(args, cwd) {
  try {
    return git(args, cwd) || null;
  } catch {
    return null;
  }
}

// All strict-semver v* tags with the commit they point at and that commit's
// parent (null for a root commit or an unresolvable ref). Failures are ignored
// per tag so one odd ref cannot break resolution.
function listVersionTags(cwd) {
  const listing = tryGit(["tag", "--list", "v*"], cwd);
  if (!listing) return [];
  const tags = [];
  for (const tag of listing
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)) {
    let version;
    try {
      version = formatVersion(parseVersion(tag.slice(1)));
    } catch {
      continue; // Not a strict vX.Y.Z tag.
    }
    const commit = tryGit(["rev-parse", `${tag}^{commit}`], cwd);
    if (!commit) continue;
    tags.push({
      tag,
      version,
      commit,
      parent: tryGit(["rev-parse", `${tag}^{commit}^`], cwd),
    });
  }
  return tags;
}

function headSha(cwd) {
  return git(["rev-parse", "HEAD"], cwd);
}

function parseResolveArgs(args) {
  let mode;
  let kind;
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === "--mode") mode = args[(i += 1)];
    else if (args[i] === "--kind") kind = args[(i += 1)];
    else throw new Error(`Unknown resolve argument "${args[i]}"`);
  }
  if (!["auto", "manual"].includes(mode)) {
    throw new Error("resolve requires --mode auto|manual");
  }
  if (!["patch", "minor", "major", "none"].includes(kind)) {
    throw new Error("resolve requires --kind patch|minor|major|none");
  }
  return { mode, kind };
}

function disagreeMessage(versions) {
  return [
    "Version files disagree:",
    `  package.json: ${versions.packageJson}`,
    `  src-tauri/tauri.conf.json: ${versions.tauriConf}`,
    `  src-tauri/Cargo.toml: ${versions.cargoToml}`,
    `  src-tauri/Cargo.lock: ${versions.cargoLock}`,
  ].join("\n");
}

function main(argv) {
  // The CLI operates on the repository in the current working directory
  // (the workflow runs it from the checkout root).
  const root = resolve(process.cwd());
  const [command, ...args] = argv;
  if (command === "check") {
    const expected = formatVersion(parseVersion(args[0]));
    const versions = readVersions(root);
    console.log(`package.json: ${versions.packageJson}`);
    console.log(`src-tauri/tauri.conf.json: ${versions.tauriConf}`);
    console.log(`src-tauri/Cargo.toml: ${versions.cargoToml}`);
    console.log(`src-tauri/Cargo.lock: ${versions.cargoLock}`);
    if (!versions.agreed || versions.packageJson !== expected) {
      console.error(`Expected every version file to be ${expected}`);
      process.exitCode = 1;
    }
    return;
  }
  if (command === "apply") {
    const version = applyVersion(root, args[0]);
    console.log(JSON.stringify({ version, ...readVersions(root) }));
    return;
  }
  if (command === "resolve") {
    const { mode, kind } = parseResolveArgs(args);
    const versions = readVersions(root);
    if (!versions.agreed) {
      console.error(disagreeMessage(versions));
      process.exitCode = 1;
      return;
    }
    const fileVersion = versions.packageJson;
    const sha = headSha(root);
    // Re-run safety: a previous run of this same workflow run may already
    // have bumped, committed and tagged. Such a tag is a "self tag" for this
    // HEAD: it points either at a bot commit whose parent is HEAD, or
    // directly at HEAD (the already-bumped / tag-only path). Self tags are
    // excluded from the latest-tag calculation, so a re-run resolves to the
    // same target version the first run produced instead of bumping again;
    // if a self tag already carries that version, nothing is left to do.
    // The reported latestTagVersion is therefore the highest tag that is NOT
    // a self tag for this HEAD (latestExcl), or null when there is none.
    const tags = listVersionTags(root);
    const selfTags = tags.filter((entry) => entry.commit === sha || entry.parent === sha);
    const otherTags = tags.filter((entry) => entry.commit !== sha && entry.parent !== sha);
    const latestExcl = otherTags.reduce(
      (highest, entry) =>
        highest === null || compareVersions(entry.version, highest) > 0 ? entry.version : highest,
      null,
    );
    const target = resolveTargetVersion({
      fileVersion,
      latestTagVersion: latestExcl,
      mode,
      kind,
    });
    const self = selfTags.find((entry) => entry.version === target.version);
    console.log(
      JSON.stringify({
        fileVersion,
        latestTagVersion: latestExcl,
        version: target.version,
        changed: self ? false : target.changed,
        alreadyReleased: Boolean(self),
        sha: self ? self.commit : sha,
      }),
    );
    return;
  }
  throw new Error(
    "Usage: bump-version.mjs check <version> | apply <version> | resolve --mode auto|manual --kind patch|minor|major|none",
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main(process.argv.slice(2));
}
