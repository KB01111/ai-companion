//! Typed controlled actions share native Rig approval, admission, preset and schema accounting.
use super::*;
use crate::automation::{self, Action, PreparedAction, Registry};
use serde_json::json;
pub const NAMES: [&str; 2] = ["observe_automation_target", "act_on_automation_target"];
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Arguments {
    action: Action,
}
pub fn catalog() -> Vec<ToolInfo> {
    NAMES.iter().enumerate().map(|(i,name)|ToolInfo {
        name:(*name).into(),
        description:"Controlled automation requires a separate explicit target grant; adding this tool to a preset never grants access.".into(),
        permission:if i==0{PermissionLevel::Read}else{PermissionLevel::Write}
    }).collect()
}
pub struct AutomationTool {
    registry: Arc<Registry>,
    owner: String,
    observe: bool,
    spec: ToolSpec,
}
impl AutomationTool {
    pub fn new(registry: Arc<Registry>, owner: String, observe: bool) -> Self {
        Self {
            registry,
            owner,
            observe,
            spec: ToolSpec {
                name: NAMES[if observe { 0 } else { 1 }],
                description: if observe {
                    "Read nonsecret controls from the user's explicitly granted automation target. Screenshot stays local in the target panel."
                } else {
                    "Act on an explicitly selected automation target after exact approval. Use only fresh observed element IDs. No login, credentials, security or Helios controls."
                },
                input_schema: if observe {
                    json!({"type":"object","properties":{},"additionalProperties":false})
                } else {
                    schema_for::<Arguments>()
                },
                output_schema: json!({"type":"object"}),
                permission: if observe { PermissionLevel::Read } else { PermissionLevel::Write },
            },
        }
    }
}
#[async_trait]
impl Tool for AutomationTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn available(&self) -> bool {
        self.registry.available(&self.owner)
    }
    async fn prepare(&self, args: &Value, _: &ToolContext) -> Result<Prepared, ToolError> {
        if !self.available() {
            return Err(automation::denied().into());
        }
        if self.observe {
            if args.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(automation::denied().into());
            }
            return Ok(Prepared {
                params: json!({}),
                gate: Gate::Allow,
                audit_summary: "Observe selected automation target".into(),
            });
        }
        let args: Arguments = serde_json::from_value(args.clone()).map_err(|_| automation::denied())?;
        let (prepared, preview) = self.registry.prepare(&self.owner, args.action)?;
        Ok(Prepared {
            params: serde_json::to_value(prepared).map_err(|_| automation::failed())?,
            gate: Gate::RequireApproval(preview),
            audit_summary: "Act on selected automation target".into(),
        })
    }
    async fn execute(&self, params: &Value, _: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if self.observe {
            let mut o = self.registry.observe(&self.owner, cancel).await?;
            o.screenshot = None;
            return Ok(serde_json::to_value(o).map_err(|_| automation::failed())?);
        }
        let action: PreparedAction = serde_json::from_value(params.clone()).map_err(|_| automation::denied())?;
        self.registry.execute(&self.owner, &action, cancel).await?;
        Ok(json!({"completed":true,"next":"Observe again before another action"}))
    }
}
