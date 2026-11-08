"""Stage the verified official-base/source-runtime composition for MXC testing."""
from pathlib import Path
import hashlib
import importlib.util
import json
import shutil


def main():
    root = Path(__file__).resolve().parents[2]
    work = root / "src-tauri/target/dotnet-prime"
    spec = importlib.util.spec_from_file_location("helios_powershell_native_stdio",
                                                root / "tools/powershell-headless/build_native_stdio.py")
    recipe = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(recipe)
    candidate, composition, manifest = recipe.verify_candidate()
    lock_path = Path(__file__).with_name("candidate-runtime.lock.json")
    lock = json.loads(lock_path.read_text(encoding="utf-8-sig"))
    destination = root / "src-tauri/target/prime-compatibility/runtime-candidate/powershell"
    for name, expected in composition["source_artifacts"].items():
        if name not in {"coreclr.dll", "System.Private.CoreLib.dll", "clrjit.dll", "pwsh-headless.exe", "System.Management.Automation.dll"}:
            raise SystemExit("Unexpected native source artifact")
        source = candidate / name
        if hashlib.sha256(source.read_bytes()).hexdigest() != expected or manifest[name] != expected:
            raise SystemExit("PowerShell source artifact differs: " + name)
        shutil.copy2(source, destination / name)
        lock["files"]["powershell/" + name] = {"sha256": expected, "size": source.stat().st_size}
    # The untouched official base was independently compared byte-for-byte.
    for name, expected in manifest.items():
        if hashlib.sha256((destination / name).read_bytes()).hexdigest() != expected:
            raise SystemExit("Staged PowerShell closure differs: " + name)
    lock["sources"]["powershell"] = composition["base"]
    lock["sources"]["powershellHeadless"] = composition["runtime_source"]
    lock["sources"]["powershellNativeStdio"] = composition["powershell_source"]
    lock_path.write_text(json.dumps(lock, indent=2) + "\n", encoding="utf-8")
    Path(__file__).with_name("powershell-composition.lock.json").write_text(json.dumps(composition, indent=2) + "\n", encoding="utf-8")
    print("Staged exact official/source PowerShell composition, including console-only source engine")


if __name__ == "__main__":
    main()
