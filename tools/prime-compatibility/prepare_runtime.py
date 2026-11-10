"""Assemble immutable Prime assets at build time; never invoked by the product."""
from pathlib import Path, PurePosixPath
import argparse
import gzip
import hashlib
import json
import shutil
import stat
import subprocess
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "src-tauri/target"
PRIME = "74591cddef28d11249c3171112114fc4755375d7"


def relative(name):
    path = PurePosixPath(name)
    devices = {"CON", "PRN", "AUX", "NUL"} | {
        prefix + digit for prefix in ("COM", "LPT") for digit in "123456789¹²³"
    }
    if (not isinstance(name, str) or str(path) != name or path.is_absolute() or not path.parts or
            any(part in (".", "..") or part.endswith((".", " ")) or
                any(ord(c) < 32 or c in '\\:<>"|?*' for c in part) or
                part.split(".")[0].upper() in devices for part in path.parts)):
        raise ValueError("Unsafe or noncanonical package path: " + str(name))
    return path


def under(root, name):
    path = root.joinpath(*relative(name).parts)
    if not path.resolve().is_relative_to(root.resolve()):
        raise ValueError("Package path leaves its intended root")
    for candidate in (path, *path.parents):
        if candidate == root:
            break
        if candidate.is_symlink() or candidate.is_junction():
            raise ValueError("Linked package input or destination")
    return path


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def copy(source, destination, expected=None):
    if source.is_symlink() or not source.is_file():
        raise ValueError("Build input is not an ordinary file: " + str(source))
    if expected and (source.stat().st_size != expected["size"] or digest(source) != expected["sha256"]):
        raise ValueError("Build input changed: " + str(source))
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)
    if expected and (destination.stat().st_size != expected["size"] or digest(destination) != expected["sha256"]):
        raise ValueError("Build input changed during copy: " + str(source))


def copy_manifest(source_root, target_root, files, qualified_files, targets=None):
    # Adjacent build receipts are diagnostic metadata, never expected hashes.
    # Validate names before looking at files, and bind the full set to the
    # reviewed source-controlled composition lock.
    for name in files:
        relative(name)
    if files != qualified_files:
        raise ValueError("Native build receipt differs from the reviewed composition lock")
    for name, expected in qualified_files.items():
        target = targets[name] if targets else name
        copy(under(source_root, name), under(target_root, target), expected)


def copy_source_tree(source, destination):
    for path in sorted(source.rglob("*")):
        name = path.relative_to(source).as_posix()
        if path.is_symlink() or path.is_junction():
            raise ValueError("Linked vendored runtime source")
        if path.is_dir():
            under(destination, name).mkdir(parents=True, exist_ok=True)
        elif path.is_file():
            copy(under(source, name), under(destination, name))
        else:
            raise ValueError("Non-file vendored runtime source")


def wheel(source, destination):
    with zipfile.ZipFile(source) as package:
        seen = set()
        for member in package.infolist():
            name = member.filename[:-1] if member.is_dir() else member.filename
            path = relative(name)
            if member.orig_filename != member.filename:
                raise ValueError("Unsafe wheel entry")
            identity = member.filename.upper()
            if identity in seen:
                raise ValueError("Duplicate or case-aliased wheel entry")
            seen.add(identity)
            kind = stat.S_IFMT(member.external_attr >> 16)
            if kind not in (0, stat.S_IFREG, stat.S_IFDIR) or member.file_size > 64 * 1024 * 1024:
                raise ValueError("Non-file or oversized wheel entry")
            if member.is_dir():
                continue
            # MCP needs the complete selected source-built pywin32 modules;
            # avoid shipping unrelated GUI modules, .pth startup code and tests.
            if source.name.startswith("pywin32-") and not any(p.endswith(".dist-info") for p in path.parts):
                continue
            target = under(destination, str(path))
            target.parent.mkdir(parents=True, exist_ok=True)
            with package.open(member) as reader, target.open("wb") as writer:
                shutil.copyfileobj(reader, writer, 65536)


def patch_click(output):
    """Remove Click's unused eager Shell32 binding; keep console APIs intact."""
    path = output / "Lib/click/_winconsole.py"
    original = path.read_bytes()
    binding = (b"CommandLineToArgvW = WINFUNCTYPE(POINTER(LPWSTR), LPCWSTR, POINTER(c_int))(\n"
               b'    ("CommandLineToArgvW", windll.shell32)\n'
               b")\n")
    if original.count(binding) != 1:
        raise ValueError("Locked Click source no longer matches click-headless.patch")
    path.write_bytes(original.replace(binding, b"", 1))


