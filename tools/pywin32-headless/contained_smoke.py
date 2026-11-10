"""Fixed qualification program. Execute only inside the host-gated MXC kernel.

No standalone main: the native qualification host must stage/hash/allowlist this
file and call exercise() after its mandatory Job assignment. Never run as a host
Python smoke test: that would not establish compatibility or containment.
"""
def exercise():
    import subprocess
    import sys
    import pywintypes
    import win32api
    import win32con
    import win32job

    assert win32job.IsProcessInJob(win32api.GetCurrentProcess(), None)
    # These are actual Windows security types and ACL operations, not shims.
    sid = pywintypes.SID()
    sid.Initialize((0, 0, 0, 0, 0, 5), 1)
    sid.SetSubAuthority(0, 18)
    acl = pywintypes.ACL()
    acl.AddAccessAllowedAce(2, win32con.GENERIC_READ, sid)
    descriptor = pywintypes.SECURITY_DESCRIPTOR()
    descriptor.SetSecurityDescriptorDacl(True, acl, False)
    assert descriptor.GetSecurityDescriptorDacl().GetAceCount() == 1

    # b312's WCHAR *lpName typemap rejects None. MCP 2.3 uses the empty string
    # for the unnamed Windows job, retaining its real native behavior.
    job = win32job.CreateJobObject(None, "")
    child = None
    process = None
    try:
        info = win32job.QueryInformationJobObject(job, win32job.JobObjectExtendedLimitInformation)
        info["BasicLimitInformation"]["LimitFlags"] |= win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        win32job.SetInformationJobObject(job, win32job.JobObjectExtendedLimitInformation, info)
        observed = win32job.QueryInformationJobObject(job, win32job.JobObjectExtendedLimitInformation)
        assert observed["BasicLimitInformation"]["LimitFlags"] & win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        # The mandatory outer host Job already contains this child at creation;
        # this test additionally proves the nested pywin32 assignment APIs work.
        child = subprocess.Popen([sys.executable, "-I", "-B", "-c", "import time; time.sleep(120)"])
        process = win32api.OpenProcess(win32con.PROCESS_SET_QUOTA | win32con.PROCESS_TERMINATE | win32con.SYNCHRONIZE | 0x1000, False, child.pid)  # PROCESS_QUERY_LIMITED_INFORMATION for IsProcessInJob
        win32job.AssignProcessToJobObject(job, process)
        assert win32job.IsProcessInJob(process, job)
        assert child.poll() is None
        win32job.TerminateJobObject(job, 37)
        assert child.wait(timeout=5) == 37
    finally:
        job.Close()
        if process is not None:
            process.Close()
        if child is not None and child.poll() is None:
            child.kill()
            child.wait(timeout=5)
    print("HELIOS_PYWIN32_REAL_SECURITY_AND_JOBS_OK", flush=True)


def exercise_mcp():
    """Assert MCP 2.3's real best-effort helpers actually established the job."""
    import subprocess
    import sys
    import win32api
    import win32job
    from mcp.os.win32 import utilities as windows

    job = windows._create_job_object()
    assert job is not None, "MCP could not create its real kill-on-close Job"
    child = None
    wrapper = None
    process_handle = None
    try:
        child = subprocess.Popen([sys.executable, "-I", "-B", "-c", "import time; time.sleep(120)"], creationflags=subprocess.CREATE_NO_WINDOW)
        wrapper = windows.FallbackProcess(child)
        windows._maybe_assign_process_to_job(wrapper, job)
        # The helper swallows native errors, so its return value is insufficient.
        assert windows._process_jobs.get(wrapper) is job, "MCP silently lost job assignment"
        process_handle = win32api.OpenProcess(0x1000, False, child.pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        assert win32job.IsProcessInJob(process_handle, job)
        assert child.poll() is None
        windows.close_process_job(wrapper)
        assert wrapper not in windows._process_jobs
        exit_code = child.wait(timeout=5)
        print("HELIOS_MCP_REAL_JOB_CLOSE_EXIT=" + str(exit_code), flush=True)
    finally:
        if wrapper is not None:
            windows.close_process_job(wrapper)
        windows._close_job_handle(job)  # Upstream tolerates an already-closed handle.
        if process_handle is not None:
            process_handle.Close()
        if child is not None and child.poll() is None:
            child.kill()
            child.wait(timeout=5)
    print("HELIOS_MCP_REAL_JOB_CLOSE_OK", flush=True)
