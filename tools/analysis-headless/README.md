# Windows analysis extensions

`runtime-overlays.zip` contains four native extensions for CPython 3.13 x64. Their Windows GUI imports resolve only if called, so the modules can initialize under the app's Win32k prohibition. The analysis runtime verifies the original archives before applying these replacements and verifies the entire finished tree before installing it. The exact member digests and sizes are in [the runtime lock](../../src-tauri/analysis-runtime.lock.json).

The ZIP has SHA-256 `6d73279385f6261164c467a8db70c73b24fe2fab06a61569ff1fde4369b73351`. It uses deflate, sorted member paths and a timestamp of 1980-01-01. The four names match their installed paths in the lock. The old Prime toolchain and the rebuilt analysis extensions use the same `_ctypes.pyd` bytes from [the Prime runtime overlay](../prime-compatibility/runtime-overlays.zip). Its [source patch](../prime-compatibility/cpython-ctypes-headless.patch) delays OLE resolution.

## Matplotlib 3.11.2

Use the VS 18 x64 developer prompt with MSVC 14.52.37025 and the following inputs.

| Input                                                                                     | SHA-256                                                            |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| `_c_internal_utils.cpp` from Matplotlib commit `d3ca9172e392048ec242b90e8423e88d1a3000b2` | `42473948f74dffdf545648b40074f95c4463d1e935a47e7d2c16bf6c6b731c18` |
| CPython 3.13.17 x64 NuGet SDK `python.3.13.17.nupkg`                                      | `dce409744b088f94c6e37ba41f8100c384c27e029e843237364c602d30d475e5` |
| `pybind11-3.0.1-py3-none-any.whl`                                                         | `aa8f0aa6e0a94d3b64adfc38f560f33f15e589be2175e103c0a33c6bce55ee89` |

Compile the upstream source with the SDK's `tools\include` and `tools\libs` and pybind11's `pybind11\include`.

```bat
cl /nologo /LD /MT /O2 /EHsc /std:c++17 /guard:cf /I"%PY_SDK%\tools\include" /I"%PYBIND_INCLUDE%" _c_internal_utils.cpp /link /LIBPATH:"%PY_SDK%\tools\libs" python313.lib ole32.lib shell32.lib user32.lib delayimp.lib /DELAYLOAD:ole32.dll /DELAYLOAD:SHELL32.dll /DELAYLOAD:USER32.dll /DYNAMICBASE /NXCOMPAT /guard:cf /OUT:_c_internal_utils.cp313-win_amd64.pyd
```

## Pillow 13.0.0

Use the upstream Pillow source archive at tag `13.0.0`, commit `293218ad059d994baf1777d882911bed6a49704a`, SHA-256 `99aad35fa52284ca1e0213927e2e8caf012289a8eef11eb6df26cbdbf94e859b`. Run `winbuild/build_prepare.py --nmake --no-imagequant --architecture AMD64` and build the dependencies using the generated scripts. Use the same VS and CPython SDK as Matplotlib. The build used CMake 4.3.3, NASM 2.16.03, Meson 1.12.1, the VS Ninja, and Git for Windows' Perl. The libavif script uses libaom `03087864cf4bea6abb0d28f95cf7843511413d8f` and dav1d 1.5.3 at `b546257f770768b2c88258c533da38b91a06f737`.

Use preinstalled Rust and Meson and omit the generated libavif script's `rustup update` and `pip install meson` lines. Pass `-DPERL_EXECUTABLE` with the full Perl path, and keep the build environment's `PATH` short enough for NMake and cmd.exe. In dav1d's `include/compat/msvc/stdatomic.h`, guard `__has_include_next` with a nested `#ifdef __clang__` so MSVC does not parse the Clang-only macro. Keep the existing Clang and native MSVC implementations. After sourcing the generated dependency environment, build the wheel with these settings.

```bat
set "LINK=delayimp.lib /DELAYLOAD:USER32.dll /DELAYLOAD:GDI32.dll"
python -m pip wheel . --no-deps -C raqm=enable -C raqm=vendor -C fribidi=vendor -C imagequant=disable
```

The built wheel SHA-256 was `ce274f2ec888b08f853f1a924a38daa8384aac35ce4b678dca665cd228b02c62`. Extract only `PIL/_imaging.cp313-win_amd64.pyd` and `PIL/_imagingcms.cp313-win_amd64.pyd` under `Lib/` in the ZIP. FriBiDi uses Pillow's runtime-loading shim. The app ships no FriBiDi DLL in this overlay. Raqm and Unicode notices accompany the existing Pillow and system codec notices.

For a rebuild, inspect eager and delayed import tables with `dumpbin /imports`, regenerate the runtime lock using the exact pinned base archives and run the [native output and isolation tests](../../docs/analysis-runtime.md). The published hashes identify the tested bytes. Byte-for-byte reproduction of the complete compiler output has yet to be verified.
