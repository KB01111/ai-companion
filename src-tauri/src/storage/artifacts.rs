//! Owner-scoped immutable versions, independent of transcript pagination.
use super::{assets, conversations, models::ArtifactVersion};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension};

pub const PAGE_SIZE: usize = 40;
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactPage {
    pub items: Vec<ArtifactVersion>,
    pub next_cursor: Option<String>,
}
pub fn get(conn: &Connection, owner: &str, id: &str, version: Option<u32>) -> AppResult<ArtifactVersion> {
    let row: Option<(u32, String, String)> = conn.query_row(
        "SELECT version,title,asset_id FROM artifact_versions WHERE conversation_id=?1 AND id=?2 AND (?3 IS NULL OR version=?3) ORDER BY version DESC LIMIT 1",
        params![owner,id,version], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional()?;
    let (version, title, asset_id) =
        row.ok_or_else(|| AppError::NotFound("Artifact version does not belong to this chat.".into()))?;
    Ok(ArtifactVersion { id: id.into(), version, title, asset: assets::get(conn, owner, &asset_id)? })
}
pub fn page(conn: &Connection, owner: &str, after: Option<&str>, images: bool) -> AppResult<ArtifactPage> {
    conversations::get(conn, owner)?;
    let mut stmt = conn.prepare("SELECT v.id FROM artifact_versions v JOIN assets a ON a.id=v.asset_id WHERE v.conversation_id=?1 AND (?2 IS NULL OR v.id>?2) AND (?3=0 OR a.mime LIKE 'image/%') AND v.version=(SELECT max(x.version) FROM artifact_versions x WHERE x.conversation_id=v.conversation_id AND x.id=v.id) ORDER BY v.id LIMIT 41")?;
    let mut ids =
        stmt.query_map(params![owner, after, images], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    let more = ids.len() > PAGE_SIZE;
    ids.truncate(PAGE_SIZE);
    let next_cursor = if more { ids.last().cloned() } else { None };
    let items = ids.into_iter().map(|id| get(conn, owner, &id, None)).collect::<AppResult<Vec<_>>>()?;
    Ok(ArtifactPage { items, next_cursor })
}
pub fn versions(conn: &Connection, owner: &str, id: &str, before: Option<u32>) -> AppResult<Vec<ArtifactVersion>> {
    get(conn, owner, id, None)?;
    let mut stmt=conn.prepare("SELECT version FROM artifact_versions WHERE conversation_id=?1 AND id=?2 AND (?3 IS NULL OR version<?3) ORDER BY version DESC LIMIT 40")?;
    let rows = stmt.query_map(params![owner, id, before], |r| r.get::<_, u32>(0))?.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(|v| get(conn, owner, id, Some(v))).collect()
}
pub fn check_base(conn: &Connection, owner: &str, id: &str, expected: u32) -> AppResult<u32> {
    let current = get(conn, owner, id, None)?;
    if current.version != expected {
        return Err(AppError::InvalidInput(format!(
            "This artifact changed in another window (current version {}). Reload before saving.",
            current.version
        )));
    }
    expected.checked_add(1).ok_or_else(|| AppError::InvalidInput("Artifact version limit reached.".into()))
}
pub fn record(conn: &Connection, owner: &str, artifact: &ArtifactVersion) -> AppResult<()> {
    if artifact.version == 0 || artifact.id.is_empty() || artifact.id.len() > 200 || artifact.title.len() > 500 {
        return Err(AppError::InvalidInput("Invalid artifact identity or title.".into()));
    }
    if assets::get(conn, owner, &artifact.asset.id)? != artifact.asset {
        return Err(AppError::Security("Artifact asset does not match its owner.".into()));
    }
    if let Ok(existing) = get(conn, owner, &artifact.id, Some(artifact.version)) {
        if existing != *artifact {
            return Err(AppError::InvalidInput("Artifact versions are immutable.".into()));
        }
        return Ok(());
    }
    conn.execute(
        "INSERT INTO artifact_versions(conversation_id,id,version,title,asset_id,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![owner, artifact.id, artifact.version, artifact.title, artifact.asset.id, super::now_ms()],
    )?;
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Revision {
    Text(String),
    Restore(u32),
}
pub fn revise(
    db: &super::Db,
    profile: &std::path::Path,
    owner: &str,
    id: &str,
    base: u32,
    revision: Revision,
    cancel: &tokio_util::sync::CancellationToken,
) -> AppResult<ArtifactVersion> {
    db.with(|c| {
        let tx=c.transaction()?;
        let version=check_base(&tx,owner,id,base)?;
        let current=get(&tx,owner,id,None)?;
        let asset=match revision {
            Revision::Text(ref text)=>{
                if current.asset.mime!="text/plain" || text.is_empty() || text.len()>crate::documents::MAX_TEXT_BYTES {
                    return Err(AppError::InvalidInput("Text editing supports nonempty UTF-8 text/code up to 200000 bytes. Use sandboxed Python to edit binary documents.".into()));
                }
                let mut asset=assets::import_cancellable(&tx,profile,owner,&current.asset.filename,text.as_bytes(),cancel)?;
                asset.provenance="artifact-edit".into();
                tx.execute("UPDATE assets SET provenance=?1 WHERE id=?2",params![asset.provenance,asset.id])?;
                asset
            }
            Revision::Restore(v)=>{
                let old=get(&tx,owner,id,Some(v))?;
                assets::read(&tx,profile,owner,&old.asset.id)?;
                old.asset
            }
        };
        if cancel.is_cancelled() { return Err(AppError::InvalidInput("Artifact operation cancelled.".into())); }
        let artifact=ArtifactVersion{id:id.into(),version,title:current.title,asset};
        // The admitted caller publishes this through its canonical message transaction.
        tx.commit()?;
        Ok(artifact)
    })
}
