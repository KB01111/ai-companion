//! Coding/Personal agent configuration, distinct from the application's data profiles.
use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AgentProfileId {
    Coding,
    Personal,
}
impl AgentProfileId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::Personal => "personal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalMode {
    ReviewEachAction,
    TaskApproval,
    FullAccept,
}
impl ApprovalMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReviewEachAction => "review-each-action",
            Self::TaskApproval => "task-approval",
            Self::FullAccept => "full-accept",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfile {
    pub id: AgentProfileId,
    pub name: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub approval_mode: ApprovalMode,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub remote_embeddings_enabled: bool,
    pub sync_enabled: bool,
    pub revision: i64,
}

/// User-reviewed policy replacement. Remote transfer controls have a separate review path.
#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileUpdate {
    pub id: AgentProfileId,
    pub expected_revision: i64,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub approval_mode: ApprovalMode,
    pub provider: Option<String>,
    pub model: Option<String>,
}

pub(crate) fn validate_update(update: &ProfileUpdate, allowed_tools: &[String]) -> AppResult<()> {
    if update.expected_revision < 1
        || update.instructions.len() > 16_000
        || update
            .tools
            .as_ref()
            .is_some_and(|tools| tools.len() > 128 || tools.iter().any(|tool| !allowed_tools.contains(tool)))
    {
        return Err(AppError::InvalidInput("Invalid profile instructions, revision or tool grants.".into()));
    }
    if update.provider.is_some() != update.model.is_some()
        || update
            .provider
            .as_ref()
            .is_some_and(|provider| crate::agent::providers::ProviderId::parse(provider).is_none())
        || update
            .model
            .as_ref()
            .is_some_and(|model| model.trim().is_empty() || model.len() > 200 || model.chars().any(char::is_control))
    {
        return Err(AppError::InvalidInput("Choose a valid provider and model together, or clear both.".into()));
    }
    Ok(())
}

/// Call only after host admission has been sealed and the old profile's work drained.
pub(crate) fn save_policy(
    conn: &mut Connection,
    update: ProfileUpdate,
    allowed_tools: &[String],
) -> AppResult<AgentProfile> {
    validate_update(&update, allowed_tools)?;
    let tx = conn.transaction()?;
    let mut tools = update.tools;
    if let Some(tools) = &mut tools {
        tools.sort();
        tools.dedup();
    }
    let changed = tx.execute("UPDATE agent_profiles SET instructions=?3,tools_json=?4,approval_mode=?5,provider=?6,model=?7,revision=revision+1,updated_at=?8 WHERE id=?1 AND revision=?2",
        rusqlite::params![update.id.as_str(),update.expected_revision,update.instructions,serde_json::to_string(&tools)?,update.approval_mode.as_str(),update.provider,update.model,super::now_ms()])?;
    if changed != 1 {
        return Err(AppError::InvalidInput("Profile changed since this review. Refresh it before saving.".into()));
    }
    tx.execute("UPDATE prime_runtime_sessions SET state='invalid',revision=revision+1,error_text='Profile policy changed',updated_at_ms=?2 WHERE profile_id=?1 AND state!='invalid'", rusqlite::params![update.id.as_str(),super::now_ms()])?;
    let profile = get(&tx, update.id)?;
    tx.commit()?;
    Ok(profile)
}

pub(super) fn enum_text<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let value = row.get::<_, Option<String>>(index)?;
    serde_json::from_value(value.map_or(serde_json::Value::Null, serde_json::Value::String))
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(error)))
}
const COLUMNS: &str =
    "id,name,instructions,tools_json,approval_mode,provider,model,remote_embeddings_enabled,sync_enabled,revision";
