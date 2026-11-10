//! Host-only artifact removal. Admission/drain is owned by the calling lifecycle.
use super::checkpoints::CheckpointStore;
use crate::{error::AppResult, storage::prime_sessions};
use std::{collections::HashSet, path::Path};

fn store(profile: &Path) -> anyhow::Result<Option<CheckpointStore>> {
    let root = dunce::canonicalize(profile)?.join("prime-checkpoints");
    if !root.try_exists()? {
        return Ok(None);
    }
    Ok(Some(CheckpointStore::open(&root, &[])?))
}

/// Startup runs after interrupted-session reconciliation and before run admission.
pub(crate) fn collect_at_startup(conn: &rusqlite::Connection, profile: &Path) -> anyhow::Result<usize> {
    let Some(store) = store(profile)? else { return Ok(0) };
    let retained = prime_sessions::ready_checkpoint_ids(conn)?;
    store.collect_unreferenced(&retained)
}

/// Called after deleting the conversation's rows, with that conversation drained.
/// Other conversations may still be active, so this never scans their pending files.
pub(crate) fn remove_deleted(
    conn: &rusqlite::Connection,
    profile: &Path,
    candidates: HashSet<uuid::Uuid>,
) -> anyhow::Result<usize> {
    let Some(store) = store(profile)? else { return Ok(0) };
    let mut removed = 0;
    for id in candidates {
        if !still_referenced(conn, id)? {
            removed += usize::from(store.remove(id)?);
        }
    }
    Ok(removed)
}
fn still_referenced(conn: &rusqlite::Connection, id: uuid::Uuid) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM prime_runtime_sessions WHERE snapshot_id=?1)",
        [id.to_string()],
        |row| row.get(0),
    )?)
}
