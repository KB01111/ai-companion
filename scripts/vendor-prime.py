"""Export the pinned Prime sources without inheriting a working copy's edits."""
from pathlib import Path
import argparse
import difflib
import hashlib
import json
import shutil
import subprocess
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
COMMIT = "74591cddef28d11249c3171112114fc4755375d7"
CRATES = ["pa-core", "pa-agent", "pa-ai", "pa-models", "pa-types", "pa-telemetry"]
DESTINATION = ROOT / "src-tauri/vendor/prime"
PATCHES = ROOT / "src-tauri/vendor/prime-patches"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=ROOT / "src-tauri/target/prime-upstream")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--refresh-line-endings", action="store_true", help="Refresh only an existing export differing by line endings and derived provenance")
    args = parser.parse_args()
    if not args.check and not args.refresh_line_endings and DESTINATION.exists():
        raise SystemExit("Vendor destination exists; review it rather than overwriting it")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=args.source, text=True).strip()
    if revision != COMMIT:
        raise SystemExit("Unexpected Prime source revision: " + revision)
    paths = ["Cargo.toml", "Cargo.lock", "LICENSE", "install-rust.sh", "prime-agent-runtime", "skills"]
    paths += ["crates/" + name for name in CRATES]
    cache = ROOT / "src-tauri/target"
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="prime-vendor-", dir=cache) as temporary:
        work = Path(temporary)
        if not work.resolve().is_relative_to(cache.resolve()):
            raise SystemExit("Temporary vendor directory is outside the build cache")
        archive = work / "source.tar"
        subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "archive", "--format=tar", "--output=" + str(archive), COMMIT, *paths], cwd=args.source, check=True)
        tree = work / "tree"
        tree.mkdir()
        with tarfile.open(archive) as package:
            if any(not (entry.isfile() or entry.isdir()) for entry in package.getmembers()):
                raise SystemExit("Unexpected link or special file in required source archive")
            package.extractall(tree, filter="data")
        upstream = {str(p.relative_to(tree)).replace("\\", "/"): hashlib.sha256(p.read_bytes()).hexdigest()
                    for p in sorted(tree.rglob("*")) if p.is_file()}
        cargo = tree / "Cargo.toml"
        original = cargo.read_text(encoding="utf-8")
        embedded = original
        for unused in ["pa-daemon", "pa-tui", "pa-cli", "pa-perf"]:
            embedded = embedded.replace(f'    "crates/{unused}",\n', "")
        start = embedded.index("# Crossterm 0.28.1")
        end = embedded.index("[workspace.package]", start)
        embedded = embedded[:start] + embedded[end:]
        cargo.write_text(embedded, encoding="utf-8", newline="\n")
        packaging_patch = "".join(difflib.unified_diff(original.splitlines(True), embedded.splitlines(True), fromfile="a/Cargo.toml", tofile="b/Cargo.toml"))
        original_lock = tomllib.loads((tree / "Cargo.lock").read_text(encoding="utf-8"))
        patches = sorted(p for p in PATCHES.glob("*.patch") if p.name != "0001-embedded-workspace.patch")
        if patches:
            subprocess.run(["git", "init", "--quiet", "--template=", str(tree)], check=True)
            for patch in patches:
                git = ["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "apply"]
                subprocess.run([*git, "--check", str(patch)], cwd=tree, check=True)
                subprocess.run([*git, "--whitespace=nowarn", str(patch)], cwd=tree, check=True)
        lock = tomllib.loads((tree / "Cargo.lock").read_text(encoding="utf-8"))
        key = lambda p: (p["name"], p["version"], p.get("source"))
        pinned = {key(p): p for p in original_lock["package"]}
        if any(key(p) not in pinned or p.get("checksum") != pinned[key(p)].get("checksum") for p in lock["package"]):
            raise SystemExit("Embedded lockfile changed an upstream dependency version or checksum")
        provenance = {"repository": "https://github.com/PrimeIntellect-ai/prime-agent", "commit": COMMIT, "crates": CRATES, "upstreamFiles": upstream}
        # LF on every platform, like the rest of the export (write_text would emit CRLF on Windows).
        (tree / "UPSTREAM.json").write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8", newline="\n")
        if args.check or args.refresh_line_endings:
            expected = {p.relative_to(tree): p.read_bytes() for p in tree.rglob("*") if p.is_file() and ".git" not in p.relative_to(tree).parts}
            actual = {p.relative_to(DESTINATION): p.read_bytes() for p in DESTINATION.rglob("*") if p.is_file()}
            if args.refresh_line_endings:
                if set(expected) != set(actual) or any(actual[p].replace(b"\r\n", b"\n") != expected[p].replace(b"\r\n", b"\n") for p in expected if p.name != "UPSTREAM.json"):
                    raise SystemExit("Existing vendor tree contains changes beyond export line endings; refresh refused")
                old_provenance = json.loads(actual[Path("UPSTREAM.json")])
                if old_provenance["commit"] != COMMIT or old_provenance["crates"] != CRATES:
                    raise SystemExit("Existing vendor provenance is not the pinned export")
                for name, content in expected.items():
                    if actual[name] != content:
                        (DESTINATION / name).write_bytes(content)
                print("Refreshed only verified export line endings and derived provenance")
                return
            if expected != actual or (PATCHES / "0001-embedded-workspace.patch").read_text(encoding="utf-8") != packaging_patch:
                mismatches = [name for name in sorted(set(expected) | set(actual)) if expected.get(name) != actual.get(name)]
                print(f"Vendor mismatches ({len(mismatches)}): " + ", ".join(str(p) for p in mismatches[:10]))
                raise SystemExit("Vendored Prime differs from the pinned export and recorded packaging change")
            print("Verified pinned Prime export and workspace packaging patch")
        else:
            PATCHES.mkdir(parents=True, exist_ok=True)
            (PATCHES / "0001-embedded-workspace.patch").write_text(packaging_patch, encoding="utf-8", newline="\n")
            shutil.copytree(tree, DESTINATION, ignore=shutil.ignore_patterns(".git"))
            print(f"Vendored {len(upstream)} pinned Prime files; no adapter or product routing added")


if __name__ == "__main__":
    main()
