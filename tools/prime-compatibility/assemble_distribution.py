"""Build-only assembly from pinned upstream archives and reviewed native overlays.

No installed tools, pip, native compiler outputs, or adjacent receipts are inputs.
The product never imports or invokes this downloader.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import stat
import sys
import tempfile
from urllib.parse import urlsplit
from urllib.request import urlopen
import zipfile

# CPython -I deliberately excludes the script directory from the import path.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from prepare_runtime import copy, digest, relative, under

ROOT = Path(__file__).resolve().parents[2]
MAX_FILE = 64 * 1024 * 1024
MAX_ARCHIVE = 256 * 1024 * 1024


def matches(path, expected):
    metadata = path.lstat()
    return (stat.S_ISREG(metadata.st_mode) and not path.is_symlink() and
            metadata.st_nlink == 1 and metadata.st_size == expected["size"] and
            digest(path) == expected["sha256"])


def checked_pin(pin, limit):
    size, sha = pin.get("size"), pin.get("sha256")
    if (type(size) is not int or not 0 <= size <= limit or not isinstance(sha, str) or
            len(sha) != 64 or any(char not in "0123456789abcdef" for char in sha)):
        raise ValueError("Invalid distribution pin")


def ordinary_directory(path):
    for candidate in (path, *path.parents):
        if candidate.is_symlink() or candidate.is_junction():
            raise ValueError("Linked build directory")


def archive_input(repository, cache, archive, offline):
    if "source" in archive:
        if "url" in archive:
            raise ValueError("Ambiguous archive source")
        path = under(repository, archive["source"])
    else:
        url = archive["url"]
        parsed = urlsplit(url)
        if (parsed.scheme != "https" or parsed.hostname not in
                {"www.python.org", "github.com", "files.pythonhosted.org"} or
                parsed.username or parsed.password or parsed.port not in (None, 443) or
                parsed.query or parsed.fragment):
            raise ValueError("Unexpected build archive URL")
        ordinary_directory(cache)
        cache.mkdir(parents=True, exist_ok=True)
        path = under(cache, archive["sha256"] + ".zip")
        if not path.exists():
            if offline:
                raise ValueError("Missing pinned build archive in offline cache: " + url)
            descriptor, name = tempfile.mkstemp(prefix="download-", dir=cache)
            import os
            os.close(descriptor)
            temporary = Path(name)
            try:
                with urlopen(url, timeout=60) as response, temporary.open("wb") as target:
                    total = 0
                    while chunk := response.read(65536):
                        total += len(chunk)
                        if total > archive["size"]:
                            raise ValueError("Build archive exceeds its pinned size")
                        target.write(chunk)
                if not matches(temporary, archive):
                    raise ValueError("Changed downloaded build archive: " + url)
                temporary.replace(path)
            finally:
                temporary.unlink(missing_ok=True)
    if not matches(path, archive):
        raise ValueError("Changed pinned build archive: " + str(path))
    return path


def extract(path, destination, archive, expected):
    prefix = archive["prefix"]
    if prefix:
        relative(prefix.removesuffix("/"))
        if not prefix.endswith("/"):
            raise ValueError("Invalid archive prefix")
    pending = set(archive["files"])
    with zipfile.ZipFile(path) as package:
        seen = set()
        total = 0
        if len(package.infolist()) > 10000:
            raise ValueError("Oversized archive inventory")
        for entry in package.infolist():
            name = entry.filename.removesuffix("/") if entry.is_dir() else entry.filename
            relative(name)
            identity = name.upper()
            kind = stat.S_IFMT(entry.external_attr >> 16)
            total += entry.file_size
            if (entry.orig_filename != entry.filename or identity in seen or
                    kind not in (0, stat.S_IFREG, stat.S_IFDIR) or
                    entry.file_size > MAX_FILE or total > 1024 * 1024 * 1024):
                raise ValueError("Unsafe, oversized, or case-aliased archive member")
            seen.add(identity)
            target = prefix + name
            if entry.is_dir() or target not in pending:
                continue
            output = under(destination, target)
            if output.exists():
                raise ValueError("Duplicate payload assignment")
            if entry.file_size != expected[target]["size"]:
                raise ValueError("Changed archive member size: " + target)
            output.parent.mkdir(parents=True, exist_ok=True)
            with package.open(entry) as reader, output.open("xb") as writer:
                shutil.copyfileobj(reader, writer, 65536)
            if not matches(output, expected[target]):
                raise ValueError("Changed archive member bytes: " + target)
            pending.remove(target)
    if pending:
        raise ValueError("Missing pinned archive members: " + ", ".join(sorted(pending)[:3]))


def assemble(repository, manifest_path, distribution_path, output, cache, offline=False):
    ordinary_directory(repository)
    ordinary_directory(output.parent)
    manifest_bytes = manifest_path.read_bytes()
    manifest = json.loads(manifest_bytes)
    distribution = json.loads(distribution_path.read_bytes())
    if (distribution["schemaVersion"] != 1 or distribution["manifestSha256"] !=
            hashlib.sha256(manifest_bytes).hexdigest()):
        raise ValueError("Distribution does not match the compiled payload manifest")
    expected = manifest["files"]
    if not expected:
        raise ValueError("Empty payload manifest")
    names = set()
    for name, pin in expected.items():
        relative(name)
        checked_pin(pin, MAX_FILE)
        if name.upper() in names:
            raise ValueError("Case-aliased payload manifest")
        names.add(name.upper())
    assignments = []
    for archive in distribution["archives"]:
        checked_pin(archive, MAX_ARCHIVE)
        assignments.extend(archive["files"])
    assignments.extend(distribution["sources"])
    if len(assignments) != len(set(assignments)) or set(assignments) != set(expected):
        raise ValueError("Incomplete or duplicate payload assignment")
    output.parent.mkdir(parents=True, exist_ok=True)
    if output.exists() or output.is_symlink():
        raise ValueError("Refusing to replace an existing package directory")
    # Verify every parent before creating the exclusively owned staging directory.
    under(output.parent, output.name)
    stage = Path(tempfile.mkdtemp(prefix="prime-stage-", dir=output.parent))
    try:
        for archive in distribution["archives"]:
            path = archive_input(repository, cache, archive, offline)
            extract(path, stage, archive, expected)
        for destination, source in distribution["sources"].items():
            copy(under(repository, source), under(stage, destination), expected[destination])
        actual = {path.relative_to(stage).as_posix() for path in stage.rglob("*") if path.is_file()}
        if actual != set(expected) or any(not matches(under(stage, name), pin) for name, pin in expected.items()):
            raise ValueError("Incomplete or changed assembled payload")
        stage.rename(output)
    finally:
        # Only this exclusive, generated direct child can be cleaned up.
        if stage.exists() and stage.parent == output.parent and not stage.is_symlink():
            shutil.rmtree(stage)
    print(f"Prepared {len(expected)} verified Prime runtime files: {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--cache", type=Path, default=ROOT / "src-tauri/target/prime-distribution-downloads")
    parser.add_argument("--offline", action="store_true")
    options = parser.parse_args()
    assemble(ROOT, ROOT / "src-tauri/prime-runtime.lock.json",
             Path(__file__).with_name("runtime-distribution.lock.json"),
             options.output.absolute(), options.cache.absolute(), options.offline)
