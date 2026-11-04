//! The model may propose a memory. Only an explicit user command may approve one.
use super::*;
use crate::storage::{context, Db};

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Proposal {
    body: String,
    scope: String,
}
pub struct ProposeMemory {
    db: Db,
    conversation: String,
    source: String,
    spec: ToolSpec,
}
impl ProposeMemory {
    pub fn new(db: Db, conversation: String, source: String) -> Self {
        Self{db,conversation,source,spec:ToolSpec{name:"propose_memory",description:"Propose memory for explicit user approval; never active before approval. Scope: chat, project, global.",input_schema:schema_for::<Proposal>(),output_schema:serde_json::json!({"type":"object"}),permission:PermissionLevel::Read}}
    }
}
#[async_trait]
impl Tool for ProposeMemory {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn prepare(&self, args: &Value, _ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let p: Proposal = serde_json::from_value(args.clone()).map_err(|_| {
            ToolError::InvalidArgs("Expected body and scope only; models cannot approve memories.".into())
        })?;
        if p.body.trim().is_empty() || p.body.len() > 2000 || !["chat", "project", "global"].contains(&p.scope.as_str())
        {
            return Err(ToolError::InvalidArgs(
                "Memory must be 1–2000 bytes with chat, project or global scope.".into(),
            ));
        }
        Ok(Prepared {
            params: serde_json::to_value(p).unwrap(),
            gate: Gate::Allow,
            audit_summary: "Propose memory for user review".into(),
        })
    }
    async fn execute(
        &self,
        params: &Value,
        _ctx: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let p: Proposal =
            serde_json::from_value(params.clone()).map_err(|_| ToolError::InvalidArgs("Invalid proposal.".into()))?;
        let memory = self.db.with(|c| {
            if cancel.is_cancelled() {
                return Err(crate::error::AppError::InvalidInput("Memory proposal cancelled.".into()));
            }
            context::propose_memory(c, &self.conversation, &p.scope, &p.body, Some(&self.source))
        })?;
        Ok(
            serde_json::json!({"id":memory.id,"status":"proposed","message":"Awaiting explicit user approval in Chat context > Memories."}),
        )
    }
}
