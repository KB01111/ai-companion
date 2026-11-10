//! Separate, destination-bound user consent for embedding and synchronizing approved memory.
use super::{
    agent_profiles::{self, AgentProfileId},
    context, now_ms,
};
use crate::{
    error::{AppError, AppResult},
    vector::types::VectorConfig,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum TransferKind {
    Embedding,
    Sync,
}
impl TransferKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedding => "embedding",
            Self::Sync => "sync",
        }
    }
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TransferReview {
    pub profile_id: AgentProfileId,
    pub profile_revision: i64,
    pub kind: TransferKind,
    pub enabled: bool,
    pub destination: String,
    pub destination_hash: String,
    pub records: Vec<context::Memory>,
    pub review_hash: String,
}

pub(crate) fn record_hash(memory: &context::Memory) -> String {
    crate::agent::tools::hash_params(&serde_json::json!({"id":memory.id,"revision":memory.revision,
        "body":memory.body,"profile":memory.profile_id,"scope":memory.scope,"scopeId":memory.scope_id,
        "project":memory.project_id,"workspace":memory.workspace_id,"kind":memory.kind,
        "sourceIds":memory.source_ids,"sourceConversation":memory.source_conversation_id,"sourceMessage":memory.source_message_id}))
}

pub(crate) fn destination(conn: &Connection, kind: TransferKind) -> AppResult<(String, String)> {
    let config: Option<String> =
        conn.query_row("SELECT value FROM vector_sync_state WHERE key='config'", [], |row| row.get(0)).optional()?;
    let config: VectorConfig = serde_json::from_str(&config.ok_or_else(|| {
        AppError::NotConfigured("Configure an embedding/vector service before reviewing memory transfers.".into())
    })?)?;
    config.validate()?;
    let description = match kind {
        TransferKind::Embedding => {
            let embedding = config
                .embedding
                .ok_or_else(|| AppError::NotConfigured("Configure an embedding provider and model first.".into()))?;
            let endpoints = crate::agent::providers::endpoint_overrides(conn)?;
            let endpoint = endpoints
                .get(embedding.provider.as_str())
                .map(String::as_str)
                .unwrap_or(embedding.provider.default_endpoint());
            serde_json::json!({"provider":embedding.provider.as_str(),"model":embedding.model,"endpoint":endpoint,"dimension":config.dimension})
        }
        TransferKind::Sync => {
            let remote = config.remote.ok_or_else(|| {
                AppError::NotConfigured("Configure a Qdrant collection before enabling memory synchronization.".into())
            })?;
            serde_json::json!({"endpoint":remote.endpoint,"collection":remote.collection,"dimension":config.dimension,"embedding":config.embedding})
        }
    };
    let hash = crate::agent::tools::hash_params(&description);
    Ok((description.to_string(), hash))
}

pub fn preview(conn: &Connection, conversation: &str, kind: TransferKind, enabled: bool) -> AppResult<TransferReview> {
    if conversation.starts_with("temporary-") {
        return Err(AppError::Security("Temporary chats cannot enable saved-memory transfers.".into()));
    }
    if context::is_library(conn, conversation)? {
        return Err(AppError::Security("Project libraries cannot enable memory transfers.".into()));
    }
    let profile = agent_profiles::get(conn, agent_profiles::conversation_profile(conn, conversation)?)?;
    let (destination, destination_hash) = if enabled {
        destination(conn, kind)?
    } else {
        ("No new transfers".into(), crate::agent::tools::hash_params(&serde_json::json!({"kind":kind,"enabled":false})))
    };
    let mut records = if enabled { context::approved_memory_candidates(conn, conversation, "")? } else { vec![] };
    records.sort_by(|a, b| a.id.cmp(&b.id));
    let review_hash = crate::agent::tools::hash_params(&serde_json::json!({"version":1,"conversation":conversation,
        "profile":profile.id,"profileRevision":profile.revision,"kind":kind,"enabled":enabled,
        "destinationHash":destination_hash,"records":records}));
    Ok(TransferReview {
        profile_id: profile.id,
        profile_revision: profile.revision,
        kind,
        enabled,
        destination,
        destination_hash,
        records,
        review_hash,
    })
}

