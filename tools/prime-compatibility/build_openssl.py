"""Build the real pinned OpenSSL OneCore DLLs and legacy provider; build time only."""
from pathlib import Path
import hashlib
import importlib.util
import os
import subprocess


def main():
    root = Path(__file__).resolve().parents[2]
    work = root / "src-tauri/target"
    source = work / "openssl-prime"
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
    if revision != "45e844fa2a14ec92d146bd8f5778ac130b6625fb":
        raise SystemExit("Unexpected OpenSSL source revision")
    if subprocess.run(["git", "diff", "--quiet", "HEAD"], cwd=source).returncode:
        raise SystemExit("OpenSSL tracked sources differ from the pinned revision")
    archive = work / "strawberry-perl-5.42.3.1-portable.zip"
    if hashlib.sha256(archive.read_bytes()).hexdigest() != "6a081a811781c30aca51dbc036afd93092af91e3297901f02c17043795a10690":
        raise SystemExit("Pinned build-only Perl archive differs")
    perl = work / "prime-perl/perl/bin/perl.exe"
    if not perl.is_file():
        raise SystemExit("Extract the pinned build-only Perl archive into target/prime-perl first")
    spec = importlib.util.spec_from_file_location("headless_build", root / "tools/powershell-headless/build.py")
    build = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(build)
    env = build.environment()
    env.update(PATH=str(perl.parent) + os.pathsep + env["PATH"], LC_ALL="C", LANG="C")
    # The supported OneCore target avoids GUI dependencies; empty multilib
    # preserves the DLL names expected by the pinned CPython distribution.
    (source / "Configurations/99-helios.conf").write_text(
        'my %targets = (\n    "helios-onecore-x64" => {\n'
        '        inherit_from => [ "VC-WIN64A-ONECORE" ],\n'
        '        multilib => "",\n    },\n);\n', encoding="utf-8")
    commands = [
        ("prime-openssl-configure.log", [str(perl), "Configure", "helios-onecore-x64", "no-asm", "no-tests", "no-apps", "no-docs", "no-ui-console", "shared"]),
        ("prime-openssl-build.log", ["nmake", "/nologo", "build_libs"]),
        ("prime-openssl-legacy.log", ["nmake", "/nologo", r"providers\legacy.dll"]),
    ]
    for name, command in commands:
        with (work / name).open("w", encoding="utf-8") as log:
            result = subprocess.run(command, cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT)
        print(f"{name}: exit={result.returncode}", flush=True)
        if result.returncode:
            raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
