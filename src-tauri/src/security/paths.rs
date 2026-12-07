//! Workspace boundary enforcement.
//!
//! Every file tool resolves user/model supplied paths through [`Workspace`]. The checks are
//! deliberately strict: `..` is rejected outright, UNC/device paths and NTFS alternate data
//! streams are rejected, and after resolving symlinks and junctions the final path must still be
//! inside the canonical workspace root.

use std::path::{Component, Path, PathBuf};

use crate::error::{AppError, AppResult};

pub const MAX_READ_BYTES: u64 = 256 * 1024;
pub const MAX_WRITE_BYTES: usize = 1024 * 1024;
pub const MAX_DIR_ENTRIES: usize = 500;

const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "CONIN$", "CONOUT$",
];

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

fn deny(msg: impl Into<String>) -> AppError {
    AppError::Security(msg.into())
}

impl Workspace {
    /// Open a workspace rooted at an existing directory.
    pub fn open(root: impl AsRef<Path>) -> AppResult<Self> {
        let root = dunce::canonicalize(root.as_ref())
            .map_err(|e| AppError::NotFound(format!("workspace folder is not accessible: {e}")))?;
        if !root.is_dir() {
            return Err(AppError::InvalidInput("workspace must be a folder".into()));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a path that must already exist (listing, reading).
    pub fn resolve_existing(&self, requested: &str) -> AppResult<PathBuf> {
        let candidate = self.candidate(requested)?;
        let canonical = dunce::canonicalize(&candidate)
            .map_err(|_| AppError::NotFound(format!("path does not exist: {requested}")))?;
        self.ensure_inside(&canonical)?;
        Ok(canonical)
    }

    /// Inspect the opened object, rather than trusting a pathname checked before open.
    #[cfg(windows)]
    pub fn open_read(&self, requested: &str) -> AppResult<(std::fs::File, PathBuf, String)> {
        use std::{
            ffi::OsString,
            os::windows::{ffi::OsStringExt, io::AsRawHandle},
        };
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{
                GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_NAME_NORMALIZED,
            },
        };
        let file = std::fs::File::open(self.resolve_existing(requested)?)?;
        let handle = HANDLE(file.as_raw_handle());
        let mut buffer = vec![0u16; 32768];
        // SAFETY: `handle` is borrowed from the live `file` and `buffer` is a valid writable UTF-16 slice.
        let length = unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, FILE_NAME_NORMALIZED) } as usize;
        if length == 0 || length >= buffer.len() {
            return Err(deny("cannot verify the opened file's final path"));
        }
        let final_path = dunce::simplified(Path::new(&OsString::from_wide(&buffer[..length]))).to_path_buf();
        self.ensure_inside(&final_path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: `handle` is borrowed from the live `file` and `info` is a valid output struct.
        unsafe { GetFileInformationByHandle(handle, &mut info) }
            .map_err(|_| deny("cannot verify the opened file's identity"))?;
        if !file.metadata()?.is_file() {
            return Err(AppError::InvalidInput("path is not a file".into()));
        }
        let identity = format!("{}:{}:{}", info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow);
        Ok((file, final_path, identity))
    }

