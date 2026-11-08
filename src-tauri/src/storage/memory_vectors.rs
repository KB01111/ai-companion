//! SQLite authorizes exact approved revisions before and after asynchronous vector search.
use super::context::{self, Memory};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, Transaction};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub vector_id: String,
    pub memory_id: String,
    pub revision: i64,
}

/// The indexer supplies a freshly generated vector ID in the same transaction as its record.
/// Arbitrary renderer/cloud vectors have no path to this binding.
pub(crate) fn bind(tx: &Transaction<'_>, vector_id: &str, memory_id: &str, revision: i64) -> AppResult<()> {
    if crate::vector::types::canonical_id(vector_id)? != vector_id {
        return Err(AppError::InvalidInput("Memory vector requires a canonical UUID.".into()));
    }
    tx.execute(
        "INSERT INTO memory_vector_bindings(vector_id,memory_id,memory_revision) VALUES(?1,?2,?3)",
        params![vector_id, memory_id, revision],
    )?;
    // Generic queued writes cannot become implicit permission to upload a profile memory.
    tx.execute("DELETE FROM vector_outbox WHERE op='upsert' AND json_extract(payload,'$.id')=?1", [vector_id])?;
    Ok(())
}

pub(crate) fn candidates(conn: &Connection, conversation: &str) -> AppResult<Vec<Candidate>> {
    if conversation.starts_with("temporary-") {
        return Ok(vec![]);
    }
    let mut query = conn.prepare("SELECT b.vector_id,m.id,m.revision FROM memory_vector_bindings b JOIN memories m ON m.id=b.memory_id JOIN vector_records v ON v.id=b.vector_id JOIN conversations c ON c.id=?1 LEFT JOIN chat_context cfg ON cfg.conversation_id=c.id WHERE m.status='approved' AND m.revision=b.memory_revision AND json_extract(v.payload,'$.deleted')=0 AND json_extract(v.payload,'$.text')=m.body AND ((m.profile_id=c.profile_id AND (m.project_id IS NULL OR m.project_id=cfg.project_id) AND (m.workspace_id IS NULL OR m.workspace_id=c.workspace_path) AND (m.scope IN ('global','profile') OR (m.scope='chat' AND m.scope_id=c.id) OR (m.scope='project' AND m.scope_id=cfg.project_id))) OR (m.profile_id IS NULL AND m.scope='shared' AND m.kind='shared-preference')) ORDER BY b.vector_id LIMIT 1024")?;
    let rows = query
        .query_map([conversation], |row| {
            Ok(Candidate { vector_id: row.get(0)?, memory_id: row.get(1)?, revision: row.get(2)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn revision_for_index(
    conn: &Connection,
    conversation: &str,
    memory: &str,
    revision: i64,
) -> AppResult<Option<Memory>> {
    if conversation.starts_with("temporary-") {
        return Ok(None);
    }
    let allowed = conn.query_row("SELECT EXISTS(SELECT 1 FROM memories m JOIN conversations c ON c.id=?1 LEFT JOIN chat_context cfg ON cfg.conversation_id=c.id WHERE m.id=?2 AND m.revision=?3 AND m.status='approved' AND ((m.profile_id=c.profile_id AND (m.project_id IS NULL OR m.project_id=cfg.project_id) AND (m.workspace_id IS NULL OR m.workspace_id=c.workspace_path) AND (m.scope IN ('global','profile') OR (m.scope='chat' AND m.scope_id=c.id) OR (m.scope='project' AND m.scope_id=cfg.project_id))) OR (m.profile_id IS NULL AND m.scope='shared' AND m.kind='shared-preference')))",params![conversation,memory,revision],|row|row.get::<_,bool>(0))?;
    if allowed {
        Ok(Some(context::memory_by_id(conn, memory)?))
    } else {
        Ok(None)
    }
}

/// Discard projection text. Only current canonical SQLite bytes may enter a prompt.
pub(crate) fn recheck(
    conn: &Connection,
    conversation: &str,
    original: &[Candidate],
    hit_ids: &[String],
) -> AppResult<Vec<Memory>> {
    if hit_ids.len() > 100 || original.len() > 1024 {
        return Err(AppError::InvalidInput("Memory search result exceeded its bounded scope.".into()));
    }
    let current = candidates(conn, conversation)?;
    let mut used = std::collections::HashSet::new();
    let mut approved = vec![];
    for id in hit_ids {
        if let Some(candidate) =
            original.iter().find(|candidate| candidate.vector_id == *id && current.contains(candidate))
        {
            if used.insert(candidate.memory_id.clone()) {
                approved.push(context::memory_by_id(conn, &candidate.memory_id)?);
            }
        }
    }
    Ok(approved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        storage::{agent_profiles::AgentProfileId, conversations, Db},
        vector::types::Record,
    };

    fn setup() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conversations::create(conn,"personal",None,None,None)?;
            conversations::create_for_profile(conn,"coding",None,None,None,AgentProfileId::Coding)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,kind,updated_at) VALUES ('p','profile','Personal fact','approved','personal','fact',1),('c','profile','Coding fact','approved','coding','fact',1),('s','shared','Shared preference','approved',NULL,'shared-preference',1),('legacy','global','Unassigned fact','approved',NULL,'legacy',1),('proposal','profile','Unapproved fact','proposed','personal','fact',1)",[])?;
            Ok(())
        }).unwrap();
        db
    }
    fn index(conn: &mut Connection, memory: &str, revision: i64, text: &str) -> AppResult<String> {
        let tx = conn.transaction()?;
        let record = Record {
            id: uuid::Uuid::new_v4().to_string(),
            vector: vec![1., 0.],
            text: text.into(),
            source: "fixture".into(),
            updated_at_ms: 1,
            deleted: false,
            memory: None,
        };
        tx.execute(
            "INSERT INTO vector_records(id,payload,updated_at_ms) VALUES(?1,?2,1)",
            params![record.id, serde_json::to_string(&record)?],
        )?;
        bind(&tx, &record.id, memory, revision)?;
        tx.commit()?;
        Ok(record.id)
    }

    #[test]
    fn only_approved_owned_exact_revisions_can_bind_to_vectors() {
        let db = setup();
        db.with(|conn| {
            assert!(index(conn, "proposal", 1, "Unapproved fact").is_err());
            assert!(index(conn, "legacy", 1, "Unassigned fact").is_err());
            assert!(index(conn, "p", 2, "Personal fact").is_err());
            assert!(index(conn, "p", 1, "Different body").is_err());
            assert!(index(conn, "p", 1, "Personal fact").is_ok());
            assert_eq!(
                conn.query_row("SELECT count(*) FROM vector_records", [], |row| row.get::<_, i64>(0))?,
                1,
                "rejected bindings roll back their record too"
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn search_membership_and_final_recheck_reject_other_profiles_and_stale_revisions() {
        let db = setup();
        db.with(|conn| {
            let personal = index(conn, "p", 1, "Personal fact")?;
            let coding = index(conn, "c", 1, "Coding fact")?;
            let shared = index(conn, "s", 1, "Shared preference")?;
            let scope = candidates(conn, "personal")?;
            assert_eq!(scope.len(), 2);
            assert!(!scope.iter().any(|candidate| candidate.vector_id == coding));
            let hits = vec![coding, personal.clone(), shared];
            let approved = recheck(conn, "personal", &scope, &hits)?;
            assert_eq!(approved.iter().map(|memory| memory.id.as_str()).collect::<Vec<_>>(), vec!["p", "s"]);
            context::review_memory(conn, "p", "edited", Some("Changed personal fact"), 1)?;
            let approved = recheck(conn, "personal", &scope, &hits)?;
            assert_eq!(approved.iter().map(|memory| memory.id.as_str()).collect::<Vec<_>>(), vec!["s"]);
            assert!(candidates(conn, "temporary-closed")?.is_empty());
            assert!(recheck(conn, "temporary-closed", &scope, &hits)?.is_empty());
            assert_eq!(
                recheck(conn, "coding", &scope, &hits)?.iter().map(|memory| memory.id.as_str()).collect::<Vec<_>>(),
                vec!["s"]
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn edit_revokes_projection_and_queued_upload_atomically_and_sends_a_newer_tombstone() {
        let db = setup();
        db.with(|conn| {
            let vector=index(conn,"p",1,"Personal fact")?;
            conn.execute("UPDATE memory_vector_bindings SET ever_uploaded=1 WHERE vector_id=?1",[&vector])?;
            conn.execute("INSERT INTO vector_outbox(op,payload,created_ms,attempts) SELECT 'upsert',payload,1,0 FROM vector_records WHERE id=?1",[&vector])?;
            {
                let tx=conn.transaction()?;
                context::review_memory(&tx,"p","edited",Some("New fact"),1)?;
                assert!(candidates(&tx,"personal")?.is_empty());
                // Rollback must also restore the queued revision and live projection.
            }
            assert_eq!(candidates(conn,"personal")?.len(),1);
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox WHERE op='upsert'",[],|row|row.get::<_,i64>(0))?,1);
            context::review_memory(conn,"p","edited",Some("New fact"),1)?;
            assert!(candidates(conn,"personal")?.is_empty());
            assert_eq!(conn.query_row("SELECT count(*) FROM vector_outbox WHERE op='upsert'",[],|row|row.get::<_,i64>(0))?,0);
            let json:String=conn.query_row("SELECT payload FROM vector_outbox WHERE op='delete'",[],|row|row.get(0))?;
            let tombstone:Record=serde_json::from_str(&json)?;
            assert_eq!(tombstone.id,vector); assert!(tombstone.deleted && tombstone.text.is_empty());
            assert!(tombstone.updated_at_ms>1);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn deleting_memory_retains_remote_tombstone_after_the_binding_is_removed() {
        let db = setup();
        db.with(|conn| {
            let vector = index(conn, "p", 1, "Personal fact")?;
            conn.execute("UPDATE memory_vector_bindings SET ever_uploaded=1 WHERE vector_id=?1", [&vector])?;
            conn.execute("DELETE FROM memories WHERE id='p'", [])?;
            assert!(candidates(conn, "personal")?.is_empty());
            assert_eq!(
                conn.query_row("SELECT count(*) FROM memory_vector_bindings", [], |row| row.get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                conn.query_row("SELECT count(*) FROM vector_outbox WHERE op='delete'", [], |row| row.get::<_, i64>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    }
}
