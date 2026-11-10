# Prime Windows compatibility and package preparation

This directory contains build and qualification tools. The application never
executes these scripts, installs packages, or discovers a host Python or shell.
The runtime adapter is in `src-tauri/src/agent/prime`; Prime source and its
separate integration patches are in `src-tauri/vendor`.

The approved Windows shell is native PowerShell. The original MSYS Git Bash
failed its real MXC startup test because its IPC namespace was denied. There is
no Git Bash, host execution, networking, or UI-policy fallback.

## Source identities

| Component                        | Pinned source                                                             |
| -------------------------------- | ------------------------------------------------------------------------- |
| Prime 0.10.2                     | `74591cddef28d11249c3171112114fc4755375d7`                                |
| CPython 3.13.17                  | `64e080d38154391ff2d2caa1161c298bb7cd8f30`                                |
| CPython libffi build input       | `94cb9a1c7feb608adf2b9f8fe2dbd6925ffbf90d`                                |
| OpenSSL 3.5.9                    | `45e844fa2a14ec92d146bd8f5778ac130b6625fb`                                |
| cryptography 50.0.2              | `4dda5c7fe4ae71b8925f2551910a0ef959df9c7a`                                |
| CFFI 2.1.1                       | `fd33e7700f0ebafe6f30bd5053f13327221b77a2`                                |
| pywin32 312                      | `2a277cb5552756c2b4d42b524dc36d25e0bb6354`                                |
| PowerShell 7.6.9 official ZIP    | SHA256 `ce7484804c0f0ad4dda10c958e71acdaf7eebfb22505c1b480f89e0e9f1da94d` |
| PowerShell 7.6.9 source engine   | `bf5fc434120666e5f1a8d1dfd6ecac7efc17a4be`                                |
| .NET runtime 10.0.14             | `6aa72daa24f66c01c3d7b6a32519e9d21396deec`                                |
| Git for Windows 2.54.0.windows.1 | `2b8a3ab140826ac423c2845ef81d4c6ac4f7bf3c`                                |
| zlib 1.4                         | `99623ef7097352da7993ba614161fd6a311e046e`                                |

`python-wheels.lock.json` records all 33 CPython 3.13 / Windows x64 wheel inputs;
`python-requirements.lock` is their pip download hash lock. The dedicated core
ZIP comes from the existing `src-tauri/analysis-runtime.lock.json`; it is
downloaded and each selected member verified at build time. No installed Helios
runtime is required. The build-only interpreter and compiler are not packaged.

`native-composition.lock.json` binds every selected source-built Python/Git
artifact to reviewed filenames, sizes and SHA256 values. Adjacent build receipts
must match that complete set and cannot authorize new bytes. PowerShell has its
own source-controlled composition lock. A rebuild that changes bytes requires a
deliberate lock review and fresh qualification before activation.

The current shell candidate also rebuilds PowerShell's native command processor
with console-only classification and redirected I/O. Its separate source patch,
.NET SDK pin and locked NuGet graphs are documented in
`tools/powershell-headless/README.md`. The launcher supplies a fixed `.EXE`
`PATHEXT`; it never inherits the host's command extensions.

## Build preparation

Normal Windows development and packaging use `pnpm tauri dev`, `pnpm tauri build`
or `pnpm tauri bundle`. These prepare and verify the dedicated runtime before
invoking Tauri. `pnpm prime:prepare` performs only preparation and writes
`src-tauri/target/prime-build.json`; `HELIOS_PRIME_BUILD_RUNTIME` can select an
already prepared directory, which is checked against every compiled file pin.

`assemble_distribution.py` downloads the official core ZIP, PowerShell ZIP and
33 locked wheels using the explicit URLs, sizes and SHA256 values in
`runtime-distribution.lock.json`. It copies 23 repository resources and 45 native
overlays from `runtime-overlays.zip`, including Git/zlib source archives and
licences. The overlays are the outputs of the source recipes below; their
individual pins remain in `src-tauri/prime-runtime.lock.json` and the composition
locks. The distribution lock also binds the exact payload-manifest digest.
Preparation validates all archive paths and publishes a new directory only
after all 1,869 payload files match. Nothing is downloaded by the installed app.

The normal build bootstraps its build-only interpreter from the existing pinned
CPython ZIP and needs no user-installed Python, Git Bash, or native overlay
compiler caches. Downloads are cached by SHA256. The standalone assembler's
`--offline` mode requires those archives to be present and still verifies them.

### Rebuilding native overlays

Use the existing verified source directories under `src-tauri/target` when
resuming. Do not overwrite a source checkout or candidate. On a clean builder,
clone the repositories above at the exact revisions into `cpython-prime`,
`openssl-prime`, `cryptography-prime`, `cffi-prime`, and `pywin32-prime`;
CPython's libffi input goes in `cpython-prime/externals/libffi-3.4.4`.
The recipes verify these revisions before compiling. Preserve LF source bytes.

