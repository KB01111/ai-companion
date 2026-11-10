"""Build the full CPython 3.13 CFFI backend with upstream CFFI_MESSAGEBOX=0."""
from pathlib import Path
import importlib.util
import subprocess


def main():
    root = Path(__file__).resolve().parents[2]
    source = root / 'src-tauri/target/cffi-prime'
    python = root / 'src-tauri/target/cpython-prime'
    for directory, expected in [(source, "fd33e7700f0ebafe6f30bd5053f13327221b77a2"),
                                (python, "64e080d38154391ff2d2caa1161c298bb7cd8f30")]:
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=directory, text=True).strip()
        if revision != expected:
            raise SystemExit("Unexpected CFFI/CPython build source revision")
    if subprocess.run(["git", "diff", "--quiet", "HEAD"], cwd=source).returncode:
        raise SystemExit("CFFI sources differ from the pinned revision")
    spec = importlib.util.spec_from_file_location('headless_build', root / 'tools/powershell-headless/build.py')
    build = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(build)
    output = root / 'src-tauri/target/prime-cffi-build'
    output.mkdir(exist_ok=True)
    ffi = source / 'src/c/libffi_x86_x64'
    sources = [source / 'src/c/_cffi_backend.c'] + [p for p in sorted(ffi.glob('*.c')) if p.name != 'win32.c']
    args = [str(build.MSVC / 'bin/Hostx64/x64/cl.exe'), '/nologo', '/LD', '/MD', '/O2', '/DNDEBUG', '/DFFI_BUILDING=1', '/DCFFI_MESSAGEBOX=0', '/I' + str(python / 'Include'), '/I' + str(python / 'PCbuild/obj/313amd64_Release/pythoncore'), '/I' + str(ffi)]
    args += list(map(str, sources)) + [str(ffi / 'win64.obj'), '/Fe' + str(output / '_cffi_backend.cp313-win_amd64.pyd'), '/link', '/LIBPATH:' + str(root / 'src-tauri/target/prime-python-delayed/amd64'), 'python313.lib', '/DYNAMICBASE', '/NXCOMPAT', '/INCREMENTAL:NO']
    with (output / 'build.log').open('w', encoding='utf-8') as log:
        result = subprocess.run(args, cwd=output, env=build.environment(), stdout=log, stderr=subprocess.STDOUT)
    print('cffi_build_exit=' + str(result.returncode))
    raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
