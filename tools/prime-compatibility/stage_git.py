"""Stage hash-checked owned Git build outputs for the qualification executable."""
from pathlib import Path, PurePosixPath
import hashlib
import json
import shutil


def main():
    repo = Path(__file__).resolve().parents[2]
    source = repo / "src-tauri/target/git-prime"
    destination = repo / "src-tauri/target/prime-compatibility/runtime-candidate"
    manifest = json.loads((source / "manifest.json").read_text(encoding="utf-8"))
    if manifest["source"] != "2b8a3ab140826ac423c2845ef81d4c6ac4f7bf3c":
        raise SystemExit("Unexpected native Git source revision")
    lock_path = repo / "tools/prime-compatibility/candidate-runtime.lock.json"
    lock = json.loads(lock_path.read_text(encoding="utf-8-sig"))
    for name, expected in manifest["files"].items():
        if "\\" in name or ":" in name or any(p in (".", "..") for p in PurePosixPath(name).parts) or PurePosixPath(name).is_absolute():
            raise SystemExit("Unsafe native Git payload path")
        payload = source / "payload" / name
        data = payload.read_bytes()
        if len(data) != expected["size"] or hashlib.sha256(data).hexdigest() != expected["sha256"]:
            raise SystemExit("Native Git output hash/size mismatch: " + name)
        target = destination / "git" / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(payload, target)
        lock["files"]["git/" + name] = expected
    lock["sources"]["nativeGit"] = {"source": manifest["source"], "zlib": manifest["zlibSource"], "patch": manifest["patchSha256"]}
    lock_path.write_text(json.dumps(lock, indent=2) + "\n", encoding="utf-8")
    shutil.copy2(Path(__file__).with_name("git_smoke.py"), destination / "git_smoke.py")
    print("Staged verified native Git: " + manifest["files"]["bin/git.exe"]["sha256"])


if __name__ == "__main__":
    main()
