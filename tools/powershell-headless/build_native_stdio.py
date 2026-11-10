"""Build a pinned console-only PowerShell engine; never run by the product."""
from pathlib import Path
import argparse
import hashlib
import importlib.util
import json
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
WORK = ROOT / "src-tauri/target/dotnet-prime"
SOURCE = WORK / "powershell-source"
OUTPUT = WORK / "powershell-native-stdio-build"
CANDIDATE = "powershell-native-stdio"
COMMIT = "bf5fc434120666e5f1a8d1dfd6ecac7efc17a4be"
TAG = "v7.6.9"
SDK = "10.0.403"
PATCH = HERE / "powershell-native-stdio.patch"
CHANGED = ("src/System.Management.Automation/System.Management.Automation.csproj",
           "src/System.Management.Automation/engine/NativeCommandProcessor.cs")
PROPERTIES = ["-p:ReleaseTag=7.6.9", "-p:HeliosContainedHeadless=true"]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def git(*args):
    return subprocess.check_output(["git", *args], cwd=SOURCE)


def source_identity():
    if git("rev-parse", "HEAD").decode().strip() != COMMIT:
        raise ValueError("Unexpected PowerShell source revision")
    if git("rev-parse", TAG + "^{commit}").decode().strip() != COMMIT:
        raise ValueError("Unexpected PowerShell release tag")
    actual = set(git("diff", "--name-only", "HEAD").decode().splitlines())
    if actual != set(CHANGED):
        raise ValueError("Unexpected tracked PowerShell source modifications")
    # Reconstruct the exact two patched files from the immutable revision.
    # A reverse-check alone would also accept unrelated edits to those files.
    with tempfile.TemporaryDirectory(prefix="helios-pwsh-source-") as name:
        expected = Path(name)
        for relative in CHANGED:
            path = expected / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(git("show", COMMIT + ":" + relative))
        subprocess.run(["git", "apply", "--check", str(PATCH)], cwd=expected, check=True)
        subprocess.run(["git", "apply", str(PATCH)], cwd=expected, check=True)
        for relative in CHANGED:
            normalize = lambda value: value.replace(b"\r\n", b"\n")
            if normalize((expected / relative).read_bytes()) != normalize((SOURCE / relative).read_bytes()):
                raise ValueError("PowerShell source differs from reviewed patch: " + relative)
    locks = {path.relative_to(HERE / "nuget-locks").as_posix(): sha256(path)
             for path in sorted((HERE / "nuget-locks").rglob("packages.lock.json"))}
    if len(locks) != 10:
        raise ValueError("Incomplete PowerShell locked dependency graph")
    untracked = set(git("ls-files", "--others", "--exclude-standard").decode().splitlines())
    if untracked - set(locks):
        raise ValueError("Unexpected untracked PowerShell build inputs")
    return {"repository": "PowerShell/PowerShell", "tag": TAG, "commit": COMMIT,
            "sdk": SDK, "patches": {PATCH.name: sha256(PATCH)}, "nuget_locks": locks}


def run(args, cwd=SOURCE):
    print("Running " + " ".join(map(str, args)), flush=True)
    subprocess.run(list(map(str, args)), cwd=cwd, check=True)


def build():
    identity = source_identity()
    if subprocess.check_output(["dotnet", "--version"], cwd=SOURCE, text=True).strip() != SDK:
        raise ValueError("Use the PowerShell source's pinned .NET SDK " + SDK)
    for relative in identity["nuget_locks"]:
        shutil.copyfile(HERE / "nuget-locks" / relative, SOURCE / relative)
    for project in ("Microsoft.PowerShell.SDK", "ResGen", "TypeCatalogGen"):
        run(["dotnet", "restore", "src/" + project + "/" + project + ".csproj",
             "--locked-mode", "--use-lock-file", *PROPERTIES])
    run(["dotnet", "run", "--no-restore", "--configuration", "Release", "--project", "ResGen.csproj"],
        SOURCE / "src/ResGen")
    dependencies = SOURCE / "src/TypeCatalogGen/powershell_win-x64.inc"
    run(["dotnet", "msbuild", "src/Microsoft.PowerShell.SDK/Microsoft.PowerShell.SDK.csproj",
         "-t:_GetDependencies", "-p:DesignTimeBuild=true", "-p:_DependencyFile=" + str(dependencies),
         *PROPERTIES, "-nologo"])
    run(["dotnet", "run", "--no-restore", "--configuration", "Release", "--project", "TypeCatalogGen.csproj",
         "--", "../System.Management.Automation/CoreCLR/CorePsTypeCatalog.cs", dependencies],
        SOURCE / "src/TypeCatalogGen")
    run(["dotnet", "build", "src/System.Management.Automation/System.Management.Automation.csproj",
         "-c", "Release", "-m:2", *PROPERTIES, "-p:UseSharedCompilation=false",
         "-p:RestorePackagesWithLockFile=true", "-p:RestoreLockedMode=true", "-o", OUTPUT])
    if source_identity() != identity:
        raise ValueError("PowerShell build inputs changed while compiling")
    receipt = {"source": identity, "sha256": sha256(OUTPUT / "System.Management.Automation.dll")}
    (WORK / "powershell-native-stdio-build.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")


