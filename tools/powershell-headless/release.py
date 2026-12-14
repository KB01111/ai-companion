"""Pinned official PowerShell release verification and safe, immutable staging."""
from pathlib import Path
import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "src-tauri/target/prime-powershell-release"
BASE = WORK / "base"


def _powershell_cache_dir(candidate):
    """Return the directory holding pwsh for an executable or directory candidate."""
    path = Path(candidate).expanduser()
    if path.is_dir():
        return path
    return path.parent


def _resolve_powershell_cache():
    """Resolve the local PowerShell install/cache directory portably.

    Order: POWERSHELL_PATH override, then pwsh/powershell on PATH, then a
    pwsh.exe discovered under ~/.cache/codex-runtimes (the original layout).
    """
    override = os.environ.get("POWERSHELL_PATH")
    if override:
        return _powershell_cache_dir(override)
    for name in ("pwsh", "powershell"):
        found = shutil.which(name)
        if found:
            return _powershell_cache_dir(found)
    runtimes = Path.home() / ".cache" / "codex-runtimes"
    candidates = sorted(runtimes.rglob("pwsh.exe")) if runtimes.is_dir() else []
    if candidates:
        preferred = [path for path in candidates if path.parent.name == "powershell"]
        return (preferred or candidates)[0].parent
    return runtimes / "codex-primary-runtime/dependencies/native/powershell"


CACHE = _resolve_powershell_cache()
REPO = "PowerShell/PowerShell"
TAG = "v7.6.9"
ARCHIVE = "PowerShell-7.6.9-win-x64.zip"
ARCHIVE_SHA256 = "ce7484804c0f0ad4dda10c958e71acdaf7eebfb22505c1b480f89e0e9f1da94d"
HASHES_SHA256 = "638e954664d07a29190570faf862b8a50b35f7e1c10dbd0f0e8a7e0f70138b45"
MAX_FILE = 64 * 1024 * 1024
MAX_TOTAL = 512 * 1024 * 1024


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def published_archive_hash(text):
    matches = [match.group(1).lower() for line in text.splitlines()
               if (match := re.fullmatch(r"([0-9a-fA-F]{64})\s+\*?" + re.escape(ARCHIVE), line.strip()))]
    if matches != [ARCHIVE_SHA256]:
        raise ValueError("Published checksum does not uniquely match the pinned archive")
    return matches[0]


