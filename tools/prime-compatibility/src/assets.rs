use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
};

pub struct AssetLocks {
    root: PathBuf,
    directories: BTreeSet<PathBuf>,
    handles: Vec<fs::File>,
}

fn open_plain(path: &Path) -> crate::Result<fs::File> {
    // Match analysis::runtime leases: no sharing writes/deletes, no reparse
    // traversal. Validate the opened object as well as its directory entry.
    if fs::symlink_metadata(path)?.file_attributes() & 0x400 != 0 {
        return Err("Runtime contains a reparse point".into());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)?;
    let mut identity = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut identity)?;
    }
    let metadata = file.metadata()?;
    if metadata.file_attributes() & 0x400 != 0
        || (metadata.is_file() && identity.nNumberOfLinks != 1)
    {
        return Err("Runtime contains a reparse point or hard link".into());
    }
    Ok(file)
}

pub fn diagnostic(root: &Path, name: &str) -> crate::Result<String> {
    if Path::new(name).components().count() != 1
        || !matches!(
            Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        return Err("Diagnostic name is not a single file".into());
    }
    let _directory_leases = AssetLocks::new(root)?;
    let file = open_plain(&root.join(name))?;
    if !file.metadata()?.is_file() {
        return Err("Diagnostic is not an ordinary file".into());
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > 65536;
    bytes.truncate(65536);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("\n[diagnostic truncated]");
    }
    Ok(text)
}

impl AssetLocks {
    pub fn new(root: &Path) -> crate::Result<Self> {
        let mut leases = Self {
            root: root.into(),
            directories: BTreeSet::new(),
            handles: Vec::new(),
        };
        if let Some(parent) = root.parent() {
            leases.directory(parent)?;
        }
        leases.directory(root)?;
        Ok(leases)
    }

    fn directory(&mut self, path: &Path) -> crate::Result<()> {
        if !self.directories.contains(path) {
            let file = open_plain(path)?;
            if !file.metadata()?.is_dir() {
                return Err("Runtime ancestor is not a directory".into());
            }
            self.handles.push(file);
            self.directories.insert(path.into());
        }
        Ok(())
    }

    pub fn read(&mut self, path: &Path) -> crate::Result<Vec<u8>> {
        let relative = path.strip_prefix(&self.root)?;
        if relative
            .components()
            .any(|p| !matches!(p, std::path::Component::Normal(_)))
        {
            return Err("Runtime path escapes its root".into());
        }
        let mut parent = self.root.clone();
        for component in relative.parent().unwrap_or(Path::new("")).components() {
            parent.push(component);
            self.directory(&parent)?;
        }
        let mut file = open_plain(path)?;
        if !file.metadata()?.is_file() || file.metadata()?.len() > 64 * 1024 * 1024 {
            return Err("Runtime asset is not a bounded ordinary file".into());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        self.handles.push(file);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn directory() -> PathBuf {
        let name = format!(
            "helios-assets-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn retains_file_and_directory_leases_until_session_end() {
        let root = directory();
        let file = root.join("library.bin");
        fs::write(&file, b"locked asset").unwrap();
        let mut leases = AssetLocks::new(&root).unwrap();
        assert_eq!(leases.read(&file).unwrap(), b"locked asset");
        assert!(fs::OpenOptions::new().write(true).open(&file).is_err());
        assert!(fs::rename(&root, root.with_extension("moved")).is_err());
        drop(leases);
        fs::write(&file, b"writable after release").unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn rejects_hardlinked_assets_before_granting_access() {
        let root = directory();
        let file = root.join("library.bin");
        let link = root.join("alias.bin");
        fs::write(&file, b"aliased asset").unwrap();
        fs::hard_link(&file, &link).unwrap();
        let mut leases = AssetLocks::new(&root).unwrap();
        assert!(leases.read(&file).is_err());
        drop(leases);
        fs::remove_file(link).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn bounds_scratch_diagnostics_and_rejects_aliases() {
        let root = directory();
        let file = root.join("trace.txt");
        fs::write(&file, vec![b'x'; 2 * 1024 * 1024]).unwrap();
        let text = diagnostic(&root, "trace.txt").unwrap();
        assert!(text.len() < 66 * 1024);
        assert!(text.ends_with("[diagnostic truncated]"));
        let alias = root.join("alias.txt");
        fs::hard_link(&file, &alias).unwrap();
        assert!(diagnostic(&root, "alias.txt").is_err());
        fs::remove_file(alias).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