def candidate():
    identity = source_identity()
    receipt = json.loads((WORK / "powershell-native-stdio-build.json").read_text(encoding="utf-8"))
    engine = OUTPUT / "System.Management.Automation.dll"
    if receipt != {"source": identity, "sha256": sha256(engine)}:
        raise ValueError("Source engine build receipt differs from current inputs/output")
    spec = importlib.util.spec_from_file_location("helios_powershell_release", HERE / "release.py")
    release = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(release)
    original, base_manifest = release.verify_base()
    pinned = json.loads((HERE / "official-release.lock.json").read_text(encoding="utf-8"))["customRuntimeSource"]
    runtime = WORK / "runtime"
    if subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=runtime, text=True).strip() != pinned["commit"]:
        raise ValueError("Unexpected CoreCLR source revision")
    for name, expected in pinned["patches"].items():
        if sha256(HERE / name) != expected:
            raise ValueError("CoreCLR patch changed: " + name)
    artifacts = {
        "coreclr.dll": runtime / "artifacts/obj/coreclr/windows.x64.Release/dlls/mscoree/coreclr/coreclr.dll",
        "System.Private.CoreLib.dll": runtime / "artifacts/bin/coreclr/windows.x64.Release/IL/System.Private.CoreLib.dll",
        "clrjit.dll": runtime / "artifacts/obj/coreclr/windows.x64.Release/jit/clrjit.dll",
        "pwsh-headless.exe": WORK / "pwsh-headless.exe",
    }
    if {name: sha256(path) for name, path in artifacts.items()} != pinned["artifacts"]:
        raise ValueError("CoreCLR/host artifacts differ from the reviewed source build")
    artifacts["System.Management.Automation.dll"] = engine
    destination = WORK / CANDIDATE
    if destination.exists():
        raise ValueError("Candidate already exists; preserve previous qualification inputs")
    shutil.copytree(original, destination)
    for name, path in artifacts.items():
        shutil.copy2(path, destination / name)
    hashes = {name: sha256(path) for name, path in artifacts.items()}
    manifest = {name: entry["sha256"] for name, entry in release.tree_manifest(destination).items()}
    if manifest != ({name: entry["sha256"] for name, entry in base_manifest.items()} | hashes):
        raise ValueError("Candidate differs from verified official/source composition")
    manifest_path = WORK / (CANDIDATE + "-sha256.json")
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    composition = {
        "base": {"repository": release.REPO, "tag": release.TAG, "archive": release.ARCHIVE,
                 "archive_sha256": release.ARCHIVE_SHA256, "checksum_list_sha256": release.HASHES_SHA256,
                 "manifest_sha256": sha256(release.WORK / "base-sha256.json")},
        "runtime_source": {"repository": "dotnet/runtime", "tag": "v10.0.14",
                           "commit": pinned["commit"], "patches": pinned["patches"]},
        "powershell_source": identity, "source_artifacts": hashes,
        "candidate_manifest_sha256": sha256(manifest_path),
    }
    (WORK / (CANDIDATE + "-composition.json")).write_text(json.dumps(composition, indent=2) + "\n", encoding="utf-8")
    print(f"Prepared new source candidate {destination}; files={len(manifest)}")


def verify_candidate():
    """Verify the entire copy against independent release and source inputs."""
    identity = source_identity()
    composition = json.loads((WORK / (CANDIDATE + "-composition.json")).read_text(encoding="utf-8"))
    manifest_path = WORK / (CANDIDATE + "-sha256.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    spec = importlib.util.spec_from_file_location("helios_powershell_release", HERE / "release.py")
    release = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(release)
    _, base_manifest = release.verify_base()
    pinned = json.loads((HERE / "official-release.lock.json").read_text(encoding="utf-8"))["customRuntimeSource"]
    receipt = json.loads((WORK / "powershell-native-stdio-build.json").read_text(encoding="utf-8"))
    engine = OUTPUT / "System.Management.Automation.dll"
    if receipt != {"source": identity, "sha256": sha256(engine)}:
        raise ValueError("PowerShell source build receipt differs")
    artifacts = pinned["artifacts"] | {"System.Management.Automation.dll": sha256(engine)}
    base = {"repository": release.REPO, "tag": release.TAG, "archive": release.ARCHIVE,
            "archive_sha256": release.ARCHIVE_SHA256, "checksum_list_sha256": release.HASHES_SHA256,
            "manifest_sha256": sha256(release.WORK / "base-sha256.json")}
    expected_composition = {"base": base, "runtime_source": {"repository": "dotnet/runtime",
        "tag": "v10.0.14", "commit": pinned["commit"], "patches": pinned["patches"]},
        "powershell_source": identity, "source_artifacts": artifacts,
        "candidate_manifest_sha256": sha256(manifest_path)}
    expected = {name: entry["sha256"] for name, entry in base_manifest.items()} | artifacts
    actual = {name: entry["sha256"] for name, entry in release.tree_manifest(WORK / CANDIDATE).items()}
    if composition != expected_composition or manifest != expected or actual != expected:
        raise ValueError("PowerShell candidate differs from independently verified composition")
    return WORK / CANDIDATE, composition, manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("verify", "build", "candidate"))
    args = parser.parse_args()
    if args.stage == "build":
        build()
    elif args.stage == "candidate":
        candidate()
    else:
        print(json.dumps(source_identity(), indent=2))
