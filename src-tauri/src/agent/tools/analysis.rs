//! Rig exposes the same compatibility-gated service as the explicit analysis action.
use super::*;
use crate::{
    analysis::{self, AnalysisRequest},
    storage::{assets, Db},
};
use std::path::PathBuf;
pub struct PythonAnalysis {
    db: Db,
    owner: String,
    profile: PathBuf,
    runtime_profile: PathBuf,
    backend: Arc<dyn sandbox::SandboxBackend>,
    gate: sandbox::GateRelease,
    spec: ToolSpec,
}
impl PythonAnalysis {
    pub(crate) fn new(
        db: Db,
        owner: String,
        profile: PathBuf,
        runtime_profile: PathBuf,
        gate: sandbox::GateRelease,
    ) -> Self {
        Self {db,owner,profile,runtime_profile,gate,backend:sandbox::default_backend(),spec:ToolSpec {
            name:"run_python_analysis",description:"Run reviewed Python locally with pandas, matplotlib, openpyxl, python-docx, python-pptx and reportlab. No network, a read-only approved workspace, bounded scratch/memory/time and selected immutable outputs. inputs maps owned asset IDs to staged paths; write files into output_dir. To edit a binary artifact, include artifactId and its current baseVersion on the selected output. Requires the optional runtime's strict compatibility check to pass.",input_schema:schema_for::<AnalysisRequest>(),output_schema:serde_json::json!({"type":"object","properties":{"parts":{"type":"array"}}}),permission:PermissionLevel::Write,
        }}
    }
}
#[async_trait]
impl Tool for PythonAnalysis {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn available(&self) -> bool {
        analysis::usable(&self.runtime_profile)
            && self.backend.available(crate::settings::SandboxBackendChoice::ProcessContainer)
    }
    async fn prepare(&self, args: &Value, _ctx: &ToolContext) -> Result<Prepared, ToolError> {
        if !self.available() {
            return Err(ToolError::Denied("Analysis runtime compatibility has not passed. Recheck the optional runtime from Analysis; the strict sandbox policy will not be weakened.".into()));
        }
        let request: AnalysisRequest = serde_json::from_value(args.clone())
            .map_err(|_| ToolError::InvalidArgs("Expected code, inputIds, outputs and timeoutSeconds.".into()))?;
        analysis::validate(&request)?;
        let names = self.db.with(|c| {
            request
                .input_ids
                .iter()
                .map(|id| assets::get(c, &self.owner, id).map(|a| a.filename))
                .collect::<crate::error::AppResult<Vec<_>>>()
        })?;
        let workspace = self.db.with(|c| Ok(crate::storage::conversations::get(c, &self.owner)?.workspace_path))?;
        let preview=ApprovalPreview{action:"Run Python analysis".into(),target:request.outputs.iter().map(|o|o.filename.as_str()).collect::<Vec<_>>().join(", "),params:vec![PreviewField{label:"Python code".into(),value:request.code.clone()},PreviewField{label:"Inputs".into(),value:names.join(", ")},PreviewField{label:"Read-only workspace".into(),value:workspace.clone().unwrap_or_else(||"None".into())},PreviewField{label:"Limits".into(),value:format!("2 GiB, one process, {} seconds, network blocked; 32 MiB collected outputs; scratch growth monitored",request.timeout_seconds)}],effect:"Run this exact code inside a bounded Windows process container. Save only selected outputs as immutable artifact versions before deleting scratch.".into(),diff:None};
        Ok(Prepared {
            params: serde_json::json!({"request":request,"workspace":workspace}),
            gate: Gate::RequireApproval(preview),
            audit_summary: "Run bounded local Python analysis".into(),
        })
    }
    async fn execute(
        &self,
        params: &Value,
        _ctx: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        let request: AnalysisRequest = serde_json::from_value(params["request"].clone())
            .map_err(|_| ToolError::InvalidArgs("Invalid prepared analysis request.".into()))?;
        let current = self.db.with(|c| Ok(crate::storage::conversations::get(c, &self.owner)?.workspace_path))?;
        if serde_json::to_value(current).unwrap() != params["workspace"] {
            return Err(ToolError::Denied("The approved workspace changed. Review the analysis again.".into()));
        }
        if !self.available() {
            return Err(ToolError::Denied("Analysis runtime is unavailable under the strict policy.".into()));
        }
        let db = self.db.clone();
        let profile = self.profile.clone();
        let runtime_profile = self.runtime_profile.clone();
        let owner = self.owner.clone();
        let backend = self.backend.clone();
        let token = cancel.clone();
        let gate = self.gate.clone();
        let parts = tokio::task::spawn_blocking(move || {
            tokio::runtime::Handle::current().block_on(analysis::execute_inner(
                &db,
                &profile,
                &runtime_profile,
                &owner,
                request,
                backend,
                &token,
                Some(gate),
            ))
        })
        .await
        .map_err(|_| ToolError::Failed("Analysis work stopped.".into()))??;
        Ok(serde_json::json!({"parts":parts}))
    }
}
