//! SQLite owns checkout association; renderer paths and Git metadata confer no authority.
use super::{
    agent_profiles::{self, AgentProfileId},
    conversations, now_ms,
};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum CheckoutStatus {
    Preparing,
    Ready,
    Interrupted,
    Applying,
    Reconciliation,
    Retired,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodingWorkspace {
    pub id: String,
    pub conversation_id: String,
    pub branch_id: String,
    pub anchor_head: String,
    pub current_head: String,
    pub original_path: String,
    pub profile_revision: i64,
    pub runtime_identity: String,
    pub base_revision: Option<String>,
    pub baseline_hash: Option<String>,
    pub file_count: u32,
    pub status: CheckoutStatus,
    pub revision: i64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodingWorkspaceState {
    pub available: bool,
    pub original_path: Option<String>,
    pub current_id: Option<String>,
    pub workspaces: Vec<CodingWorkspace>,
}

/// An explicit native user action. No renderer path or new grant is accepted.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodingWorkspaceReplacement {
    pub workspace_id: String,
    pub expected_revision: i64,
}

/// Constructed by host capture or read from authoritative SQLite. Not an IPC input.
#[derive(Clone, Debug)]
pub(crate) struct CodingSnapshot {
    pub id: uuid::Uuid,
    pub workspace_id: String,
    pub conversation_id: String,
    pub head: String,
    pub runtime_identity: String,
    pub sha256: String,
    pub bytes: u64,
}

pub(crate) fn record_snapshot(conn: &Connection, snapshot: &CodingSnapshot) -> AppResult<()> {
    let workspace = get(conn, &snapshot.conversation_id, &snapshot.workspace_id)?;
    if workspace.runtime_identity != snapshot.runtime_identity
        || workspace.current_head != snapshot.head
        || workspace.status != CheckoutStatus::Ready
        || !hex(&snapshot.sha256, 64)
        || !(1..=33554432).contains(&snapshot.bytes)
    {
        return Err(AppError::Security("Coding snapshot lost its exact saved workspace ownership.".into()));
    }
    let bytes =
        i64::try_from(snapshot.bytes).map_err(|_| AppError::Security("Invalid Coding snapshot byte count.".into()))?;
    conn.execute("INSERT INTO coding_workspace_states(workspace_id,history_head,snapshot_id,snapshot_sha256,snapshot_bytes,created_at) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(workspace_id,history_head) DO NOTHING",params![snapshot.workspace_id,snapshot.head,snapshot.id.to_string(),snapshot.sha256,bytes,now_ms()])?;
    let matches: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM coding_workspace_states WHERE workspace_id=?1 AND history_head=?2 AND snapshot_id=?3 AND snapshot_sha256=?4 AND snapshot_bytes=?5)",params![snapshot.workspace_id,snapshot.head,snapshot.id.to_string(),snapshot.sha256,bytes],|row|row.get(0))?;
    if !matches {
        return Err(AppError::Security("A different filesystem state already owns this saved head.".into()));
    }
    Ok(())
}

pub(crate) fn find_snapshot(
    conn: &Connection,
    conversation: &str,
    head: &str,
    runtime_identity: &str,
) -> AppResult<Option<(CodingWorkspace, CodingSnapshot)>> {
    let owner = coding(conn, conversation)?;
    let Some(original) = owner.workspace_path else { return Ok(None) };
    if head != "root" {
        let id = head
            .strip_prefix("message:")
            .ok_or_else(|| AppError::InvalidInput("Invalid Coding history head.".into()))?;
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)",
            params![id, conversation],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(AppError::Security("Coding history belongs to another chat.".into()));
        }
    }
    let row = conn.query_row("SELECT s.workspace_id,s.snapshot_id,s.snapshot_sha256,s.snapshot_bytes FROM coding_workspace_states s JOIN coding_workspaces w ON w.id=s.workspace_id WHERE w.conversation_id=?1 AND w.original_path=?2 AND w.runtime_identity=?3 AND s.history_head=?4 AND w.status IN ('ready','interrupted','reconciliation') ORDER BY s.created_at DESC,s.snapshot_id LIMIT 1",params![conversation,original,runtime_identity,head],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,i64>(3)?))).optional()?;
    row.map(|(workspace, id, sha256, bytes)| {
        if !hex(&sha256, 64) || !(1..=33554432).contains(&bytes) {
            return Err(AppError::Database("Invalid saved Coding state.".into()));
        }
        let id = uuid::Uuid::parse_str(&id)
            .map_err(|_| AppError::Database("Invalid saved Coding state identity.".into()))?;
        Ok((
            get(conn, conversation, &workspace)?,
            CodingSnapshot {
                id,
                workspace_id: workspace,
                conversation_id: conversation.into(),
                head: head.into(),
                runtime_identity: runtime_identity.into(),
                sha256,
                bytes: bytes as u64,
            },
        ))
    })
    .transpose()
}

