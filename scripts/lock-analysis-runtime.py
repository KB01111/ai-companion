"""Build-time only: lock actual downloaded target wheels and official CPython archive.

First pip download all six packages with all target selectors (see docs/analysis-runtime.md).
Never used by the shipped application. Does not execute downloaded code.
"""
import hashlib
import json
from pathlib import Path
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
        assert actual == release["digests"]["sha256"], wheel.name
        assert release["url"].startswith("https://files.pythonhosted.org/")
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
            assert not (info.external_attr >> 16) & 0o170000 == 0o120000
            assert not any(p in ("..", "") for p in info.filename.split("/"))
            path = (archive["destination"] + "/" + info.filename).lstrip("/")
            if path == "python313._pth":
                continue
            assert path.lower() not in (p.lower() for p in files), path
            payload = z.read(info)
            files[path] = {"sha256": hashlib.sha256(payload).hexdigest(), "size": len(payload)}
manifest = {"id": f"cpython-{version}-win-amd64-analysis-1", "pythonVersion": version,
            "archives": archives, "files": files}
Path("src-tauri/analysis-runtime.lock.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
notice_text = "\n".join(notices).replace("\r\r\n", "\n").replace("\r\n", "\n").replace("\r", "\n")
notice_text = "\n".join(line.rstrip() for line in notice_text.split("\n")).rstrip() + "\n"
Path("ANALYSIS-RUNTIME-NOTICES.txt").write_text(notice_text, encoding="utf-8", newline="\n")
print(f"Locked {len(archives)} actual archives, {sum(a['size'] for a in archives)} bytes; all wheel hashes matched PyPI.")