fn from_row(row: &Row<'_>) -> rusqlite::Result<AgentProfile> {
    let tools: String = row.get(3)?;
    Ok(AgentProfile {
        id: enum_text(row, 0)?,
        name: row.get(1)?,
        instructions: row.get(2)?,
        tools: serde_json::from_str(&tools).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(error))
        })?,
        approval_mode: enum_text(row, 4)?,
        provider: row.get(5)?,
        model: row.get(6)?,
        remote_embeddings_enabled: row.get(7)?,
        sync_enabled: row.get(8)?,
        revision: row.get(9)?,
    })
}
pub fn get(conn: &Connection, id: AgentProfileId) -> AppResult<AgentProfile> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM agent_profiles WHERE id=?1"), [id.as_str()], from_row)
        .optional()?
        .ok_or_else(|| AppError::NotFound("Agent profile is missing.".into()))
}
pub fn list(conn: &Connection) -> AppResult<Vec<AgentProfile>> {
    Ok(conn
        .prepare(&format!("SELECT {COLUMNS} FROM agent_profiles ORDER BY id"))?
        .query_map([], from_row)?
        .collect::<Result<Vec<_>, _>>()?)
}
pub fn conversation_profile(conn: &Connection, conversation: &str) -> AppResult<AgentProfileId> {
    conn.query_row("SELECT profile_id FROM conversations WHERE id=?1", [conversation], |row| enum_text(row, 0))
        .optional()?
        .ok_or_else(|| AppError::NotFound("Conversation is missing.".into()))
}

pub fn new_conversation_model(
    conn: &Connection,
    profile: AgentProfileId,
    provider: Option<&str>,
    model: Option<&str>,
    default_provider: Option<&str>,
    default_model: Option<&str>,
) -> AppResult<(Option<String>, Option<String>)> {
    let invalid = || AppError::InvalidInput("Choose a provider and model together, or clear both.".into());
    if provider.is_some() != model.is_some() {
        return Err(invalid());
    }
    let defaults = get(conn, profile)?;
    let (provider, model) = if provider.is_some() {
        (provider, model)
    } else if defaults.provider.is_some() || defaults.model.is_some() {
        (defaults.provider.as_deref(), defaults.model.as_deref())
    } else {
        (default_provider, default_model)
    };
    if provider.is_some() != model.is_some() {
        return Err(invalid());
    }
    Ok((provider.map(str::to_string), model.map(str::to_string)))
}

