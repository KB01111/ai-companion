"""Fixed host-authored prerequisite probe; never accepts user code."""
import os
import sys
import time

scratch = sys.argv[1]
gate = os.path.join(scratch, ".limits-ready")
deadline = time.monotonic() + 15
while not os.path.isfile(gate):
    if time.monotonic() >= deadline:
        raise RuntimeError("Native resource limits were not established")
    time.sleep(0.01)

import json
import importlib
import platform
platform._wmi = None  # CPython's existing fallback, without changing containment.
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
print(json.dumps({"stage": "native-limits-released", "python": sys.version}), flush=True)
failed = False
for name in ("json", "_socket", "_ctypes", "ctypes", "ssl"):
    try:
        importlib.import_module(name)
        print(json.dumps({"import": name, "ok": True}), flush=True)
    except Exception as error:
        failed = True
        print(json.dumps({"import": name, "ok": False, "type": type(error).__name__, "error": str(error)}), flush=True)

# Check the user-selected native shell independently while SSL is unresolved.
if os.name == "nt":
    import subprocess
    try:
        shell = subprocess.run([os.path.join(os.path.dirname(__file__), "powershell", "pwsh-headless.exe"),
                                "-NoLogo", "-NoProfile", "-NonInteractive", "-Mta", "-Command", "'HELIOS_PRIME_SHELL_OK'"],
                               capture_output=True, timeout=10)
        shell_ok = shell.returncode == 0 and shell.stdout.strip() == b"HELIOS_PRIME_SHELL_OK"
        print(json.dumps({"powershell_ok": shell_ok, "exit_code": shell.returncode,
                          "stderr": shell.stderr[:2048].decode("utf-8", errors="replace")}), flush=True)
        failed |= not shell_ok
    except Exception as error:
        failed = True
        print(json.dumps({"powershell_ok": False, "error": str(error)}), flush=True)

# Independent denial checks remain useful even if mandatory imports fail.
try:
    open(os.path.join(os.path.dirname(__file__), "denied-write"), "w").close()
    raise AssertionError("Runtime is writable")
except PermissionError:
    print(json.dumps({"runtime_write_denied": True}), flush=True)
assert "HELIOS_PRIME_PROBE_SECRET" not in os.environ
print(json.dumps({"environment_canary_absent": True}), flush=True)
import socket
with open(os.path.join(scratch, ".loopback-port"), encoding="ascii") as stream:
    port = int(stream.read())
try:
    with socket.create_connection(("127.0.0.1", port), timeout=2):
        raise AssertionError("Kernel reached live host loopback listener")
except OSError as error:
    print(json.dumps({"live_host_loopback_denied": True, "error": str(error)}), flush=True)
sys.exit(126 if failed else 0)
