"""Qualification-only source build; never installs or activates a product runtime."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess

# Other pinned native recipes import this module for its explicit compiler
# environment. Resolve the sibling release helper from this file, rather than
# the caller's sys.path or an unrelated ambient module named "release".
release_spec = importlib.util.spec_from_file_location("helios_powershell_release", Path(__file__).with_name("release.py"))
official_release = importlib.util.module_from_spec(release_spec)
release_spec.loader.exec_module(official_release)

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "src-tauri/target/dotnet-prime"
SOURCE = WORK / "runtime"
VS = Path("C:/Program Files/Microsoft Visual Studio/18/Insiders")
MSVC = VS / "VC/Tools/MSVC/14.51.36231"
SDK = Path("C:/Program Files (x86)/Windows Kits/10")
SDK_VERSION = "10.0.28000.0"
SOURCE_COMMIT = "6aa72daa24f66c01c3d7b6a32519e9d21396deec"


def environment():
    env = os.environ.copy()
    env.update({
        "PATH": os.pathsep.join(map(str, [MSVC / "bin/Hostx64/x64", SDK / f"bin/{SDK_VERSION}/x64", VS / "Common7/IDE/CommonExtensions/Microsoft/CMake/Ninja"])) + os.pathsep + env["PATH"],
        "INCLUDE": os.pathsep.join(map(str, [MSVC / "include", SDK / f"Include/{SDK_VERSION}/ucrt", SDK / f"Include/{SDK_VERSION}/shared", SDK / f"Include/{SDK_VERSION}/um", SDK / f"Include/{SDK_VERSION}/winrt"])),
        "LIB": os.pathsep.join(map(str, [MSVC / "lib/x64", SDK / f"Lib/{SDK_VERSION}/ucrt/x64", SDK / f"Lib/{SDK_VERSION}/um/x64"])),
        "VisualStudioVersion": "18.0", "VCINSTALLDIR": str(VS / "VC") + "\\",
        "SkipVCEnvInit": "1", "CMAKE_BUILD_PARALLEL_LEVEL": "2", "NumberOfCores": "2",
    })
    return env


def run(args, log):
    WORK.mkdir(parents=True, exist_ok=True)
    with (WORK / log).open("w", encoding="utf-8") as output:
        result = subprocess.run(args, cwd=SOURCE, env=environment(), stdout=output, stderr=subprocess.STDOUT)
    print(f"exit={result.returncode} log={WORK / log}", flush=True)
    if result.returncode:
        print((WORK / log).read_text(encoding="utf-8", errors="replace")[-9000:])
        raise SystemExit(result.returncode)


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=["configure", "coreclr", "corelib", "jit", "host", "patch", "candidate"])
    parser.add_argument("--candidate-name", default="powershell-official-source", choices=["powershell", "powershell-apiset", "powershell-trace", "powershell-corelib", "powershell-corelib-com", "powershell-corelib-memory", "powershell-corelib-labels", "powershell-official-source"])
    parser.add_argument("--with-corelib", action="store_true")
    parser.add_argument("--with-jit", action="store_true")
    args = parser.parse_args()
    actual_commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=SOURCE, text=True).strip()
    if actual_commit != SOURCE_COMMIT:
        raise SystemExit(f"unexpected runtime source commit: {actual_commit}")
    if args.stage == "configure":
        run(["cmd", "/c", str(SOURCE / "src/coreclr/build-runtime.cmd"), "-x64", "-release", "-configureonly"], "configure.log")
    elif args.stage == "coreclr":
        run(["cmake", "--build", str(SOURCE / "artifacts/obj/coreclr/windows.x64.Release"), "--target", "coreclr", "--parallel", "2"], "coreclr-build.log")
    elif args.stage == "jit":
        run(["cmake", "--build", str(SOURCE / "artifacts/obj/coreclr/windows.x64.Release"), "--target", "clrjit", "--parallel", "2"], "jit-build.log")
    elif args.stage == "corelib":
        # Repo RID graphs live outside the SDK; provide the real SDK directory to task hosts.
        run(["dotnet", "build", str(SOURCE / "src/coreclr/System.Private.CoreLib/System.Private.CoreLib.csproj"), "-c", "Release", "-m:2", "-p:TargetOS=windows", "-p:TargetArchitecture=x64", "-p:UseSharedCompilation=false", "-p:NetCoreSdkRoot=C:/Program Files/dotnet/sdk/10.0.300"], "corelib-build.log")
    elif args.stage == "host":
        run([str(MSVC / "bin/Hostx64/x64/cl.exe"), "/nologo", "/std:c++17", "/O2", "/MT", "/EHsc", "/W4", "/WX", "/I" + str(SOURCE / "src/native/corehost"), str(ROOT / "tools/powershell-headless/host.cpp"), "/Fo" + str(WORK / "host.obj"), "/Fe" + str(WORK / "pwsh-headless.exe"), "/link", "/SUBSYSTEM:CONSOLE", "/INCREMENTAL:NO", "/DYNAMICBASE", "/NXCOMPAT", "/Brepro", "kernel32.lib"], "host-build.log")
    elif args.stage == "patch":
        patches = [str(ROOT / "tools/powershell-headless" / name) for name in ("runtime-headless.patch", "corelib-knownfolders.patch", "corelib-com-apiset.patch", "corelib-timezone-labels.patch")]
        run(["git", "apply", "--check", *patches], "patch-check.log")
        run(["git", "apply", *patches], "patch.log")
    else:
        # New owned copy only. Existing candidates remain intact for probe provenance.
        candidate = WORK / args.candidate_name
        if candidate.exists():
            raise SystemExit(f"candidate already exists: {candidate}")
        if args.candidate_name == "powershell-official-source" and not (args.with_corelib and args.with_jit):
            raise SystemExit("the official source candidate requires --with-corelib --with-jit")
        # Recheck the pinned archive, published checksums, and every staged base file.
        # There is no Codex cache, patched candidate, or host runtime fallback.
        original, base_manifest = official_release.verify_base()
        runtime = SOURCE / "artifacts/obj/coreclr/windows.x64.Release/dlls/mscoree/coreclr/coreclr.dll"
        corelib = SOURCE / "artifacts/bin/coreclr/windows.x64.Release/IL/System.Private.CoreLib.dll"
        jit = SOURCE / "artifacts/obj/coreclr/windows.x64.Release/jit/clrjit.dll"
        if not runtime.is_file() or not (WORK / "pwsh-headless.exe").is_file():
            raise SystemExit("build coreclr and host before candidate preparation")
        if args.with_corelib and not corelib.is_file():
            raise SystemExit("build corelib before requesting its candidate")
        if args.with_jit and not jit.is_file():
            raise SystemExit("build jit before requesting its candidate")
        artifacts = {"coreclr.dll": runtime, "pwsh-headless.exe": WORK / "pwsh-headless.exe"}
        if args.with_corelib:
            artifacts["System.Private.CoreLib.dll"] = corelib
        if args.with_jit:
            artifacts["clrjit.dll"] = jit
        source_hashes = {name: sha256(path) for name, path in artifacts.items()}
        shutil.copytree(original, candidate)
        for name, path in artifacts.items():
            shutil.copy2(path, candidate / name)
        manifest = {name: entry["sha256"] for name, entry in official_release.tree_manifest(candidate).items()}
        expected = {name: entry["sha256"] for name, entry in base_manifest.items()}
        expected.update(source_hashes)
        if manifest != expected:
            raise SystemExit("candidate differs from its verified official base/source composition")
        (WORK / (args.candidate_name + "-sha256.json")).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        patches = ("runtime-headless.patch", "corelib-knownfolders.patch", "corelib-com-apiset.patch", "corelib-timezone-labels.patch")
        composition = {"base": {"repository": official_release.REPO, "tag": official_release.TAG,
                                "archive": official_release.ARCHIVE, "archive_sha256": official_release.ARCHIVE_SHA256,
                                "checksum_list_sha256": official_release.HASHES_SHA256,
                                "manifest_sha256": sha256(official_release.WORK / "base-sha256.json")},
                       "runtime_source": {"repository": "dotnet/runtime", "tag": "v10.0.14", "commit": SOURCE_COMMIT,
                                          "patches": {name: sha256(ROOT / "tools/powershell-headless" / name) for name in patches}},
                       "source_artifacts": source_hashes, "candidate_manifest_sha256": sha256(WORK / (args.candidate_name + "-sha256.json"))}
        (WORK / (args.candidate_name + "-composition.json")).write_text(json.dumps(composition, indent=2) + "\n", encoding="utf-8")
        print(f"prepared qualification candidate={candidate} files={len(manifest)}")
