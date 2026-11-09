//! Only generated managed UUID namespaces are removed, after their caller drains execution.
use super::assets;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    kind: String,
    id: String,
    conversation: String,
}

pub(crate) fn initialize(root: &Path, id: uuid::Uuid, conversation: &str) -> Result<()> {
    let owner =
        Owner { kind: "helios-coding-checkout-v1".into(), id: id.to_string(), conversation: conversation.into() };
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(root.join("owner.json"))?;
    file.write_all(&serde_json::to_vec(&owner)?)?;
    file.sync_all()?;
    Ok(())
}
pub(super) fn verify(root: &Path, id: uuid::Uuid, conversation: Option<&str>) -> Result<()> {
    let _leases = assets::lock_private_ancestors(root)?;
    let file = assets::open_plain(&root.join("owner.json"))?;
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 4096, "Coding cleanup owner exceeds its limit");
    let owner: Owner = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        owner.kind == "helios-coding-checkout-v1"
            && owner.id == id.to_string()
            && !owner.conversation.is_empty()
            && conversation.is_none_or(|conversation| conversation == owner.conversation),
        "Coding cleanup owner is invalid"
    );
    Ok(())
}
fn remove_tree(path: &Path, entries: &mut usize) -> Result<()> {
    // A reparse point is unlinked as one object and is never traversed.
    use std::os::windows::fs::MetadataExt;
    *entries += 1;
    anyhow::ensure!(*entries <= 1_000_000, "Coding cleanup exceeds its entry limit");
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & 0x400 != 0 || metadata.file_type().is_symlink() {
        if metadata.is_dir() {
            fs::remove_dir(path)?;
        } else {
            fs::remove_file(path)?;
        }
    } else if metadata.is_dir() {
        let mut owner = None;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_name() == "owner.json" {
                owner = Some(entry.path());
            } else {
                remove_tree(&entry.path(), entries)?;
            }
        }
        if let Some(owner) = owner {
            remove_tree(&owner, entries)?;
        }
        fs::remove_dir(path)?;
    } else {
        if metadata.permissions().readonly() {
            // Git marks its private packs read-only. Never change attributes on
            // a hardlinked outside object merely to remove one owned name.
            clear_readonly_for_owned_file(path)?;
        }
        fs::remove_file(path)?;
    }
    Ok(())
}

