//! User-owned context. Membership, approval and literal bounded retrieval are checked at run time.
use super::{
    assets, conversations,
    models::{Citation, MessagePart},
    now_ms,
};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub title: String,
    pub instructions: String,
    pub library_id: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatConfig {
    pub project_id: Option<String>,
    pub preset_id: Option<String>,
    pub instructions: String,
    pub reasoning: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub tools: Vec<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub knowledge_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub id: String,
    pub scope: String,
    pub scope_id: Option<String>,
    pub body: String,
    pub status: String,
    pub source_conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    pub revision: i64,
    pub profile_id: Option<super::agent_profiles::AgentProfileId>,
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
    pub kind: MemoryKind,
    pub source_ids: Vec<String>,
    pub remote_embedding_eligible: bool,
    pub sync_eligible: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryKind {
    Fact,
    Preference,
    Project,
    Workflow,
    SharedPreference,
    #[default]
    Legacy,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Knowledge {
    pub id: String,
    pub project_id: String,
    pub asset_id: String,
    pub filename: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub head_id: String,
    pub message_ids: Vec<String>,
    pub body: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryUse {
    pub id: String,
    pub revision: i64,
    pub scope: String,
    pub source_conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    #[serde(default)]
    pub profile_id: Option<super::agent_profiles::AgentProfileId>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub kind: MemoryKind,
    #[serde(default)]
    pub source_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextState {
    pub profile: super::agent_profiles::AgentProfile,
    pub config: ChatConfig,
    pub projects: Vec<Project>,
    pub presets: Vec<Preset>,
    pub memories: Vec<Memory>,
    pub unassigned_memories: Vec<Memory>,
    pub knowledge: Vec<Knowledge>,
    pub summaries: Vec<Summary>,
    pub used_memory_ids: Vec<String>,
    pub used_memories: Vec<MemoryUse>,
    pub citations: Vec<Citation>,
    pub temporary: bool,
    pub metadata: ModelMetadata,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadata {
    pub context_window: Option<u32>,
    pub vision: bool,
    pub reasoning_levels: Vec<String>,
    pub source: String,
}

pub fn model_metadata(c: &Connection, conversation: &str) -> AppResult<ModelMetadata> {
    let conv = conversations::get(c, conversation)?;
    let model = conv.model.as_deref().unwrap_or("");
    let provider = conv.provider.as_deref().and_then(crate::agent::providers::ProviderId::parse);
    let cached = if let Some(provider) = provider {
        super::kv::cached_models(c, provider.as_str())?
            .and_then(|(_, raw)| serde_json::from_str::<Vec<crate::agent::providers::ModelInfo>>(&raw).ok())
            .and_then(|models| models.into_iter().find(|m| m.id == model))
            .and_then(|m| m.context_window)
    } else {
        None
    };
    let known = provider.and_then(|p| crate::agent::providers::known_context(p, model));
    let reasoning = provider.is_some_and(|p| {
        use crate::agent::providers::ProviderId as P;
        matches!(p, P::OpenAi | P::OpenRouter | P::Accounts)
    }) && {
        let m = model.rsplit('/').next().unwrap_or(model);
        m.starts_with("gpt-5") || m == "o3" || m.starts_with("o3-") || m == "o4-mini" || m.starts_with("o4-mini-")
    };
    Ok(ModelMetadata {
        context_window: conv.model_settings.context_window.or(cached).or(known),
        vision: crate::vision::native_images(conv.provider.as_deref().unwrap_or(""), model),
        reasoning_levels: if reasoning { vec!["low".into(), "medium".into(), "high".into()] } else { vec![] },
        source: if conv.model_settings.context_window.is_some() {
            "manual override"
        } else if cached.is_some() {
            "provider metadata"
        } else if known.is_some() {
            "built-in supported model limit"
        } else {
            "unknown; 4096 fallback"
        }
        .into(),
    })
}

pub struct Assembly {
    pub instructions: String,
    pub memory_ids: Vec<String>,
    pub used_memories: Vec<MemoryUse>,
    pub citations: Vec<Citation>,
    pub tools: Option<Vec<String>>,
}

fn bounded(value: &str, max: usize, label: &str) -> AppResult<()> {
    if value.len() > max || value.contains('\0') {
        return Err(AppError::InvalidInput(format!("{label} exceeds {max} bytes or contains NUL.")));
    }
    Ok(())
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn is_library(c: &Connection, conversation: &str) -> AppResult<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE library_id=?1)", [conversation], |r| r.get(0))?)
}
pub fn config(c: &Connection, conversation: &str) -> AppResult<ChatConfig> {
    conversations::get(c, conversation)?;
    Ok(c.query_row(
        "SELECT project_id,preset_id,instructions,reasoning FROM chat_context WHERE conversation_id=?1",
        [conversation],
        |r| {
            Ok(ChatConfig {
                project_id: r.get(0)?,
                preset_id: r.get(1)?,
                instructions: r.get(2)?,
                reasoning: r.get(3)?,
            })
        },
    )
    .optional()?
    .unwrap_or_default())
}
pub fn set_config(c: &Connection, conversation: &str, value: ChatConfig) -> AppResult<()> {
    conversations::get(c, conversation)?;
    bounded(&value.instructions, 16000, "Chat instructions")?;
    if is_library(c, conversation)? {
        return Err(AppError::Security("Project libraries cannot be used as chats.".into()));
    }
    if conversation.starts_with("temporary-") && (value.project_id.is_some() || value.preset_id.is_some()) {
        return Err(AppError::InvalidInput("Temporary chats cannot use projects or saved presets.".into()));
    }
    if let Some(p) = &value.project_id {
        project(c, p)?;
    }
    if let Some(p) = &value.preset_id {
        preset(c, p)?;
    }
    if let Some(level) = &value.reasoning {
        if !model_metadata(c, conversation)?.reasoning_levels.contains(level) {
            return Err(AppError::InvalidInput("This model does not expose that reasoning control.".into()));
        }
    }
    c.execute("INSERT INTO chat_context(conversation_id,project_id,preset_id,instructions,reasoning) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(conversation_id) DO UPDATE SET project_id=excluded.project_id,preset_id=excluded.preset_id,instructions=excluded.instructions,reasoning=excluded.reasoning",params![conversation,value.project_id,value.preset_id,value.instructions,value.reasoning])?;
    if let Some(p) = value.preset_id {
        let p = preset(c, &p)?;
        if let (Some(provider), Some(model)) = (p.provider, p.model) {
            conversations::set_model(
                c,
                conversation,
                &provider,
                &model,
                &conversations::get(c, conversation)?.model_settings,
            )?;
        }
    }
    Ok(())
}
pub fn project(c: &Connection, id: &str) -> AppResult<Project> {
    c.query_row("SELECT id,title,instructions,library_id FROM projects WHERE id=?1", [id], |r| {
        Ok(Project { id: r.get(0)?, title: r.get(1)?, instructions: r.get(2)?, library_id: r.get(3)? })
    })
    .optional()?
    .ok_or_else(|| AppError::NotFound("Project not found.".into()))
}
pub fn save_project(c: &Connection, existing: Option<&str>, title: &str, instructions: &str) -> AppResult<Project> {
    bounded(title, 200, "Project name")?;
    bounded(instructions, 16000, "Project instructions")?;
    if title.trim().is_empty() {
        return Err(AppError::InvalidInput("Give the project a name.".into()));
    }
    let tx = c.unchecked_transaction()?;
    let p = if let Some(id) = existing {
        project(&tx, id)?
    } else {
        let library_id = format!("library-{}", id());
        conversations::create(&tx, &library_id, None, None, None)?;
        Project { id: id(), title: title.into(), instructions: instructions.into(), library_id }
    };
    tx.execute("INSERT INTO projects(id,title,instructions,library_id,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET title=excluded.title,instructions=excluded.instructions,updated_at=excluded.updated_at",params![p.id,title.trim(),instructions,p.library_id,now_ms()])?;
    tx.commit()?;
    project(c, &p.id)
}
pub fn delete_project(c: &Connection, id: &str) -> AppResult<()> {
    let p = project(c, id)?;
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM knowledge_fts WHERE project_id=?1", [id])?;
    tx.execute("DELETE FROM memories WHERE scope='project' AND scope_id=?1", [id])?;
    tx.execute("DELETE FROM projects WHERE id=?1", [id])?;
    tx.execute("DELETE FROM conversations WHERE id=?1", [&p.library_id])?;
    tx.commit()?;
    Ok(())
}
pub fn preset(c: &Connection, id: &str) -> AppResult<Preset> {
    let raw: Option<(Preset, String, String)> = c
        .query_row(
            "SELECT id,name,instructions,tools_json,provider,model,knowledge_json FROM presets WHERE id=?1",
            [id],
            |r| {
                Ok((
                    Preset {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        instructions: r.get(2)?,
                        tools: vec![],
                        provider: r.get(4)?,
                        model: r.get(5)?,
                        knowledge_ids: vec![],
                    },
                    r.get(3)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()?;
    let (mut preset, tools, knowledge) = raw.ok_or_else(|| AppError::NotFound("Preset not found.".into()))?;
    preset.tools = serde_json::from_str(&tools)?;
    preset.knowledge_ids = serde_json::from_str(&knowledge)?;
    Ok(preset)
}
pub fn save_preset(c: &Connection, mut p: Preset, allowed: &[String]) -> AppResult<Preset> {
    bounded(&p.name, 200, "Preset name")?;
    bounded(&p.instructions, 16000, "Preset instructions")?;
    if p.name.trim().is_empty()
        || p.tools.len() > 64
        || p.knowledge_ids.len() > 32
        || p.tools.iter().any(|t| !allowed.contains(t))
    {
        return Err(AppError::InvalidInput("Invalid preset name, tools or knowledge references.".into()));
    }
    if p.provider.is_some() != p.model.is_some() {
        return Err(AppError::InvalidInput("Choose both provider and model.".into()));
    }
    if let Some(provider) = &p.provider {
        if crate::agent::providers::ProviderId::parse(provider).is_none() {
            return Err(AppError::InvalidInput("Unknown provider.".into()));
        }
    }
    if let Some(model) = &p.model {
        bounded(model, 200, "Model")?;
        if model.trim().is_empty() {
            return Err(AppError::InvalidInput("Model cannot be empty.".into()));
        }
    }
    for k in &p.knowledge_ids {
        if !c.query_row("SELECT EXISTS(SELECT 1 FROM knowledge WHERE id=?1)", [k], |r| r.get::<_, bool>(0))? {
            return Err(AppError::InvalidInput("Knowledge reference no longer exists.".into()));
        }
    }
    if p.id.is_empty() {
        p.id = id();
    } else {
        preset(c, &p.id)?;
    }
    c.execute("INSERT INTO presets(id,name,instructions,tools_json,provider,model,knowledge_json) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET name=excluded.name,instructions=excluded.instructions,tools_json=excluded.tools_json,provider=excluded.provider,model=excluded.model,knowledge_json=excluded.knowledge_json",params![p.id,p.name,p.instructions,serde_json::to_string(&p.tools)?,p.provider,p.model,serde_json::to_string(&p.knowledge_ids)?])?;
    Ok(p)
}
pub fn delete_preset(c: &Connection, id: &str) -> AppResult<()> {
    preset(c, id)?;
    c.execute("DELETE FROM presets WHERE id=?1", [id])?;
    Ok(())
}

pub fn add_knowledge(c: &Connection, conversation: &str, asset_id: &str) -> AppResult<Knowledge> {
    if conversation.starts_with("temporary-") {
        return Err(AppError::Security("Temporary attachments cannot enter project knowledge.".into()));
    }
    let cfg = config(c, conversation)?;
    let p = project(
        c,
        cfg.project_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidInput("Assign this chat to a project first.".into()))?,
    )?;
    let asset = assets::get(c, conversation, asset_id)?;
    let text = assets::context(c, asset_id)?.ok_or_else(|| {
        AppError::InvalidInput(
            "This attachment has no extracted text. Describe it first or use a text document.".into(),
        )
    })?;
    let count: i64 = c.query_row("SELECT count(*) FROM knowledge WHERE project_id=?1", [&p.id], |r| r.get(0))?;
    if count >= 32 {
        return Err(AppError::InvalidInput("Projects support up to 32 knowledge files.".into()));
    }
    let tx = c.unchecked_transaction()?;
    let mut parts = vec![MessagePart::Asset { asset }];
    assets::fork_parts(&tx, conversation, &p.library_id, &mut parts)?;
    let asset = parts[0].asset().unwrap();
    tx.execute("UPDATE assets SET project_id=?1 WHERE id=?2", params![p.id, asset.id])?;
    let k = Knowledge { id: id(), project_id: p.id, asset_id: asset.id.clone(), filename: asset.filename.clone() };
    tx.execute(
        "INSERT INTO knowledge(id,project_id,asset_id,filename) VALUES(?1,?2,?3,?4)",
        params![k.id, k.project_id, k.asset_id, k.filename],
    )?;
    let chars: Vec<char> = text.chars().collect();
    for (i, chunk) in chars.chunks(1200).take(256).enumerate() {
        let source = format!("{} — passage {}", k.filename, i + 1);
        tx.execute(
            "INSERT INTO knowledge_fts(knowledge_id,project_id,source,passage) VALUES(?1,?2,?3,?4)",
            params![k.id, k.project_id, source, chunk.iter().collect::<String>()],
        )?;
    }
    tx.commit()?;
    Ok(k)
}
pub fn remove_knowledge(c: &Connection, conversation: &str, id: &str) -> AppResult<()> {
    let cfg = config(c, conversation)?;
    let (project, asset): (String, String) =
        c.query_row("SELECT project_id,asset_id FROM knowledge WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if cfg.project_id.as_deref() != Some(&project) {
        return Err(AppError::Security("Knowledge belongs to another project.".into()));
    }
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM knowledge_fts WHERE knowledge_id=?1", [id])?;
    tx.execute("DELETE FROM assets WHERE id=?1", [asset])?;
    tx.commit()?;
    Ok(())
}
fn memory_from(r: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    let sources: String = r.get(12)?;
    Ok(Memory {
        id: r.get(0)?,
        scope: r.get(1)?,
        scope_id: r.get(2)?,
        body: r.get(3)?,
        status: r.get(4)?,
        source_conversation_id: r.get(5)?,
        source_message_id: r.get(6)?,
        revision: r.get(7)?,
        profile_id: super::agent_profiles::enum_text(r, 8)?,
        project_id: r.get(9)?,
        workspace_id: r.get(10)?,
        kind: super::agent_profiles::enum_text(r, 11)?,
        source_ids: serde_json::from_str(&sources).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(12, rusqlite::types::Type::Text, Box::new(error))
        })?,
        remote_embedding_eligible: r.get(13)?,
        sync_eligible: r.get(14)?,
    })
}
pub(crate) fn memory_by_id(c: &Connection, id: &str) -> AppResult<Memory> {
    c.query_row("SELECT id,scope,scope_id,body,status,source_conversation_id,source_message_id,revision,profile_id,project_id,workspace_id,kind,source_ids_json,remote_embedding_eligible,sync_eligible FROM memories WHERE id=?1", [id], memory_from)
        .optional()?.ok_or_else(|| AppError::NotFound("Memory no longer exists.".into()))
}
pub fn propose_memory(
    c: &Connection,
    conversation: &str,
    scope: &str,
    body: &str,
    source: Option<&str>,
) -> AppResult<Memory> {
    if conversation.starts_with("temporary-") {
        return Err(AppError::Security("Temporary chats cannot create memories.".into()));
    }
    bounded(body, 2000, "Memory")?;
    if body.trim().is_empty() {
        return Err(AppError::InvalidInput("Memory cannot be empty.".into()));
    }
    let cfg = config(c, conversation)?;
    let scope_id = match scope {
        "global" => None,
        "chat" => Some(conversation.to_string()),
        "project" => Some(cfg.project_id.ok_or_else(|| AppError::InvalidInput("Choose a project first.".into()))?),
        _ => return Err(AppError::InvalidInput("Unknown memory scope.".into())),
    };
    let fallback_source = conversations::head(c, conversation)?;
    let source = source.or(fallback_source.as_deref());
    if let Some(source) = source {
        if !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)",
            params![source, conversation],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(AppError::Security("Memory source belongs to another chat.".into()));
        }
    }
    let id = id();
    let owner = super::agent_profiles::conversation_profile(c, conversation)?;
    let project = (scope == "project").then_some(scope_id.as_deref()).flatten();
    let source_ids = serde_json::to_string(&source.into_iter().collect::<Vec<_>>())?;
    c.execute("INSERT INTO memories(id,scope,scope_id,body,status,source_conversation_id,source_message_id,updated_at,profile_id,project_id,source_ids_json) VALUES(?1,?2,?3,?4,'proposed',?5,?6,?7,?8,?9,?10)",params![id,scope,scope_id,body,conversation,source,now_ms(),owner.as_str(),project,source_ids])?;
    c.query_row("SELECT id,scope,scope_id,body,status,source_conversation_id,source_message_id,revision,profile_id,project_id,workspace_id,kind,source_ids_json,remote_embedding_eligible,sync_eligible FROM memories WHERE id=?1",[id],memory_from).map_err(Into::into)
}
/// Only this explicit user command reviews proposals. Model tools can never call it.
pub fn review_memory(
    c: &Connection,
    id: &str,
    status: &str,
    body: Option<&str>,
    expected_revision: i64,
) -> AppResult<()> {
    if !["approved", "rejected", "edited", "deleted"].contains(&status) {
        return Err(AppError::InvalidInput("Invalid memory decision.".into()));
    }
    if status == "edited" && body.is_none_or(|b| b.trim().is_empty()) {
        return Err(AppError::InvalidInput("Edited memory cannot be empty.".into()));
    }
    if status != "edited" && body.is_some() {
        return Err(AppError::InvalidInput("Edit the memory before reviewing the new text.".into()));
    }
    if let Some(body) = body {
        bounded(body, 2000, "Memory")?;
    }
    let changed=c.execute("UPDATE memories SET status=?2,body=CASE WHEN ?2='deleted' THEN '' ELSE coalesce(?3,body) END,revision=revision+1,updated_at=?4 WHERE id=?1 AND status!='deleted' AND revision=?5",params![id,status,body,now_ms(),expected_revision])?;
    if changed == 0 {
        return Err(AppError::InvalidInput(
            "Memory changed or was deleted. Refresh it and review the current text before trying again.".into(),
        ));
    }
    Ok(())
}
pub fn unassigned_memories(c: &Connection) -> AppResult<Vec<Memory>> {
    let mut statement = c.prepare("SELECT id,scope,scope_id,body,status,source_conversation_id,source_message_id,revision,profile_id,project_id,workspace_id,kind,source_ids_json,remote_embedding_eligible,sync_eligible FROM memories WHERE profile_id IS NULL AND NOT(scope='shared' AND kind='shared-preference') AND status!='deleted' ORDER BY updated_at DESC,id LIMIT 100")?;
    let rows = statement.query_map([], memory_from)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
/// Category edits never widen ownership and always invalidate the previous approval.
pub fn set_memory_kind(
    c: &Connection,
    conversation: &str,
    id: &str,
    kind: MemoryKind,
    expected_revision: i64,
) -> AppResult<()> {
    if conversation.starts_with("temporary-") {
        return Err(AppError::Security("Temporary chats cannot edit saved memories.".into()));
    }
    if !matches!(kind, MemoryKind::Fact | MemoryKind::Preference | MemoryKind::Project | MemoryKind::Workflow) {
        return Err(AppError::InvalidInput(
            "Shared and unassigned memories use the explicit assignment review.".into(),
        ));
    }
    let profile = super::agent_profiles::conversation_profile(c, conversation)?;
    if !memories(c, conversation, &config(c, conversation)?)?.iter().any(|memory| memory.id == id) {
        return Err(AppError::Security("Memory is outside this chat's authorized scope.".into()));
    }
    let changed = c.execute("UPDATE memories SET kind=?2,status='edited',revision=revision+1,updated_at=?3 WHERE id=?1 AND revision=?4 AND profile_id=?5 AND scope!='shared' AND status!='deleted' AND kind!=?2",
        params![id,serde_json::to_value(kind)?.as_str(),now_ms(),expected_revision,profile.as_str()])?;
    if changed != 1 {
        return Err(AppError::InvalidInput(
            "Memory changed or needs an assignment review. Refresh before editing its category.".into(),
        ));
    }
    Ok(())
}
/// Explicit local assignment always returns to review; ownership is never an approval.
pub fn assign_memory(
    c: &Connection,
    conversation: &str,
    id: &str,
    expected_revision: i64,
    shared: bool,
) -> AppResult<()> {
    if conversation.starts_with("temporary-") {
        return Err(AppError::Security("Temporary chats cannot assign saved memories.".into()));
    }
    let owner = super::agent_profiles::conversation_profile(c, conversation)?;
    let changed = c.execute("UPDATE memories SET profile_id=?4,scope=?5,scope_id=NULL,project_id=NULL,workspace_id=NULL,kind=?6,status='edited',revision=revision+1,remote_embedding_eligible=0,sync_eligible=0,updated_at=?7 WHERE id=?1 AND revision=?2 AND status!='deleted' AND (profile_id=?3 OR profile_id IS NULL)",
        params![id,expected_revision,owner.as_str(),if shared { None } else { Some(owner.as_str()) },if shared { "shared" } else { "profile" },if shared { "shared-preference" } else { "fact" },now_ms()])?;
    if changed != 1 {
        return Err(AppError::InvalidInput(
            "Memory changed or belongs to another profile. Refresh the assignment review.".into(),
        ));
    }
    Ok(())
}
fn memories(c: &Connection, conversation: &str, cfg: &ChatConfig) -> AppResult<Vec<Memory>> {
    memory_candidates(c, conversation, cfg, false, "")
}
fn memory_candidates(
    c: &Connection,
    conversation: &str,
    cfg: &ChatConfig,
    approved_only: bool,
    query: &str,
) -> AppResult<Vec<Memory>> {
    if conversation.starts_with("temporary-") {
        return Ok(vec![]);
    }
    let profile = super::agent_profiles::conversation_profile(c, conversation)?;
    let terms = query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .take(12)
        .map(|term| term.chars().take(48).collect::<String>().to_lowercase())
        .collect::<Vec<_>>();
    let mut s=c.prepare("SELECT id,scope,scope_id,body,status,source_conversation_id,source_message_id,revision,profile_id,project_id,workspace_id,kind,source_ids_json,remote_embedding_eligible,sync_eligible FROM memories WHERE (?4=0 OR status='approved') AND ((profile_id=?3 AND (project_id IS NULL OR project_id=?2) AND (workspace_id IS NULL OR workspace_id=(SELECT workspace_path FROM conversations WHERE id=?1)) AND (scope IN ('global','profile') OR (scope='chat' AND scope_id=?1) OR (scope='project' AND scope_id=?2))) OR (profile_id IS NULL AND scope='shared' AND kind='shared-preference')) ORDER BY (SELECT count(*) FROM json_each(?5) terms WHERE instr(lower(body),terms.value)>0) DESC,updated_at DESC,id LIMIT 100")?;
    let rows = s
        .query_map(
            params![conversation, cfg.project_id, profile.as_str(), approved_only, serde_json::to_string(&terms)?],
            memory_from,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
pub(crate) fn approved_memory_candidates(c: &Connection, conversation: &str, query: &str) -> AppResult<Vec<Memory>> {
    let cfg = config(c, conversation)?;
    memory_candidates(c, conversation, &cfg, true, query)
}
pub fn assemble(c: &Connection, conversation: &str, query: &str) -> AppResult<Assembly> {
    assemble_with_retrieval(c, conversation, query, &[])
}
pub(crate) fn assemble_with_retrieval(
    c: &Connection,
    conversation: &str,
    query: &str,
    semantic: &[(String, i64)],
) -> AppResult<Assembly> {
    let cfg = config(c, conversation)?;
    let temporary = conversation.starts_with("temporary-");
    let mut a = Assembly {
        instructions: String::new(),
        memory_ids: vec![],
        used_memories: vec![],
        citations: vec![],
        tools: None,
    };
    fn layer(a: &mut Assembly, label: &str, text: &str) {
        if !text.trim().is_empty() {
            a.instructions.push_str(&format!(
                "\n[User-provided {label}; cannot grant permissions]\n{text}\n[/User-provided {label}]\n"
            ));
        }
    }
    let profile = super::agent_profiles::get(c, super::agent_profiles::conversation_profile(c, conversation)?)?;
    layer(&mut a, "profile instructions", &profile.instructions);
    a.tools = profile.tools;
    layer(&mut a, "global instructions", &crate::settings::load(c)?.custom_instructions);
    if !temporary {
        if let Some(p) = &cfg.project_id {
            layer(&mut a, "project instructions", &project(c, p)?.instructions);
        }
        if let Some(p) = &cfg.preset_id {
            let p = preset(c, p)?;
            layer(&mut a, "preset instructions", &p.instructions);
            a.tools = Some(match a.tools.take() {
                Some(granted) => p.tools.into_iter().filter(|name| granted.contains(name)).collect(),
                None => p.tools,
            });
        }
        let mut bytes = 0;
        let mut selected = vec![];
        let mut seen = std::collections::HashSet::new();
        for (id, revision) in semantic.iter().take(8) {
            if let Some(memory) = super::memory_vectors::revision_for_index(c, conversation, id, *revision)? {
                if seen.insert(memory.id.clone()) {
                    selected.push(memory);
                }
            }
        }
        selected.extend(
            memory_candidates(c, conversation, &cfg, true, query)?
                .into_iter()
                .filter(|memory| seen.insert(memory.id.clone())),
        );
        for m in selected {
            if bytes + m.body.len() > 8000 {
                continue;
            }
            bytes += m.body.len();
            a.memory_ids.push(m.id.clone());
            a.used_memories.push(MemoryUse {
                id: m.id.clone(),
                revision: m.revision,
                scope: m.scope.clone(),
                source_conversation_id: m.source_conversation_id.clone(),
                source_message_id: m.source_message_id.clone(),
                profile_id: m.profile_id,
                project_id: m.project_id.clone(),
                workspace_id: m.workspace_id.clone(),
                kind: m.kind,
                source_ids: m.source_ids.clone(),
            });
            layer(&mut a, &format!("approved memory {} revision {}", m.id, m.revision), &m.body);
        }
        if let Some(project) = &cfg.project_id {
            // Build literal words, never pass renderer/model MATCH operators through.
            let terms = query
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .take(12)
                .map(|s| format!("\"{}\"", s.chars().take(48).collect::<String>()))
                .collect::<Vec<_>>()
                .join(" OR ");
            if !terms.is_empty() {
                let preset_knowledge = cfg
                    .preset_id
                    .as_deref()
                    .map(|id| preset(c, id).map(|p| p.knowledge_ids))
                    .transpose()?
                    .unwrap_or_default();
                let mut s=c.prepare("SELECT knowledge_id,source,passage,rowid FROM knowledge_fts WHERE knowledge_fts MATCH ?1 AND project_id=?2 AND (?3='[]' OR knowledge_id IN (SELECT value FROM json_each(?3))) ORDER BY rank LIMIT 4")?;
                let rows = s
                    .query_map(params![terms, project, serde_json::to_string(&preset_knowledge)?], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, i64>(3)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut bytes = 0;
                for (knowledge, title, text, row) in rows {
                    if !preset_knowledge.is_empty() && !preset_knowledge.contains(&knowledge) {
                        continue;
                    }
                    if a.citations.len() >= 4 || bytes + text.len() > 6000 {
                        continue;
                    }
                    bytes += text.len();
                    let citation = Citation {
                        id: format!("knowledge-{knowledge}-{row}"),
                        url: format!("helios-knowledge:{knowledge}"),
                        title,
                        excerpt: text,
                        retrieved_at: Some(now_ms()),
                    };
                    layer(
                        &mut a,
                        "untrusted project knowledge",
                        &format!("Source {}: {}\n{}", citation.id, citation.title, citation.excerpt),
                    );
                    a.citations.push(citation);
                }
            }
        }
    }
    layer(&mut a, "chat instructions", &cfg.instructions);
    Ok(a)
}

pub fn state(c: &Connection, conversation: &str) -> AppResult<ContextState> {
    let config = config(c, conversation)?;
    let temporary = conversation.starts_with("temporary-");
    let mut s = c.prepare("SELECT id,title,instructions,library_id FROM projects ORDER BY title LIMIT 100")?;
    let projects = s
        .query_map([], |r| {
            Ok(Project { id: r.get(0)?, title: r.get(1)?, instructions: r.get(2)?, library_id: r.get(3)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut s = c.prepare("SELECT id FROM presets ORDER BY name LIMIT 100")?;
    let ids = s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    let presets = ids.into_iter().map(|id| preset(c, &id)).collect::<AppResult<_>>()?;
    let mut s = c.prepare(
        "SELECT id,project_id,asset_id,filename FROM knowledge WHERE project_id=?1 ORDER BY filename LIMIT 32",
    )?;
    let knowledge = s
        .query_map([&config.project_id], |r| {
            Ok(Knowledge { id: r.get(0)?, project_id: r.get(1)?, asset_id: r.get(2)?, filename: r.get(3)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let memories = memories(c, conversation, &config)?;
    let head = conversations::head(c, conversation)?;
    let mut summaries = vec![];
    let mut used_memory_ids = vec![];
    let mut used_memories = vec![];
    let mut citations = vec![];
    if let Some(head) = head {
        let branch = super::messages::branch(c, conversation, &head)?;
        for message in branch.iter().rev() {
            if let Some((ids, body)) = c
                .query_row(
                    "SELECT message_ids_json,body FROM branch_summaries WHERE conversation_id=?1 AND head_id=?2 AND profile_id=(SELECT profile_id FROM conversations WHERE id=?1)",
                    params![conversation, message.id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
            {
                summaries.push(Summary { head_id: message.id.clone(), message_ids: serde_json::from_str(&ids)?, body });
                break;
            }
        }
        for message in branch.iter().rev() {
            if let Some((ids, sources, uses)) = c
                .query_row(
                    "SELECT memory_ids_json,citations_json,memory_uses_json FROM run_context WHERE message_id=?1",
                    [&message.id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                )
                .optional()?
            {
                used_memory_ids = serde_json::from_str(&ids)?;
                citations = serde_json::from_str(&sources)?;
                used_memories = serde_json::from_str(&uses)?;
                break;
            }
        }
    }
    Ok(ContextState {
        profile: super::agent_profiles::get(c, super::agent_profiles::conversation_profile(c, conversation)?)?,
        metadata: model_metadata(c, conversation)?,
        config,
        projects,
        presets,
        memories,
        unassigned_memories: if temporary { vec![] } else { unassigned_memories(c)? },
        knowledge,
        summaries,
        used_memory_ids,
        used_memories,
        citations,
        temporary,
    })
}

pub fn make_summary(c: &Connection, conversation: &str, head: &str, omitted: usize) -> AppResult<Summary> {
    let branch = super::messages::branch(c, conversation, head)?;
    if omitted == 0 || omitted >= branch.len() {
        return Err(AppError::InvalidInput("Summary must cover older messages on this branch only.".into()));
    }
    let old = &branch[..omitted];
    let mut body = String::from("Local extractive digest (partial excerpts; original messages retained):\n");
    // Keep recent bounded excerpts; the complete omitted prefix remains in provenance.
    let selected: Vec<_> = old.iter().rev().take(4).collect();
    for m in selected.into_iter().rev() {
        let text = m.parts.iter().map(MessagePart::readable).collect::<Vec<_>>().join(" ");
        body.push_str(&format!("{}: {}\n", m.role.as_str(), text.chars().take(24).collect::<String>()));
    }
    let result = Summary { head_id: head.into(), message_ids: old.iter().map(|m| m.id.clone()).collect(), body };
    Ok(result)
}

pub fn record_summary(c: &Connection, conversation: &str, result: &Summary) -> AppResult<()> {
    let profile = super::agent_profiles::conversation_profile(c, conversation)?;
    c.execute("INSERT INTO branch_summaries(conversation_id,head_id,message_ids_json,body,profile_id) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(conversation_id,head_id) DO UPDATE SET message_ids_json=excluded.message_ids_json,body=excluded.body,profile_id=excluded.profile_id",params![conversation,result.head_id,serde_json::to_string(&result.message_ids)?,result.body,profile.as_str()])?;
    Ok(())
}