    /// Resolve a path that may not exist yet (writing). The nearest existing ancestor is
    /// canonicalised and checked, then the remaining plain components are re-attached.
    pub fn resolve_for_write(&self, requested: &str) -> AppResult<PathBuf> {
        let candidate = self.candidate(requested)?;
        if candidate == self.root {
            return Err(AppError::InvalidInput("cannot write to the workspace folder itself".into()));
        }

        if candidate.exists() {
            let canonical = dunce::canonicalize(&candidate)?;
            self.ensure_inside(&canonical)?;
            if canonical.is_dir() {
                return Err(AppError::InvalidInput("target is a directory, not a file".into()));
            }
            return Ok(canonical);
        }

        // A dangling symlink reports `exists() == false` but would still be followed by a write.
        if std::fs::symlink_metadata(&candidate).is_ok() {
            return Err(deny("target is a dangling link"));
        }

        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        let mut ancestor = candidate.as_path();
        loop {
            match ancestor.parent() {
                Some(parent) => {
                    if let Some(name) = ancestor.file_name() {
                        tail.push(name.to_os_string());
                    }
                    ancestor = parent;
                    if ancestor.exists() {
                        break;
                    }
                    if std::fs::symlink_metadata(ancestor).is_ok() {
                        return Err(deny("ancestor of target is a dangling link"));
                    }
                }
                None => return Err(deny("path has no existing ancestor")),
            }
        }

        let base = dunce::canonicalize(ancestor)?;
        self.ensure_inside(&base)?;
        if !base.is_dir() {
            return Err(AppError::InvalidInput("parent of target is not a directory".into()));
        }
        let mut resolved = base;
        for part in tail.into_iter().rev() {
            resolved.push(part);
        }
        Ok(resolved)
    }

    /// Path relative to the workspace root using forward slashes, for display and prompts.
    pub fn display(&self, absolute: &Path) -> String {
        absolute
            .strip_prefix(&self.root)
            .map(|p| {
                let s = p.to_string_lossy().replace('\\', "/");
                if s.is_empty() {
                    ".".to_string()
                } else {
                    s
                }
            })
            .unwrap_or_else(|_| absolute.to_string_lossy().into_owned())
    }

    fn candidate(&self, requested: &str) -> AppResult<PathBuf> {
        let requested = requested.trim();
        if requested.contains('\0') {
            return Err(deny("path contains a NUL byte"));
        }
        if requested.is_empty() || requested == "." {
            return Ok(self.root.clone());
        }
        if requested.starts_with("\\\\") || requested.starts_with("//") {
            return Err(deny("UNC and device paths are not allowed"));
        }

        let path = Path::new(requested);
        for component in path.components() {
            match component {
                Component::ParentDir => return Err(deny("'..' is not allowed in paths")),
                Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
                Component::Normal(name) => validate_component(&name.to_string_lossy())?,
            }
        }

        if path.is_absolute() {
            Ok(path.to_path_buf())
        } else if path.has_root() || path.components().next().is_some_and(|c| matches!(c, Component::Prefix(_))) {
            // `\foo` (root-relative) or `C:foo` (drive-relative) are ambiguous on Windows.
            Err(deny("ambiguous drive-relative path"))
        } else {
            Ok(self.root.join(path))
        }
    }

    fn ensure_inside(&self, canonical: &Path) -> AppResult<()> {
        if canonical.starts_with(&self.root) {
            Ok(())
        } else {
            Err(deny("path is outside the approved workspace"))
        }
    }
}