pub fn select_for_window(
    conn: &Connection,
    owner: &str,
    profile: AgentProfileId,
    current: Option<&str>,
    default_provider: Option<&str>,
    default_model: Option<&str>,
) -> AppResult<super::models::ConversationSummary> {
    if !matches!(owner, "main" | "companion") {
        return Err(AppError::Security("Unknown conversation window.".into()));
    }
    let tx = conn.unchecked_transaction()?;
    let key = |id: AgentProfileId| format!("agentProfileWindow.{owner}.{}", id.as_str());
    // Remember the actual current owner; no saved conversation is retargeted.
    if let Some(id) = current.filter(|id| !id.starts_with("temporary-")) {
        match super::conversations::get(&tx, id) {
            Ok(chat) if !chat.archived && !super::context::is_library(&tx, &chat.id)? => {
                super::kv::set(&tx, &key(chat.profile_id), &chat.id)?
            }
            Ok(_) | Err(AppError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let mut selected = None;
    if let Some(id) = super::kv::get::<String>(&tx, &key(profile))? {
        match super::conversations::get(&tx, &id) {
            Ok(chat) if chat.profile_id == profile && !chat.archived && !super::context::is_library(&tx, &chat.id)? => {
                selected = Some(chat)
            }
            Ok(_) | Err(AppError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let selected = match selected {
        Some(chat) => chat,
        None => {
            let (provider, model) = new_conversation_model(&tx, profile, None, None, default_provider, default_model)?;
            super::conversations::create_for_profile(
                &tx,
                &uuid::Uuid::new_v4().to_string(),
                provider.as_deref(),
                model.as_deref(),
                None,
                profile,
            )?
        }
    };
    super::kv::set(&tx, &key(profile), &selected.id)?;
    tx.commit()?;
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::super::{Db, MIGRATIONS};
    use super::{select_for_window, AgentProfileId};

    #[test]
    fn new_chat_model_defaults_prefer_explicit_choice_then_profile_then_application() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            let resolve = |provider, model| {
                super::new_conversation_model(
                    conn,
                    AgentProfileId::Personal,
                    provider,
                    model,
                    Some("openai"),
                    Some("application-model"),
                )
            };
            assert_eq!(resolve(None, None)?, (Some("openai".into()), Some("application-model".into())));
            conn.execute(
                "UPDATE agent_profiles SET provider='anthropic', model='profile-model' WHERE id='personal'",
                [],
            )?;
            let (provider, model) = resolve(None, None)?;
            let chat = super::super::conversations::create(
                conn,
                "normal-new-chat",
                provider.as_deref(),
                model.as_deref(),
                None,
            )?;
            assert_eq!(chat.provider.as_deref(), Some("anthropic"));
            assert_eq!(chat.model.as_deref(), Some("profile-model"));
            assert_eq!(
                resolve(Some("openrouter"), Some("chosen"))?,
                (Some("openrouter".into()), Some("chosen".into()))
            );
            assert!(resolve(Some("openai"), None).is_err());
            assert!(resolve(None, Some("chosen")).is_err());
            conn.execute("UPDATE agent_profiles SET model='updated-profile-model' WHERE id='personal'", [])?;
            assert_eq!(super::super::conversations::get(conn, &chat.id)?.model.as_deref(), Some("profile-model"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn bounded_literal_retrieval_ranks_before_limiting_and_keeps_workspace_scope() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create(conn, "personal", None, None, None)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES('old-match','profile','Favourite herb is cilantro','approved','personal',0)", [])?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,workspace_id,updated_at) VALUES('wrong-workspace','profile','Cilantro private workspace','approved','personal','other-workspace',999)", [])?;
            for index in 0..120 {
                conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES(?1,'profile',?2,'approved','personal',?3)", rusqlite::params![format!("recent-{index}"), "Unrelated remembered detail. ".repeat(65),index+1])?;
            }
            let result = super::super::context::assemble(conn, "personal", "What herb do I like? cilantro")?;
            assert_eq!(result.memory_ids.first().map(String::as_str), Some("old-match"));
            assert!(!result.memory_ids.iter().any(|id| id == "wrong-workspace"));
            assert!(result.used_memories.len() < 10, "prompt retrieval stays within the existing byte budget");
            Ok(())
        }).unwrap();
    }

    #[test]
    fn legacy_assignment_requires_another_approval_and_cannot_take_another_profiles_memory() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create(conn, "personal", None, None, None)?;
            super::super::conversations::create_for_profile(conn, "coding", None, None, None, AgentProfileId::Coding)?;
            conn.execute("INSERT INTO memories(id,scope,body,status,kind,updated_at) VALUES('legacy','global','Explicit preference','approved','legacy',1)", [])?;
            super::super::context::assign_memory(conn, "personal", "legacy", 1, false)?;
            assert!(super::super::context::assemble(conn, "personal", "preference")?.memory_ids.is_empty());
            assert!(super::super::context::assign_memory(conn, "coding", "legacy", 2, false).is_err());
            assert!(super::super::context::assign_memory(conn, "personal", "legacy", 1, true).is_err());
            super::super::context::review_memory(conn, "legacy", "approved", None, 2)?;
            assert_eq!(super::super::context::assemble(conn, "personal", "preference")?.memory_ids, vec!["legacy"]);
            assert!(super::super::context::assemble(conn, "coding", "preference")?.memory_ids.is_empty());
            super::super::context::assign_memory(conn, "personal", "legacy", 3, true)?;
            assert!(super::super::context::assemble(conn, "coding", "preference")?.memory_ids.is_empty());
            super::super::context::review_memory(conn, "legacy", "approved", None, 4)?;
            assert_eq!(super::super::context::assemble(conn, "coding", "preference")?.memory_ids, vec!["legacy"]);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn profile_policy_updates_are_exact_reviewed_revisions_and_cannot_enable_remote_transfers() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            let update = super::ProfileUpdate {
                id: AgentProfileId::Personal,
                expected_revision: 1,
                instructions: "New policy".into(),
                tools: Some(vec!["read_file".into(), "read_file".into()]),
                approval_mode: super::ApprovalMode::TaskApproval,
                provider: None,
                model: None,
            };
            let allowed = vec!["read_file".into()];
            let saved = super::save_policy(conn, update.clone(), &allowed)?;
            assert_eq!(saved.revision, 2);
            assert_eq!(saved.tools, Some(allowed.clone()));
            assert!(!saved.remote_embeddings_enabled && !saved.sync_enabled);
            assert!(
                super::save_policy(conn, update.clone(), &allowed).is_err(),
                "stale review cannot overwrite a newer policy"
            );
            let mut invalid = update.clone();
            invalid.expected_revision = 2;
            invalid.tools = Some(vec!["invented_tool".into()]);
            assert!(super::save_policy(conn, invalid, &allowed).is_err());
            let mut invalid = update;
            invalid.expected_revision = 2;
            invalid.provider = Some("openai".into());
            assert!(super::save_policy(conn, invalid, &allowed).is_err());
            assert_eq!(super::get(conn, AgentProfileId::Personal)?.revision, 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn forks_and_summaries_keep_the_saved_profile_without_a_workspace() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create_for_profile(conn, "coding", None, None, None, AgentProfileId::Coding)?;
            conn.execute("INSERT INTO messages(id,conversation_id,role,content_json,status,created_at) VALUES('head','coding','user','[]','complete',1)", [])?;
            super::super::conversations::set_head(conn, "coding", "head")?;
            let fork = super::super::messages::fork(conn, "coding", "head")?;
            assert_eq!(fork.profile_id, AgentProfileId::Coding);
            let summary = super::super::context::Summary { head_id: "head".into(), message_ids: vec!["head".into()], body: "Coding digest".into() };
            super::super::context::record_summary(conn, "coding", &summary)?;
            let owner: String = conn.query_row("SELECT profile_id FROM branch_summaries WHERE conversation_id='coding'", [], |row| row.get(0))?;
            assert_eq!(owner, "coding");
            conn.execute("UPDATE branch_summaries SET profile_id='personal' WHERE conversation_id='coding'", [])?;
            assert!(super::super::context::state(conn, "coding")?.summaries.is_empty(), "a foreign summary must never be reused");
            Ok(())
        }).unwrap();
    }

    #[test]
    fn profile_instructions_and_tool_grants_are_refreshed_and_intersected() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create(conn, "personal", None, None, None)?;
            conn.execute("UPDATE agent_profiles SET instructions='Profile instruction',tools_json='[\"read_file\",\"write_file\"]' WHERE id='personal'", [])?;
            let first = super::super::context::assemble(conn, "personal", "")?;
            assert!(first.instructions.contains("Profile instruction"));
            assert_eq!(first.tools, Some(vec!["read_file".into(), "write_file".into()]));
            conn.execute("INSERT INTO presets(id,name,instructions,tools_json,knowledge_json) VALUES('narrow','Narrow','Preset instruction','[\"read_file\",\"external_tool\"]','[]')", [])?;
            conn.execute("INSERT INTO chat_context(conversation_id,preset_id) VALUES('personal','narrow')", [])?;
            let second = super::super::context::assemble(conn, "personal", "")?;
            assert_eq!(second.tools, Some(vec!["read_file".into()]));
            assert!(second.instructions.contains("cannot grant permissions"));
            Ok(())
        }).unwrap();
    }

    #[test]
    fn temporary_configuration_refreshes_profiles_without_copying_memories() {
        let db = Db::open_in_memory().unwrap();
        let mirror = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conn.execute("UPDATE agent_profiles SET instructions='Fresh policy',approval_mode='task-approval',revision=2 WHERE id='personal'", [])?;
            conn.execute("INSERT INTO memories(id,scope,body,status,profile_id,updated_at) VALUES('private','global','Must not copy','approved','personal',1)", [])?;
            Ok(())
        }).unwrap();
        db.copy_configuration(&mirror).unwrap();
        mirror
            .with(|conn| {
                let profile = super::get(conn, AgentProfileId::Personal)?;
                assert_eq!(profile.instructions, "Fresh policy");
                assert_eq!(profile.approval_mode, super::ApprovalMode::TaskApproval);
                assert_eq!(profile.revision, 2);
                let count: i64 = conn.query_row("SELECT count(*) FROM memories", [], |row| row.get(0))?;
                assert_eq!(count, 0);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn profile_selection_keeps_window_conversations_independent_across_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile-chats.sqlite");
        let db = Db::open(&path).unwrap();
        let coding_id = db
            .with(|conn| {
                super::super::conversations::create(conn, "main-personal", Some("openai"), Some("chosen"), None)?;
                let coding = select_for_window(
                    conn,
                    "main",
                    AgentProfileId::Coding,
                    Some("main-personal"),
                    Some("openai"),
                    Some("default"),
                )?;
                let companion = select_for_window(conn, "companion", AgentProfileId::Coding, None, None, None)?;
                assert_ne!(coding.id, companion.id, "the other window must not inherit an unrelated active chat");
                let personal = select_for_window(conn, "main", AgentProfileId::Personal, Some(&coding.id), None, None)?;
                assert_eq!(personal.id, "main-personal");
                assert_eq!(personal.profile_id, AgentProfileId::Personal);
                assert_eq!(personal.model.as_deref(), Some("chosen"));
                Ok(coding.id)
            })
            .unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        db.with(|conn| {
            assert_eq!(select_for_window(conn, "main", AgentProfileId::Coding, None, None, None)?.id, coding_id);
            super::super::conversations::delete(conn, &coding_id)?;
            let replacement = select_for_window(conn, "main", AgentProfileId::Coding, None, None, None)?;
            assert_ne!(replacement.id, coding_id);
            assert_eq!(replacement.profile_id, AgentProfileId::Coding);
            assert!(select_for_window(conn, "untrusted-owner", AgentProfileId::Personal, None, None, None).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn profile_model_defaults_do_not_replace_an_existing_conversation_choice() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conn.execute(
                "UPDATE agent_profiles SET provider='anthropic',model='profile-default' WHERE id='coding'",
                [],
            )?;
            let chat =
                select_for_window(conn, "main", AgentProfileId::Coding, None, Some("openai"), Some("global-default"))?;
            assert_eq!(chat.provider.as_deref(), Some("anthropic"));
            assert_eq!(chat.model.as_deref(), Some("profile-default"));
            super::super::conversations::set_model(
                conn,
                &chat.id,
                "openai",
                "conversation-choice",
                &Default::default(),
            )?;
            conn.execute(
                "UPDATE agent_profiles SET model='changed-profile-default',revision=revision+1 WHERE id='coding'",
                [],
            )?;
            let restored = select_for_window(conn, "main", AgentProfileId::Coding, None, None, None)?;
            assert_eq!(restored.id, chat.id);
            assert_eq!(restored.provider.as_deref(), Some("openai"));
            assert_eq!(restored.model.as_deref(), Some("conversation-choice"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn scoped_memory_retrieval_excludes_other_profile_and_unassigned_legacy_records() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conn.execute(
                "INSERT INTO conversations(id,profile_id,created_at,updated_at) VALUES
                ('personal','personal',1,1),('coding','coding',1,1)",
                [],
            )?;
            conn.execute(
                "INSERT INTO memories(id,scope,body,status,profile_id,kind,updated_at) VALUES
                ('p','global','PERSONAL_PREFERENCE','approved','personal','preference',1),
                ('c','global','CODING_PREFERENCE','approved','coding','preference',1),
                ('shared','shared','SHARED_PREFERENCE','approved',NULL,'shared-preference',1),
                ('legacy','global','LEGACY_UNASSIGNED','approved',NULL,'legacy',1),
                ('edited','global','EDITED_NOT_APPROVED','edited','personal','preference',1)",
                [],
            )?;
            for (conversation, own, forbidden) in
                [("personal", "p", "CODING_PREFERENCE"), ("coding", "c", "PERSONAL_PREFERENCE")]
            {
                let context = super::super::context::assemble(conn, conversation, "preference")?;
                let mut actual = context.memory_ids;
                actual.sort();
                let mut expected = vec![own.to_string(), "shared".to_string()];
                expected.sort();
                assert_eq!(
                    actual, expected,
                    "retrieval must filter profile and current approval before prompt inclusion"
                );
                assert!(!context.instructions.contains(forbidden));
                assert!(!context.instructions.contains("LEGACY_UNASSIGNED"));
                assert!(!context.instructions.contains("EDITED_NOT_APPROVED"));
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn new_global_proposals_belong_to_the_conversation_profile_and_stay_local_unapproved() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create(conn, "personal", None, None, None)?;
            let memory =
                super::super::context::propose_memory(conn, "personal", "global", "Personal preference", None)?;
            let actual = conn.query_row(
                "SELECT profile_id,status,remote_embedding_eligible,sync_eligible FROM memories WHERE id=?1",
                [&memory.id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )?;
            assert_eq!(actual, (Some("personal".into()), "proposed".into(), false, false));
            assert!(super::super::context::assemble(conn, "personal", "preference")?.memory_ids.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn new_conversations_choose_profile_once_and_cannot_be_retargeted() {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            super::super::conversations::create(conn, "general", None, None, None)?;
            super::super::conversations::create(conn, "repo", None, None, Some("D:/repo"))?;
            let owner: String =
                conn.query_row("SELECT profile_id FROM conversations WHERE id='repo'", [], |row| row.get(0))?;
            assert_eq!(owner, "coding");
            assert!(conn.execute("UPDATE conversations SET profile_id='coding' WHERE id='general'", []).is_err());
            assert!(conn.execute("DELETE FROM agent_profiles WHERE id='personal'", []).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn profile_migration_assigns_legacy_ownership_and_holds_global_memories_for_review() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.sqlite");
        let old = Db::open_with_migrations(&path, &MIGRATIONS[..12]).unwrap();
        old.with(|conn| {
            conn.execute(
                "INSERT INTO conversations(id,title,workspace_path,created_at,updated_at) VALUES
                ('personal','General',NULL,1,1),('repo','Repository','D:\\repo',1,1),
                ('project','Project',NULL,1,1),('library','Library',NULL,1,1)",
                [],
            )?;
            conn.execute("INSERT INTO projects(id,title,library_id,updated_at) VALUES('p','Project','library',1)", [])?;
            conn.execute("INSERT INTO chat_context(conversation_id,project_id) VALUES('project','p')", [])?;
            conn.execute(
                "INSERT INTO memories(id,scope,scope_id,body,status,source_conversation_id,revision,updated_at) VALUES
                ('global','global',NULL,'Legacy global preference','approved','personal',4,1),
                ('chat','chat','personal','Approved personal fact','approved','personal',2,1),
                ('project-memory','project','p','Approved project fact','approved','project',3,1),
                ('orphan','chat','missing','Unassigned legacy fact','approved',NULL,1,1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        drop(old);
        let db = Db::open(&path).unwrap();
        db.with(|conn| {
            let defaults = conn
                .prepare("SELECT id,approval_mode FROM agent_profiles ORDER BY id")?
                .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(
                defaults,
                vec![("coding".into(), "full-accept".into()), ("personal".into(), "review-each-action".into())]
            );
            for (id, expected) in
                [("personal", "personal"), ("repo", "coding"), ("project", "coding"), ("library", "coding")]
            {
                let actual: String =
                    conn.query_row("SELECT profile_id FROM conversations WHERE id=?1", [id], |row| row.get(0))?;
                assert_eq!(actual, expected);
            }
            for (id, expected, revision) in [
                ("global", None, 4),
                ("chat", Some("personal"), 2),
                ("project-memory", Some("coding"), 3),
                ("orphan", None, 1),
            ] {
                let actual = conn.query_row(
                    "SELECT profile_id,revision,remote_embedding_eligible,sync_eligible FROM memories WHERE id=?1",
                    [id],
                    |row| {
                        Ok((
                            row.get::<_, Option<String>>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, bool>(2)?,
                            row.get::<_, bool>(3)?,
                        ))
                    },
                )?;
                assert_eq!(actual, (expected.map(str::to_string), revision, false, false));
            }
            Ok(())
        })
        .unwrap();
    }
}