pub(crate) fn run_workspace(conn: &Connection, run: &str) -> AppResult<Option<(CodingWorkspace, String)>> {
    let row = conn.query_row("SELECT cr.workspace_id,cr.workspace_revision,cr.previous_head,r.conversation_id,r.assistant_message_id FROM coding_workspace_runs cr JOIN runs r ON r.id=cr.run_id WHERE cr.run_id=?1 AND cr.status='running' AND r.status='running'",[run],|row|Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?))).optional()?;
    row.map(|(id, revision, head, conversation, answer)| {
        let workspace = get(conn, &conversation, &id)?;
        if workspace.revision != revision || workspace.current_head != head || workspace.status != CheckoutStatus::Ready
        {
            return Err(AppError::Security("Coding state capture lost its original execution lease.".into()));
        }
        Ok((workspace, format!("message:{answer}")))
    })
    .transpose()
}

pub(crate) fn reserve_replacement(
    conn: &mut Connection,
    conversation: &str,
    runtime_identity: &str,
    replacement: Option<CodingWorkspaceReplacement>,
) -> AppResult<CodingWorkspace> {
    let tx = conn.transaction()?;
    if let Some(replacement) = replacement {
        let current = current(&tx, conversation)?
            .ok_or_else(|| AppError::Security("The reviewed Coding checkout is no longer current.".into()))?;
        if current.id != replacement.workspace_id
            || current.revision != replacement.expected_revision
            || !matches!(current.status, CheckoutStatus::Ready | CheckoutStatus::Reconciliation)
        {
            return Err(AppError::Security(
                "Coding work changed. Review the current checkout before preparing fresh work.".into(),
            ));
        }
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM coding_workspace_runs WHERE workspace_id=?1 AND status='running')",
            [&current.id],
            |row| row.get(0),
        )?;
        if active {
            return Err(AppError::Security("Coding execution has not been drained.".into()));
        }
        // Keep both the files and sealed baseline available for read-only inspection.
        let changed = tx.execute("UPDATE coding_workspaces SET status='interrupted',revision=revision+1,error_text='Retained for inspection after an explicit fresh checkout action.',updated_at=?3 WHERE id=?1 AND revision=?2", params![current.id,current.revision,now_ms()])?;
        if changed != 1 {
            return Err(AppError::Security("Coding checkout replacement was superseded.".into()));
        }
    }
    let reserved = reserve(&tx, conversation, runtime_identity)?;
    super::audit::log(
        &tx,
        "coding.checkout_preparation",
        None,
        None,
        serde_json::json!({"conversationId":conversation,"workspaceId":reserved.id,"runtimeIdentity":runtime_identity}),
    )?;
    tx.commit()?;
    Ok(reserved)
}

