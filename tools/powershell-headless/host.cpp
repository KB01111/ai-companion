// Qualification host: the same standalone startup-info ABI used by .NET apphost.
// No GUI error reporting, browser launch, environment discovery, or runtime fallback.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cstdio>
#include <string>
#include "hostfxr.h"

static bool tracing = false;
static void trace(const char* stage)
{
    if (tracing) {
        std::fprintf(stderr, "HEADLESS_HOST_TRACE: tick=%llu stage=%s\n", GetTickCount64(), stage);
        std::fflush(stderr);
    }
}

int wmain(int argc, wchar_t** argv)
{
    wchar_t enabled[2];
    tracing = GetEnvironmentVariableW(L"HELIOS_HEADLESS_TRACE", enabled, ARRAYSIZE(enabled)) == 1 && enabled[0] == L'1';
    trace("native-entry");
    // A standalone diagnostic probe must establish its native job before .NET runs.
    // The product's existing Python parent already establishes that inherited job.
    wchar_t gate[32768];
    DWORD gate_length = GetEnvironmentVariableW(L"HELIOS_HEADLESS_LIMITS_GATE", gate, ARRAYSIZE(gate));
    if (gate_length >= ARRAYSIZE(gate)) return 123;
    if (gate_length) {
        ULONGLONG deadline = GetTickCount64() + 10000;
        while (GetFileAttributesW(gate) == INVALID_FILE_ATTRIBUTES) {
            if (GetTickCount64() >= deadline) {
                std::fputs("HEADLESS_HOST: native limits gate not established\n", stderr);
                return 123;
            }
            Sleep(10);
        }
    }
    trace("native-limits-ready");
    wchar_t path[32768];
    DWORD length = GetModuleFileNameW(nullptr, path, ARRAYSIZE(path));
    if (length == 0 || length >= ARRAYSIZE(path)) {
        std::fputs("HEADLESS_HOST: invalid executable path\n", stderr);
        return 120;
    }
    std::wstring executable(path, length);
    auto separator = executable.find_last_of(L"\\/");
    if (separator == std::wstring::npos) return 120;
    auto directory = executable.substr(0, separator);
    auto fxr_path = directory + L"\\hostfxr.dll";
    auto app_path = directory + L"\\pwsh.dll";
    HMODULE fxr = LoadLibraryExW(fxr_path.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (!fxr) {
        std::fprintf(stderr, "HEADLESS_HOST: hostfxr load failed win32=%lu\n", GetLastError());
        return 121;
    }
    trace("hostfxr-loaded");
    auto launch = reinterpret_cast<hostfxr_main_startupinfo_fn>(
        GetProcAddress(fxr, "hostfxr_main_startupinfo"));
    if (!launch) {
        std::fputs("HEADLESS_HOST: missing standalone startup-info ABI\n", stderr);
        return 122;
    }
    // apphost passes argv unchanged and the absolute app path separately.
    trace("startupinfo-enter");
    int result = launch(argc, const_cast<const wchar_t**>(argv), executable.c_str(),
        directory.c_str(), app_path.c_str());
    trace("startupinfo-return");
    return result;
}
