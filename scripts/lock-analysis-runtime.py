"""Build-time only: lock actual downloaded target wheels and official CPython archive.

First pip download all six packages with all target selectors (see docs/analysis-runtime.md).
Never used by the shipped application. Does not execute downloaded code.
"""
import hashlib
import json
from pathlib import Path
import stat
import sys
import urllib.request
import zipfile
from email.parser import BytesParser

downloads = Path(sys.argv[1])
version = "3.13.17"
name = f"python-{version}-embed-amd64.zip"
url = f"https://www.python.org/ftp/python/{version}/{name}"
target = downloads / name
if not target.exists():
    urllib.request.urlretrieve(url, target)
archives = [{"name": name, "url": url, "sha256": hashlib.sha256(target.read_bytes()).hexdigest(),
             "size": target.stat().st_size, "destination": "", "package": f"CPython {version}"}]
notices = [f"Optional analysis runtime: CPython {version} (PSF License)\n{url}\n"]
with zipfile.ZipFile(target) as z:
    notices.append(z.read("LICENSE.txt").decode("utf-8", errors="replace"))
for wheel in sorted(downloads.glob("*.whl")):
    with zipfile.ZipFile(wheel) as z:
        meta = BytesParser().parsebytes(z.read(next(n for n in z.namelist() if n.endswith(".dist-info/METADATA"))))
        package, ver = meta["Name"], meta["Version"]
        data = json.load(urllib.request.urlopen(f"https://pypi.org/pypi/{package}/{ver}/json"))
        release = next(f for f in data["urls"] if f["filename"] == wheel.name)
        actual = hashlib.sha256(wheel.read_bytes()).hexdigest()
        if actual != release["digests"]["sha256"]:
            raise ValueError(f"PyPI SHA256 mismatch for {wheel.name}")
        if not release["url"].startswith("https://files.pythonhosted.org/"):
            raise ValueError(f"Unexpected PyPI download host for {wheel.name}")
        archives.append({"name": wheel.name, "url": release["url"], "sha256": actual,
                         "size": wheel.stat().st_size, "destination": "Lib", "package": f"{package}=={ver}"})
        notices.append(f"\n{'=' * 72}\n{package} {ver}\nhttps://pypi.org/project/{package}/{ver}/\n")
        for entry in z.namelist():
            if ".dist-info/" in entry and any(word in entry.lower() for word in ("license", "copying", "notice")) and not entry.endswith("/"):
                notices.append(f"\n--- {entry}\n" + z.read(entry).decode("utf-8", errors="replace"))
files = {}
for archive in archives:
    with zipfile.ZipFile(downloads / archive["name"]) as z:
        for info in z.infolist():
            if info.is_dir():
                continue
            if stat.S_ISLNK(info.external_attr >> 16):
                raise ValueError(f"Symbolic link in {archive['name']}: {info.filename}")
            if any(part in ("..", "") for part in info.filename.split("/")):
                raise ValueError(f"Invalid entry path in {archive['name']}: {info.filename}")
            path = (archive["destination"] + "/" + info.filename).lstrip("/")
            if path == "python313._pth":
                continue
            if path.lower() in (known_path.lower() for known_path in files):
                raise ValueError(f"Duplicate runtime path: {path}")
            payload = z.read(info)
            files[path] = {"sha256": hashlib.sha256(payload).hexdigest(), "size": len(payload)}
overlay_dir = Path("tools/analysis-headless")
overlays = {}
with zipfile.ZipFile(overlay_dir / "runtime-overlays.zip") as z:
    for entry in sorted(z.namelist()):
        if entry not in files or entry in overlays:
            raise ValueError(f"Unknown or duplicate headless extension: {entry}")
        payload = z.read(entry)
        digest = hashlib.sha256(payload).hexdigest()
        if digest == files[entry]["sha256"]:
            raise ValueError(f"Headless extension matches the stock build: {entry}")
        overlays[entry] = {"sha256": digest, "size": len(payload)}
if not overlays:
    raise ValueError("Missing headless runtime extensions")
for filename, attribution in (
    ("pybind11-LICENSE.txt", "pybind11 3.0.1 (Matplotlib headless extension)\nhttps://github.com/pybind/pybind11/tree/v3.0.1"),
    ("raqm-LICENSE.txt", "Raqm bundled by Pillow 13.0.0 (Pillow headless extension)\nhttps://github.com/python-pillow/Pillow/tree/13.0.0/src/thirdparty/raqm"),
    ("unicode-LICENSE.txt", "Unicode 17.0.0 data in Pillow's bundled Raqm\nhttps://www.unicode.org/versions/Unicode17.0.0/"),
):
    notices.append(f"\n{'=' * 72}\n{attribution}\n\n" + (overlay_dir / filename).read_text(encoding="utf-8"))
manifest = {"id": f"cpython-{version}-win-amd64-analysis-2", "pythonVersion": version,
            "archives": archives, "files": files, "overlays": overlays}
Path("src-tauri/analysis-runtime.lock.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
notice_text = "\n".join(notices).replace("\r\r\n", "\n").replace("\r\n", "\n").replace("\r", "\n")
notice_text = "\n".join(line.rstrip() for line in notice_text.split("\n")).rstrip() + "\n"
Path("ANALYSIS-RUNTIME-NOTICES.txt").write_text(notice_text, encoding="utf-8", newline="\n")
print(f"Locked {len(archives)} actual archives, {sum(a['size'] for a in archives)} bytes; all wheel hashes matched PyPI.")
