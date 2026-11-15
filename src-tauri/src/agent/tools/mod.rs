//! Native tool registry.
//!
//! A tool call goes through two phases so approvals can be bound to validated parameters:
//! `prepare` parses and canonicalises the arguments and decides whether the call may run
//! (`Gate`), and `execute` performs the effect from the *prepared* parameters only, re-checking
//! every precondition because the world may have changed while the user was deciding.

pub mod analysis;
pub mod automation;
pub mod fs;
pub mod images;
pub mod knowledge;
pub mod memory;
pub mod model_images;
pub mod research;
pub mod sandbox;

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use specta::Type;
use tokio_util::sync::CancellationToken;

use crate::security::paths::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum PermissionLevel {
    /// Reads inside the approved workspace; runs without asking.
    Read,
    /// Changes state; always requires explicit approval.
    Write,
}

/// JSON Schema for a tool's arguments or result, generated from the Rust type that parses or
/// produces it so the schema the model sees and the code that handles it cannot drift apart.
///
/// The schema is inlined (no `$ref`), carries none of schemars' meta keys, and optional fields are
/// simply not required instead of being nullable, which is what model providers handle best.
pub fn schema_for<T: schemars::JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|s| {
            s.inline_subschemas = true;
            s.meta_schema = None;
        })
        .into_generator();
    let mut schema =
        serde_json::to_value(generator.into_root_schema_for::<T>()).expect("a schema is always serialisable");
    tidy_schema(&mut schema);
    schema
}

/// Drops what only adds noise for a model: titles, `uint64`-style formats, and the `null` that
/// schemars adds to every `Option` (an optional field is just not listed as required).
fn tidy_schema(schema: &mut Value) {
    let Value::Object(map) = schema else { return };
    map.remove("title");
    if map.get("format").and_then(Value::as_str).is_some_and(|f| f.starts_with("uint") || f.starts_with("int")) {
        map.remove("format");
    }
    if let Some(Value::Array(types)) = map.get_mut("type") {
        types.retain(|t| t != "null");
        if types.len() == 1 {
            let only = types.remove(0);
            map.insert("type".into(), only);
        }
    }
    if let Some(Value::Array(variants)) = map.get_mut("anyOf") {
        variants.retain(|v| v != &serde_json::json!({ "type": "null" }));
        if variants.len() == 1 {
            if let Value::Object(inner) = variants.remove(0) {
                map.remove("anyOf");
                for (k, v) in inner {
                    map.entry(k).or_insert(v);
                }
            }
        }
    }
    for (key, child) in map.iter_mut() {
        match (key.as_str(), child) {
            // Keys of `properties` are argument names, not schema keywords: only their values are schemas.
            ("properties", Value::Object(props)) => props.values_mut().for_each(tidy_schema),
            (_, Value::Array(items)) => items.iter_mut().for_each(tidy_schema),
            (_, child) => tidy_schema(child),
        }
    }
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub output_schema: Value,
    pub permission: PermissionLevel,
}

pub struct ToolContext {
    pub workspace: Option<Workspace>,
}

