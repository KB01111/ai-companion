pub mod runtime;
#[cfg(test)]
mod tests;
use crate::{
    agent::tools::sandbox::{decode_console, SandboxBackend, SandboxJob, SandboxLimits},
    error::{AppError, AppResult},
    settings::SandboxBackendChoice,
    storage::{
        artifacts, assets, conversations,
        models::{ArtifactVersion, MessagePart},
        Db,
    },
};
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
const COMPATIBILITY_PASSED:&str="Required packages and all eight output formats passed the trusted strict-container compatibility check. Every run probes packages again before user code.";
const COMPATIBILITY_FAILED:&str="The required analysis packages or output formats failed the trusted strict-container compatibility check. Analysis is unavailable under this runtime/policy combination; no unrestricted fallback is used.";
const SANDBOX_UNAVAILABLE:&str="The host could not establish the strict analysis process-container policy, including the required closed runtime file namespace. Analysis is unavailable; no weaker sandbox fallback is used.";
#[derive(Clone, Copy, PartialEq, Eq)]
enum QualificationObservation {
    Unknown,
    SandboxUnavailable,
    StartupFailed,
    TimedOut,
    Exited,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisRequest {
    pub code: String,
    pub input_ids: Vec<String>,
    pub outputs: Vec<OutputSelection>,
    pub timeout_seconds: u64,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputSelection {
    pub filename: String,
    pub artifact_id: Option<String>,
    pub base_version: Option<u32>,
}
fn simple_name(name: &str) -> AppResult<()> {
    let path = runtime::safe_relative(name)?;
    if path.components().count() != 1 || name.starts_with('.') || name.len() > 200 {
        return Err(AppError::InvalidInput(
            "Select a simple output filename without folders or path characters.".into(),
        ));
    }
    Ok(())
}
pub fn validate(request: &AnalysisRequest) -> AppResult<()> {
    if request.code.trim().is_empty()
        || request.code.len() > 100_000
        || request.input_ids.len() > 16
        || request.outputs.is_empty()
        || request.outputs.len() > 16
        || !(1..=120).contains(&request.timeout_seconds)
    {
        return Err(AppError::InvalidInput(
            "Analysis needs code up to 100000 bytes, 0–16 inputs, 1–16 selected outputs and a 1–120 second timeout."
                .into(),
        ));
    }
    let mut names = BTreeSet::new();
    let mut edits = BTreeSet::new();
    for out in &request.outputs {
        simple_name(&out.filename)?;
        if !names.insert(out.filename.to_ascii_lowercase())
            || out.artifact_id.is_some() != out.base_version.is_some()
            || out.artifact_id.as_ref().is_some_and(|id| !edits.insert(id.clone()))
        {
            return Err(AppError::InvalidInput(
                "Outputs must be distinct; an edit requires its artifact ID and current base version.".into(),
            ));
        }
    }
    Ok(())
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn quote(path: &Path) -> AppResult<String> {
    let value =
        path.to_str().ok_or_else(|| AppError::InvalidInput("Analysis requires a UTF-8 profile path.".into()))?;
    if value.contains(['"', '\r', '\n']) {
        return Err(AppError::InvalidInput("Unsupported analysis profile path.".into()));
    }
    Ok(format!("\"{value}\""))
}

/// Call on tracked job work: it owns the verified runtime/scratch until the actual container drains.
pub async fn execute(
    db: &Db,
    profile: &Path,
    runtime_profile: &Path,
    owner: &str,
    request: AnalysisRequest,
    backend: Arc<dyn SandboxBackend>,
    cancel: &CancellationToken,
) -> AppResult<Vec<MessagePart>> {
    execute_inner(db, profile, runtime_profile, owner, request, backend, cancel, None).await
}
#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_inner(
    db: &Db,
    profile: &Path,
    runtime_profile: &Path,
    owner: &str,
    request: AnalysisRequest,
    backend: Arc<dyn SandboxBackend>,
    cancel: &CancellationToken,
    release_gate: Option<crate::agent::tools::sandbox::GateRelease>,
) -> AppResult<Vec<MessagePart>> {
    execute_observed(db, profile, runtime_profile, owner, request, backend, cancel, release_gate, None).await
}
// Only the fixed, host-owned qualification program receives an observation channel. It cannot
// skip a package probe or alter policy, and ordinary job output has no readiness authority.
#[allow(clippy::too_many_arguments)]
async fn execute_observed(
    db: &Db,
    profile: &Path,
    runtime_profile: &Path,
    owner: &str,
    request: AnalysisRequest,
    backend: Arc<dyn SandboxBackend>,
    cancel: &CancellationToken,
    release_gate: Option<crate::agent::tools::sandbox::GateRelease>,
    mut observation: Option<&mut QualificationObservation>,
) -> AppResult<Vec<MessagePart>> {
    validate(&request)?;
    runtime::check(cancel)?;
    let _runtime_access = runtime::access().read_owned().await;
    if !backend.available(SandboxBackendChoice::ProcessContainer) {
        if let Some(value) = observation.as_deref_mut() {
            *value = QualificationObservation::SandboxUnavailable;
        }
        return Err(AppError::NotConfigured("Python analysis requires a supported Windows process container. Enable Windows sandbox support; there is no unrestricted execution fallback.".into()));
    }
    let verified = runtime::verify(&runtime::location(runtime_profile), cancel)?;
    let conversation = db.with(|c| conversations::get(c, owner))?;
    let workspace = conversation
        .workspace_path
        .as_ref()
        .map(crate::security::paths::Workspace::open)
        .transpose()?
        .map(|w| w.root().to_path_buf());
    runtime::deny_workspace_overlap(&verified.root, workspace.as_deref())?;
    let scratch_root = profile.join("analysis-scratch");
    std::fs::create_dir_all(&scratch_root)?;
    runtime::plain_metadata(&scratch_root)?;
    let scratch = Scratch(scratch_root.join(format!("run-{}", uuid::Uuid::new_v4())));
    std::fs::create_dir(&scratch.0)?;
    std::fs::create_dir(scratch.0.join("inputs"))?;
    std::fs::create_dir(scratch.0.join("outputs"))?;
    let mut inputs = serde_json::Map::new();
    let mut total = 0usize;
    for (n, id) in request.input_ids.iter().enumerate() {
        runtime::check(cancel)?;
        let asset = db.with(|c| assets::get(c, owner, id))?;
        let bytes = db.with(|c| assets::read(c, profile, owner, id))?;
        total += bytes.len();
        if total > 64 * 1024 * 1024 {
            return Err(AppError::InvalidInput("Analysis staged inputs exceed 64 MiB.".into()));
        }
        let name = format!("{n}-{}", asset.filename);
        let target = scratch.0.join("inputs").join(name);
        std::fs::write(&target, bytes)?;
        inputs.insert(id.clone(), serde_json::Value::String(target.to_string_lossy().into_owned()));
    }
    db.with(|c| {
        for out in &request.outputs {
            if let (Some(id), Some(base)) = (&out.artifact_id, out.base_version) {
                artifacts::check_base(c, owner, id, base)?;
            }
        }
        Ok(())
    })?;
    std::fs::write(scratch.0.join("analysis.py"), &request.code)?;
    std::fs::write(
        scratch.0.join("request.json"),
        serde_json::to_vec(&serde_json::json!({"inputs":inputs,"workspace":workspace}))?,
    )?;
    let command = format!(
        "{} -I -B {} {}",
        quote(&verified.root.join("python.exe"))?,
        quote(&verified.root.join("bootstrap.py"))?,
        quote(&scratch.0)?
    );
    let mut limits = SandboxLimits::analysis(&verified, &scratch.0);
    limits.release_gate = release_gate;
    let job = SandboxJob {
        command,
        backend: SandboxBackendChoice::ProcessContainer,
        workspace_root: workspace,
        working_directory: Some(scratch.0.clone()),
        scratch_dir: scratch.0.clone(),
        timeout: Duration::from_secs(request.timeout_seconds),
        max_output_bytes: 32 * 1024,
        limits: Some(limits),
    };
    let run = match backend.run(job, cancel).await {
        Ok(run) => run,
        Err(error) => {
            if let Some(value) = observation.as_deref_mut() {
                *value = QualificationObservation::StartupFailed;
            }
            return Err(AppError::InvalidInput(format!("Analysis sandbox stopped: {error}")));
        }
    };
    if let Some(value) = observation {
        *value = if run.timed_out { QualificationObservation::TimedOut } else { QualificationObservation::Exited };
    }
    runtime::check(cancel)?;
    if run.timed_out || run.exit_code != Some(0) {
        let diagnostic = decode_console(&run.stderr);
        let tail = diagnostic.chars().rev().take(700).collect::<String>().chars().rev().collect::<String>();
        return Err(AppError::InvalidInput(format!(
            "Analysis {} (exit {:?}). {} {}{}",
            if run.timed_out { "timed out and was killed" } else { "failed" },
            run.exit_code,
            tail,
            decode_console(&run.stdout).chars().take(100).collect::<String>(),
            if run.stderr_truncated { " [diagnostics truncated]" } else { "" }
        )));
    }
    let parts = promote(db, profile, owner, &scratch.0.join("outputs"), &request.outputs, cancel)?;
    drop(verified);
    Ok(parts)
}

pub fn promote(
    db: &Db,
    profile: &Path,
    owner: &str,
    output_dir: &Path,
    selections: &[OutputSelection],
    cancel: &CancellationToken,
) -> AppResult<Vec<MessagePart>> {
    runtime::check(cancel)?;
    if !runtime::plain_metadata(output_dir)?.is_dir() {
        return Err(AppError::Security("Analysis outputs folder is invalid.".into()));
    }
    let root = dunce::canonicalize(output_dir)?;
    let _root_lease = runtime::lock(output_dir)?;
    let mut pending = vec![output_dir.to_path_buf()];
    let mut count = 0usize;
    let mut total = 0u64;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir)? {
            runtime::check(cancel)?;
            let path = entry?.path();
            let meta = runtime::plain_metadata(&path)?;
            if !dunce::canonicalize(&path)?.starts_with(&root) {
                return Err(AppError::Security("Analysis output leaves its scratch directory.".into()));
            }
            let _lease = runtime::lock(&path)?;
            count += 1;
            total = total.saturating_add(meta.len());
            if count > 128 || total > 32 * 1024 * 1024 {
                return Err(AppError::InvalidInput(
                    "Analysis outputs exceed 32 MiB or 128 entries. Nothing was promoted.".into(),
                ));
            }
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    let mut outputs = Vec::new();
    for out in selections {
        simple_name(&out.filename)?;
        runtime::check(cancel)?;
        let path = output_dir.join(&out.filename);
        runtime::plain_metadata(&path)?;
        let mut file = runtime::lock(&path)?;
        let mut bytes = Vec::new();
        file.by_ref().take(assets::MAX_ASSET_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > assets::MAX_ASSET_BYTES {
            return Err(AppError::InvalidInput("Selected analysis output is empty or larger than 32 MiB.".into()));
        }
        outputs.push((out, bytes));
    }
    db.with(|c| {
        let tx = c.transaction()?;
        conversations::get(&tx, owner)?;
        let mut parts = Vec::new();
        for (out, bytes) in &outputs {
            runtime::check(cancel)?;
            let (id, version) = if let (Some(id), Some(base)) = (&out.artifact_id, out.base_version) {
                (id.clone(), artifacts::check_base(&tx, owner, id, base)?)
            } else {
                (uuid::Uuid::new_v4().to_string(), 1)
            };
            let mut asset = assets::import_cancellable(&tx, profile, owner, &out.filename, &bytes[..], cancel)?;
            asset.provenance = "sandboxed-python-analysis".into();
            tx.execute("UPDATE assets SET provenance=?1 WHERE id=?2", rusqlite::params![asset.provenance, asset.id])?;
            let artifact = ArtifactVersion { id, version, title: out.filename.clone(), asset };
            // Canonical message/job persistence publishes the index after cancellation checks.
            parts.push(MessagePart::Artifact { artifact });
        }
        runtime::check(cancel)?;
        tx.commit()?;
        Ok(parts)
    })
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Qualification {
    pub runtime_id: String,
    #[serde(default)]
    pub trust_identity: String,
    pub usable: bool,
    pub detail: String,
}
pub fn qualification(profile: &Path) -> Option<Qualification> {
    let path = profile.join("analysis-runtime-state.json");
    if runtime::plain_metadata(&path).ok()?.len() > 16000 {
        return None;
    }
    let value: Qualification = serde_json::from_reader(runtime::lock(&path).ok()?).ok()?;
    (value.runtime_id == runtime::manifest().id && value.trust_identity == runtime::trust_identity()).then_some(value)
}
pub fn usable(profile: &Path) -> bool {
    qualification(profile).is_some_and(|q| q.usable) && runtime::location(profile).is_dir()
}
pub(crate) async fn qualify(
    profile: &Path,
    backend: Arc<dyn SandboxBackend>,
    cancel: &CancellationToken,
    gate: crate::agent::tools::sandbox::GateRelease,
) -> AppResult<()> {
    let scratch_root = profile.join("analysis-scratch");
    std::fs::create_dir_all(&scratch_root)?;
    runtime::plain_metadata(&scratch_root)?;
    let scratch = Scratch(scratch_root.join(format!("run-check-{}", uuid::Uuid::new_v4())));
    std::fs::create_dir(&scratch.0)?;
    let db = Db::open_in_memory()?;
    db.with(|c| conversations::create(c, "runtime-preflight", None, None, None))?;
    let outputs =
        ["data.csv", "data.xlsx", "chart.png", "report.docx", "slides.pptx", "report.pdf", "report.md", "analysis.py"]
            .into_iter()
            .map(|name| OutputSelection { filename: name.into(), artifact_id: None, base_version: None })
            .collect();
    let request = AnalysisRequest {
        code: include_str!("qualification.py").into(),
        input_ids: vec![],
        outputs,
        timeout_seconds: 120,
    };
    let mut observation = QualificationObservation::Unknown;
    let outcome = execute_observed(
        &db,
        &scratch.0,
        profile,
        "runtime-preflight",
        request,
        backend,
        cancel,
        Some(gate),
        Some(&mut observation),
    )
    .await;
    runtime::check(cancel)?;
    if observation == QualificationObservation::StartupFailed {
        // A backend start can fail because its time budget elapsed. It is not a package verdict.
        return Err(AppError::NotConfigured(SANDBOX_UNAVAILABLE.into()));
    }
    if observation == QualificationObservation::TimedOut || observation == QualificationObservation::Unknown {
        return Err(AppError::InvalidInput("The trusted runtime compatibility check did not finish. Existing compatibility was not changed; recheck when ready.".into()));
    }
    let detail = if outcome.is_ok() {
        COMPATIBILITY_PASSED
    } else if observation == QualificationObservation::SandboxUnavailable {
        SANDBOX_UNAVAILABLE
    } else {
        COMPATIBILITY_FAILED
    };
    let state = Qualification {
        runtime_id: runtime::manifest().id.clone(),
        trust_identity: runtime::trust_identity().into(),
        usable: outcome.is_ok(),
        detail: detail.into(),
    };
    let target = profile.join("analysis-runtime-state.json");
    if target.exists() {
        runtime::plain_metadata(&target)?;
    }
    let stage = profile.join(format!(".analysis-state-{}", uuid::Uuid::new_v4()));
    std::fs::write(&stage, serde_json::to_vec(&state)?)?;
    crate::storage::recovery::replace_file(&stage, &target)?;
    if state.usable {
        Ok(())
    } else {
        Err(AppError::NotConfigured(detail.into()))
    }
}