Prepare a separate build-tools environment with Python, pip, maturin 1.14.1 and
setuptools 82.0.1 in `src-tauri/target/prime-build-tools`. Download the locked
wheels into `src-tauri/target/prime-wheels`, for example:

```powershell
rtk proxy python -m pip download --require-hashes --only-binary=:all: --platform win_amd64 --python-version 3.13 --implementation cp --abi cp313 --dest src-tauri/target/prime-wheels -r tools/prime-compatibility/python-requirements.lock
rtk proxy powershell -NoProfile -File scripts/prepare-prime-probe.ps1
rtk proxy powershell -NoProfile -File tools/prime-compatibility/build_ctypes.ps1
rtk proxy python tools/prime-compatibility/build_openssl.py
rtk proxy python tools/prime-compatibility/build_crypto.py
rtk proxy python tools/prime-compatibility/build_cffi.py
rtk proxy python tools/pywin32-headless/build.py
```

OpenSSL needs the build-only Strawberry Perl 5.42.3.1 archive named and hash
checked in its recipe, extracted into `target/prime-perl`. Cryptography's wheel
must be extracted into `target/prime-crypto-stage` after a successful build.
CFFI's upstream repository includes the original `win64.obj`; the recipe checks
tracked source modifications. The CPython recipe generates its exact import
library from the verified official interpreter and generates release headers
without rebuilding the interpreter.

Build the managed shell using [its source recipe](../powershell-headless/README.md),
and native local Git using [its source recipe](../git-headless/README.md).
These document the precise compiler/SDK inputs used by this qualification.
Current recipes require that Windows development toolchain; they do not claim
to support arbitrary compiler installations. Rust remains 1.95.0.

Once every source build has succeeded, assemble a **new** owned directory:

```powershell
rtk proxy python tools/prime-compatibility/prepare_runtime.py --output src-tauri/target/prime-runtime-release
rtk proxy node scripts/prime-preview-config.mjs src-tauri/target/prime-preview.json D:/D-Projekt/KB-LLM/src-tauri/target/prime-runtime-release
rtk proxy pnpm prime:qualify -RuntimeRoot D:/D-Projekt/KB-LLM/src-tauri/target/prime-runtime-release
rtk proxy pnpm tauri build --config src-tauri/target/prime-preview.json
```

Use the actual absolute package path on your builder. Preparation refuses an
existing destination. It checks locked inputs, extracts dependency wheels,
applies the separately recorded Click patch, overlays the real source-built
native modules, and copies current vendored Python and host resources. The
generated `src-tauri/prime-runtime.lock.json` becomes **compiled** authority;
never replace it from an installed receipt. Await preparation completion before
compiling. Preview configuration verifies every package byte again, selects the
optional Cargo feature, and maps the whole tree to `$RESOURCE/prime-runtime`.
The primary Windows build enables `prime-runtime` by default. The historical
`prime-runtime-preview` feature name is an alias for qualification scripts.

Preparation validates canonical Windows-safe paths and source/destination
containment before copying any manifest member. Its focused tests exercise
traversal, ADS, drive paths, case/normalized aliases, symlink archive entries,
changed binaries and forged adjacent receipts. Complete original Git and zlib
source archives, the local-only patch and build instructions are distributed
beside their licences in the package.

## Compatibility patches

- `_ctypes`: delay-load real OLE libraries through the upstream linker seam.
- OpenSSL: supported OneCore target, real crypto/TLS implementations.
- cryptography: unchanged source with dynamic OneCore OpenSSL.
- CFFI: unchanged backend with upstream `CFFI_MESSAGEBOX=0`.
- pywin32: complete selected MCP-required modules; optional UI/COM libraries
  delayed, real ACL/Job implementations and exports preserved.
- Click: remove an unused eager Shell32 binding; console behavior is retained.
- CPython asyncio: `mxc_asyncio.py` replaces its socketpair wakeup with a real
  unnamed Windows Event and existing IOCP wait registration. Registrations drain
  before closing the event. Kernel networking stays denied.
- PowerShell/.NET and native Git: separately documented source patches in their
  own directories. No fake WinAPI implementations are used.

## Evidence and limits

The combined real MXC gate passed with required imports, protocol handshake,
variable persistence, host bridge, PowerShell, native Git private local/file URL
clones and diff/apply, real ACL/nested Jobs, IOCP stress, running interruption,
snapshot/fresh-process restore, and shell/Python descendant termination. Both
descendants were held alive and verified members of Helios's limiting Job
before teardown. Network/loopback/UI denial and exact runtime read grants were
retained. `official-composition-gate-2.log` under the ignored qualification
target records the source-JIT composition run.

Eight qualification unit tests cover bounded/malformed framing, aggregate
output, expired deadlines, immutable assets and bounded no-follow diagnostics.
These are separate from the production adapter's tests. The adapter must pass
its real MXC qualification after packaging; neither a successful diagnostic
probe nor source compilation establishes installed acceptance. Product
dispatcher, provider accounting, profiles, memory, installer upgrade/recovery,
and power measurements have their own remaining gates in the approved plan.
