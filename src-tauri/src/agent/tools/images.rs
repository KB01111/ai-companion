//! Paid image actions use the ordinary prepare/approve/execute and native-work drain.
use super::*;
use crate::{
    capabilities::{self, CapabilityService},
    media_http::ImageRequest,
    security::secrets::SecretStore,
    storage::{assets, Db},
};
use serde_json::json;
use std::path::PathBuf;
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Generate {
    prompt: String,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    quality: Option<String>,
}
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Edit {
    prompt: String,
    reference_ids: Vec<String>,
    #[serde(default)]
    previous_artifact_id: Option<String>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    quality: Option<String>,
}
pub struct ImageTool {
    edit: bool,
    db: Db,
    owner: String,
    profile: PathBuf,
    secrets: Arc<dyn SecretStore>,
    spec: ToolSpec,
    #[cfg(test)]
    pub(crate) endpoint: Option<String>,
}
impl ImageTool {
    pub fn new(edit: bool, db: Db, owner: String, profile: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            edit,
            db,
            owner,
            profile,
            secrets,
            spec: ToolSpec {
                name: if edit { "edit_image" } else { "generate_image" },
                description: if edit {
                    "Edit owned image references using OpenAI after approval; creates an immutable image version."
                } else {
                    "Generate an image using OpenAI after approval; saves an immutable artifact."
                },
                input_schema: if edit { schema_for::<Edit>() } else { schema_for::<Generate>() },
                output_schema: json!({"type":"object"}),
                permission: PermissionLevel::Write,
            },
            #[cfg(test)]
            endpoint: None,
        }
    }
    fn parse(&self, args: &Value) -> Result<ImageRequest, ToolError> {
        let r = if self.edit {
            let e: Edit = serde_json::from_value(args.clone()).map_err(|_| {
                ToolError::InvalidArgs(
                    "Expected prompt, owned referenceIds and optional size, quality, previousArtifactId.".into(),
                )
            })?;
            if e.reference_ids.is_empty() {
                return Err(ToolError::InvalidArgs("Editing needs at least one owned reference image.".into()));
            }
            ImageRequest {
                prompt: e.prompt,
                size: e.size.unwrap_or("1024x1024".into()),
                quality: e.quality.unwrap_or("auto".into()),
                reference_ids: e.reference_ids,
                previous_artifact_id: e.previous_artifact_id,
            }
        } else {
            let g: Generate = serde_json::from_value(args.clone())
                .map_err(|_| ToolError::InvalidArgs("Expected prompt and optional size, quality.".into()))?;
            ImageRequest {
                prompt: g.prompt,
                size: g.size.unwrap_or("1024x1024".into()),
                quality: g.quality.unwrap_or("auto".into()),
                reference_ids: vec![],
                previous_artifact_id: None,
            }
        };
        crate::media_http::validate_image_request(&r)?;
        Ok(r)
    }
}
#[async_trait]
impl Tool for ImageTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn available(&self) -> bool {
        self.secrets.has(CapabilityService::Openai.account()).unwrap_or(false)
    }
    async fn prepare(&self, args: &Value, _ctx: &ToolContext) -> Result<Prepared, ToolError> {
        capabilities::credential(&*self.secrets, CapabilityService::Openai)?;
        let request = self.parse(args)?;
        let names = self.db.with(|c| {
            request
                .reference_ids
                .iter()
                .map(|id| assets::get(c, &self.owner, id).map(|a| a.filename))
                .collect::<crate::error::AppResult<Vec<_>>>()
        })?;
        let preview=ApprovalPreview{action:if self.edit{"Edit image"}else{"Generate image"}.into(),target:"OpenAI image service".into(),params:vec![PreviewField{label:"Prompt".into(),value:request.prompt.clone()},PreviewField{label:"References".into(),value:names.join(", ")},PreviewField{label:"Size / quality".into(),value:format!("{} / {}",request.size,request.quality)}],effect:"Send this prompt and these image references to OpenAI using the capability service key. This may incur API charges. Save a new immutable image version.".into(),diff:None};
        Ok(Prepared {
            params: serde_json::to_value(&request).unwrap(),
            gate: Gate::RequireApproval(preview),
            audit_summary: if self.edit { "Edit owned image" } else { "Generate image" }.into(),
        })
    }
    async fn execute(
        &self,
        params: &Value,
        _ctx: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<Value, ToolError> {
        let request: ImageRequest = serde_json::from_value(params.clone())
            .map_err(|_| ToolError::InvalidArgs("Invalid prepared image parameters.".into()))?;
        let key = capabilities::credential(&*self.secrets, CapabilityService::Openai)?;
        let db = self.db.clone();
        let profile = self.profile.clone();
        let owner = self.owner.clone();
        let work = request.clone();
        let token = cancel.clone();
        let prepared =
            tokio::task::spawn_blocking(move || crate::media_images::prepare(&db, &profile, &owner, &work, &token))
                .await
                .map_err(|_| ToolError::Failed("Image preparation stopped.".into()))??;
        #[cfg(test)]
        let png = if let Some(endpoint) = &self.endpoint {
            crate::media_http::images_at(&key, &request, prepared.references, cancel, endpoint).await?
        } else {
            crate::media_http::images(&key, &request, prepared.references, cancel).await?
        };
        #[cfg(not(test))]
        let png = crate::media_http::images(&key, &request, prepared.references, cancel).await?;
        let db = self.db.clone();
        let profile = self.profile.clone();
        let owner = self.owner.clone();
        let token = cancel.clone();
        let artifact = tokio::task::spawn_blocking(move || {
            crate::media_images::persist(&db, &profile, &owner, &request, (prepared.id, prepared.version), png, &token)
        })
        .await
        .map_err(|_| ToolError::Failed("Image saving stopped.".into()))??;
        Ok(json!({"artifact":artifact}))
    }
}
