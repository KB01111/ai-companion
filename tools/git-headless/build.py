"""Build a pinned native local-Git candidate; no product runtime installation."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "src-tauri/target/git-prime"
SOURCE = WORK / "source"
ZLIB = WORK / "zlib"
SOURCE_SHA = "2b8a3ab140826ac423c2845ef81d4c6ac4f7bf3c"
ZLIB_SHA = "99623ef7097352da7993ba614161fd6a311e046e"
PATCH = Path(__file__).with_name("local-only.patch")
spec = importlib.util.spec_from_file_location("headless_environment", ROOT / "tools/powershell-headless/build.py")
compiler_environment = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compiler_environment)
ENV = compiler_environment.environment()
CMAKE = compiler_environment.VS / "Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe"
NINJA = compiler_environment.VS / "Common7/IDE/CommonExtensions/Microsoft/CMake/Ninja/ninja.exe"
CL = compiler_environment.MSVC / "bin/Hostx64/x64/cl.exe"
SH = Path("C:/Program Files/Git/bin/sh.exe")
# Explicit trusted build tools only; these paths never enter a candidate runtime.
ENV["PATH"] = os.pathsep.join([str(SH.parent), "C:/Program Files/Git/usr/bin", str(CMAKE.parent), ENV["PATH"]])


def run(args, log):
    with (WORK / log).open("w", encoding="utf-8") as stream:
        result = subprocess.run(list(map(str, args)), cwd=WORK, env=ENV, stdout=stream, stderr=subprocess.STDOUT)
    print(f"exit={result.returncode} log={WORK / log}", flush=True)
    if result.returncode:
        print((WORK / log).read_text(encoding="utf-8", errors="replace")[-14000:])
        raise SystemExit(result.returncode)


def configure(source, destination, extra, log):
    run([CMAKE, "-S", source, "-B", destination, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_C_COMPILER=" + str(CL), "-DCMAKE_MAKE_PROGRAM=" + str(NINJA), *extra], log)


def check_sources(require_patch=False):
    for folder, expected in ((SOURCE, SOURCE_SHA), (ZLIB, ZLIB_SHA)):
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=folder, text=True).strip()
        if actual != expected:
            raise SystemExit(f"Unexpected source: {folder}: {actual}")
        difference = subprocess.check_output(["git", "diff", "--binary", "HEAD"], cwd=folder)
        expected = PATCH.read_bytes() if folder == SOURCE and require_patch else b""
        if difference != expected:
            raise SystemExit(f"Unexpected tracked source modifications: {folder}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=["patch", "zlib", "configure", "build", "package"])
    args = parser.parse_args()
    check_sources(args.stage in ("configure", "build", "package"))
    if args.stage == "patch":
        run(["git", "-C", SOURCE, "apply", "--check", PATCH], "patch-check.log")
        run(["git", "-C", SOURCE, "apply", PATCH], "patch.log")
    elif args.stage == "zlib":
        configure(ZLIB, WORK / "zlib-build", ["-DZLIB_BUILD_SHARED=OFF", "-DZLIB_BUILD_STATIC=ON", "-DZLIB_BUILD_TESTING=OFF", "-DCMAKE_INSTALL_PREFIX=" + str(WORK / "zlib-install")], "zlib-configure.log")
        run([CMAKE, "--build", WORK / "zlib-build", "--parallel", "2", "--target", "install"], "zlib-build.log")
    elif args.stage == "configure":
        configure(SOURCE / "contrib/buildsystems", WORK / "build", [
            "-DUSE_VCPKG=OFF", "-DSH_EXE=" + str(SH), "-DNO_GETTEXT=ON", "-DSKIP_DASHED_BUILT_INS=OFF",
            "-DZLIB_ROOT=" + str(WORK / "zlib-install"), "-DZLIB_USE_STATIC_LIBS=ON",
            "-DCMAKE_DISABLE_FIND_PACKAGE_CURL=ON", "-DCMAKE_DISABLE_FIND_PACKAGE_EXPAT=ON",
            "-DCMAKE_DISABLE_FIND_PACKAGE_Iconv=ON", "-DCMAKE_DISABLE_FIND_PACKAGE_PkgConfig=ON",
            "-DBUILD_TESTING=OFF", "-DCMAKE_EXE_LINKER_FLAGS=/DYNAMICBASE /NXCOMPAT /Brepro",
            "-DCMAKE_C_FLAGS=/DHELIOS_LOCAL_GIT",
        ], "git-configure.log")
    elif args.stage == "build":
        run([CMAKE, "--build", WORK / "build", "--parallel", "2", "--target", "git"], "git-build.log")
    else:
        output = WORK / "payload"
        (WORK / "manifest.json").unlink(missing_ok=True)
        (output / "bin").mkdir(parents=True, exist_ok=True)
        shutil.copy2(WORK / "build/git.exe", output / "bin/git.exe")
        core_manifest = json.loads((ROOT / "src-tauri/analysis-runtime.lock.json").read_text(encoding="utf-8"))
        crt = ROOT / "src-tauri/target/prime-compatibility/runtime/vcruntime140.dll"
        if hashlib.sha256(crt.read_bytes()).hexdigest() != core_manifest["files"]["vcruntime140.dll"]["sha256"]:
            raise SystemExit("Unverified CPython-packaged VCRUNTIME140 source")
        shutil.copy2(crt, output / "bin/vcruntime140.dll")
        shutil.copytree(WORK / "build/templates/blt", output / "share/git-core/templates", dirs_exist_ok=True)
        shutil.copy2(SOURCE / "COPYING", output / "Git-COPYING.txt")
        shutil.copy2(ZLIB / "LICENSE", output / "zlib-LICENSE.txt")
        dumpbin = compiler_environment.MSVC / "bin/Hostx64/x64/dumpbin.exe"
        run([dumpbin, "/DEPENDENTS", output / "bin/git.exe"], "git-dependencies.log")
        dependencies = re.findall(r"^\s+([\w.-]+\.dll)\s*$", (WORK / "git-dependencies.log").read_text(encoding="utf-8"), re.M | re.I)
        if not dependencies or any(name.lower() not in {"ws2_32.dll", "ntdll.dll", "kernel32.dll", "advapi32.dll", "vcruntime140.dll"} and not name.lower().startswith("api-ms-win-crt-") for name in dependencies):
            raise SystemExit(f"Unexpected native Git dependencies: {dependencies}")
        manifest = {"source": SOURCE_SHA, "zlibSource": ZLIB_SHA, "patchSha256": hashlib.sha256(PATCH.read_bytes()).hexdigest(), "architecture": "win_amd64", "scope": "Native local Git; optional CURL/EXPAT/iconv/gettext/PCRE2 and external runtime helpers excluded", "dependencies": dependencies, "buildTools": {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in [CMAKE, NINJA, CL, SH, Path(__file__).resolve(), ROOT / "tools/powershell-headless/build.py"]}, "files": {str(p.relative_to(output)).replace("\\", "/"): {"sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "size": p.stat().st_size} for p in sorted(output.rglob("*")) if p.is_file()}}
        (WORK / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        print(f"Prepared qualification candidate: {output}", flush=True)


if __name__ == "__main__":
    main()