pub(crate) fn state(conn: &Connection, conversation: &str, available: bool) -> AppResult<CodingWorkspaceState> {
    let owner = coding(conn, conversation)?;
    Ok(CodingWorkspaceState {
        available,
        original_path: owner.workspace_path,
        current_id: current(conn, conversation)?.map(|workspace| workspace.id),
        workspaces: list(conn, conversation)?,
    })
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchFile {
    pub path: String,
    pub base_sha256: Option<String>,
    pub original_sha256: Option<String>,
    pub proposed_sha256: Option<String>,
    pub original_text: Option<String>,
    pub proposed_text: Option<String>,
    pub original_diverged: bool,
    pub diff: String,
}
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchReview {
    pub checkout_id: String,
    pub conversation_id: String,
    pub profile_id: String,
    pub workspace_revision: i64,
    pub base_revision: String,
    pub original_repository: String,
    pub original_identity: String,
    pub files: Vec<PatchFile>,
    pub review_hash: String,
}
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PatchApplyResult {
    pub review_hash: String,
    pub applied_paths: Vec<String>,
}

const COLUMNS: &str =
    "id,conversation_id,branch_id,anchor_head,current_head,original_path,profile_revision,runtime_identity,base_revision,baseline_hash,file_count,status,revision,error_text";
fn from_row(row: &Row<'_>) -> rusqlite::Result<CodingWorkspace> {
    let status: String = row.get(11)?;
    let status = match status.as_str() {
        "preparing" => CheckoutStatus::Preparing,
        "ready" => CheckoutStatus::Ready,
        "interrupted" => CheckoutStatus::Interrupted,
        "applying" => CheckoutStatus::Applying,
        "reconciliation" => CheckoutStatus::Reconciliation,
        "retired" => CheckoutStatus::Retired,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(CodingWorkspace {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        branch_id: row.get(2)?,
        anchor_head: row.get(3)?,
        current_head: row.get(4)?,
        original_path: row.get(5)?,
        profile_revision: row.get(6)?,
        runtime_identity: row.get(7)?,
        base_revision: row.get(8)?,
        baseline_hash: row.get(9)?,
        file_count: row.get(10)?,
        status,
        revision: row.get(12)?,
        error: row.get(13)?,
    })
}
fn head(conn: &Connection, conversation: &str) -> AppResult<String> {
    Ok(conversations::head(conn, conversation)?.map(|head| format!("message:{head}")).unwrap_or_else(|| "root".into()))
}
fn coding(conn: &Connection, conversation: &str) -> AppResult<super::models::ConversationSummary> {
    if conversation.starts_with("temporary-") || super::context::is_library(conn, conversation)? {
        return Err(AppError::Security("Saved Coding checkouts require a saved chat.".into()));
    }
    let conversation = conversations::get(conn, conversation)?;
    if conversation.profile_id != AgentProfileId::Coding {
        return Err(AppError::Security("This checkout belongs to the Coding profile.".into()));
    }
    Ok(conversation)
}
pub fn get(conn: &Connection, conversation: &str, id: &str) -> AppResult<CodingWorkspace> {
    coding(conn, conversation)?;
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM coding_workspaces WHERE id=?1 AND conversation_id=?2"),
            params![id, conversation],
            from_row,
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound("Coding checkout is outside this chat.".into()))?)
}
pub fn current(conn: &Connection, conversation: &str) -> AppResult<Option<CodingWorkspace>> {
    at_head(conn, conversation, &head(conn, conversation)?)
}
pub(crate) fn at_head(conn: &Connection, conversation: &str, branch: &str) -> AppResult<Option<CodingWorkspace>> {
    let owner = coding(conn, conversation)?;
    let Some(source) = owner.workspace_path else { return Ok(None) };
    Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM coding_workspaces WHERE conversation_id=?1 AND current_head=?2 AND original_path=?3 AND status IN ('preparing','ready','applying','reconciliation') ORDER BY updated_at DESC LIMIT 1"),params![conversation,branch,source],from_row).optional()?)
}
pub fn list(conn: &Connection, conversation: &str) -> AppResult<Vec<CodingWorkspace>> {
    coding(conn, conversation)?;
    let mut statement=conn.prepare(&format!("SELECT {COLUMNS} FROM coding_workspaces WHERE conversation_id=?1 AND status!='retired' ORDER BY updated_at DESC,id LIMIT 20"))?;
    let rows = statement.query_map([conversation], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
pub(crate) fn owned_ids(conn: &Connection, conversation: &str) -> AppResult<Vec<String>> {
    let mut statement = conn.prepare("SELECT id FROM coding_workspaces WHERE conversation_id=?1")?;
    let ids = statement.query_map([conversation], |row| row.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}
pub(crate) fn fail_preparation(conn: &Connection, lease: &CodingWorkspace, error: &str) -> AppResult<()> {
    let error = error.chars().take(2000).collect::<String>();
    conn.execute("UPDATE coding_workspaces SET status='interrupted',error_text=?3,revision=revision+1,updated_at=?4 WHERE id=?1 AND revision=?2 AND status='preparing' AND conversation_id=?5",params![lease.id,lease.revision,error,now_ms(),lease.conversation_id])?;
    Ok(())
}
/// Called after native selection/admission, before starting the contained preparation.
pub fn reserve(conn: &Connection, conversation: &str, runtime_identity: &str) -> AppResult<CodingWorkspace> {
    reserve_at_head(conn, conversation, runtime_identity, &head(conn, conversation)?)
}
pub(crate) fn reserve_at_head(
    conn: &Connection,
    conversation: &str,
    runtime_identity: &str,
    selected_head: &str,
) -> AppResult<CodingWorkspace> {
    let owner = coding(conn, conversation)?;
    let source = owner
        .workspace_path
        .filter(|path| !path.is_empty())
        .ok_or_else(|| AppError::InvalidInput("Choose a repository first.".into()))?;
    if runtime_identity.is_empty() || runtime_identity.len() > 1024 || runtime_identity.chars().any(char::is_control) {
        return Err(AppError::InvalidInput("Coding runtime identity is invalid.".into()));
    }
    if selected_head != "root" {
        let selected = selected_head
            .strip_prefix("message:")
            .ok_or_else(|| AppError::Security("Invalid Coding branch head.".into()))?;
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)",
            params![selected, conversation],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(AppError::Security("Coding branch belongs to another chat.".into()));
        }
    }
    if at_head(conn, conversation, selected_head)?.is_some() {
        return Err(AppError::InvalidInput(
            "This branch already has an active Coding checkout. Inspect or reconcile it first.".into(),
        ));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let branch = format!("coding:{id}");
    let head = selected_head;
    let profile = agent_profiles::get(conn, AgentProfileId::Coding)?;
    conn.execute("INSERT INTO coding_workspaces(id,conversation_id,branch_id,anchor_head,current_head,original_path,profile_revision,runtime_identity,status,updated_at) VALUES(?1,?2,?3,?4,?4,?5,?6,?7,'preparing',?8)",params![id,conversation,branch,head,source,profile.revision,runtime_identity,now_ms()])?;
    get(conn, conversation, &id)
}
pub(crate) struct CheckoutReady {
    pub base_revision: String,
    pub baseline_hash: String,
    pub file_count: u32,
}
fn hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
pub(crate) fn complete_preparation(
    conn: &Connection,
    original: &CodingWorkspace,
    evidence: CheckoutReady,
) -> AppResult<CodingWorkspace> {
    complete_preparation_at_head(conn, original, evidence, &original.anchor_head)
}
pub(crate) fn complete_preparation_at_head(
    conn: &Connection,
    original: &CodingWorkspace,
    evidence: CheckoutReady,
    expected_visible_head: &str,
) -> AppResult<CodingWorkspace> {
    let owner = coding(conn, &original.conversation_id)?;
    let profile = agent_profiles::get(conn, AgentProfileId::Coding)?;
    if owner.workspace_path.as_deref() != Some(original.original_path.as_str())
        || head(conn, &original.conversation_id)? != expected_visible_head
        || profile.revision != original.profile_revision
    {
        return Err(AppError::Security(
            "Coding preparation lost its original repository, branch or profile lease.".into(),
        ));
    }
    if !hex(&evidence.base_revision, 40) || !hex(&evidence.baseline_hash, 64) || evidence.file_count > 20000 {
        return Err(AppError::InvalidInput("Coding preparation evidence is invalid.".into()));
    }
    let changed=conn.execute("UPDATE coding_workspaces SET base_revision=?3,baseline_hash=?4,file_count=?5,status='ready',revision=revision+1,error_text=NULL,updated_at=?6 WHERE id=?1 AND revision=?2 AND status='preparing' AND conversation_id=?7 AND branch_id=?8 AND anchor_head=?9 AND original_path=?10 AND runtime_identity=?11",params![original.id,original.revision,evidence.base_revision,evidence.baseline_hash,evidence.file_count,now_ms(),original.conversation_id,original.branch_id,original.anchor_head,original.original_path,original.runtime_identity])?;
    if changed != 1 {
        return Err(AppError::Security("Coding preparation was revoked or superseded.".into()));
    }
    get(conn, &original.conversation_id, &original.id)
}
pub fn reconcile_interrupted(conn: &Connection) -> AppResult<()> {
    conn.execute("UPDATE coding_workspaces SET status='interrupted',error_text='The previous execution was interrupted. Inspect the retained checkout before preparing fresh work.',revision=revision+1,updated_at=?1 WHERE id IN (SELECT workspace_id FROM coding_workspace_runs WHERE status='running')", [now_ms()])?;
    conn.execute("UPDATE coding_workspace_runs SET status='interrupted' WHERE status='running'", [])?;
    conn.execute("UPDATE coding_workspaces SET status=CASE WHEN status='applying' THEN 'reconciliation' ELSE 'interrupted' END,error_text='The previous Coding operation was interrupted. Inspect its files before continuing.',revision=revision+1,updated_at=?1 WHERE status IN ('preparing','applying')",[now_ms()])?;
    Ok(())
}

/// Runs and their in-progress messages must already exist in this transaction;
/// the conversation still points to the exact reviewed previous head.
pub(crate) fn attach_run(conn: &Connection, lease: &CodingWorkspace, run: &str) -> AppResult<()> {
    let current = at_head(conn, &lease.conversation_id, &lease.current_head)?
        .ok_or_else(|| AppError::Security("Coding checkout branch changed before execution.".into()))?;
    let owns: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM runs r JOIN messages a ON a.id=r.assistant_message_id JOIN messages u ON u.id=a.parent_id WHERE r.id=?1 AND r.conversation_id=?2 AND r.status='running' AND a.conversation_id=?2 AND u.conversation_id=?2 AND u.role='user' AND ((u.parent_id IS NULL AND ?3='root') OR ('message:'||u.parent_id)=?3))",
        params![run, lease.conversation_id,lease.current_head],
        |row| row.get(0),
    )?;
    if !owns || current.id != lease.id || current.revision != lease.revision || current.status != CheckoutStatus::Ready
    {
        return Err(AppError::Security("Coding execution authority changed before startup.".into()));
    }
    conn.execute(
        "INSERT INTO coding_workspace_runs(run_id,workspace_id,workspace_revision,previous_head) VALUES(?1,?2,?3,?4)",
        params![run, lease.id, lease.revision, lease.current_head],
    )?;
    Ok(())
}

