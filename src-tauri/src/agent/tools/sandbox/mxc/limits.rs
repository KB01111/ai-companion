//! Native, host-owned limits. The trusted interpreter waits until assignment succeeds.
use crate::agent::tools::ToolError;
use std::{mem::size_of, path::Path};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::*,
        Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
    },
};

pub struct ProcessLimits(HANDLE);
impl Drop for ProcessLimits {
    fn drop(&mut self) {
        // SAFETY: our unnamed, noninherited job handle; all descendants belong to it.
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
            let _ = CloseHandle(self.0);
        }
    }
}
impl ProcessLimits {
    pub fn attach(pid: u32, memory: usize) -> Result<Self, ToolError> {
        let unsupported = || {
            ToolError::Denied("This Windows host could not enforce analysis memory/process limits. Analysis was stopped before user code. Enable a supported Windows process container and try again.".into())
        };
        // SAFETY: owned handles, exact structure length; no handles inherited by the sandbox.
        unsafe {
            let handle = CreateJobObjectW(None, None).map_err(|_| unsupported())?;
            let job = Self(handle);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            info.BasicLimitInformation.ActiveProcessLimit = 1;
            info.ProcessMemoryLimit = memory;
            info.JobMemoryLimit = memory;
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|_| unsupported())?;
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid).map_err(|_| unsupported())?;
            let result = AssignProcessToJobObject(handle, process);
            let _ = CloseHandle(process);
            result.map_err(|_| unsupported())?;
            Ok(job)
        }
    }
}
/// Best-effort stop policy, sampled by the host. This is not a filesystem quota.
pub fn scratch_usage(root: &Path, bytes: u64, files: usize) -> Result<(), ToolError> {
    let failed = || {
        ToolError::Failed(
            "Analysis exceeded its scratch file/byte limit or created a link. No outputs were promoted.".into(),
        )
    };
    let mut pending = vec![root.to_path_buf()];
    let mut count = 0usize;
    let mut size = 0u64;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).map_err(|_| failed())? {
            let path = entry.map_err(|_| failed())?.path();
            // Files may disappear during a scan; the final promotion scan is strict.
            let metadata = match crate::analysis::runtime::plain_metadata(&path) {
                Ok(m) => m,
                Err(_) if !path.exists() => continue,
                Err(_) => return Err(failed()),
            };
            count += 1;
            size = size.saturating_add(metadata.len());
            if count > files || size > bytes {
                return Err(failed());
            }
            if metadata.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}
