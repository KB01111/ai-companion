# Headless PowerShell compatibility candidate

## Native command stdio source candidate

The full Prime command gate exposed a further compatibility failure in ordinary
PowerShell `& executable` invocation: Shell32 executable classification attempted
to load a DLL forbidden by the strict MXC policy. The earlier marker and explicit
`ProcessStartInfo` probes did not exercise this path.

`powershell-native-stdio.patch` is a separate, opt-in PowerShell source change at
`v7.6.9` / `bf5fc434120666e5f1a8d1dfd6ecac7efc17a4be`. With
`HeliosContainedHeadless=true`, native commands use redirected stdin/stdout/stderr,
no console allocation, and no ShellExecute fallback. Bounded PE header inspection
accepts Windows console executables and rejects GUI images, DLLs, documents and
malformed headers. This does not modify platform identity, language policy,
AppLocker, Safer, AMSI, process limits, networking, UI restrictions or MXC grants.

The source recipe requires .NET SDK 10.0.403 and the ten reviewed dependency graphs
under `nuget-locks/`. It performs locked restores, runs the upstream resource/type
catalog generators, then builds only `System.Management.Automation.dll`. It checks
the exact two patched source files against a reconstructed pristine revision and
records every lock and patch hash with the output hash. Candidate preparation
revalidates the official release archive and all four previously reviewed native
runtime/host artifacts. It creates a new copy; it never modifies the earlier
`powershell-official-source` or any prepared Prime runtime.

After preparing the pinned runtime source/build prerequisites below:

```powershell
rtk proxy git clone --depth 1 --no-checkout --branch v7.6.9 https://github.com/PowerShell/PowerShell.git src-tauri/target/dotnet-prime/powershell-source
rtk proxy git -C src-tauri/target/dotnet-prime/powershell-source sparse-checkout set --cone src tools assets
rtk proxy git -C src-tauri/target/dotnet-prime/powershell-source checkout --detach bf5fc434120666e5f1a8d1dfd6ecac7efc17a4be
rtk proxy git -C src-tauri/target/dotnet-prime/powershell-source apply ../../../../tools/powershell-headless/powershell-native-stdio.patch
rtk proxy python tools/powershell-headless/build_native_stdio.py verify
rtk proxy python tools/powershell-headless/build_native_stdio.py build
rtk proxy python tools/powershell-headless/build_native_stdio.py candidate
rtk proxy python tools/prime-compatibility/stage_powershell.py
```

`stage_powershell.py` independently checks the entire candidate against the
verified official base plus five exact source artifacts before updating the
reviewable composition lock. Host compilation and these integrity checks do not
qualify executable behavior. The new candidate still requires the full strict
Prime/MXC command and snapshot tests before activation.

This is an isolated qualification build, not an activated or release-qualified runtime. It leaves the product, MXC policy, and bundled source runtime untouched. The actual strict contained marker passed with the final `powershell-corelib-labels` candidate: exit 0, exact `HELIOS_PRIME_SHELL_OK`, 1.653 seconds after native job attachment, no diagnostic startup hook. Evidence is in `target/dotnet-prime/strict-scratch-163492/{stdout,stderr}.log`.

The newer `powershell-official-source` packaging candidate uses a verified official PowerShell release base and rebuilds all three critical runtime components (CoreCLR, CoreLib, JIT) from the same pinned public source. It is a custom source composition, not an unmodified Microsoft release. Root owns its combined MXC rerun; the older marker evidence does not automatically qualify the new JIT candidate.

The stock PowerShell 7.6.9 apphost imports USER32/SHELL32. Its bundled CoreCLR 10.0.14 imports USER32/OLE32/OLEAUT32. With mandatory MXC `ui.disable=true`, these stock processes fail initialization (`0xC0000142`).

`host.cpp` calls the same `hostfxr_main_startupinfo` ABI used by .NET's standalone apphost (`src/native/corehost/corehost.cpp`), passing the absolute local `pwsh.dll` and local runtime directory. It does not convert the self-contained app into a framework-dependent custom host, perform global runtime discovery, or supply a fallback. Its only DLL import is KERNEL32. Normal stderr errors remain available; GUI error reporting/browser launch is absent.

`runtime-headless.patch` replaces the CoreCLR OLE32 import library with the SDK's real OneCore_apiset import library, preserving real COM calls through the supported API sets. The initial OneCore.lib link still selected legacy OLE32; the API-set variant is required. It delays optional USER32 and OLEAUT32 loading. It does not alter implementation, add stubs, rewrite binary imports, suppress loader failure, or weaken containment. GUI/Automation requests that require forbidden libraries remain subject to the sandbox and may fail. PowerShell's supported `-Mta` mode should be used for the headless marker, avoiding its default STA apartment.

The actual strict probe then reached managed PowerShell but failed in `Platform` initialization: .NET's `Environment.GetFolderPath` attempted `Shell32.SHGetKnownFolderPath`, and mandatory UI restriction caused a missing-DLL exception. `corelib-knownfolders.patch` catches only `DllNotFoundException` there and uses .NET's existing NanoServer fallback: explicit environment folders where available, empty strings for unavailable folders. It does not replace or simulate a security API. All profile/cache writes still require the existing private scratch grant. The managed CoreLib is rebuilt from the same pinned runtime source.

