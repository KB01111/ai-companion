# pywin32 312 strict Windows qualification candidate

This source build addresses eager optional GUI imports in the Python modules
required by MCP 2.3.0's Windows subprocess transport. It is qualification tooling,
not a product installer or an alternative to the mandatory native MXC launcher.

## Sources and change

- pywin32 tag `b312`, commit `2a277cb5552756c2b4d42b524dc36d25e0bb6354`.
- CPython 3.13.17 headers, commit `64e080d38154391ff2d2caa1161c298bb7cd8f30`;
  generated release `pyconfig.h` and `python313.lib` derived from the matching
  official runtime exports by the parent qualification workflow.
- MSVC 14.51.36231 x64 / Windows SDK 10.0.28000.0, through the explicit environment
  in `tools/powershell-headless/build.py`.

No upstream source functions were modified. `build.py` compiles the complete
upstream source lists for `pywintypes`, `win32api`, `win32job` and
`_win32sysloader`, using the repository's bundled SWIG executable and interface
files. It reproduces the upstream `delay_load_libraries` linker mechanism with
these additional delayed DLLs:

| Module              | Delayed DLLs                                         |
| ------------------- | ---------------------------------------------------- |
| pywintypes313.dll   | USER32, ole32, OLEAUT32                              |
| win32api.pyd        | USER32, SHELL32, POWRPROF (already delayed upstream) |
| win32job.pyd        | USER32                                               |
| _win32sysloader.pyd | None                                                 |

Real Job Object, process, SID, ACL and security descriptor APIs remain compiled
and linked. Delayed optional calls still target the genuine Windows libraries;
they are not emulated. GUI/COM calls that require prohibited libraries remain
unavailable under the unchanged MXC policy and can fail at the delay loader.

## Reproduction and staging

Clone the exact tag into `src-tauri/target/pywin32-prime`, then run the recipe
using the separate build-only interpreter:

```powershell
rtk proxy src-tauri/target/prime-build-tools/Scripts/python.exe tools/pywin32-headless/build.py
```

Outputs and PE dependency reports live in
`src-tauri/target/pywin32-prime/build-headless/`; `manifest.json` records every
payload SHA-256. The build script never modifies an installed application,
candidate runtime, product dispatcher, or source lock.

The qualification owner must separately stage and pin `pywintypes313.dll` beside
the candidate `python.exe`, with the `.pyd` and upstream `.py` files in its
explicit `Lib` path. This uses the original pywintypes loader's runtime-prefix
lookup. It requires neither `.pth` execution nor ambient Python paths. Grant
only the intended candidate DLL; do not also grant another wheel copy.

`contained_smoke.py` is a fixed test body for the native MXC qualification host.
It exercises actual security descriptor/ACL operations, nested Job creation,
assignment, information query/update, and child termination. Do not run it as an
uncontained host test. Import success alone does not qualify subprocess security
or the complete Prime protocol and managed-shell lifecycle.

Build and dependency inspection passed on the qualification machine. Actual
strict-container import and smoke results must be recorded by the parent probe
after staging these exact hashes; no full qualification is claimed here.

The first strict-container run passed `pywintypes` and `win32api` imports but
rejected `win32job` because the direct linker invocation omitted setuptools'
`/EXPORT:PyInit_win32job` behavior. The bundled legacy SWIG emits this initializer
without `__declspec(dllexport)`. The recipe now includes the real initializer
export explicitly for every extension and verifies each PE export table before
publishing the manifest. The corrected build and all four export checks passed;
this changes build plumbing, not the generated module implementation.

The corrected candidate subsequently passed the parent's complete required
`mcp`/`tyro`/`ctypes`/`ssl`/`dill` import stage in the real strict container. The
first direct job smoke then exposed a test argument error: pywin32 312 declares
the job name as ordinary `WCHAR *lpName`, whose upstream SWIG typemap calls
`PyWinObject_AsWCHAR(..., FALSE)` and therefore rejects `None`. The fixture now
uses `CreateJobObject(None, "")`, matching the exact installed MCP 2.3 helper.
Neither pywin32 native source nor MCP helper security behavior was changed.