fn validate_component(name: &str) -> AppResult<()> {
    if name.contains(':') {
        return Err(deny("':' is not allowed in path components (alternate data streams)"));
    }
    if name.chars().any(|c| matches!(c, '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Err(deny("path contains characters that are not allowed"));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(deny("path components must not end with '.' or a space"));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    if RESERVED_NAMES.contains(&stem.as_str()) {
        return Err(deny("reserved device names are not allowed"));
    }
    Ok(())
}

/// Files whose contents are likely to hold secrets: reading them requires explicit approval.
pub fn is_sensitive(path: &Path) -> bool {
    let in_sensitive_dir = path.components().any(|c| match c {
        Component::Normal(n) => {
            let n = n.to_string_lossy().to_ascii_lowercase();
            n == ".git" || n == ".ssh" || n == ".aws" || n == ".gnupg"
        }
        _ => false,
    });
    if in_sensitive_dir {
        return true;
    }
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) else {
        return false;
    };
    name.starts_with(".env")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name == ".npmrc"
        || name == ".netrc"
        || name == "credentials"
        || [".pem", ".key", ".pfx", ".p12", ".kdbx", ".ppk"].iter().any(|ext| name.ends_with(ext))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("a.txt"), "hello").unwrap();
        let ws = Workspace::open(dir.path()).unwrap();
        (dir, ws)
    }

    #[test]
    fn resolves_files_inside_workspace() {
        let (_d, ws) = ws();
        let p = ws.resolve_existing("src/a.txt").unwrap();
        assert!(p.starts_with(ws.root()));
        assert_eq!(ws.display(&p), "src/a.txt");
        assert_eq!(ws.resolve_existing(".").unwrap(), ws.root());
        assert_eq!(ws.resolve_existing("").unwrap(), ws.root());
    }

    #[test]
    fn rejects_parent_traversal() {
        let (_d, ws) = ws();
        assert!(ws.resolve_existing("../outside.txt").is_err());
        assert!(ws.resolve_existing("src/../../outside.txt").is_err());
        assert!(ws.resolve_for_write("src/../../outside.txt").is_err());
        assert!(ws.resolve_existing("src\\..\\a.txt").is_err());
    }

    #[test]
    fn rejects_absolute_paths_outside_workspace() {
        let (_d, ws) = ws();
        let other = tempfile::tempdir().unwrap();
        let f = other.path().join("x.txt");
        fs::write(&f, "x").unwrap();
        assert!(ws.resolve_existing(&f.to_string_lossy()).is_err());
        assert!(ws.resolve_for_write(&f.to_string_lossy()).is_err());
    }

    #[test]
    fn allows_absolute_paths_inside_workspace() {
        let (_d, ws) = ws();
        let inside = ws.root().join("src").join("a.txt");
        assert!(ws.resolve_existing(&inside.to_string_lossy()).is_ok());
    }

    #[test]
    fn rejects_unc_streams_and_reserved_names() {
        let (_d, ws) = ws();
        for bad in [
            "\\\\server\\share\\x",
            "\\\\?\\C:\\Windows",
            "//server/share",
            "src/a.txt:hidden",
            "CON",
            "src/nul.txt",
            "src/aux",
            "name.",
            "bad|name",
            "wild*.txt",
            "C:relative.txt",
            "\\rooted.txt",
        ] {
            assert!(ws.resolve_for_write(bad).is_err(), "should reject {bad:?}");
        }
        assert!(ws.resolve_existing("a\0b").is_err());
    }

    #[test]
    fn write_target_may_not_exist_but_parents_must_resolve_inside() {
        let (_d, ws) = ws();
        let p = ws.resolve_for_write("new/dir/file.txt").unwrap();
        assert!(p.starts_with(ws.root()));
        assert!(p.ends_with("file.txt"));
        assert!(ws.resolve_for_write(".").is_err());
        assert!(ws.resolve_for_write("src").is_err(), "directories are not valid write targets");
    }

    #[test]
    fn missing_existing_path_is_not_found() {
        let (_d, ws) = ws();
        assert!(matches!(ws.resolve_existing("nope.txt"), Err(AppError::NotFound(_))));
    }

    /// Creates a directory link (symlink if permitted, otherwise an NTFS junction).
    #[cfg(windows)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    #[test]
    fn rejects_link_escape_out_of_workspace() {
        let (_d, ws) = ws();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "top secret").unwrap();
        let link = ws.root().join("escape");
        if !make_dir_link(&link, outside.path()) {
            eprintln!("skipping: cannot create symlink or junction in this environment");
            return;
        }
        assert!(ws.resolve_existing("escape/secret.txt").is_err());
        assert!(ws.resolve_for_write("escape/new.txt").is_err());
        assert!(ws.resolve_for_write("escape/deeper/new.txt").is_err());
    }

    #[test]
    fn sensitive_file_detection() {
        for s in [
            ".env",
            ".env.local",
            "id_rsa",
            "server.pem",
            "keys/api.key",
            ".git/config",
            ".ssh/known_hosts",
            "x/.aws/credentials",
        ] {
            assert!(is_sensitive(Path::new(s)), "{s} should be sensitive");
        }
        for s in ["src/main.rs", "README.md", "environment.ts", "notes.txt"] {
            assert!(!is_sensitive(Path::new(s)), "{s} should not be sensitive");
        }
    }
}
