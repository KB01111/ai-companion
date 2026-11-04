//! Shared image preparation/storage for standalone jobs and already-admitted Rig tools.
use crate::{
    error::{AppError, AppResult},
    media_http::ImageRequest,
    storage::{
        assets, messages,
        models::{ArtifactVersion, MessagePart},
        Db,
    },
};
use std::path::Path;
use tokio_util::sync::CancellationToken;
pub fn gallery(db: &Db, owner: &str) -> AppResult<Vec<ArtifactVersion>> {
    db.with(|c| {
        crate::storage::conversations::get(c, owner)?;
        Ok(messages::list_for_conversation(c, owner)?
            .into_iter()
            .flat_map(|m| m.parts)
            .filter_map(|p| match p {
                MessagePart::Artifact { artifact } if artifact.asset.mime.starts_with("image/") => Some(artifact),
                _ => None,
            })
            .collect())
    })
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
        let v = gallery(db, owner)?
            .iter()
            .filter(|a| a.id == *previous)
            .map(|a| a.version)
            .max()
            .ok_or_else(|| AppError::NotFound("Image version does not belong to this chat.".into()))?;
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
    let mut asset =
        db.with(|c| assets::import_cancellable(c, profile, owner, &format!("image-v{version}.png"), &png[..], cancel))?;
    asset.provenance = "openai-image-generation".into();
    db.with(|c| {
        c.execute("UPDATE assets SET provenance=?1 WHERE id=?2", rusqlite::params![asset.provenance, asset.id])?;
        Ok(())
    })?;
    Ok(ArtifactVersion { id, version, title: request.prompt.chars().take(100).collect(), asset })
}
