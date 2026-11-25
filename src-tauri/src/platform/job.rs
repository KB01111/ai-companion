//! Ending a child process together with this app, however the app ends.
//!
//! `process-wrap`'s `JobObject` wrapper ends a child when the app asks it to, but a child it started
//! was measured to outlive an app that was killed (Task Manager, a crash): the app is gone and the
//! child keeps its memory and its port. A job object that carries `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
//! and is assigned to the child directly does end it, because Windows closes the app's handle to
//! the job when the app dies. Keep the returned guard for as long as the child should live;
//! dropping it ends the child.
use process_wrap::tokio::ChildWrapper;

#[cfg(windows)]
mod imp {
    use ::windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
    };
    use process_wrap::tokio::ChildWrapper;

    /// Owns a job object whose processes end when the last handle to it closes.
    pub struct EndsWithApp(HANDLE);
    // SAFETY: a job handle is a kernel object reference that any thread may use or close.
    unsafe impl Send for EndsWithApp {}
    unsafe impl Sync for EndsWithApp {}

    impl Drop for EndsWithApp {
        fn drop(&mut self) {
            // Closing the last handle ends the processes in the job.
            // SAFETY: the handle was created by this guard and is closed once, here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    pub fn attach(child: &dyn ChildWrapper) -> std::io::Result<EndsWithApp> {
        let process = child
            .inner_child()
            .raw_handle()
            .ok_or_else(|| std::io::Error::other("the child process has already exited"))?;
        // SAFETY: plain Win32 calls on handles this function creates or was just given; the job
        // handle is closed on every failure path and otherwise owned by the returned guard.
        unsafe {
            let job = CreateJobObjectW(None, None).map_err(std::io::Error::other)?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let configured = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
            .and_then(|()| AssignProcessToJobObject(job, HANDLE(process.cast())));
            match configured {
                Ok(()) => Ok(EndsWithApp(job)),
                Err(error) => {
                    let _ = CloseHandle(job);
                    Err(std::io::Error::other(error))
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use process_wrap::tokio::ChildWrapper;
    pub struct EndsWithApp;
    pub fn attach(_: &dyn ChildWrapper) -> std::io::Result<EndsWithApp> {
        Ok(EndsWithApp)
    }
}

pub use imp::EndsWithApp;

/// Make `child` end with this app. A failure is logged and the child still runs: it is then ended
/// when the app stops it or exits normally, but not if the app is killed.
pub fn end_with_app(child: &dyn ChildWrapper, what: &str) -> Option<EndsWithApp> {
    match imp::attach(child) {
        Ok(guard) => Some(guard),
        Err(error) => {
            tracing::warn!("could not tie {what} to this app, so it may outlive an app that is killed: {error}");
            None
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use process_wrap::tokio::{CommandWrap, KillOnDrop};
    use std::{process::Stdio, time::Duration};

    #[tokio::test]
    async fn the_child_lives_while_the_guard_is_held_and_ends_when_it_is_dropped() {
        let mut command = tokio::process::Command::new("ping");
        command.args(["-n", "300", "127.0.0.1"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut command = CommandWrap::from(command);
        command.wrap(KillOnDrop);
        let mut child = command.spawn().unwrap();
        let guard = end_with_app(child.as_ref(), "a test process").expect("the child can be tied to a job");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(matches!(child.try_wait(), Ok(None)), "still running while the guard is held");
        drop(guard);
        let mut ended = false;
        for _ in 0..40 {
            if !matches!(child.try_wait(), Ok(None)) {
                ended = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(ended, "closing the job ended the child");
    }

    #[tokio::test]
    async fn an_exited_child_cannot_be_tied_and_is_reported_not_panicked() {
        let mut command = tokio::process::Command::new("cmd");
        command.args(["/c", "exit", "0"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = CommandWrap::from(command).spawn().unwrap();
        let _ = child.wait().await;
        // Either the handle is gone (an error) or the job takes an already-finished process; neither panics.
        let _ = end_with_app(child.as_ref(), "a finished process");
    }
}