def verify_downloads(work=WORK):
    if sha256(work / "hashes.sha256") != HASHES_SHA256:
        raise ValueError("Published checksum-list hash mismatch")
    raw = (work / "hashes.sha256").read_bytes()
    published_archive_hash(raw.decode("utf-16" if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"))
    if sha256(work / ARCHIVE) != ARCHIVE_SHA256:
        raise ValueError("Official release archive hash mismatch")


def validate_members(infos):
    if len(infos) > 10000 or sum(item.file_size for item in infos) > MAX_TOTAL:
        raise ValueError("Archive exceeds the fixed entry/expanded-size bounds")
    seen, prefixes, kinds = set(), {}, {}
    result = []
    reserved = {"CON", "PRN", "AUX", "NUL"} | {f"{stem}{number}" for stem in ("COM", "LPT") for number in range(1, 10)}
    for item in infos:
        raw = item.filename
        if raw != item.orig_filename or not raw or raw.startswith("/") or "\\" in raw or item.flag_bits & 1:
            raise ValueError("Archive has an unsafe, truncated, or encrypted path")
        name = raw[:-1] if item.is_dir() else raw
        parts = name.split("/")
        for part in parts:
            if (not part or part in (".", "..") or part.endswith((".", " "))
                    or any(ord(char) < 32 or char in ':*?"<>|' for char in part)
                    or part.split(".")[0].upper() in reserved):
                raise ValueError("Archive contains a Windows-unsafe path")
        kind = stat.S_IFMT(item.external_attr >> 16)
        if kind not in (0, stat.S_IFDIR if item.is_dir() else stat.S_IFREG) or item.external_attr & 0x400:
            raise ValueError("Archive contains a link, reparse point, or special file")
        if item.file_size > MAX_FILE or (item.is_dir() and item.file_size):
            raise ValueError("Archive member exceeds its ordinary-file bound")
        folded = name.casefold()
        if folded in seen:
            raise ValueError("Archive contains duplicate/case-aliased entries")
        seen.add(folded)
        for index in range(1, len(parts) + 1):
            prefix = "/".join(parts[:index])
            key = prefix.casefold()
            if key in prefixes and prefixes[key] != prefix:
                raise ValueError("Archive contains case-aliased parent directories")
            prefixes[key] = prefix
            is_dir = index < len(parts) or item.is_dir()
            if key in kinds and (kinds[key] != "dir" or not is_dir):
                raise ValueError("Archive contains a file/directory collision")
            kinds[key] = "dir" if is_dir else "file"
        result.append((item, name))
    return result


def hash_zip_member(archive, info, output=None):
    digest, size = hashlib.sha256(), 0
    with archive.open(info) as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > MAX_FILE or size > info.file_size:
                raise ValueError("Archive expanded beyond its verified member size")
            digest.update(chunk)
            if output is not None:
                output.write(chunk)
    if size != info.file_size:
        raise ValueError("Archive member size mismatch")
    return {"sha256": digest.hexdigest(), "size": size}


def tree_manifest(root):
    result = {}
    if root.is_symlink() or root.lstat().st_file_attributes & 0x400:
        raise ValueError("Staging root is a reparse point")
    for path in sorted(root.rglob("*")):
        metadata = path.lstat()
        if path.is_symlink() or metadata.st_file_attributes & 0x400:
            raise ValueError("Staging contains a link/reparse point")
        if path.is_file():
            if metadata.st_nlink != 1 or metadata.st_size > MAX_FILE:
                raise ValueError("Staging contains a hard link or oversized file")
            result[path.relative_to(root).as_posix()] = {"sha256": sha256(path), "size": metadata.st_size}
        elif not path.is_dir():
            raise ValueError("Staging contains a special file")
    return result


def verify_base():
    """The archive/code pins, not the editable staging receipt, are the trust root."""
    verify_downloads()
    with zipfile.ZipFile(WORK / ARCHIVE) as archive:
        expected = {name: hash_zip_member(archive, info) for info, name in validate_members(archive.infolist()) if not info.is_dir()}
    receipt = json.loads((WORK / "base-sha256.json").read_text(encoding="utf-8"))
    if receipt != expected or tree_manifest(BASE) != expected:
        raise ValueError("Official staging inventory/hash mismatch")
    return BASE, expected


def prepare():
    verify_downloads()  # Always before creating any extraction output.
    if BASE.exists():
        raise ValueError("Official base already exists; it is never overwritten")
    with zipfile.ZipFile(WORK / ARCHIVE) as archive:
        members = validate_members(archive.infolist())
        BASE.mkdir()
        manifest = {}
        for info, name in members:
            target = BASE.joinpath(*name.split("/"))
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as output:
                    manifest[name] = hash_zip_member(archive, info, output)
    (WORK / "base-sha256.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    verify_base()
    cache = tree_manifest(CACHE)  # Read-only comparison; never modified.
    common = manifest.keys() & cache.keys()
    different = {name: {"release": manifest[name], "cache": cache[name]} for name in sorted(common) if manifest[name] != cache[name]}
    comparison = {"archive_sha256": ARCHIVE_SHA256, "release_files": len(manifest), "cache_files": len(cache),
                  "equal_files": len(common) - len(different), "different_files": different,
                  "release_only": sorted(manifest.keys() - cache.keys()), "cache_only": sorted(cache.keys() - manifest.keys())}
    (WORK / "cache-comparison.json").write_text(json.dumps(comparison, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({**{key: value for key, value in comparison.items() if key not in ("different_files", "release_only", "cache_only")},
                      "different_count": len(different), "release_only_count": len(comparison["release_only"]), "cache_only_count": len(comparison["cache_only"])}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("download", "prepare", "verify"))
    stage = parser.parse_args().stage
    if stage == "download":
        WORK.mkdir(parents=True, exist_ok=True)
        subprocess.run(["gh", "release", "download", TAG, "--repo", REPO, "--pattern", "hashes.sha256", "--pattern", ARCHIVE, "--dir", str(WORK)], check=True)
        metadata = subprocess.check_output(["gh", "release", "view", TAG, "--repo", REPO, "--json", "tagName,url,assets"], text=True)
        release = json.loads(metadata)
        release["assets"] = [item for item in release["assets"] if item["name"] in (ARCHIVE, "hashes.sha256")]
        (WORK / "release-metadata.json").write_text(json.dumps(release, indent=2) + "\n", encoding="utf-8")
        verify_downloads()
    elif stage == "prepare":
        prepare()
    else:
        _, files = verify_base()
        print(f"verified_official_base_files={len(files)} archive_sha256={ARCHIVE_SHA256}")
