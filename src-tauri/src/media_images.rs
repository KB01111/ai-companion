//! Shared image preparation/storage for standalone jobs and already-admitted Rig tools.
use crate::{
    error::{AppError, AppResult},
    media_http::ImageRequest,
    storage::{artifacts, assets, models::ArtifactVersion, Db},
};
use std::path::Path;
use tokio_util::sync::CancellationToken;
pub fn gallery(db: &Db, owner: &str) -> AppResult<Vec<ArtifactVersion>> {
    db.with(|c| Ok(artifacts::page(c, owner, None, true)?.items))
}
pub struct PreparedImage {
    pub references: Vec<(String, String, Vec<u8>)>,
    pub id: String,
    pub version: u32,
}
pub fn prepare(
    db: &Db,
    profile: &Path,
    owner: &str,
    request: &ImageRequest,
    cancel: &CancellationToken,
) -> AppResult<PreparedImage> {
    crate::media_http::validate_image_request(request)?;
    db.with(|c| crate::storage::conversations::get(c, owner))?;
    let mut references = Vec::new();
    for id in &request.reference_ids {
        if cancel.is_cancelled() {
            return Err(AppError::InvalidInput("Image operation cancelled.".into()));
        }
        let a = db.with(|c| assets::get(c, owner, id))?;
        if !["image/png", "image/jpeg", "image/webp"].contains(&a.mime.as_str()) {
            return Err(AppError::InvalidInput("Choose PNG, JPEG or WebP image references.".into()));
        }
        let bytes = db.with(|c| assets::read(c, profile, owner, &a.id))?;
        references.push((a.filename, a.mime, bytes));
    }
    let (id, version) = if let Some(previous) = &request.previous_artifact_id {
        let v = db.with(|c| Ok(artifacts::get(c, owner, previous, None)?.version))?;
        (
            previous.clone(),
            v.checked_add(1).ok_or_else(|| AppError::InvalidInput("Image version limit reached.".into()))?,
        )
    } else {
        (uuid::Uuid::new_v4().to_string(), 1)
    };
    Ok(PreparedImage { references, id, version })
}
pub fn persist(
    db: &Db,
    profile: &Path,
    owner: &str,
    request: &ImageRequest,
    identity: (String, u32),
    png: Vec<u8>,
    cancel: &CancellationToken,
) -> AppResult<ArtifactVersion> {
    let (id, version) = identity;
    db.with(|c| {
        let tx = c.transaction()?;
        if version > 1 {
            artifacts::check_base(&tx, owner, &id, version - 1)?;
        }
        let mut asset =
            assets::import_cancellable(&tx, profile, owner, &format!("image-v{version}.png"), &png[..], cancel)?;
        asset.provenance = "openai-image-generation".into();
        tx.execute("UPDATE assets SET provenance=?1 WHERE id=?2", rusqlite::params![asset.provenance, asset.id])?;
        let artifact = ArtifactVersion { id, version, title: request.prompt.chars().take(100).collect(), asset };
        // The admitted run/job's canonical Artifact checkpoint publishes the index.
        if cancel.is_cancelled() {
            return Err(AppError::InvalidInput("Image operation cancelled.".into()));
        }
        tx.commit()?;
        Ok(artifact)
    })
}