pub(crate) fn apply(
    conn: &mut Connection,
    conversation: &str,
    kind: TransferKind,
    enabled: bool,
    review_hash: &str,
) -> AppResult<agent_profiles::AgentProfile> {
    let tx = conn.transaction()?;
    let reviewed = preview(&tx, conversation, kind, enabled)?;
    if reviewed.review_hash != review_hash {
        return Err(AppError::InvalidInput(
            "Memory records, profile or destination changed. Refresh the transfer review.".into(),
        ));
    }
    match kind {
        TransferKind::Embedding=>tx.execute("UPDATE agent_profiles SET remote_embeddings_enabled=?2,remote_embedding_destination=?3,revision=revision+1,updated_at=?4 WHERE id=?1 AND revision=?5",params![reviewed.profile_id.as_str(),enabled,reviewed.destination_hash,now_ms(),reviewed.profile_revision])?,
        TransferKind::Sync=>tx.execute("UPDATE agent_profiles SET sync_enabled=?2,sync_destination=?3,revision=revision+1,updated_at=?4 WHERE id=?1 AND revision=?5",params![reviewed.profile_id.as_str(),enabled,reviewed.destination_hash,now_ms(),reviewed.profile_revision])?,
    };
    tx.execute(
        "DELETE FROM memory_transfer_grants WHERE profile_id=?1 AND kind=?2",
        params![reviewed.profile_id.as_str(), kind.as_str()],
    )?;
    if enabled {
        for memory in &reviewed.records {
            match kind {
                TransferKind::Embedding => tx.execute(
                    "UPDATE memories SET remote_embedding_eligible=1 WHERE id=?1 AND revision=?2 AND status='approved'",
                    params![memory.id, memory.revision],
                )?,
                TransferKind::Sync => tx.execute(
                    "UPDATE memories SET sync_eligible=1 WHERE id=?1 AND revision=?2 AND status='approved'",
                    params![memory.id, memory.revision],
                )?,
            };
            tx.execute("INSERT INTO memory_transfer_grants(profile_id,memory_id,memory_revision,kind,destination_hash,record_hash,review_hash,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![reviewed.profile_id.as_str(),memory.id,memory.revision,kind.as_str(),reviewed.destination_hash,record_hash(memory),reviewed.review_hash,now_ms()])?;
            if kind == TransferKind::Sync {
                crate::vector::memory::enqueue_existing_exports(&tx, memory, reviewed.profile_id)?;
            }
        }
    } else if kind == TransferKind::Sync {
        tx.execute(
            "DELETE FROM vector_outbox WHERE op='upsert' AND json_extract(payload,'$.memory.exportProfileId')=?1",
            [reviewed.profile_id.as_str()],
        )?;
    }
    tx.execute("UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,error_text='Memory transfer policy changed',updated_at_ms=?2 WHERE profile_id=?1 AND state!='invalid'",params![reviewed.profile_id.as_str(),now_ms()])?;
    super::audit::log(
        &tx,
        "memory.transferConsent",
        None,
        Some(reviewed.profile_id.as_str()),
        serde_json::json!({"kind":kind,"enabled":enabled,"reviewHash":reviewed.review_hash,"destinationHash":reviewed.destination_hash,"records":reviewed.records.iter().map(|memory|serde_json::json!({"id":memory.id,"revision":memory.revision})).collect::<Vec<_>>()}),
    )?;
    let profile = agent_profiles::get(&tx, reviewed.profile_id)?;
    tx.commit()?;
    Ok(profile)
}

pub(crate) fn authorized(
    conn: &Connection,
    profile: AgentProfileId,
    memory: &str,
    revision: i64,
    kind: TransferKind,
) -> AppResult<bool> {
    let policy = agent_profiles::get(conn, profile)?;
    let enabled = match kind {
        TransferKind::Embedding => policy.remote_embeddings_enabled,
        TransferKind::Sync => policy.sync_enabled,
    };
    if !enabled {
        return Ok(false);
    }
    let stored: Option<String> = match kind {
        TransferKind::Embedding => conn.query_row(
            "SELECT remote_embedding_destination FROM agent_profiles WHERE id=?1",
            [profile.as_str()],
            |row| row.get(0),
        )?,
        TransferKind::Sync => {
            conn.query_row("SELECT sync_destination FROM agent_profiles WHERE id=?1", [profile.as_str()], |row| {
                row.get(0)
            })?
        }
    };
    let (_, destination) = destination(conn, kind)?;
    if stored.as_deref() != Some(destination.as_str()) {
        return Ok(false);
    }
    let current = match context::memory_by_id(conn, memory) {
        Ok(memory) => memory,
        Err(AppError::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_transfer_grants g JOIN memories m ON m.id=g.memory_id WHERE g.profile_id=?1 AND g.memory_id=?2 AND g.memory_revision=?3 AND m.revision=g.memory_revision AND m.status='approved' AND g.kind=?4 AND g.destination_hash=?5 AND g.record_hash=?6 AND ((?4='embedding' AND m.remote_embedding_eligible=1) OR (?4='sync' AND m.sync_eligible=1)))",params![profile.as_str(),memory,revision,kind.as_str(),destination,record_hash(&current)],|row|row.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{conversations, kv, Db};
    fn setup() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conversations::create(conn,"personal",None,None,None)?;
            conversations::create_for_profile(conn,"coding",None,None,None,AgentProfileId::Coding)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES('p','profile','Approved personal preference','approved','personal',1),('c','profile','Approved coding preference','approved','coding',1),('unapproved','profile','Do not export','proposed','personal',1)",[])?;
            conn.execute("INSERT INTO vector_sync_state(key,value) VALUES('config',?1)",[serde_json::json!({"dimension":2,"distance":"cosine","embedding":{"provider":"openai","model":"reviewed-embedding"},"remote":{"endpoint":"https://example.cloud.qdrant.io:6334","collection":"reviewed"}}).to_string()])?;
            Ok(())
        }).unwrap();
        db
    }
    #[test]
    fn consent_is_exact_profile_revision_destination_and_records_and_cannot_replay() {
        let db = setup();
        db.with(|conn| {
            let reviewed = preview(conn, "personal", TransferKind::Embedding, true)?;
            assert_eq!(reviewed.records.iter().map(|memory| memory.id.as_str()).collect::<Vec<_>>(), vec!["p"]);
            apply(conn, "personal", TransferKind::Embedding, true, &reviewed.review_hash)?;
            assert!(authorized(conn, AgentProfileId::Personal, "p", 1, TransferKind::Embedding)?);
            assert!(!authorized(conn, AgentProfileId::Coding, "p", 1, TransferKind::Embedding)?);
            assert!(!authorized(conn, AgentProfileId::Personal, "p", 1, TransferKind::Sync)?);
            assert!(apply(conn, "personal", TransferKind::Embedding, true, &reviewed.review_hash).is_err());
            kv::set(conn, "providerEndpoints", &serde_json::json!({"openai":"https://changed.example/v1"}))?;
            assert!(
                !authorized(conn, AgentProfileId::Personal, "p", 1, TransferKind::Embedding)?,
                "a changed destination cannot reuse consent"
            );
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn changed_and_new_records_require_a_fresh_review_and_edited_revisions_lose_both_grants() {
        let db = setup();
        db.with(|conn| {
            let stale=preview(conn,"personal",TransferKind::Sync,true)?;
            context::review_memory(conn,"p","edited",Some("Revised private preference"),1)?;
            assert!(apply(conn,"personal",TransferKind::Sync,true,&stale.review_hash).is_err());
            context::review_memory(conn,"p","approved",None,2)?;
            for kind in [TransferKind::Embedding,TransferKind::Sync] {
                let reviewed=preview(conn,"personal",kind,true)?;
                apply(conn,"personal",kind,true,&reviewed.review_hash)?;
                assert!(authorized(conn,AgentProfileId::Personal,"p",3,kind)?);
            }
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES('new','profile','Newly approved data','approved','personal',1)",[])?;
            assert!(!authorized(conn,AgentProfileId::Personal,"new",1,TransferKind::Sync)?);
            context::review_memory(conn,"p","edited",Some("Changed again"),3)?;
            assert!(!authorized(conn,AgentProfileId::Personal,"p",3,TransferKind::Embedding)?);
            assert_eq!(conn.query_row("SELECT remote_embedding_eligible+sync_eligible FROM memories WHERE id='p'",[],|row|row.get::<_,i64>(0))?,0);
            assert!(preview(conn,"temporary-closed",TransferKind::Embedding,true).is_err());
            Ok(())
        }).unwrap();
    }
    #[test]
    fn shared_preferences_require_each_exporting_profiles_own_review() {
        let db = setup();
        db.with(|conn| {
            conn.execute("INSERT INTO memories(id,scope,body,status,kind,updated_at) VALUES('shared','shared','Shared preference','approved','shared-preference',1)",[])?;
            for owner in ["personal","coding"] {
                let reviewed=preview(conn,owner,TransferKind::Embedding,true)?;
                apply(conn,owner,TransferKind::Embedding,true,&reviewed.review_hash)?;
            }
            assert!(authorized(conn,AgentProfileId::Personal,"shared",1,TransferKind::Embedding)?);
            assert!(authorized(conn,AgentProfileId::Coding,"shared",1,TransferKind::Embedding)?);
            let disable=preview(conn,"personal",TransferKind::Embedding,false)?;
            apply(conn,"personal",TransferKind::Embedding,false,&disable.review_hash)?;
            assert!(!authorized(conn,AgentProfileId::Personal,"shared",1,TransferKind::Embedding)?);
            assert!(authorized(conn,AgentProfileId::Coding,"shared",1,TransferKind::Embedding)?,"one profile cannot remove or borrow another profile's reviewed grant");
            conn.execute("UPDATE memories SET workspace_id='changed-without-revision' WHERE id='shared'",[])?;
            assert!(!authorized(conn,AgentProfileId::Coding,"shared",1,TransferKind::Embedding)?,"scope is checked even if an association changes without a content revision");
            Ok(())
        }).unwrap();
    }
}