Further strict runs exposed legacy OLE32 loads in `Guid.NewGuid` and COM memory allocation during real AppLocker/Safer initialization. `corelib-com-apiset.patch` maps CoCreateGuid and CoTaskMemAlloc/Realloc/Free source imports to `api-ms-win-core-com-l1-1-0.dll`, matching the real pinned SDK's OneCore import contracts. They still invoke the same Windows GUID and memory implementations with unchanged error handling. AppLocker, Safer, AMSI, and lockdown checks were not modified or suppressed.

The remaining failure was USER32 `LoadString` while loading localized time-zone display labels. `corelib-timezone-labels.patch` catches only a missing UI DLL there and returns through the existing registry/invariant label fallback. Resource handles are still freed by the existing finally block. Time-zone identity, offsets, DST rules, and calculations are unchanged. The ordinary strict marker passed after this source change.

## Source and build

The original CoreCLR reports `10,0,1426,52326 @Commit: 0427b9abbead3fa64c6655eb4290c537397131fa`. The version is 10.0.14 in `pwsh.runtimeconfig.json`. Fetching that reported commit from dotnet/runtime fails (`not our ref`). The public `v10.0.14` tag resolves to `6aa72daa24f66c01c3d7b6a32519e9d21396deec`; our CoreCLR, patched CoreLib, and unmodified JIT source builds all use that exact source. We do not claim the original unfetchable commit equals the public tag.

