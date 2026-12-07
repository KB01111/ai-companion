//! The per-run scratch directories of the harness sidecar.
//!
//! Each run gets `%TEMP%\helios-harness\<run id>`, the only place the sidecar may write, and the
//! run removes it when it ends. A run that never ended (the app was killed, or the machine lost
//! power) leaves its directory behind; [`sweep_stale`] removes those at the next start.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Older than any run: another profile of the app may share the temporary folder and still be
/// running, so only directories nobody can still be using are removed.
const STALE_AFTER: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// The folder holding every run's scratch directory.
pub fn root() -> PathBuf {
    std::env::temp_dir().join("helios-harness")
}

/// Where one run may write.
pub fn for_run(run_id: &str) -> PathBuf {
    root().join(run_id)
}

/// Remove scratch directories left by runs that never ended. Best effort.
pub fn sweep_stale() {
    let removed = sweep(&root(), SystemTime::now(), STALE_AFTER);
    if removed > 0 {
        tracing::info!("removed {removed} leftover harness scratch directories");
    }
}

fn sweep(root: &Path, now: SystemTime, stale_after: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    let mut removed = 0;
    for entry in entries.flatten() {
        // Never follows a link: only real directories this app created are removed.
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.file_type().is_dir() {
            continue;
        }
        let age = meta.modified().ok().and_then(|modified| now.duration_since(modified).ok());
        if age.is_some_and(|age| age >= stale_after) && std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_dir_modified(dir: &Path, when: SystemTime) {
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0200_0000); // FILE_FLAG_BACKUP_SEMANTICS: needed to open a directory
        }
        #[cfg(not(windows))]
        options.write(false).read(true);
        options.open(dir).unwrap().set_modified(when).unwrap();
    }

    #[test]
    fn only_directories_older_than_any_run_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old-run");
        let fresh = dir.path().join("fresh-run");
        std::fs::create_dir_all(old.join("nested")).unwrap();
        std::fs::write(old.join("nested").join("db"), b"x").unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(dir.path().join("a-file"), b"x").unwrap();
        // Pretend it is four days later for the old run only.
        let now = SystemTime::now() + Duration::from_secs(60);
        set_dir_modified(&old, now - Duration::from_secs(4 * 24 * 60 * 60));
        assert_eq!(sweep(dir.path(), now, STALE_AFTER), 1);
        assert!(!old.exists());
        assert!(fresh.exists(), "a directory another running instance may use stays");
        assert!(dir.path().join("a-file").exists(), "only directories are removed");
        assert_eq!(sweep(&dir.path().join("missing"), now, STALE_AFTER), 0);
    }

    #[test]
    fn each_run_writes_under_the_shared_root() {
        assert_eq!(for_run("run-1"), root().join("run-1"));
        assert!(root().ends_with("helios-harness"));
    }
}
