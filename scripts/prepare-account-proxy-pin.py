"""Pin an already downloaded official CLIProxyAPI release archive; never launch it.

Usage: python scripts/prepare-account-proxy-pin.py <version> <CLIProxyAPI_<version>_windows_amd64.zip>

Download the archive and `checksums.txt` from the project's GitHub release first, and check the
archive against `checksums.txt` yourself. This script only records what it is given.
"""
import hashlib
import json
import pathlib
import sys
import zipfile

version = sys.argv[1]
archive = pathlib.Path(sys.argv[2]).resolve(strict=True)
name = f"CLIProxyAPI_{version}_windows_amd64.zip"
if archive.name != name:
    sys.exit(f"expected {name}, got {archive.name}")
# Only these two are installed. The example config and readmes stay in the archive.
wanted = ("cli-proxy-api.exe", "LICENSE")
files = {}
with zipfile.ZipFile(archive) as z:
    for entry in wanted:
        content = z.read(entry)
        files[entry] = {"sha256": hashlib.sha256(content).hexdigest(), "size": len(content)}
with archive.open("rb") as f:
    digest = hashlib.file_digest(f, "sha256").hexdigest()
manifest = {
    "version": version,
    "url": f"https://github.com/router-for-me/CLIProxyAPI/releases/download/v{version}/{name}",
    "sha256": digest,
    "size": archive.stat().st_size,
    "source": f"https://github.com/router-for-me/CLIProxyAPI/releases/tag/v{version}",
    "license": "MIT",
    "files": files,
}
destination = pathlib.Path(__file__).resolve().parents[1] / "src-tauri/account-proxy.lock.json"
destination.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
print(f"Pinned {version}, {len(files)} files, {digest}")
