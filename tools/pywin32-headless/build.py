"""Build the complete MCP-required pywin32 312 extension surfaces for CPython 3.13.

Qualification only. Optional UI/COM DLLs use the upstream delay-load linker seam;
all functions, Windows job logic, security descriptors and ACL code are retained.
The build host Python merely orchestrates cl/link; it supplies no target headers.
"""
from pathlib import Path
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "src-tauri/target/pywin32-prime"
WORK = SOURCE / "build-headless"
OUT = WORK / "payload"
SOURCE_SHA = "2a277cb5552756c2b4d42b524dc36d25e0bb6354"
CPYTHON_SHA = "64e080d38154391ff2d2caa1161c298bb7cd8f30"
PYTHON = ROOT / "src-tauri/target/cpython-prime"
spec = importlib.util.spec_from_file_location("headless_environment", ROOT / "tools/powershell-headless/build.py")
environment_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(environment_module)
ENV = environment_module.environment()
ENV["SWIG_LIB"] = str(SOURCE / "SWIG/swig_lib")


def run(args, log):
    args = list(map(str, args))
    if args[0] in ("cl.exe", "link.exe", "dumpbin.exe"):
        args[0] = str(environment_module.MSVC / "bin/Hostx64/x64" / args[0])
    with (WORK / log).open("w", encoding="utf-8") as stream:
        result = subprocess.run(args, cwd=SOURCE, env=ENV, stdout=stream, stderr=subprocess.STDOUT)
    if result.returncode:
        print((WORK / log).read_text(encoding="utf-8", errors="replace")[-12000:])
        raise SystemExit(result.returncode)
    print(f"PASS {log}", flush=True)


def build(name, sources, libraries, delayed, macros=()):
    directory = WORK / name
    directory.mkdir(exist_ok=True)
    include = [PYTHON / "Include", PYTHON / "PCbuild/obj/313amd64_Release/pythoncore", SOURCE / "com/win32com/src/include", SOURCE / "win32/src"]
    flags = ["/nologo", "/c", "/O2", "/MD", "/EHsc", "/std:c++17", "/DWINNT", "/DUNICODE", "/D_UNICODE", "/D_WIN32_WINNT=0x0601", "/DWINVER=0x0601", "/D_CRT_SECURE_NO_WARNINGS", "/DCRYPT_DECRYPT_MESSAGE_PARA_HAS_EXTRA_FIELDS"]
    objects = []
    for source in sources:
        source = SOURCE / source
        obj = directory / (source.stem + ".obj")
        run(["cl.exe", *flags, *("/D" + macro for macro in macros), *("/I" + str(p) for p in include), source, "/Fo" + str(obj)], f"{name}-{source.stem}.log")
        objects.append(obj)
    destination = OUT / ("pywintypes313.dll" if name == "pywintypes" else name + ".pyd")
    # setuptools build_ext.get_export_symbols adds this for every extension.
    # The bundled older SWIG emits the function without __declspec(dllexport).
    run(["link.exe", "/NOLOGO", "/DLL", "/MACHINE:X64", "/INCREMENTAL:NO", "/DYNAMICBASE", "/NXCOMPAT", "/Brepro", "/EXPORT:PyInit_" + name, "/OUT:" + str(destination), "/IMPLIB:" + str(WORK / (name + ".lib")), *objects, "/LIBPATH:" + str(ROOT / "src-tauri/target/prime-python-delayed/amd64"), "/LIBPATH:" + str(WORK), "python313.lib", "kernel32.lib", *(lib + ".lib" for lib in libraries), *("/DELAYLOAD:" + lib + ".dll" for lib in delayed), *( ["delayimp.lib"] if delayed else [])], name + "-link.log")
    run(["dumpbin.exe", "/DEPENDENTS", destination], name + "-dependencies.log")
    run(["dumpbin.exe", "/EXPORTS", destination], name + "-exports.log")
    if "PyInit_" + name not in (WORK / (name + "-exports.log")).read_text(encoding="utf-8", errors="replace"):
        raise SystemExit(f"Missing CPython module initializer export: {name}")


def main():
    for folder, expected in ((SOURCE, SOURCE_SHA), (PYTHON, CPYTHON_SHA)):
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=folder, text=True).strip()
        if actual != expected:
            raise SystemExit(f"Unexpected source revision: {folder}: {actual}")
    if subprocess.run(["git", "diff", "--quiet", "HEAD"], cwd=SOURCE).returncode:
        raise SystemExit("pywin32 tracked sources differ from the pinned revision")
    OUT.mkdir(parents=True, exist_ok=True)
    (WORK / "manifest.json").unlink(missing_ok=True)
    pywintypes = ["PyACL", "PyDEVMODE", "PyHANDLE", "PyIID", "PyLARGE_INTEGER", "PyOVERLAPPED", "PySECURITY_ATTRIBUTES", "PySECURITY_DESCRIPTOR", "PySID", "PyTime", "PyUnicode", "PyWAVEFORMATEX", "PyWinTypesmodule"]
    build("pywintypes", [f"win32/src/{name}.cpp" for name in pywintypes], ["advapi32", "user32", "ole32", "oleaut32"], ["user32", "ole32", "oleaut32"], ["BUILD_PYWINTYPES"])
    build("win32api", ["win32/src/win32apimodule.cpp", "win32/src/win32api_display.cpp", "win32/src/win32api_cputopo.cpp"], ["pywintypes", "user32", "advapi32", "shell32", "version", "secur32", "powrprof"], ["user32", "shell32", "powrprof"])
    generated = WORK / "win32job_swig.cpp"
    run([SOURCE / "SWIG/swig.exe", "-python", "-dnone", "-c++", "-DSWIG_PY64BIT", "-o", generated, SOURCE / "win32/src/win32job.i"], "win32job-swig.log")
    build("win32job", [generated], ["pywintypes", "user32"], ["user32"])
    build("_win32sysloader", ["win32/src/_win32sysloader.cpp"], [], [])
    for name in ("pywintypes.py", "win32con.py", "win32timezone.py"):
        shutil.copy2(SOURCE / "win32/Lib" / name, OUT / name)
    shutil.copy2(SOURCE / "win32/License.txt", OUT / "pywin32-LICENSE.txt")
    inputs = [PYTHON / "Include/Python.h", PYTHON / "PCbuild/obj/313amd64_Release/pythoncore/pyconfig.h", ROOT / "src-tauri/target/prime-python-delayed/amd64/python313.lib", SOURCE / "SWIG/swig.exe", Path(__file__).resolve()]
    manifest = {"source": SOURCE_SHA, "pythonSource": CPYTHON_SHA, "architecture": "cp313-win_amd64", "configuration": "Original full module sources; optional USER32/OLE/SHELL/POWRPROF delay loads only", "buildInputs": {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs}, "files": {p.name: {"sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "size": p.stat().st_size} for p in sorted(OUT.iterdir()) if p.is_file()}}
    (WORK / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Prepared qualification artifacts: {OUT}", flush=True)


if __name__ == "__main__":
    main()