/// Called in the authoritative final-answer transaction, including Retry save.
pub(crate) fn finalize_run(conn: &Connection, run: &str, execution_drained: bool) -> AppResult<()> {
    let row = conn.query_row("SELECT cr.workspace_id,cr.workspace_revision,cr.previous_head,r.conversation_id,r.assistant_message_id FROM coding_workspace_runs cr JOIN runs r ON r.id=cr.run_id WHERE cr.run_id=?1 AND cr.status='running'", [run], |row| Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?))).optional()?;
    let Some((workspace, revision, previous, conversation, answer)) = row else { return Ok(()) };
    let status = if execution_drained { "ready" } else { "interrupted" };
    let error = (!execution_drained)
        .then_some("Coding filesystem state or execution teardown could not be confirmed. Inspect retained work before continuing.");
    let changed = conn.execute("UPDATE coding_workspaces SET current_head=?4,status=?5,error_text=?6,revision=revision+1,updated_at=?7 WHERE id=?1 AND revision=?2 AND current_head=?3 AND conversation_id=?8 AND status='ready'",params![workspace,revision,previous,format!("message:{answer}"),status,error,now_ms(),conversation])?;
    if changed != 1 {
        return Err(AppError::Security(
            "Coding execution state needs reconciliation before its answer can be saved.".into(),
        ));
    }
    conn.execute(
        "UPDATE coding_workspace_runs SET status=?2 WHERE run_id=?1 AND status='running'",
        params![run, if execution_drained { "saved" } else { "interrupted" }],
    )?;
    Ok(())
}
pub(crate) fn begin_apply(
    conn: &Connection,
    conversation: &str,
    id: &str,
    expected_revision: i64,
) -> AppResult<CodingWorkspace> {
    let current = current(conn, conversation)?
        .ok_or_else(|| AppError::Security("This branch has no current Coding checkout.".into()))?;
    if current.id != id || current.status != CheckoutStatus::Ready || current.revision != expected_revision {
        return Err(AppError::Security("Coding patch review changed; refresh it before applying.".into()));
    }
    let changed=conn.execute("UPDATE coding_workspaces SET status='applying',revision=revision+1,error_text=NULL,updated_at=?3 WHERE id=?1 AND revision=?2 AND status='ready'",params![id,expected_revision,now_ms()])?;
    if changed != 1 {
        return Err(AppError::Security("Coding patch application was superseded.".into()));
    }
    get(conn, conversation, id)
}
pub(crate) fn finish_apply(
    conn: &Connection,
    lease: &CodingWorkspace,
    needs_reconciliation: bool,
) -> AppResult<CodingWorkspace> {
    if lease.status != CheckoutStatus::Applying {
        return Err(AppError::Security("Coding application has no originating lease.".into()));
    }
    let status = if needs_reconciliation { "reconciliation" } else { "ready" };
    let error = needs_reconciliation.then_some("Inspect the interrupted application journal before continuing.");
    let changed=conn.execute("UPDATE coding_workspaces SET status=?3,revision=revision+1,error_text=?4,updated_at=?5 WHERE id=?1 AND revision=?2 AND status='applying' AND conversation_id=?6 AND original_path=?7 AND branch_id=?8",params![lease.id,lease.revision,status,error,now_ms(),lease.conversation_id,lease.original_path,lease.branch_id])?;
    if changed != 1 {
        return Err(AppError::Security("Coding application lease was revoked; reconciliation is required.".into()));
    }
    get(conn, &lease.conversation_id, &lease.id)
}
pub(crate) fn invalidate_restored(conn: &Connection) -> AppResult<()> {
    conn.execute("DELETE FROM coding_workspace_states", [])?;
    conn.execute("UPDATE coding_workspace_runs SET status='interrupted' WHERE status='running'", [])?;
    conn.execute("UPDATE coding_workspaces SET status=CASE WHEN status IN ('applying','reconciliation') THEN 'reconciliation' ELSE 'interrupted' END,error_text='Restored checkout ownership requires local reconciliation.',revision=revision+1,updated_at=?1 WHERE status!='retired'",[now_ms()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Db;
    use super::*;
    fn fixture() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conversations::create_for_profile(conn, "coding", None, None, Some("D:/source"), AgentProfileId::Coding)?;
            conversations::create_for_profile(conn, "other", None, None, Some("D:/source"), AgentProfileId::Coding)?;
            conversations::create(conn, "personal", None, None, None)?;
            Ok(())
        })
        .unwrap();
        db
    }
    fn evidence() -> CheckoutReady {
        CheckoutReady { base_revision: "a".repeat(40), baseline_hash: "b".repeat(64), file_count: 2 }
    }
    #[test]
    fn checkout_ownership_is_exact_and_interrupted_preparation_cannot_resurrect() {
        let db = fixture();
        db.with(|conn| {
            assert!(reserve(conn, "personal", "runtime").is_err());
            let first = reserve(conn, "coding", "runtime")?;
            let other = reserve(conn, "other", "runtime")?;
            let mut forged = first.clone();
            forged.id = other.id;
            assert!(complete_preparation(conn, &forged, evidence()).is_err());
            assert!(get(conn, "other", &first.id).is_err());
            assert!(reserve(conn, "coding", "runtime").is_err());
            reconcile_interrupted(conn)?;
            assert!(complete_preparation(conn, &first, evidence()).is_err());
            let second = reserve(conn, "coding", "runtime")?;
            let ready = complete_preparation(conn, &second, evidence())?;
            assert_eq!(ready.status, CheckoutStatus::Ready);
            assert_eq!(current(conn, "coding")?.unwrap().id, ready.id);
            assert!(conn
                .execute("UPDATE coding_workspaces SET conversation_id='other' WHERE id=?1", [&ready.id])
                .is_err());
            conversations::set_workspace(conn, "coding", Some("D:/different"))?;
            assert!(current(conn, "coding")?.is_none());
            assert_eq!(get(conn, "coding", &ready.id)?.original_path, "D:/source");
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn fresh_checkout_rejects_stale_and_foreign_reviews_and_retains_the_original_record() {
        let db = fixture();
        db.with(|conn| {
            let pending = reserve(conn, "coding", "old-runtime")?;
            let ready = complete_preparation(conn, &pending, evidence())?;
            let reviewed =
                CodingWorkspaceReplacement { workspace_id: ready.id.clone(), expected_revision: ready.revision };
            assert!(reserve_replacement(conn, "other", "new-runtime", Some(reviewed.clone())).is_err());
            assert!(reserve_replacement(
                conn,
                "coding",
                "new-runtime",
                Some(CodingWorkspaceReplacement { expected_revision: ready.revision + 1, ..reviewed.clone() })
            )
            .is_err());
            assert_eq!(current(conn, "coding")?.unwrap().id, ready.id);
            // Reservation failures roll back the old checkout's status too.
            assert!(reserve_replacement(conn, "coding", "", Some(reviewed.clone())).is_err());
            assert_eq!(get(conn, "coding", &ready.id)?.status, CheckoutStatus::Ready);
            let replacement = reserve_replacement(conn, "coding", "new-runtime", Some(reviewed.clone()))?;
            assert_ne!(replacement.id, ready.id);
            assert_eq!(replacement.runtime_identity, "new-runtime");
            let retained = get(conn, "coding", &ready.id)?;
            assert_eq!(retained.status, CheckoutStatus::Interrupted);
            assert_eq!(retained.baseline_hash, ready.baseline_hash);
            assert!(list(conn, "coding")?.iter().any(|row| row.id == ready.id));
            assert!(reserve_replacement(conn, "coding", "new-runtime", Some(reviewed)).is_err());
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn filesystem_states_publish_atomically_reject_replacement_and_keep_exact_scope() {
        let db = fixture();
        db.with(|conn| {
            let pending = reserve(conn, "coding", "runtime")?;
            let ready = complete_preparation(conn, &pending, evidence())?;
            let initial = CodingSnapshot {
                id: uuid::Uuid::new_v4(),
                workspace_id: ready.id.clone(),
                conversation_id: "coding".into(),
                head: "root".into(),
                runtime_identity: "runtime".into(),
                sha256: "c".repeat(64),
                bytes: 20,
            };
            record_snapshot(conn, &initial)?;
            record_snapshot(conn, &initial)?;
            assert_eq!(find_snapshot(conn, "coding", "root", "runtime")?.unwrap().1.id, initial.id);
            assert!(find_snapshot(conn, "other", "root", "runtime")?.is_none());
            assert!(find_snapshot(conn, "personal", "root", "runtime").is_err());
            assert!(find_snapshot(conn, "coding", "root", "other-runtime")?.is_none());
            assert!(record_snapshot(conn, &CodingSnapshot { id: uuid::Uuid::new_v4(), ..initial.clone() }).is_err());
            fake_run(conn, &ready, "state-run", "state-answer")?;
            let saved =
                CodingSnapshot { id: uuid::Uuid::new_v4(), head: "message:state-answer".into(), ..initial.clone() };
            {
                let tx = conn.transaction()?;
                finalize_run(&tx, "state-run", true)?;
                record_snapshot(&tx, &saved)?;
                // Simulate a failed final-answer commit.
            }
            assert!(find_snapshot(conn, "coding", "message:state-answer", "runtime")?.is_none());
            {
                let tx = conn.transaction()?;
                finalize_run(&tx, "state-run", true)?;
                record_snapshot(&tx, &saved)?;
                tx.commit()?;
            }
            assert_eq!(find_snapshot(conn, "coding", "message:state-answer", "runtime")?.unwrap().1.id, saved.id);
            assert_eq!(find_snapshot(conn, "coding", "root", "runtime")?.unwrap().1.id, initial.id);
            assert!(conn.execute("UPDATE coding_workspace_states SET snapshot_bytes=1", []).is_err());
            conversations::set_workspace(conn, "coding", Some("D:/elsewhere"))?;
            assert!(find_snapshot(conn, "coding", "root", "runtime")?.is_none());
            conversations::set_workspace(conn, "coding", Some("D:/source"))?;
            invalidate_restored(conn)?;
            assert!(find_snapshot(conn, "coding", "root", "runtime")?.is_none());
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn preparation_rechecks_authority_and_restore_never_regrants_executable_checkout_state() {
        let db = fixture();
        db.with(|conn| {
            let pending = reserve(conn, "coding", "runtime")?;
            conn.execute("UPDATE agent_profiles SET revision=revision+1 WHERE id='coding'", [])?;
            assert!(complete_preparation(conn, &pending, evidence()).is_err());
            reconcile_interrupted(conn)?;
            let next = reserve(conn, "coding", "runtime")?;
            let ready = complete_preparation(conn, &next, evidence())?;
            conn.execute("UPDATE coding_workspaces SET status='applying' WHERE id=?1", [&ready.id])?;
            reconcile_interrupted(conn)?;
            assert_eq!(get(conn, "coding", &ready.id)?.status, CheckoutStatus::Reconciliation);
            invalidate_restored(conn)?;
            assert_eq!(get(conn, "coding", &ready.id)?.status, CheckoutStatus::Reconciliation);
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn application_lease_rejects_other_branches_replay_and_late_completion() {
        let db = fixture();
        db.with(|conn| {
            let reserved = reserve(conn, "coding", "runtime")?;
            let ready = complete_preparation(conn, &reserved, evidence())?;
            assert!(begin_apply(conn, "other", &ready.id, ready.revision).is_err());
            let applying = begin_apply(conn, "coding", &ready.id, ready.revision)?;
            assert!(begin_apply(conn, "coding", &ready.id, ready.revision).is_err());
            let completed = finish_apply(conn, &applying, false)?;
            assert_eq!(completed.status, CheckoutStatus::Ready);
            assert!(begin_apply(conn, "coding", &ready.id, ready.revision).is_err());
            assert!(finish_apply(conn, &applying, false).is_err());
            let next = begin_apply(conn, "coding", &ready.id, completed.revision)?;
            reconcile_interrupted(conn)?;
            assert!(finish_apply(conn, &next, false).is_err());
            assert_eq!(get(conn, "coding", &ready.id)?.status, CheckoutStatus::Reconciliation);
            Ok(())
        })
        .unwrap();
    }

    fn fake_run(conn: &Connection, workspace: &CodingWorkspace, run: &str, answer: &str) -> AppResult<()> {
        use super::super::models::{MessageRole, MessageStatus, StoredMessage};
        let user = format!("{run}-user");
        super::super::messages::upsert(
            conn,
            &StoredMessage {
                id: user.clone(),
                conversation_id: workspace.conversation_id.clone(),
                parent_id: workspace.current_head.strip_prefix("message:").map(str::to_string),
                role: MessageRole::User,
                parts: vec![],
                status: MessageStatus::Complete,
                stop_reason: None,
                provider: None,
                model: None,
                usage: None,
                error: None,
                created_at: 0,
            },
        )?;
        super::super::messages::upsert(
            conn,
            &StoredMessage {
                id: answer.into(),
                conversation_id: workspace.conversation_id.clone(),
                parent_id: Some(user),
                role: MessageRole::Assistant,
                parts: vec![],
                status: MessageStatus::Running,
                stop_reason: None,
                provider: None,
                model: None,
                usage: None,
                error: None,
                created_at: 0,
            },
        )?;
        super::super::audit::run_started(conn, run, &workspace.conversation_id, answer, "openai", "model")?;
        attach_run(conn, workspace, run)?;
        conversations::set_head(conn, &workspace.conversation_id, answer)?;
        Ok(())
    }

    #[test]
    fn saved_execution_advances_only_its_own_branch_and_retry_never_replays_effects() {
        let db = fixture();
        db.with(|conn| {
            let pending = reserve(conn, "coding", "runtime")?;
            let ready = complete_preparation(conn, &pending, evidence())?;
            fake_run(conn, &ready, "run-one", "answer-one")?;
            assert!(current(conn, "coding")?.is_none(), "Unsettled effects are not a new execution grant");
            {
                let tx = conn.transaction()?;
                finalize_run(&tx, "run-one", true)?;
                // Simulate the final-answer transaction failing to save.
            }
            assert_eq!(get(conn, "coding", &ready.id)?.current_head, "root");
            finalize_run(conn, "run-one", true)?;
            let saved = current(conn, "coding")?.unwrap();
            assert_eq!(saved.id, ready.id);
            assert_eq!(saved.current_head, "message:answer-one");
            finalize_run(conn, "run-one", true)?;
            assert_eq!(get(conn, "coding", &ready.id)?.revision, saved.revision);
            conn.execute("UPDATE conversations SET head_message_id=NULL WHERE id='coding'", [])?;
            assert!(current(conn, "coding")?.is_none());
            let other = reserve(conn, "coding", "runtime")?;
            let other = complete_preparation(conn, &other, evidence())?;
            finalize_run(conn, "run-one", true)?;
            assert_eq!(current(conn, "coding")?.unwrap().id, other.id);
            fake_run(conn, &other, "run-two", "answer-two")?;
            finalize_run(conn, "run-two", false)?;
            assert_eq!(get(conn, "coding", &other.id)?.status, CheckoutStatus::Interrupted);
            assert!(current(conn, "coding")?.is_none());
            let fresh = reserve(conn, "coding", "runtime")?;
            let fresh = complete_preparation(conn, &fresh, evidence())?;
            fake_run(conn, &fresh, "run-three", "answer-three")?;
            reconcile_interrupted(conn)?;
            finalize_run(conn, "run-three", true)?;
            assert_eq!(
                get(conn, "coding", &fresh.id)?.status,
                CheckoutStatus::Interrupted,
                "Startup invalidation cannot be revived by a late completion"
            );
            Ok(())
        })
        .unwrap();
    }
}
