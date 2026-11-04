"""Trusted, hash-verified entry point. No user code/imports before native limit gate."""
import os
import sys
import time

scratch = sys.argv[1]
gate = os.path.join(scratch, ".limits-ready")
deadline = time.monotonic() + 15
while not os.path.isfile(gate):
    if time.monotonic() >= deadline:
        raise RuntimeError("Native resource limits were not established; analysis refused.")
    time.sleep(0.01)

# Only native-created inputs/script are read after the host attaches the non-inherited job.
import json
import platform
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.stderr.reconfigure(encoding="utf-8", errors="replace")

# CPython 3.13's WMI probe delay-loads unavailable COM services in an AppContainer.
# Select its existing getwindowsversion fallback; never broaden the container policy.
platform._wmi = None
os.environ["PROCESSOR_ARCHITECTURE"] = "AMD64"
os.environ["MPLCONFIGDIR"] = os.path.join(scratch, "matplotlib-cache")
os.environ["MPLBACKEND"] = "Agg"
os.environ["PYTHONDONTWRITEBYTECODE"] = "1"

# Mandatory compatibility probe precedes reading/compiling arbitrary user code.
try:
    import pandas
    import matplotlib
    import openpyxl
    import docx
    import pptx
    import reportlab
except Exception as error:
    print("HELIOS_ANALYSIS_RUNTIME_UNAVAILABLE: Required analysis packages cannot load under the strict Windows process-container policy: " + str(error), file=sys.stderr)
    sys.exit(126)
with open(os.path.join(scratch, ".packages-ready"), "w", encoding="ascii") as marker:
    marker.write("required packages imported")

os.chdir(scratch)
with open("request.json", encoding="utf-8") as stream:
    request = json.load(stream)
with open("analysis.py", encoding="utf-8") as stream:
    code = stream.read()
output_dir = os.path.join(scratch, "outputs")
scope = {"__name__": "__main__", "__file__": os.path.join(scratch, "analysis.py"),
         "inputs": request["inputs"], "output_dir": output_dir,
         "workspace": request.get("workspace")}
exec(compile(code, "analysis.py", "exec"), scope)