def git_sources(output):
    """Distribute complete corresponding Git/zlib sources beside their licenses."""
    for name, source, revision in (
        ("git", WORK / "git-prime/source", "2b8a3ab140826ac423c2845ef81d4c6ac4f7bf3c"),
        ("zlib", WORK / "git-prime/zlib", "99623ef7097352da7993ba614161fd6a311e046e"),
    ):
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
        if actual != revision:
            raise ValueError("Unexpected corresponding source revision: " + name)
        archive = output / "licenses" / (name + "-source.tar.gz")
        with archive.open("wb") as target:
            # Git archive emits the pinned original source, with a separate
            # reviewed patch and exact build scripts included below.
            result = subprocess.run(["git", "-c", "core.autocrlf=false", "archive", "--format=tar",
                                     "--prefix=" + name + "/", revision], cwd=source, stdout=subprocess.PIPE,
                                    check=True)
            with gzip.GzipFile(filename="", mode="wb", fileobj=target, mtime=0) as compressed:
                compressed.write(result.stdout)
    for name in ("build.py", "local-only.patch", "README.md"):
        copy(ROOT / "tools/git-headless" / name, output / "licenses/git-build/tools/git-headless" / name)
    for name in ("build.py", "release.py"):
        copy(ROOT / "tools/powershell-headless" / name, output / "licenses/git-build/tools/powershell-headless" / name)
    copy(ROOT / "src-tauri/analysis-runtime.lock.json", output / "licenses/git-build/src-tauri/analysis-runtime.lock.json")
    (output / "licenses/git-build/BUILD.txt").write_text(
        "Corresponding source for the distributed native local Git\n\n"
        "Use this directory as the build root. Unpack ../git-source.tar.gz and\n"
        "../zlib-source.tar.gz, placing their complete git/ and zlib/ contents in\n"
        "src-tauri/target/git-prime/source and src-tauri/target/git-prime/zlib.\n"
        "Archives contain the exact original revisions; tools/git-headless/local-only.patch\n"
        "is the complete integration change. Retain .git metadata at those revisions\n"
        "when invoking the source-verifying recipe (the README also gives clone commands).\n"
        "Use the MSVC/SDK/build tools identified in tools/git-headless/README.md.\n"
        "For the packaging stage, copy the distributed git/bin/vcruntime140.dll to\n"
        "src-tauri/target/prime-compatibility/runtime/vcruntime140.dll; the recipe\n"
        "checks its SHA256 against the included source-controlled CPython core lock.\n"
        "Run build.py zlib, patch, configure, build, and package in that order,\n"
        "as shown in tools/git-headless/README.md. No Helios app source or service\n"
        "credentials are needed to compile this Git distribution.\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=WORK / "prime-runtime")
    parser.add_argument("--manifest", type=Path, default=ROOT / "src-tauri/prime-runtime.lock.json")
    args = parser.parse_args()
    output = args.output.resolve()
    if not output.is_relative_to(WORK.resolve()) or output == WORK.resolve() or output.exists():
        raise SystemExit("Use a new owned directory below src-tauri/target; existing packages are preserved")
    core_lock = json.loads((ROOT / "src-tauri/analysis-runtime.lock.json").read_text(encoding="utf-8"))
    inputs = json.loads(Path(__file__).with_name("python-wheels.lock.json").read_text(encoding="utf-8"))
    native = json.loads(Path(__file__).with_name("native-composition.lock.json").read_text(encoding="utf-8"))
    # Python startup code must reproduce the exact upstream+reviewed patches;
    # don't promote a stray build cache or an unrecorded source edit.
    subprocess.run([sys.executable, "-X", "utf8", str(ROOT / "scripts/vendor-prime.py"), "--check"],
                   cwd=ROOT, check=True)
    # Verify all locked wheel inputs before creating a package directory.
    for name, expected in inputs["files"].items():
        source = under(WORK / "prime-wheels", name)
        if not source.is_file() or source.stat().st_size != expected["size"] or digest(source) != expected["sha256"]:
            raise SystemExit("Missing/changed locked wheel; prepare build inputs first: " + name)
    output.mkdir()
    for name, expected in core_lock["files"].items():
        relative(name)
        if "/" not in name and name != "bootstrap.py":
            copy(under(WORK / "prime-compatibility/runtime", name), under(output, name), expected)
    for name in inputs["files"]:
        wheel(under(WORK / "prime-wheels", name), output / "Lib")
    patch_click(output)
    # Native overlays retain real APIs; these artifacts were built from the
    # recorded source revisions, not installed or compiled during app startup.
    overlays = {
        "_ctypes.pyd": WORK / "prime-python-delayed/amd64/_ctypes.pyd",
        "libcrypto-3.dll": WORK / "openssl-prime/libcrypto-3.dll",
        "libssl-3.dll": WORK / "openssl-prime/libssl-3.dll",
        "openssl-modules/legacy.dll": WORK / "openssl-prime/providers/legacy.dll",
        "Lib/_cffi_backend.cp313-win_amd64.pyd": WORK / "prime-cffi-build/_cffi_backend.cp313-win_amd64.pyd",
        "Lib/cryptography/hazmat/bindings/_rust.pyd": WORK / "prime-crypto-stage/cryptography/hazmat/bindings/_rust.pyd",
    }
    if set(overlays) != set(native["overlays"]):
        raise ValueError("Native overlay set changed without composition review")
    for name, source in overlays.items():
        copy(source, under(output, name), native["overlays"][name])
    pywin = WORK / "pywin32-prime/build-headless"
    pywin_manifest = json.loads((pywin / "manifest.json").read_text(encoding="utf-8"))
    if pywin_manifest["source"] != native["sources"]["pywin32"]:
        raise SystemExit("Unexpected pywin32 source")
    targets = {name: name if name == "pywintypes313.dll" else "Lib/" + name for name in native["pywin32"]}
    copy_manifest(pywin / "payload", output, pywin_manifest["files"], native["pywin32"], targets)
    rlm = ROOT / "src-tauri/vendor/prime/prime-agent-runtime/src/rlm"
    copy_source_tree(rlm, output / "Lib/rlm")
    resources = ROOT / "src-tauri/src/agent/prime/resources"
    for name in ("helios_kernel.py", "mxc_asyncio.py"):
        copy(resources / name, output / name)
    powershell = WORK / "dotnet-prime/powershell-native-stdio"
    composition = json.loads((WORK / "dotnet-prime/powershell-native-stdio-composition.json").read_text(encoding="utf-8"))
    ps_lock = json.loads(Path(__file__).with_name("powershell-composition.lock.json").read_text(encoding="utf-8"))
    ps_manifest_path = WORK / "dotnet-prime/powershell-native-stdio-sha256.json"
    ps_manifest = json.loads(ps_manifest_path.read_text(encoding="utf-8"))
    if composition != ps_lock or digest(ps_manifest_path) != ps_lock["candidate_manifest_sha256"]:
        raise SystemExit("Unexpected PowerShell source composition or payload manifest")
    for name, expected in ps_manifest.items():
        source = under(powershell, name)
        copy(source, under(output / "powershell", name), {"sha256": expected, "size": source.stat().st_size})
    git = WORK / "git-prime"
    git_manifest = json.loads((git / "manifest.json").read_text(encoding="utf-8"))
    if git_manifest["source"] != native["sources"]["git"]:
        raise SystemExit("Unexpected native Git source")
    copy_manifest(git / "payload", output / "git", git_manifest["files"], native["git"])
    copy(resources / "empty.gitconfig", output / "git/helios-empty.gitconfig")
    for name, source in {
        "Prime-MIT.txt": ROOT / "src-tauri/vendor/prime/LICENSE",
        "OpenSSL.txt": WORK / "openssl-prime/LICENSE.txt",
        "dotnet-runtime.txt": WORK / "dotnet-prime/runtime/LICENSE.TXT",
    }.items():
        copy(source, output / "licenses" / name)
    git_sources(output)
    files = {str(p.relative_to(output)).replace("\\", "/"): {"sha256": digest(p), "size": p.stat().st_size}
             for p in sorted(output.rglob("*")) if p.is_file()}
    manifest = {"id": "prime-0.10.2-cpython-3.13.17-win-amd64-headless", "primeRevision": PRIME,
                "pythonVersion": "3.13.17", "files": files}
    args.manifest.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
    print(f"Prepared build-only runtime package: {output}; files={len(files)} bytes={sum(v['size'] for v in files.values())}")


if __name__ == "__main__":
    main()
