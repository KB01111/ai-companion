//! Explicit local analysis and owner-scoped artifact actions share native job/lifecycle admission.
use crate::{
    agent::{
        runtime::{jobs::CapabilityResult, AgentRuntime},
        tools::sandbox::SandboxHandle,
    },
    analysis::{self, runtime},
    error::{AppError, CmdResult},
    storage::{
        artifacts::{self, ArtifactPage, Revision},
        models::{ArtifactVersion, MessagePart},
        recovery::DataProfile,
        Db,
    },
};
use tauri::{AppHandle, Manager, State};
#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisRuntimeStatus {
    pub id: String,
    pub installed: bool,
    pub usable: bool,
    pub supported: bool,
    pub guidance: Option<String>,
    pub download_bytes: u64,
    pub packages: Vec<String>,
}
#[tauri::command]
#[specta::specta]
pub async fn analysis_runtime_status(
    profile: State<'_, DataProfile>,
    sandbox: State<'_, SandboxHandle>,
) -> CmdResult<AnalysisRuntimeStatus> {
    let root = runtime::location(&profile.0);
    let checked = tokio::task::spawn_blocking(move || {
        runtime::verify(&root, &tokio_util::sync::CancellationToken::new()).map(drop)
    })
    .await
    .map_err(|_| AppError::Internal("Runtime inspection stopped.".into()))?;
    let qualification = analysis::qualification(&profile.0);
    let usable = checked.is_ok() && qualification.as_ref().is_some_and(|q| q.usable);
    let installed = checked.is_ok();
    let guidance=checked.err().map(|e|e.to_string()).unwrap_or_else(||qualification.map(|q|q.detail).unwrap_or_else(||"Runtime files verified. Required package compatibility has not passed; select Recheck compatibility before analysis.".into()));
    Ok(AnalysisRuntimeStatus {
        id: runtime::manifest().id.clone(),
        installed,
        usable,
        supported: sandbox.0.available(crate::settings::SandboxBackendChoice::ProcessContainer),
        guidance: Some(guidance),
        download_bytes: runtime::manifest().archives.iter().map(|a| a.size).sum(),
        packages: runtime::manifest().archives.iter().map(|a| a.package.clone()).collect(),
    })
}
#[tauri::command]
#[specta::specta]
pub async fn install_analysis_runtime(
    app: AppHandle,
    jobs: State<'_, AgentRuntime>,
    profile: State<'_, DataProfile>,
) -> CmdResult<String> {
    let profile = profile.0.clone();
    let backend = app.state::<SandboxHandle>().0.clone();
    Ok(jobs
        .start_capability_job(
            "analysis-runtime-install",
            None,
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let access = runtime::access().write_owned().await;
                let archives = runtime::download(&profile, &ctx.token).await?;
                let token = ctx.token.clone();
                let gate = ctx.analysis_gate();
                ctx.blocking(move || {
                    runtime::install_archives(&profile, &archives, &token)?;
                    drop(access);
                    tokio::runtime::Handle::current().block_on(analysis::qualify(&profile, backend, &token, gate))
                })
                .await?;
                Ok(CapabilityResult::Connection { models: vec![runtime::manifest().id.clone()] })
            },
        )
        .await?)
}
#[tauri::command]
#[specta::specta]
pub async fn analysis_action(
    app: AppHandle,
    jobs: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    request: analysis::AnalysisRequest,
) -> CmdResult<String> {
    analysis::validate(&request)?;
    let runtime_profile = profile.0.clone();
    if !analysis::usable(&runtime_profile) {
        return Err(AppError::NotConfigured(analysis::qualification(&runtime_profile).map(|q|q.detail).unwrap_or_else(||"Install the optional runtime and pass its strict process-container compatibility check before analysis.".into())).into());
    }
    let profile = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    let backend = app.state::<SandboxHandle>().0.clone();
    Ok(jobs
        .start_capability_job(
            "python-analysis",
            Some(conversation_id.clone()),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let token = ctx.token.clone();
                let gate = ctx.analysis_gate();
                let parts = ctx
                    .blocking(move || {
                        tokio::runtime::Handle::current().block_on(analysis::execute_inner(
                            &db,
                            &profile,
                            &runtime_profile,
                            &conversation_id,
                            request,
                            backend,
                            &token,
                            Some(gate),
                        ))
                    })
                    .await?;
                Ok(CapabilityResult::Content { parts })
            },
        )
        .await?)
}
#[tauri::command]
#[specta::specta]
pub async fn artifact_page(
    db: State<'_, Db>,
    conversation_id: String,
    after: Option<String>,
    images: bool,
) -> CmdResult<ArtifactPage> {
    let db = db.for_conversation(&conversation_id)?;
    Ok(db.call(move |c| artifacts::page(c, &conversation_id, after.as_deref(), images)).await?)
}
#[tauri::command]
#[specta::specta]
pub async fn artifact_versions(
    db: State<'_, Db>,
    conversation_id: String,
    id: String,
    before: Option<u32>,
) -> CmdResult<Vec<ArtifactVersion>> {
    let db = db.for_conversation(&conversation_id)?;
    Ok(db.call(move |c| artifacts::versions(c, &conversation_id, &id, before)).await?)
}
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)] // Four parameters are injected native state, not IPC payload.
pub async fn revise_artifact(
    app: AppHandle,
    jobs: State<'_, AgentRuntime>,
    db: State<'_, Db>,
    profile: State<'_, DataProfile>,
    conversation_id: String,
    id: String,
    base_version: u32,
    revision: Revision,
) -> CmdResult<String> {
    let profile = db.profile_for(&conversation_id, &profile.0)?;
    let db = db.for_conversation(&conversation_id)?;
    Ok(jobs
        .start_capability_job(
            "artifact-edit",
            Some(conversation_id.clone()),
            Some(super::capabilities::observer(app)),
            move |ctx| async move {
                let token = ctx.token.clone();
                let artifact = ctx
                    .blocking(move || {
                        artifacts::revise(&db, &profile, &conversation_id, &id, base_version, revision, &token)
                    })
                    .await?;
                Ok(CapabilityResult::Content { parts: vec![MessagePart::Artifact { artifact }] })
            },
        )
        .await?)
}