impl ToolContext {
    pub fn workspace(&self) -> Result<&Workspace, ToolError> {
        self.workspace.as_ref().ok_or_else(|| {
            ToolError::Denied(
                "No workspace folder is selected for this conversation. Ask the user to choose one.".into(),
            )
        })
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ToolError {
    #[error("invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Failed(String),
    #[error("cancelled")]
    Cancelled,
}

impl From<crate::error::AppError> for ToolError {
    fn from(e: crate::error::AppError) -> Self {
        use crate::error::AppError as A;
        match e {
            A::Security(m) => ToolError::Denied(m),
            A::InvalidInput(m) | A::NotFound(m) => ToolError::InvalidArgs(m),
            other => ToolError::Failed(other.to_string()),
        }
    }
}

/// What the user sees when asked to approve a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPreview {
    /// Short verb phrase, e.g. "Write file".
    pub action: String,
    /// The resource being acted on, workspace-relative.
    pub target: String,
    /// Human-readable parameters (content is summarised, never dumped).
    pub params: Vec<PreviewField>,
    /// Plain-language statement of the effect.
    pub effect: String,
    pub diff: Option<DiffPreview>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewField {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffPreview {
    pub unified: String,
    pub added: u32,
    pub removed: u32,
    pub is_new_file: bool,
    pub truncated: bool,
}

pub enum Gate {
    Allow,
    RequireApproval(ApprovalPreview),
}

/// A validated call. `params` holds everything `execute` needs, in canonical form, and the
/// approval is bound to its hash.
pub struct Prepared {
    pub params: Value,
    pub gate: Gate,
    /// Short, secret-free description for the audit log.
    pub audit_summary: String,
}

impl Prepared {
    pub fn params_hash(&self) -> String {
        hash_params(&self.params)
    }
}

/// Canonical approval parameters: recursively sorted object keys, array order and
/// serde_json scalar encoding preserved. This also preserves existing hashes from
/// sorted maps when another dependency enables serde_json's preserve_order feature.
pub fn hash_params(params: &Value) -> String {
    fn write(value: &Value, output: &mut String) {
        match value {
            Value::Object(fields) => {
                let mut entries = fields.iter().collect::<Vec<_>>();
                entries.sort_unstable_by_key(|(left, _)| *left);
                output.push('{');
                for (index, (name, child)) in entries.into_iter().enumerate() {
                    if index != 0 {
                        output.push(',');
                    }
                    output.push_str(&Value::String(name.clone()).to_string());
                    output.push(':');
                    write(child, output);
                }
                output.push('}');
            }
            Value::Array(values) => {
                output.push('[');
                for (index, child) in values.iter().enumerate() {
                    if index != 0 {
                        output.push(',');
                    }
                    write(child, output);
                }
                output.push(']');
            }
            scalar => output.push_str(&scalar.to_string()),
        }
    }
    let mut canonical = String::new();
    write(params, &mut canonical);
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

#[cfg(test)]
mod canonical_hash_tests {
    use super::*;

    #[test]
    fn canonical_hash_sorts_nested_objects_independently_of_json_map_features() {
        let first: Value = serde_json::from_str(r#"{"z":{"é":"x","a":true},"a":[2,1]}"#).unwrap();
        let second: Value = serde_json::from_str(r#"{"a":[2,1],"z":{"a":true,"é":"x"}}"#).unwrap();
        let canonical = r#"{"a":[2,1],"z":{"a":true,"é":"x"}}"#;
        assert_eq!(hash_params(&first), hash_params(&second));
        assert_eq!(hash_params(&first), hex::encode(Sha256::digest(canonical.as_bytes())));
    }

    #[test]
    fn canonical_hash_preserves_arrays_and_scalar_identity() {
        assert_ne!(hash_params(&serde_json::json!([1, 2])), hash_params(&serde_json::json!([2, 1])));
        assert_ne!(hash_params(&serde_json::json!(true)), hash_params(&serde_json::json!("true")));
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> &ToolSpec;
    /// Optional narrower originating action lease. It never replaces the run lease.
    fn cancellation(&self) -> Option<CancellationToken> {
        None
    }
    /// Remote definitions contain variable, untrusted metadata and keep the full byte bound.
    fn definition_is_static(&self) -> bool {
        true
    }
    /// Only native implementations with effects confined to the run's private checkout/scratch
    /// opt in. Remote tools, approvals of memory and changes to host settings remain exact actions.
    fn contained_task_work(&self) -> bool {
        false
    }
    /// Host-owned computer-use tools (desktop and browser drivers) opt in. Only they may return
    /// model-only screenshots (sent only when the run allows it; see `model_images`), and a run
    /// that offers them uses the larger computer-use step budget.
    fn computer_use(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        self.spec().name
    }
    fn description(&self) -> &str {
        self.spec().description
    }

    /// Whether the tool can run right now. Unavailable tools are not offered to the model;
    /// `prepare` still refuses them, in case settings changed mid-run.
    fn available(&self) -> bool {
        true
    }

    /// Validate and canonicalise `args`; decide whether approval is required.
    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError>;

    /// Perform the effect. Called only with the `params` returned by `prepare`, and for gated
    /// calls only after the approval has been consumed.
    async fn execute(&self, params: &Value, ctx: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError>;

    /// A completed operation may report failure with useful partial output. Keep that output
    /// while marking the recorded outcome and audit as failed.
    fn outcome_error(&self, _result: &Value) -> Option<String> {
        None
    }
}

pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self { tools }
    }

    pub fn builtin() -> Self {
        Self::new(vec![Arc::new(fs::ListDirectory), Arc::new(fs::ReadTextFile), Arc::new(fs::WriteTextFile)])
    }

    /// Add a tool that needs construction-time configuration (e.g. the sandbox).
    pub fn with(mut self, tool: Arc<dyn Tool>) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.name() == name).cloned()
    }

    pub fn all(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    pub fn infos(&self) -> Vec<ToolInfo> {
        self.tools
            .iter()
            .filter(|t| t.available())
            .map(|t| {
                let s = t.spec();
                ToolInfo {
                    name: t.name().to_string(),
                    description: t.description().to_string(),
                    permission: s.permission,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    pub permission: PermissionLevel,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{
        agent::tools::sandbox::{SandboxPrefs, SandboxTool, UnavailableBackend, MAX_COMMAND_CHARS, MAX_TIMEOUT_SECS},
        settings::SandboxBackendChoice,
    };

    fn every_tool() -> ToolRegistry {
        let prefs = SandboxPrefs { enabled: true, backend: SandboxBackendChoice::ProcessContainer };
        ToolRegistry::builtin().with(Arc::new(SandboxTool::new(
            Arc::new(UnavailableBackend),
            Arc::new(move || prefs),
            PathBuf::from("unused"),
        )))
    }

    /// Every key anywhere in a schema, so a forbidden one cannot hide in a nested object.
    fn keys(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, child) in m {
                    out.push(k.clone());
                    // Argument names are free-form; only their values are schemas.
                    if k == "properties" {
                        if let Value::Object(props) = child {
                            props.values().for_each(|p| keys(p, out));
                        }
                    } else {
                        keys(child, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|c| keys(c, out)),
            _ => {}
        }
    }

    #[test]
    fn schemas_are_what_a_model_provider_can_use() {
        for tool in every_tool().all() {
            let spec = tool.spec();
            for (kind, schema) in [("input", &spec.input_schema), ("output", &spec.output_schema)] {
                let label = format!("{} {kind} schema: {schema}", spec.name);
                assert_eq!(schema["type"], "object", "{label}");
                let mut all = Vec::new();
                keys(schema, &mut all);
                for forbidden in ["$schema", "$ref", "$defs", "definitions", "title"] {
                    assert!(!all.iter().any(|k| k == forbidden), "{forbidden} in {label}");
                }
                assert!(!schema.to_string().contains("\"null\""), "optional fields must not be nullable: {label}");
            }
            assert_eq!(
                spec.input_schema["additionalProperties"], false,
                "{}: unknown arguments are refused",
                spec.name
            );
            for (name, prop) in spec.input_schema["properties"].as_object().into_iter().flatten() {
                let described = prop["description"].as_str().is_some_and(|d| !d.trim().is_empty());
                assert!(described, "{}.{name} needs a description: the model reads it", spec.name);
            }
        }
    }

    #[test]
    fn required_arguments_are_exactly_the_ones_without_defaults() {
        let reg = every_tool();
        let required = |tool: &str| -> Vec<String> {
            let tool = reg.get(tool).unwrap();
            let schema = &tool.spec().input_schema;
            let mut r: Vec<String> = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            r.sort();
            r
        };
        assert!(required("list_directory").is_empty());
        assert_eq!(required("read_text_file"), ["path"]);
        assert_eq!(required("write_text_file"), ["content", "path"]);
        assert_eq!(required("run_sandboxed_command"), ["command"]);
    }

    #[test]
    fn the_schema_limits_are_the_limits_the_code_enforces() {
        let reg = every_tool();
        let sandbox = reg.get("run_sandboxed_command").unwrap();
        let schema = &sandbox.spec().input_schema;
        assert_eq!(schema["properties"]["command"]["maxLength"], MAX_COMMAND_CHARS);
        assert_eq!(schema["properties"]["timeoutSeconds"]["minimum"], 1);
        assert_eq!(schema["properties"]["timeoutSeconds"]["maximum"], MAX_TIMEOUT_SECS);
        assert_eq!(schema["properties"]["timeoutSeconds"]["type"], "integer");
        assert_eq!(reg.get("read_text_file").unwrap().spec().input_schema["properties"]["maxBytes"]["minimum"], 1);
    }

    #[test]
    fn output_schemas_describe_the_real_results() {
        let reg = every_tool();
        let props = |tool: &str| -> Vec<String> {
            let mut p: Vec<String> = reg.get(tool).unwrap().spec().output_schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            p.sort();
            p
        };
        assert_eq!(props("write_text_file"), ["bytesWritten", "created", "path"]);
        assert_eq!(props("list_directory"), ["entries", "path", "truncated"]);
        assert!(props("run_sandboxed_command").contains(&"exitCode".to_string()));
        let list = reg.get("list_directory").unwrap();
        let entry = &list.spec().output_schema["properties"]["entries"]["items"];
        assert_eq!(entry["properties"]["kind"]["enum"], serde_json::json!(["file", "dir", "symlink"]));
    }
}