// On Windows this clears the read-only file attribute. Clippy warns because
// the portable Unix behavior can make a file world-writable; this helper is
// in the Windows-only Prime module and only touches an owned, verified file.
#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly_for_owned_file(path: &Path) -> Result<()> {
    let file = assets::open_plain(path)?;
    let mut permissions = file.metadata()?.permissions();
    permissions.set_readonly(false);
    drop(file);
    fs::set_permissions(path, permissions)?;
    Ok(())
}
pub(crate) struct Removal {
    root: std::path::PathBuf,
    quarantine: std::path::PathBuf,
    moved: bool,
    committed: bool,
}
impl Removal {
    pub(crate) fn commit(mut self) -> Result<()> {
        self.committed = true;
        remove_tree(&self.quarantine, &mut 0)
    }
}
impl Drop for Removal {
    fn drop(&mut self) {
        if self.moved && !self.committed {
            if let Err(error) = fs::rename(&self.quarantine, &self.root) {
                tracing::error!(%error,"Coding deletion rollback requires reconciliation");
            }
        }
    }
}
/// Moving is also an ownership barrier: a retained live execution lease denies
/// the rename, so SQLite deletion cannot precede uncertain process cleanup.
pub(crate) fn stage_removal(
    private_parent: &Path,
    id: uuid::Uuid,
    conversation: Option<&str>,
) -> Result<Option<Removal>> {
    stage_removal_inner(private_parent, id, conversation, || Ok(()))
}
fn stage_removal_inner(
    private_parent: &Path,
    id: uuid::Uuid,
    conversation: Option<&str>,
    after_move: impl FnOnce() -> Result<()>,
) -> Result<Option<Removal>> {
    let _parent = assets::lock_private_ancestors(private_parent)?;
    let parent = dunce::canonicalize(private_parent)?;
    let root = parent.join(id.to_string());
    let quarantine = parent.join(format!("deleted-{id}"));
    anyhow::ensure!(
        root.parent() == Some(parent.as_path()) && quarantine.parent() == Some(parent.as_path()),
        "Coding cleanup escaped its managed parent"
    );
    let mut moved = false;
    if root.try_exists()? {
        verify(&root, id, conversation)?;
        fs::rename(&root, &quarantine)
            .context("Coding checkout is still busy; cleanup was retained for reconciliation")?;
        moved = true;
    }
    // Own rollback immediately after the move, including verification failure.
    let removal = Removal { root, quarantine, moved, committed: false };
    if moved {
        after_move()?;
    }
    if removal.quarantine.try_exists()? {
        verify(&removal.quarantine, id, conversation)?;
        return Ok(Some(removal));
    }
    Ok(None)
}
pub(crate) fn remove(private_parent: &Path, id: uuid::Uuid, conversation: Option<&str>) -> Result<()> {
    if let Some(removal) = stage_removal(private_parent, id, conversation)? {
        removal.commit()?;
    }
    Ok(())
}
pub(crate) fn collect_at_startup(conn: &rusqlite::Connection, profile: &Path) -> Result<()> {
    collect_parent(Some(conn), &profile.join("coding-workspaces"))
}
pub(crate) fn collect_scratch_at_startup(profile: &Path) -> Result<()> {
    collect_parent(None, &profile.join("prime-scratch"))
}
fn collect_parent(conn: Option<&rusqlite::Connection>, parent: &Path) -> Result<()> {
    if !parent.try_exists()? {
        return Ok(());
    }
    let _lease = assets::lock_private_ancestors(parent)?;
    for (count, entry) in fs::read_dir(parent)?.enumerate() {
        anyhow::ensure!(count < 100000, "Coding namespace inventory exceeds its limit");
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(id) = name.strip_prefix("deleted-").unwrap_or(&name).parse::<uuid::Uuid>().ok() else { continue };
        if name != id.to_string() && name != format!("deleted-{id}") {
            continue;
        }
        let retained = match conn {
            Some(conn) => {
                conn.query_row("SELECT EXISTS(SELECT 1 FROM coding_workspaces WHERE id=?1)", [id.to_string()], |row| {
                    row.get::<_, bool>(0)
                })?
            }
            None => false,
        };
        if !retained {
            if verify(&entry.path(), id, None).is_ok() {
                remove(parent, id, None)?;
            } else {
                tracing::warn!("Unrecognized Coding namespace preserved during cleanup");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coding_cleanup_removes_only_owned_namespaces_and_never_the_hardlink_target() {
        let directory = tempfile::tempdir().unwrap();
        let parent = directory.path().join("coding-workspaces");
        fs::create_dir(&parent).unwrap();
        let id = uuid::Uuid::new_v4();
        let root = parent.join(id.to_string());
        fs::create_dir(&root).unwrap();
        initialize(&root, id, "conversation").unwrap();
        let outside = directory.path().join("outside.txt");
        fs::write(&outside, "retain this").unwrap();
        fs::hard_link(&outside, root.join("hardlink.txt")).unwrap();
        let readonly = root.join("private.pack");
        fs::write(&readonly, "owned pack").unwrap();
        let mut permissions = fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&readonly, permissions).unwrap();
        remove(&parent, id, Some("conversation")).unwrap();
        assert!(!root.exists());
        assert_eq!(fs::read_to_string(outside).unwrap(), "retain this");
        let unknown = uuid::Uuid::new_v4();
        fs::create_dir(parent.join(unknown.to_string())).unwrap();
        assert!(remove(&parent, unknown, None).is_err());
        assert!(parent.join(unknown.to_string()).exists());
    }
    #[test]
    fn post_move_verification_failure_restores_the_registered_directory() {
        let directory = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        let root = directory.path().join(id.to_string());
        fs::create_dir(&root).unwrap();
        initialize(&root, id, "owner").unwrap();
        fs::write(root.join("changes.txt"), "retain edits").unwrap();
        let quarantine = directory.path().join(format!("deleted-{id}"));
        assert!(stage_removal_inner(directory.path(), id, Some("owner"), || {
            fs::write(quarantine.join("owner.json"), "invalid")?;
            Ok(())
        })
        .is_err());
        assert_eq!(fs::read_to_string(root.join("changes.txt")).unwrap(), "retain edits");
        assert!(!quarantine.exists());
    }

    #[test]
    fn deletion_cannot_precede_a_live_namespace_lease_and_failed_sql_can_restore_the_staged_data() {
        let directory = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        let root = directory.path().join(id.to_string());
        fs::create_dir(&root).unwrap();
        initialize(&root, id, "owner").unwrap();
        fs::write(root.join("changes.txt"), "retain edits").unwrap();
        let live = assets::lock_private_ancestors(&root).unwrap();
        assert!(stage_removal(directory.path(), id, Some("owner")).is_err());
        drop(live);
        assert!(stage_removal(directory.path(), id, Some("other")).is_err());
        let staged = stage_removal(directory.path(), id, Some("owner")).unwrap().unwrap();
        assert!(!root.exists());
        drop(staged);
        assert_eq!(fs::read_to_string(root.join("changes.txt")).unwrap(), "retain edits");
        remove(directory.path(), id, Some("owner")).unwrap();
        assert!(!root.exists());
    }
}
