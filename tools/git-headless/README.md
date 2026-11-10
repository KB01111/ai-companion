# Native local Git compatibility candidate

Qualification tooling only. This builds Git from real upstream source for the
strict Windows MXC gate. It does not activate a product runtime, install tools,
change permissions, or qualify an unrestricted host run as sandbox acceptance.

## Pinned sources and dependencies

| Input               | Identity                                                                                    |
| ------------------- | ------------------------------------------------------------------------------------------- |
| Git for Windows     | `v2.54.0.windows.1`, commit `2b8a3ab140826ac423c2845ef81d4c6ac4f7bf3c`                      |
| zlib                | `v1.4`, commit `99623ef7097352da7993ba614161fd6a311e046e`, compiled statically              |
| Compiler            | MSVC 14.51.36231 x64, Windows SDK 10.0.28000.0                                              |
| Build orchestration | Separate `prime-build-tools` Python; it supplies no product interpreter                     |
| C runtime           | `vcruntime140.dll` from the exact locked CPython 3.13.17 core, hash verified before copying |

Sources are [Git for Windows](https://github.com/git-for-windows/git/tree/v2.54.0.windows.1)
and [zlib](https://github.com/madler/zlib/tree/v1.4). The source helper verifies
both commits and the exact reviewed Git source patch before compiling. The
generated manifest records payload hashes, patch hash, compiler/build-tool
hashes, and inspected native dependencies.

## Integration patch

`local-only.patch` is separate from Helios application code. It changes five
upstream files behind the explicit `HELIOS_LOCAL_GIT` definition:

- `compat/poll/poll.c`: use the actual Kernel32 `WaitForMultipleObjects` on the
  original native event/pipe handles with the original timeout. Preserve socket
  readiness registration and pipe readiness checks. The optional GUI message
  pump is excluded because this distribution has no GUI. Native wait errors
  fail with `errno` after socket-event cleanup; oversized descriptor lists fail.
- `run-command.c`: reject POSIX shell command preparation with an explicit error.
- `compat/mingw.c`: reject detected shebang script interpreters before interpreter
  lookup. No PowerShell substitution or ambient interpreter fallback occurs.
- `connect.c`: after the original file transport policy check, construct native
  arguments for the exact default `git-upload-pack` and `git-receive-pack`
  commands. Pass the repository path as one argument without shell parsing.
  For decoded `file:///D:/...` URLs only, remove the leading slash from an
  absolute ASCII drive-letter path before passing the native argument. This
  replaces the shell's former drive-path conversion; UNC, ordinary local paths,
  drive-relative paths, and all other URL forms retain the upstream parser's
  result. URL decoding is still performed once by the upstream parser.
  Preserve protocol negotiation, repository environment removal, option-like
  path rejection, and child cleanup. Reject custom local transport command
  strings explicitly. SSH and other protocol branches retain their checks.
- `exec-cmd.c`: internal `git_cmd` children and `execv_git_cmd` execute the same
  absolute Git executable captured from the Windows CRT's authoritative
  `_wpgmptr`. Missing resolution fails closed; neither caller-supplied `argv[0]`
  nor a bare `git` lookup is accepted. The build requires `RUNTIME_PREFIX` and
  `HAVE_WPGMPTR` to prevent an unsupported platform fallback.

Git repository integrity checks, permissions, object formats, compression,
hashing, native builtins, and native subprocess implementation remain real.
No WinAPI functions are stubbed and no container policy is changed.

## Build-time shell versus runtime shell

`SH_EXE` is explicitly `C:/Program Files/Git/bin/sh.exe` for trusted build-time
source generation. Its hash is recorded. This path is not packaged as a runtime
dependency. Upstream CMake sets `SHELL_PATH=/bin/sh` for generated shell scripts;
on Windows, upstream `git_shell_path()` would otherwise search `PATH` for `sh`.
The local-only source guard instead terminates with a clear unsupported-helper
error. Neither the build shell nor ambient shells become runtime fallbacks.

## Local-only scope

The candidate contains the genuine Git executable and standard templates for
local `init`, index/object operations, commits, checkout/worktrees, diff and patch
application. The strict qualification owner must exercise these operations.

Normal CMake configuration excludes optional CURL/EXPAT network helpers,
gettext translation catalogs, iconv encoding conversion and PCRE2 regex support.
The core uses upstream SHA1 collision detection and internal SHA256, not a
substitute hashing implementation. No optional exclusion grants network access.

POSIX hooks, `!` aliases, shell-based filters, shell scripts and Perl/Python
helpers are not supported in this distribution. In particular, upstream
`connect.c` normally constructs a shell command even for local/file transport;
the narrow native argument adaptation above permits the default builtins while
preserving `transport_check_allowed("file")`. Do not silently skip hooks or
redirect them to PowerShell. Remote publishing and credential helpers are
outside this gate; the receive-pack argument seam does not qualify publishing.

## Reproduce

Use the existing source directories if already present; do not repeat a clone
or overwrite a working candidate. For a fresh owned build directory:

```powershell
rtk git clone --depth 1 --branch v2.54.0.windows.1 https://github.com/git-for-windows/git src-tauri/target/git-prime/source
rtk git clone --depth 1 --branch v1.4 https://github.com/madler/zlib src-tauri/target/git-prime/zlib
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/git-headless/build.py zlib
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/git-headless/build.py patch
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/git-headless/build.py configure
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/git-headless/build.py build
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/git-headless/build.py package
```

The shared explicit compiler environment lives in
`tools/powershell-headless/build.py`. Compilation uses two parallel jobs. It does
not invoke the newly built Git on the unrestricted host as an acceptance test.

## Artifacts and evidence

- `src-tauri/target/git-prime/payload/`: copy this entire directory to the
  candidate's `git/` directory, preserving `bin/` and `share/` layout.
- `src-tauri/target/git-prime/manifest.json`: pin and verify every payload file;
  grant exact files read-only. Writable repository data belongs in private
  scratch only.
- Launch the absolute `git/bin/git.exe` path. Preserve the gate's environment
  allowlist, networking denial, UI prohibition, and pre-code native Job limits.
- Native PE inspection rejects unexpected dependencies before manifest output.
  Observed patched executable imports only WS2_32, ntdll, Kernel32, Advapi32,
  the packaged VCRUNTIME140 and Windows UCRT API sets. The initial unpatched
  MSVC executable imported USER32 through Git's own poll message pump.

Source builds and PE checks passed. Real contained local repository operations,
patch handling, private checkout, pipe readiness/timeout behavior, teardown,
and explicit unsupported-helper errors remain the qualification host's gate.
Import inspection alone is not a compatibility pass.

## Required contained transport comparisons

The qualification host should compare these outcomes within the unchanged
strict container, using only private scratch repositories and the absolute
managed executable:

- Clone a committed source with `--no-local --no-hardlinks --no-checkout`, then
  detach checkout at the captured commit. Confirm uncommitted source files are
  absent, object storage contains no alternates or hardlinks, and diff/apply
  preserves exact expected content. Repeat using an explicit `file://` URL.
- Include spaces and shell metacharacters in the source directory name to
  exercise native argument preservation without executing any command text.
- Set `-c protocol.file.allow=never` and confirm clone is rejected by the
  existing file policy check before transport startup.
- Supply a custom `--upload-pack` command and confirm the explicit unsupported
  local transport error. No shell or alternate executable may be launched.
- Confirm `!` aliases and POSIX hooks fail clearly, with no ambient interpreter
  lookup. Exercise clone with a curated empty executable search path to confirm
  internal Git children resolve the managed executable itself.

These checks are acceptance requirements, not claims about an unrestricted
host test. Parent Job teardown remains mandatory for every child process.
