//! Explicit capability actions remain usable without chat-model tool calling.
use crate::{
    agent::runtime::{jobs::CapabilityResult, AgentRuntime},
    capabilities::{self, CapabilityService},
    error::{AppError, CmdResult},
    state::Secrets,
    storage::{recovery::DataProfile, Db},
};
use tauri::{AppHandle, State};

#[tauri::command]
#[specta::specta]
pub async fn research_action(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    secrets: State<'_, Secrets>,
    conversation_id: String,
    input: String,
    extract: bool,
) -> CmdResult<String> {
    let key = capabilities::credential(&*secrets.0, CapabilityService::Tavily)?;
    Ok(runtime
        .start_capability_job(
            "web-research",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                ctx.progress(10).await?;
                let sources = crate::research::research(&key, &input, extract, &ctx.token).await?;
                ctx.progress(90).await?;
                let mut parts = vec![crate::storage::models::MessagePart::Text {
                    text: format!("{}: {input}", if extract { "Extracted source" } else { "Web research" }),
                }];
                parts.extend(sources.into_iter().map(|s| s.part()));
                Ok(CapabilityResult::Content { parts })
            },
        )
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn describe_attachment(
    app: AppHandle,
    runtime: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    secrets: State<'_, Secrets>,
    conversation_id: String,
    id: String,
) -> CmdResult<String> {
    let (key, model) = crate::vision::configuration(&db, &*secrets.0)?;
    let dir = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    let asset = db.with(|c| crate::storage::assets::get(c, &conversation_id, &id))?;
    if !asset.mime.starts_with("image/") && asset.mime != "application/pdf" {
        return Err(AppError::InvalidInput("Describe attachment supports images and PDF pages.".into()).into());
    }
    let profile = dir;
    Ok(runtime
        .start_capability_job(
            "vision",
            Some(conversation_id),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                ctx.progress(10).await?;
                let work_db = db.clone();
                let work_asset = asset.clone();
                let token = ctx.token.clone();
                let images =
                    ctx.blocking(move || crate::vision::image_inputs(&work_db, &profile, &work_asset, &token)).await?;
                let text = crate::vision::describe_inputs(&key, &model, images, &ctx.token).await?;
                ctx.progress(90).await?;
                if ctx.token.is_cancelled() {
                    return Err(AppError::InvalidInput("Vision cancelled.".into()));
                }
                db.with(|c| {
                    crate::storage::assets::save_context_with_pdf_state(
                        c,
                        &asset.id,
                        &text,
                        (asset.mime == "application/pdf").then_some(crate::storage::assets::PdfState::Described),
                    )
                })?;
                Ok(CapabilityResult::Content { parts: vec![crate::storage::models::MessagePart::Text { text }] })
            },
        )
        .await?)
}