The base now comes from [PowerShell's official v7.6.9 release](https://github.com/PowerShell/PowerShell/releases/tag/v7.6.9), downloaded through authenticated `gh release download`. `release.py` pins the archive SHA256 `ce7484804c0f0ad4dda10c958e71acdaf7eebfb22505c1b480f89e0e9f1da94d` and the published `hashes.sha256` file SHA256 `638e954664d07a29190570faf862b8a50b35f7e1c10dbd0f0e8a7e0f70138b45`. The archive matches both that published entry and GitHub's asset digest. Hash verification precedes extraction. Extraction rejects traversal/absolute paths, Windows aliases and alternate streams, links/reparse/special entries, case collisions, encryption, and oversized inventories; it writes new ordinary files without applying archived metadata.

All 658 official base files were compared with the original read-only Codex cache: 658 identical, zero changed, zero release-only, zero cache-only. This establishes the cached bytes' official binary provenance without changing the cache. `target/prime-powershell-release` retains the raw archive, published checksums, filtered release metadata, safely extracted `base`, per-file manifest, and full cache comparison.

`official-release.lock.json` is the persistent, reviewable input/composition lock: official asset identities, raw hashes/sizes, base comparison, separate original/public source commits, patch hashes, and owned artifact hashes. It mirrors the source pins enforced by `release.py`; an editable lock or staging receipt cannot override the source-pinned archive/checksum trust root.

Windows x64 build prerequisites in `build.py` are explicit: VS18 Insiders MSVC 14.51.36231, Windows SDK 10.0.28000.0, installed .NET SDK 10.0.300, CMake, Ninja, Python, Git. The CoreLib build passes the real SDK directory as NetCoreSdkRoot because the runtime repo supplies its own RID graph outside the SDK. The wrapper sets compiler/include/library paths only for child build processes and caps compilation at two jobs. It never prints environment contents.

From the repository root, with an initially absent target source directory:

```powershell
rtk proxy python tools/powershell-headless/release.py download
rtk proxy python tools/powershell-headless/release.py prepare
rtk proxy python -m unittest discover -s tools/powershell-headless -p test_release.py
rtk proxy git clone --depth 1 --no-checkout --branch v10.0.14 https://github.com/dotnet/runtime.git src-tauri/target/dotnet-prime/runtime
rtk proxy git -C src-tauri/target/dotnet-prime/runtime config core.longpaths true
rtk proxy git -C src-tauri/target/dotnet-prime/runtime sparse-checkout set --cone src/coreclr src/native src/libraries src/tools/illink/src eng docs
rtk proxy git -C src-tauri/target/dotnet-prime/runtime checkout --detach 6aa72daa24f66c01c3d7b6a32519e9d21396deec
rtk proxy python tools/powershell-headless/build.py patch
rtk proxy python tools/powershell-headless/build.py configure
rtk proxy python tools/powershell-headless/build.py coreclr
rtk proxy python tools/powershell-headless/build.py corelib
rtk proxy python tools/powershell-headless/build.py jit
rtk proxy python tools/powershell-headless/build.py host
rtk proxy python tools/powershell-headless/build.py candidate --with-corelib --with-jit
```

The JIT stage invokes the existing configured CMake `clrjit` target with `--parallel 2`. Candidate preparation defaults to `powershell-official-source` and requires both source CoreLib/JIT flags. It rechecks the pinned archive/checksum list, reconstructs expected file hashes directly from the archive, and verifies the entire official staging tree and receipt before copying. Missing/changed files or receipts fail closed; there is no Codex-cache, root-patched-candidate, or ambient-runtime fallback. After copying it checks the entire candidate against the official base plus exact source artifact hashes, then writes its hash manifest and composition record. Only CoreCLR/CoreLib/JIT differ from the official archive; the other 655 files are unchanged and the headless host is added (659 candidate files).

The candidate stage refuses to overwrite any existing candidate. All historical candidates and their evidence remain unchanged: `powershell`, `powershell-apiset`, `powershell-trace`, `powershell-corelib`, `powershell-corelib-com`, `powershell-corelib-memory`, and `powershell-corelib-labels`. The old feature-specific probes below reproduce those earlier snapshots; root's full compatibility probe qualifies the newer official/source composition.

Official/source candidate identity (SHA256):

| Artifact                                    | SHA256                                                           |
| ------------------------------------------- | ---------------------------------------------------------------- |
| source clrjit.dll (2,340,352 bytes)         | a7418a3f38c95c78ddec1300a2c63fbced74c9db759f7b48b34627bc03a28e64 |
| powershell-official-source-sha256.json      | f71d3486ef0e929e118c679b158fcffefece49e2832aab2593734c49c65b8fb6 |
| powershell-official-source-composition.json | c2d6e71dd769a89c894d86885f185612b7c3a0753086df4e1f5bebe91a6ebee1 |
| official base-sha256.json                   | 39781974305306c854b5c58ba8f9aae6fcb27dc8bafa75cbd9929f18df6e4307 |

The other three owned artifact hashes are unchanged from the table below. The composition record names the official archive, public source commit, four source patches, and every replaced/added artifact. Safe-archive/fail-closed tests passed 9/9, including forged receipt/inventory and missing-receipt cases.

## Strict diagnostic probe

The qualification-only Rust probe embeds the candidate's exact hash manifest, clears inherited environment, retains the strict policy and native job, and releases .NET startup only after the job-ready scratch marker exists. Host tracing is optional via `HELIOS_HEADLESS_TRACE=1`; no arbitrary command is accepted. The probe always runs a fixed marker, caps stderr capture at 1 MiB, and kills the native job at the 55-second diagnostic deadline. Trace output uses .NET 10's documented `DOTNET_HOST_TRACE`/`DOTNET_HOST_TRACE_VERBOSITY` variables; it does not enable runtime diagnostics IPC.

```powershell
rtk proxy cargo test --manifest-path tools/powershell-headless/Cargo.toml --target-dir src-tauri/target/dotnet-prime/probe-build --features timezone-label-runtime --jobs 2 --offline
rtk proxy cargo run --manifest-path tools/powershell-headless/Cargo.toml --target-dir src-tauri/target/dotnet-prime/probe-build --features timezone-label-runtime --jobs 2 --offline
```

Without features it targets preserved `powershell-trace`; `corelib-runtime`, `com-apiset-runtime`, and `memory-apiset-runtime` select the corresponding earlier candidates. Optional `startup-trace` enables the fixed trusted hook from `diagnostics/` to record first-chance exception stacks; its DLL must match the compiled diagnostic artifact and receives an exact read grant. The passing final candidate contains no hook DLL, and the final run did not enable this feature. Scratch logs remain under `target/dotnet-prime/strict-scratch-<probe-pid>`.

Previously qualified marker candidate hashes (SHA256):

| Artifact                              | SHA256                                                           |
| ------------------------------------- | ---------------------------------------------------------------- |
| pwsh-headless.exe                     | d07b09902b5265f0491ebfa303a0258e6644f3abd6e60e02946219012fdf75ff |
| coreclr.dll                           | 820776914ebcb0a3639be678233bb8c5a3b0fbf913d79d560715a264af0372bb |
| System.Private.CoreLib.dll            | e1336fe0b9d7c33edd0d45065dc6d6d56824c158d1a979d45e0954655ae23401 |
| powershell-corelib-labels-sha256.json | 407e92488b737fa196f10013d86ed6696604c31c9007701e97ab3f9003eda256 |

All 659 manifest entries were independently recomputed and matched. The source diff is five files, 30 inserted lines and nine removed lines; all four patches reverse-check against the built source, and whitespace checks pass. This establishes the fixed-marker compatibility gate only. Full shell command coverage, source provenance equivalence, installed release behavior, and production signing remain unqualified.

The root-owned compatibility harness must grant exact candidate files read-only, enumerate only their containing runtime directories, use private scratch writes, deny all network including host loopback, request no capabilities, retain `ui.disable=true`, and attach the 2 GiB/eight-process native job before invoking managed code. Invoke `pwsh-headless.exe -NoLogo -NoProfile -NonInteractive -Mta -Command "'HELIOS_PRIME_SHELL_OK'"` as the contained child. Host execution or PE inspection is not acceptance.

Documentation consulted: [.NET native hosting](https://github.com/dotnet/docs/blob/main/docs/core/tutorials/netcore-hosting.md) (normal nethost/hostfxr custom-host APIs support framework-dependent deployments only) and the pinned runtime's actual standalone apphost call site/header.
