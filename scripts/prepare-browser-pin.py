"""Hash an already downloaded official archive; never launch it."""
import hashlib
import json
import pathlib
import sys
import zipfile

archive = pathlib.Path(sys.argv[1]).resolve(strict=True)
version = "157.0.8103.38"
files = {}
with zipfile.ZipFile(archive) as z:
    for entry in z.infolist():
        if entry.is_dir():
            continue
        path = pathlib.PurePosixPath(entry.filename)
        assert path.parts[0] == "chrome-win64" and ".." not in path.parts
        content = z.read(entry)
        files[entry.filename] = {"sha256": hashlib.sha256(content).hexdigest(), "size": len(content)}
with archive.open("rb") as f:
    digest = hashlib.file_digest(f, "sha256").hexdigest()
with archive.open("rb") as f:
    assert hashlib.file_digest(f, "md5").hexdigest() == "05be497e31689214ca8a1530ba5765fd"
assert archive.stat().st_size == 210600182
manifest = {"version": version, "url": f"https://storage.googleapis.com/chrome-for-testing-public/{version}/win64/chrome-win64.zip", "sha256": digest, "size": archive.stat().st_size, "source": "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json", "files": dict(sorted(files.items()))}
destination = pathlib.Path(__file__).resolve().parents[1] / "src-tauri/browser-runtime.lock.json"
destination.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
print(f"Pinned {version}, {len(files)} files, {digest}")
