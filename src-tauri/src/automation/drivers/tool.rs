//! Driver tools as host tools: reads run directly, actions go through the approval broker, which
//! applies the agent profile's approval mode to computer use.
use super::{catalog::ToolDef, session::DriverSession, *};
use crate::agent::tools::{
    ApprovalPreview, Gate, PermissionLevel, Prepared, PreviewField, Tool, ToolContext, ToolError, ToolSpec,
};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct DriverTool {
    def: ToolDef,
    spec: ToolSpec,
    session: Arc<DriverSession>,
}

impl DriverTool {
    fn new(def: ToolDef, session: Arc<DriverSession>) -> Self {
        let spec = ToolSpec {
            name: def.name,
            description: def.description,
            input_schema: def.input_schema(),
            output_schema: serde_json::json!({"type":"object"}),
            permission: def.permission,
        };
        Self { def, spec, session }
    }
}

/// Which drivers the user selected; each must also be installed to be offered.
#[derive(Debug, Clone, Copy, Default)]
pub struct Selection {
    pub desktop: Option<DriverId>,
    pub browser: bool,
}

/// The run's driver tools. Each selected driver gets one session, shared by its tools and ended
/// when they are dropped with the run.
pub fn tools(profile: &Path, selection: Selection) -> Vec<Arc<dyn Tool>> {
    tools_with_registry(profile, selection, &session::Registry::default())
}

pub fn tools_with_registry(profile: &Path, selection: Selection, registry: &session::Registry) -> Vec<Arc<dyn Tool>> {
    let mut drivers: Vec<DriverId> = selection.desktop.into_iter().collect();
    if selection.browser {
        drivers.push(DriverId::AgentBrowser);
    }
    let installed = status(profile);
    drivers.retain(|id| installed.iter().any(|s| s.id == *id && s.installed) && !registry.is_removing(*id));
    // agent-browser is useless without the app's own browser runtime; don't offer tools that fail.
    if !crate::automation::runtime::location(profile).join("chrome-win64/chrome.exe").is_file() {
        drivers.retain(|id| *id != DriverId::AgentBrowser);
    }
    let sessions: Vec<_> = drivers.iter().map(|id| (*id, DriverSession::new(profile.to_path_buf(), *id))).collect();
    for (_, session) in &sessions {
        registry.register(session);
    }
    catalog::all()
        .into_iter()
        .filter_map(|def| {
            let session = sessions.iter().find(|(id, _)| *id == def.driver)?.1.clone();
            Some(Arc::new(DriverTool::new(def, session)) as Arc<dyn Tool>)
        })
        .collect()
}

fn preview_value(value: &Value) -> String {
    let text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
    let mut short: String = text.chars().take(200).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

#[async_trait]
impl Tool for DriverTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn computer_use(&self) -> bool {
        true
    }
    async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        let params = catalog::prepare(&self.def, args).map_err(ToolError::Denied)?;
        let label = self.def.driver.label();
        let audit_summary = format!("{label}: {}", self.def.name);
        let gate = match self.def.permission {
            PermissionLevel::Read => Gate::Allow,
            PermissionLevel::Write => Gate::RequireApproval(ApprovalPreview {
                action: if self.def.driver == DriverId::AgentBrowser {
                    "Operate the assistant's browser".into()
                } else {
                    "Operate an app on this computer".into()
                },
                target: format!("{label} · {}", self.def.name),
                params: params
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| k.as_str() != "session")
                    .map(|(k, v)| PreviewField { label: k.clone(), value: preview_value(v) })
                    .collect(),
                effect: format!(
                    "{label} performs this action as you would, in the app it names. It may change documents, settings or data there. Stop the run at any time."
                ),
                diff: None,
            }),
        };
        Ok(Prepared { params, gate, audit_summary })
    }
    async fn execute(&self, params: &Value, _: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        self.session.call(self.def.remote, params.clone(), cancel).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_offered_until_a_selected_driver_is_installed() {
        let profile = tempfile::tempdir().unwrap();
        let all = Selection { desktop: Some(DriverId::AgentDesktop), browser: true };
        assert!(tools(profile.path(), all).is_empty());
        let dir = location(profile.path(), DriverId::AgentDesktop);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent-desktop.exe"), b"x").unwrap();
        let offered = tools(profile.path(), all);
        assert!(!offered.is_empty());
        assert!(offered.iter().all(|t| t.computer_use() && t.name().starts_with("desktop_")));
        assert!(tools(profile.path(), Selection::default()).is_empty());
    }

    #[tokio::test]
    async fn reads_run_directly_and_actions_ask_with_the_exact_arguments() {
        let profile = tempfile::tempdir().unwrap();
        let session = DriverSession::new(profile.path().into(), DriverId::AgentDesktop);
        let find = |name: &str| catalog::all().into_iter().find(|d| d.name == name).unwrap();
        let ctx = ToolContext { workspace: None };
        let read = DriverTool::new(find("desktop_snapshot"), session.clone());
        assert!(matches!(read.prepare(&serde_json::json!({"app":"Notepad"}), &ctx).await.unwrap().gate, Gate::Allow));
        let write = DriverTool::new(find("desktop_set_value"), session);
        let prepared = write.prepare(&serde_json::json!({"ref_id":"@s1:e1","value":"hi"}), &ctx).await.unwrap();
        let Gate::RequireApproval(preview) = prepared.gate else { panic!("actions need approval") };
        assert!(preview.params.iter().any(|f| f.label == "value" && f.value == "hi"));
        assert!(matches!(
            write.prepare(&serde_json::json!({"ref_id":"@s1:e1","value":"x","force":true}), &ctx).await,
            Err(ToolError::Denied(_))
        ));
    }
}
