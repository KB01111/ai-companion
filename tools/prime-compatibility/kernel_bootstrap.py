"""Trusted qualification bootstrap; the native job gate precedes all kernel imports."""
import os
import sys
import time

scratch = sys.argv[1]
deadline = time.monotonic() + 15
while not os.path.isfile(os.path.join(scratch, ".limits-ready")):
    if time.monotonic() >= deadline:
        raise RuntimeError("Native resource limits were not established")
    time.sleep(0.01)

import platform

platform._wmi = None
root = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(root, "Lib"))
os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
os.environ["PROCESSOR_ARCHITECTURE"] = "AMD64"
os.chdir(scratch)
import ctypes
import ssl
import dill
import asyncio
from mxc_asyncio import MxcEventLoopPolicy

asyncio.set_event_loop_policy(MxcEventLoopPolicy())
import faulthandler

startup_trace = open(os.path.join(scratch, "kernel-stack.txt"), "w", encoding="utf-8")
faulthandler.dump_traceback_later(3, file=startup_trace)

def stage(message):
    with open(os.path.join(scratch, "kernel-stages.txt"), "a", encoding="utf-8") as output:
        output.write(message + "\n")

original_new_loop = asyncio.new_event_loop
def traced_new_loop():
    stage("event-loop-creating")
    loop = original_new_loop()
    faulthandler.cancel_dump_traceback_later()
    stage("event-loop-created")
    return loop
asyncio.new_event_loop = traced_new_loop

try:
    stage("rlm-importing")
    from rlm import repl
    stage("rlm-imported")
    # The host has attached a noninherited kill-on-close job before this gate.
    repl.main(external_lifecycle=True)
except BaseException:
    import traceback
    with open(os.path.join(scratch, "kernel-startup-error.txt"), "w", encoding="utf-8") as error_file:
        error_file.write(traceback.format_exc(limit=12)[:65536])
    raise
