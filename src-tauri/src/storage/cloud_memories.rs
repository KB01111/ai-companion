//! Cloud memory data is untrusted. Unknown revisions become proposals, never retrieval grants.
use super::{agent_profiles::AgentProfileId, context, now_ms};
use crate::{
    error::{AppError, AppResult},
    vector::types::Record,
};
use rusqlite::{params, OptionalExtension, Transaction};

fn tombstone(record: &Record) -> Record {
    let mut record = record.clone();
    record.deleted = true;
    record.text.clear();
    record.source.clear();
    record.vector.fill(0.);
    record.vector[0] = 1.;
    record
}

/// Returns the projection to store; this function never queues a cloud upload.
pub(crate) fn import(tx: &Transaction<'_>, record: &Record) -> AppResult<Record> {
    let Some(metadata) = &record.memory else {
        return Ok(record.clone());
    };
    metadata.validate()?;
    if record.vector.is_empty() || record.text.len() > 2000 || (!record.deleted && record.text.trim().is_empty()) {
        return Err(AppError::InvalidInput("Cloud memory content is empty or oversized.".into()));
    }
    if !record.deleted && metadata.content_hash(&record.text) != metadata.record_hash {
        return Err(AppError::InvalidInput("Cloud memory content does not match its metadata.".into()));
    }
    // Apply the vector timestamp rule before changing canonical SQLite memory too.
    // Rejecting only the later projection write would leave a stale deletion effective.
    let current_timestamp: Option<i64> = tx
        .query_row("SELECT updated_at_ms FROM vector_records WHERE id=?1", [&record.id], |row| row.get(0))
        .optional()?;
    if current_timestamp.is_some_and(|timestamp| timestamp > record.updated_at_ms) {
        return Ok(record.clone()); // The projection write applies the same comparison.
    }
    let known:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM memory_vector_bindings b JOIN memories m ON m.id=b.memory_id WHERE b.vector_id=?1 AND m.id=?2 AND m.revision=?3 AND b.memory_revision=m.revision AND m.status='approved')",params![record.id,metadata.memory_id,metadata.revision],|row|row.get(0))?;
    if known {
        let current = context::memory_by_id(tx, &metadata.memory_id)?;
        if metadata.record_hash == super::memory_transfers::record_hash(&current)
            && (record.deleted || current.body == record.text)
        {
            if record.deleted {
                let profile: Option<AgentProfileId> =
                    serde_json::from_value(serde_json::Value::String(metadata.export_profile_id.clone())).ok();
                if let Some(profile) = profile {
                    if super::memory_transfers::authorized(
                        tx,
                        profile,
                        &current.id,
                        current.revision,
                        super::memory_transfers::TransferKind::Sync,
                    )? && metadata == &crate::vector::memory::export_metadata(tx, &current, profile)?
                    {
                        // This exact known revision was already deleted remotely. Do not echo it.
                        tx.execute(
                            "UPDATE memory_vector_bindings SET ever_uploaded=0 WHERE vector_id=?1",
                            [&record.id],
                        )?;
                        context::review_memory(tx, &current.id, "deleted", None, current.revision)?;
                    }
                }
            }
            return Ok(record.clone());
        }
    }
    let previous:Option<(Option<String>,i64,bool,String,String)>=tx.query_row("SELECT memory_id,remote_updated_at_ms,suppressed,metadata_json,body_hash FROM cloud_memory_imports WHERE remote_vector_id=?1",[&record.id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?))).optional()?;
    if previous.as_ref().is_some_and(|(_, _, suppressed, _, _)| *suppressed) {
        return Ok(tombstone(record));
    }
    if previous.as_ref().is_some_and(|(_, timestamp, _, _, _)| *timestamp > record.updated_at_ms) {
        return Ok(record.clone());
    }
    let json = serde_json::to_string(metadata)?;
    let body_hash = crate::agent::tools::hash_params(&serde_json::json!({"body":record.text}));
    let mut local = previous.as_ref().and_then(|(id, _, _, _, _)| id.clone());
    if record.deleted {
        if let Some(id) = &local {
            let memory = context::memory_by_id(tx, id)?;
            if memory.status == "proposed" {
                // A remote-only proposal can be withdrawn without changing locally approved data.
                tx.execute("DELETE FROM cloud_memory_sources WHERE memory_id=?1", [id])?;
                tx.execute("UPDATE cloud_memory_imports SET memory_id=NULL WHERE remote_vector_id=?1", [&record.id])?;
                tx.execute(
                    "UPDATE memories SET body='',status='deleted',revision=revision+1,updated_at=?2 WHERE id=?1",
                    params![id, now_ms()],
                )?;
                local = None;
            }
        }
    } else if !record.text.trim().is_empty() {
        let unchanged =
            previous.as_ref().is_some_and(|(_, _, _, old_meta, old_body)| *old_meta == json && *old_body == body_hash);
        if !unchanged {
            let owner: Option<AgentProfileId> = metadata
                .profile_id
                .as_ref()
                .and_then(|owner| serde_json::from_value(serde_json::Value::String(owner.clone())).ok());
            let kind = if owner.is_none() {
                context::MemoryKind::Legacy
            } else if metadata.kind == context::MemoryKind::SharedPreference {
                context::MemoryKind::Preference
            } else {
                metadata.kind
            };
            let mut sources = vec![format!("cloud-vector:{}", record.id)];
            if let Some(id) = &metadata.source_conversation_id {
                sources.push(format!("cloud-conversation:{id}"));
            }
            if let Some(id) = &metadata.source_message_id {
                sources.push(format!("cloud-message:{id}"));
            }
            sources.extend(metadata.source_ids.iter().take(29).cloned());
            sources.truncate(32);
            let reusable = local
                .as_ref()
                .map(|id| context::memory_by_id(tx, id))
                .transpose()?
                .is_some_and(|memory| memory.status == "proposed");
            if reusable {
                tx.execute("UPDATE memories SET body=?2,profile_id=?3,kind=?4,source_ids_json=?5,revision=revision+1,updated_at=?6 WHERE id=?1 AND status='proposed'",params![local,record.text,owner.map(AgentProfileId::as_str),serde_json::to_value(kind)?.as_str(),serde_json::to_string(&sources)?,now_ms()])?;
            } else {
                let id = uuid::Uuid::new_v4().to_string();
                tx.execute("INSERT INTO memories(id,scope,body,status,profile_id,kind,source_ids_json,updated_at) VALUES(?1,?2,?3,'proposed',?4,?5,?6,?7)",params![id,if owner.is_some(){"profile"}else{"global"},record.text,owner.map(AgentProfileId::as_str),serde_json::to_value(kind)?.as_str(),serde_json::to_string(&sources)?,now_ms()])?;
                local = Some(id);
            }
        }
    }
    tx.execute("INSERT INTO cloud_memory_imports(remote_vector_id,memory_id,remote_updated_at_ms,remote_deleted,metadata_json,body_hash) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(remote_vector_id) DO UPDATE SET memory_id=excluded.memory_id,remote_updated_at_ms=excluded.remote_updated_at_ms,remote_deleted=excluded.remote_deleted,metadata_json=excluded.metadata_json,body_hash=excluded.body_hash",params![record.id,local,record.updated_at_ms,record.deleted,json,body_hash])?;
    if let Some(local) = local {
        tx.execute(
            "INSERT OR IGNORE INTO cloud_memory_sources(memory_id,remote_vector_id) VALUES(?1,?2)",
            params![local, record.id],
        )?;
    }
    Ok(record.clone())
}
