//! Workspace-scoped file tools: list, read and (approval-gated) write.

use std::{fs, io::Read, path::Path};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use tokio_util::sync::CancellationToken;

use super::{
    schema_for, ApprovalPreview, DiffPreview, Gate, PermissionLevel, Prepared, PreviewField, Tool, ToolContext,
    ToolError, ToolSpec,
};
use crate::security::paths::{self, MAX_DIR_ENTRIES, MAX_READ_BYTES, MAX_WRITE_BYTES};

fn parse_args<T: for<'de> Deserialize<'de>>(args: &Value) -> Result<T, ToolError> {
    serde_json::from_value(args.clone()).map_err(|e| ToolError::InvalidArgs(e.to_string()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn output<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("tool output is always serialisable")
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ToolError::Failed(format!("tool task failed: {e}")))?
}

// ---------------------------------------------------------------------------------------------
// list_directory
// ---------------------------------------------------------------------------------------------

pub struct ListDirectory;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    /// Directory relative to the workspace root. Defaults to the root.
    #[serde(default)]
    path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ListOutput {
    /// The listed directory, relative to the workspace root.
    path: String,
    entries: Vec<ListEntry>,
    /// More entries exist than were returned.
    truncated: bool,
}

#[derive(Serialize, JsonSchema)]
struct ListEntry {
    name: String,
    kind: EntryKind,
    /// Bytes; only for files.
    size: Option<u64>,
}

#[derive(Serialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum EntryKind {
    File,
    Dir,
    Symlink,
}

fn list_spec() -> &'static ToolSpec {
    use std::sync::LazyLock;
    static SPEC: LazyLock<ToolSpec> = LazyLock::new(|| {
        ToolSpec {
        name: "list_directory",
        description: "List the files and folders in a directory inside the user's workspace. Paths are relative to the workspace root; omit the path to list the root.",
        input_schema: schema_for::<ListArgs>(),
        output_schema: schema_for::<ListOutput>(),
        permission: PermissionLevel::Read,
    }
    });
    &SPEC
}

#[async_trait]
impl Tool for ListDirectory {
    fn spec(&self) -> &ToolSpec {
        list_spec()
    }

    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let a: ListArgs = parse_args(args)?;
        let ws = ctx.workspace()?;
        let abs = ws.resolve_existing(a.path.as_deref().unwrap_or("."))?;
        if !abs.is_dir() {
            return Err(ToolError::InvalidArgs("path is not a directory".into()));
        }
        let rel = ws.display(&abs);
        Ok(Prepared {
            params: json!({ "path": abs.to_string_lossy(), "relativePath": rel }),
            gate: Gate::Allow,
            audit_summary: format!("list {rel}"),
        })
    }

    async fn execute(&self, params: &Value, ctx: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let ws = ctx.workspace()?.clone();
        let rel = params["relativePath"].as_str().unwrap_or(".").to_string();
        blocking(move || {
            // Re-resolve: the directory may have been replaced by a link since `prepare`.
            let abs = ws.resolve_existing(&rel)?;
            let mut entries = Vec::new();
            let mut truncated = false;
            let mut read: Vec<_> = fs::read_dir(&abs)
                .map_err(|e| ToolError::Failed(format!("cannot read directory: {e}")))?
                .filter_map(Result::ok)
                .collect();
            read.sort_by_key(|e| e.file_name());
            for entry in read {
                if entries.len() >= MAX_DIR_ENTRIES {
                    truncated = true;
                    break;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                // `file_type` does not follow links, so links are reported as links.
                let Ok(ft) = entry.file_type() else { continue };
                let (kind, size) = if ft.is_symlink() {
                    (EntryKind::Symlink, None)
                } else if ft.is_dir() {
                    (EntryKind::Dir, None)
                } else {
                    (EntryKind::File, entry.metadata().ok().map(|m| m.len()))
                };
                entries.push(ListEntry { name, kind, size });
            }
            // Directories first, then files, both alphabetical.
            entries.sort_by(|a, b| {
                let rank = |e: &ListEntry| if e.kind == EntryKind::Dir { 0 } else { 1 };
                rank(a).cmp(&rank(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(output(&ListOutput { path: ws.display(&abs), entries, truncated }))
        })
        .await
    }
}

// ---------------------------------------------------------------------------------------------
// read_text_file
// ---------------------------------------------------------------------------------------------

pub struct ReadTextFile;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadArgs {
    /// File path relative to the workspace root.
    path: String,
    /// Optional byte limit (capped at 262144).
    #[serde(default)]
    #[schemars(range(min = 1))]
    max_bytes: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
struct ReadOutput {
    path: String,
    content: String,
    /// Size of the whole file in bytes.
    bytes: u64,
    /// The file is larger than what was returned.
    truncated: bool,
}

fn read_spec() -> &'static ToolSpec {
    use std::sync::LazyLock;
    static SPEC: LazyLock<ToolSpec> = LazyLock::new(|| {
        ToolSpec {
        name: "read_text_file",
        description: "Read a UTF-8 text file inside the user's workspace. Large files are truncated. Files that commonly hold secrets (.env, keys, .git) require the user's approval.",
        input_schema: schema_for::<ReadArgs>(),
        output_schema: schema_for::<ReadOutput>(),
        permission: PermissionLevel::Read,
    }
    });
    &SPEC
}

#[async_trait]
impl Tool for ReadTextFile {
    fn spec(&self) -> &ToolSpec {
        read_spec()
    }

    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let a: ReadArgs = parse_args(args)?;
        let ws = ctx.workspace()?;
        let (_file, abs, identity) = ws.open_read(&a.path)?;
        let limit = a.max_bytes.unwrap_or(MAX_READ_BYTES).clamp(1, MAX_READ_BYTES);
        let rel = ws.display(&abs);
        let params = json!({ "path": abs.to_string_lossy(), "relativePath": rel, "maxBytes": limit,
            "identity": identity, "sensitive": paths::is_sensitive(&abs) });
        let gate = if paths::is_sensitive(&abs) {
            Gate::RequireApproval(ApprovalPreview {
                action: "Read sensitive file".into(),
                target: rel.clone(),
                params: vec![PreviewField { label: "Path".into(), value: rel.clone() }],
                effect: "The file's contents will be sent to the AI model. This file name suggests it may contain credentials or private keys.".into(),
                diff: None,
            })
        } else {
            Gate::Allow
        };
        Ok(Prepared { params, gate, audit_summary: format!("read {rel}") })
    }

    async fn execute(&self, params: &Value, ctx: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let ws = ctx.workspace()?.clone();
        let rel = params["relativePath"].as_str().unwrap_or_default().to_string();
        let limit = params["maxBytes"].as_u64().unwrap_or(MAX_READ_BYTES);
        let expected_identity = params["identity"].as_str().unwrap_or_default().to_owned();
        let approved_sensitive = params["sensitive"].as_bool().unwrap_or(false);
        blocking(move || {
            let (file, abs, identity) = ws.open_read(&rel)?;
            if identity != expected_identity
                || ws.display(&abs) != rel
                || (paths::is_sensitive(&abs) && !approved_sensitive)
            {
                return Err(ToolError::Denied(
                    "The read target changed. Request fresh approval before reading it.".into(),
                ));
            }
            let total = file.metadata().map(|m| m.len()).unwrap_or(0);
            let mut buf = Vec::new();
            file.take(limit).read_to_end(&mut buf).map_err(|e| ToolError::Failed(format!("cannot read file: {e}")))?;
            let truncated = total > buf.len() as u64;
            let text = match String::from_utf8(buf) {
                Ok(s) => s,
                // A limit can cut a multi-byte character in half; anything else is binary.
                Err(e) if truncated && e.utf8_error().error_len().is_none() => {
                    let valid = e.utf8_error().valid_up_to();
                    String::from_utf8_lossy(&e.as_bytes()[..valid]).into_owned()
                }
                Err(_) => return Err(ToolError::InvalidArgs("file is not valid UTF-8 text".into())),
            };
            if text.contains('\0') {
                return Err(ToolError::InvalidArgs("file looks like binary data".into()));
            }
            Ok(output(&ReadOutput { path: ws.display(&abs), content: text, bytes: total, truncated }))
        })
        .await
    }
}

// ---------------------------------------------------------------------------------------------
// write_text_file
// ---------------------------------------------------------------------------------------------

pub struct WriteTextFile;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WriteArgs {
    /// File path relative to the workspace root.
    path: String,
    /// The complete new content of the file.
    content: String,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WriteOutput {
    path: String,
    bytes_written: u64,
    /// The file did not exist before.
    created: bool,
}

fn write_spec() -> &'static ToolSpec {
    use std::sync::LazyLock;
    static SPEC: LazyLock<ToolSpec> = LazyLock::new(|| {
        ToolSpec {
        name: "write_text_file",
        description: "Create or replace a UTF-8 text file inside the granted workspace. Host policy validates the exact prepared bytes and any required approval before writing. Provide the complete new file content.",
        input_schema: schema_for::<WriteArgs>(),
        output_schema: schema_for::<WriteOutput>(),
        permission: PermissionLevel::Write,
    }
    });
    &SPEC
}

const MAX_DIFF_LINES: usize = 400;

pub fn make_diff(old: &str, new: &str, is_new_file: bool) -> DiffPreview {
    let diff = TextDiff::from_lines(old, new);
    let (mut added, mut removed) = (0u32, 0u32);
    for c in diff.iter_all_changes() {
        match c.tag() {
            ChangeTag::Insert => added += 1,
            ChangeTag::Delete => removed += 1,
            ChangeTag::Equal => {}
        }
    }
    let unified = diff.unified_diff().context_radius(3).to_string();
    let lines: Vec<&str> = unified.lines().collect();
    let truncated = lines.len() > MAX_DIFF_LINES;
    let unified = if truncated { lines[..MAX_DIFF_LINES].join("\n") } else { unified };
    DiffPreview { unified, added, removed, is_new_file, truncated }
}

/// Existing file content for diffing; refuses to overwrite things that are not plain UTF-8 text.
fn read_existing(ws: &paths::Workspace, abs: &Path) -> Result<Option<Vec<u8>>, ToolError> {
    if !abs.exists() {
        return Ok(None);
    }
    let (file, final_path, _) = ws.open_read(&abs.to_string_lossy())?;
    if final_path != abs || paths::is_sensitive(&final_path) {
        return Err(ToolError::Denied("the existing write target changed; request a fresh diff".into()));
    }
    let meta = file.metadata().map_err(|e| ToolError::Failed(format!("cannot inspect file: {e}")))?;
    if meta.len() > MAX_WRITE_BYTES as u64 * 4 {
        return Err(ToolError::Denied("refusing to overwrite a very large file".into()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_WRITE_BYTES as u64 * 4 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ToolError::Failed(format!("cannot read existing file: {e}")))?;
    if bytes.len() > MAX_WRITE_BYTES * 4 {
        return Err(ToolError::Denied("refusing to overwrite a very large file".into()));
    }
    if std::str::from_utf8(&bytes).is_err() || bytes.contains(&0) {
        return Err(ToolError::Denied("refusing to overwrite a file that is not UTF-8 text".into()));
    }
    Ok(Some(bytes))
}

#[async_trait]
impl Tool for WriteTextFile {
    fn contained_task_work(&self) -> bool {
        true
    }
    fn spec(&self) -> &ToolSpec {
        write_spec()
    }

    async fn prepare(&self, args: &Value, ctx: &ToolContext) -> Result<Prepared, ToolError> {
        let a: WriteArgs = parse_args(args)?;
        if a.content.len() > MAX_WRITE_BYTES {
            return Err(ToolError::InvalidArgs(format!("content exceeds the {} byte limit", MAX_WRITE_BYTES)));
        }
        if a.content.contains('\0') {
            return Err(ToolError::InvalidArgs("content must be text (found a NUL byte)".into()));
        }
        let ws = ctx.workspace()?.clone();
        let content = a.content;
        let requested = a.path;
        blocking(move || {
            let abs = ws.resolve_for_write(&requested)?;
            if paths::is_sensitive(&abs) {
                return Err(ToolError::Denied("writing to credential or version-control files is not allowed".into()));
            }
            let rel = ws.display(&abs);
            let existing = read_existing(&ws, &abs)?;
            let (base_hash, old_text) = match &existing {
                Some(bytes) => (Some(sha256_hex(bytes)), String::from_utf8_lossy(bytes).into_owned()),
                None => (None, String::new()),
            };
            let diff = make_diff(&old_text, &content, existing.is_none());
            let params = json!({
                "path": abs.to_string_lossy(),
                "relativePath": rel,
                "content": content,
                "baseSha256": base_hash,
            });
            let preview = ApprovalPreview {
                action: if existing.is_some() { "Overwrite file" } else { "Create file" }.into(),
                target: rel.clone(),
                params: vec![
                    PreviewField { label: "Path".into(), value: rel.clone() },
                    PreviewField { label: "Size".into(), value: format!("{} bytes", content.len()) },
                    PreviewField { label: "Lines".into(), value: format!("+{} / -{}", diff.added, diff.removed) },
                ],
                effect: if existing.is_some() {
                    format!("Replaces the current contents of {rel} with the shown version.")
                } else {
                    format!("Creates {rel} in your workspace.")
                },
                diff: Some(diff),
            };
            Ok(Prepared {
                audit_summary: format!(
                    "write {rel} ({} bytes, sha256 {})",
                    content.len(),
                    &sha256_hex(content.as_bytes())[..12]
                ),
                params,
                gate: Gate::RequireApproval(preview),
            })
        })
        .await
    }

    async fn execute(&self, params: &Value, ctx: &ToolContext, cancel: &CancellationToken) -> Result<Value, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let ws = ctx.workspace()?.clone();
        let rel = params["relativePath"].as_str().unwrap_or_default().to_string();
        let content = params["content"].as_str().unwrap_or_default().to_string();
        let base_hash = params["baseSha256"].as_str().map(str::to_string);
        blocking(move || {
            // Everything is re-validated: approval authorises exactly this write to exactly this
            // file as it looked when the diff was shown.
            let abs = ws.resolve_for_write(&rel)?;
            if ws.display(&abs) != rel {
                return Err(ToolError::Denied("the write target changed; request a fresh diff".into()));
            }
            if paths::is_sensitive(&abs) {
                return Err(ToolError::Denied("writing to credential or version-control files is not allowed".into()));
            }
            let current = read_existing(&ws, &abs)?;
            match (&current, &base_hash) {
                (None, None) => {}
                (Some(bytes), Some(expected)) if &sha256_hex(bytes) == expected => {}
                _ => return Err(ToolError::Failed(
                    "the file changed after the diff was shown; nothing was written. Ask again to get a fresh diff."
                        .into(),
                )),
            }
            if let Some(parent) = abs.parent() {
                fs::create_dir_all(parent).map_err(|e| ToolError::Failed(format!("cannot create folder: {e}")))?;
                // Directory creation may have followed a link planted meanwhile.
                ws.resolve_for_write(&rel)?;
            }
            // Write to a sibling temp file and rename so a crash never leaves a half-written file.
            let tmp = abs.with_file_name(format!(
                ".{}.{}.tmp",
                abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                uuid::Uuid::new_v4().simple()
            ));
            fs::write(&tmp, content.as_bytes()).map_err(|e| ToolError::Failed(format!("cannot write file: {e}")))?;
            if let Err(e) = fs::rename(&tmp, &abs) {
                let _ = fs::remove_file(&tmp);
                return Err(ToolError::Failed(format!("cannot finalise file: {e}")));
            }
            Ok(output(&WriteOutput {
                path: ws.display(&abs),
                bytes_written: content.len() as u64,
                created: current.is_none(),
            }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::paths::Workspace;

    fn ctx() -> (tempfile::TempDir, ToolContext) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        fs::write(dir.path().join("docs").join("a.md"), "# Title\nline two\n").unwrap();
        fs::write(dir.path().join("b.txt"), "bee").unwrap();
        fs::write(dir.path().join(".env"), "SECRET=1").unwrap();
        let ws = Workspace::open(dir.path()).unwrap();
        (dir, ToolContext { workspace: Some(ws) })
    }

    async fn run(tool: &dyn Tool, args: Value, ctx: &ToolContext) -> Result<Value, ToolError> {
        let p = tool.prepare(&args, ctx).await?;
        assert!(matches!(p.gate, Gate::Allow), "expected a read to run without approval");
        tool.execute(&p.params, ctx, &CancellationToken::new()).await
    }

    #[tokio::test]
    async fn lists_directories_first_and_reports_kinds() {
        let (_d, ctx) = ctx();
        let out = run(&ListDirectory, json!({}), &ctx).await.unwrap();
        let names: Vec<_> =
            out["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["docs", ".env", "b.txt"]);
        assert_eq!(out["entries"][0]["kind"], "dir");
        assert_eq!(out["entries"][2]["size"], 3);
        assert_eq!(out["path"], ".");

        let sub = run(&ListDirectory, json!({"path": "docs"}), &ctx).await.unwrap();
        assert_eq!(sub["entries"][0]["name"], "a.md");
    }

    #[tokio::test]
    async fn list_rejects_escapes_files_and_unknown_fields() {
        let (_d, ctx) = ctx();
        assert!(matches!(ListDirectory.prepare(&json!({"path": ".."}), &ctx).await, Err(ToolError::Denied(_))));
        assert!(matches!(ListDirectory.prepare(&json!({"path": "b.txt"}), &ctx).await, Err(ToolError::InvalidArgs(_))));
        assert!(matches!(ListDirectory.prepare(&json!({"bogus": 1}), &ctx).await, Err(ToolError::InvalidArgs(_))));
        assert!(matches!(ListDirectory.prepare(&json!({"path": "nope"}), &ctx).await, Err(ToolError::InvalidArgs(_))));
    }

    #[tokio::test]
    async fn tools_need_a_workspace() {
        let ctx = ToolContext { workspace: None };
        assert!(matches!(ListDirectory.prepare(&json!({}), &ctx).await, Err(ToolError::Denied(_))));
        assert!(matches!(ReadTextFile.prepare(&json!({"path":"a"}), &ctx).await, Err(ToolError::Denied(_))));
        assert!(matches!(
            WriteTextFile.prepare(&json!({"path":"a","content":""}), &ctx).await,
            Err(ToolError::Denied(_))
        ));
    }

    #[tokio::test]
    async fn reads_text_and_truncates_on_a_char_boundary() {
        let (d, ctx) = ctx();
        let out = run(&ReadTextFile, json!({"path": "docs/a.md"}), &ctx).await.unwrap();
        assert_eq!(out["content"], "# Title\nline two\n");
        assert_eq!(out["truncated"], false);

        fs::write(d.path().join("uni.txt"), "héllo wörld").unwrap();
        let out = run(&ReadTextFile, json!({"path": "uni.txt", "maxBytes": 2}), &ctx).await.unwrap();
        assert_eq!(out["content"], "h", "a limit that splits 'é' must not produce invalid text");
        assert_eq!(out["truncated"], true);
    }

    #[tokio::test]
    async fn rejects_binary_files() {
        let (d, ctx) = ctx();
        fs::write(d.path().join("bin.dat"), [0u8, 159, 146, 150]).unwrap();
        assert!(run(&ReadTextFile, json!({"path": "bin.dat"}), &ctx).await.is_err());
    }

    #[tokio::test]
    async fn sensitive_reads_require_approval() {
        let (_d, ctx) = ctx();
        let p = ReadTextFile.prepare(&json!({"path": ".env"}), &ctx).await.unwrap();
        match p.gate {
            Gate::RequireApproval(preview) => assert_eq!(preview.action, "Read sensitive file"),
            Gate::Allow => panic!(".env must require approval"),
        }
    }

    #[tokio::test]
    async fn replaced_read_target_requires_fresh_approval() {
        let (d, ctx) = ctx();
        let p = ReadTextFile.prepare(&json!({"path": "b.txt"}), &ctx).await.unwrap();
        fs::remove_file(d.path().join("b.txt")).unwrap();
        fs::hard_link(d.path().join(".env"), d.path().join("b.txt")).unwrap();
        assert!(
            matches!(ReadTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await, Err(ToolError::Denied(_))),
            "an opened replacement must not inherit authorization"
        );
    }

    #[cfg(windows)]
    fn directory_link(link: &Path, target: &Path) {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return;
        }
        let output =
            std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(output.status.success(), "junction creation failed: {output:?}");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn directory_link_swaps_cannot_read_sensitive_or_outside_targets() {
        for outside in [false, true] {
            let (d, ctx) = ctx();
            let external = tempfile::tempdir().unwrap();
            let target = if outside { external.path().to_path_buf() } else { d.path().join(".ssh") };
            fs::create_dir_all(&target).unwrap();
            fs::write(target.join("a.md"), "credentials must stay private").unwrap();
            let p = ReadTextFile.prepare(&json!({"path":"docs/a.md"}), &ctx).await.unwrap();
            fs::rename(d.path().join("docs"), d.path().join("old-docs")).unwrap();
            directory_link(&d.path().join("docs"), &target);
            assert!(
                matches!(
                    ReadTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await,
                    Err(ToolError::Denied(_))
                ),
                "swapped directory must fail closed, outside={outside}"
            );
            fs::remove_dir(d.path().join("docs")).unwrap();
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_changed_write_destination_cannot_inherit_an_identical_content_approval() {
        let (d, ctx) = ctx();
        fs::create_dir(d.path().join("other")).unwrap();
        let original = fs::read(d.path().join("docs/a.md")).unwrap();
        fs::write(d.path().join("other/a.md"), &original).unwrap();
        let p = WriteTextFile.prepare(&json!({"path":"docs/a.md", "content":"replacement"}), &ctx).await.unwrap();
        fs::rename(d.path().join("docs"), d.path().join("old-docs")).unwrap();
        directory_link(&d.path().join("docs"), &d.path().join("other"));
        assert!(matches!(
            WriteTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await,
            Err(ToolError::Denied(_))
        ));
        assert_eq!(fs::read(d.path().join("other/a.md")).unwrap(), original);
        fs::remove_dir(d.path().join("docs")).unwrap();
    }

    #[tokio::test]
    async fn write_requires_approval_and_shows_a_diff() {
        let (_d, ctx) = ctx();
        let p = WriteTextFile
            .prepare(&json!({"path": "docs/a.md", "content": "# Title\nline TWO\nline three\n"}), &ctx)
            .await
            .unwrap();
        let Gate::RequireApproval(preview) = &p.gate else { panic!("writes must be gated") };
        assert_eq!(preview.action, "Overwrite file");
        let diff = preview.diff.as_ref().unwrap();
        assert_eq!((diff.added, diff.removed), (2, 1));
        assert!(!diff.is_new_file);
        assert!(diff.unified.contains("-line two"));
        assert!(diff.unified.contains("+line three"));
        // Hash covers the full parameter set, including the content.
        let again = WriteTextFile
            .prepare(&json!({"path": "docs/a.md", "content": "# Title\nline TWO\nline three\n"}), &ctx)
            .await
            .unwrap();
        assert_eq!(p.params_hash(), again.params_hash());
        let different = WriteTextFile.prepare(&json!({"path": "docs/a.md", "content": "other"}), &ctx).await.unwrap();
        assert_ne!(p.params_hash(), different.params_hash());
    }

    #[tokio::test]
    async fn prepare_never_touches_the_disk() {
        let (d, ctx) = ctx();
        WriteTextFile.prepare(&json!({"path": "new/file.txt", "content": "x"}), &ctx).await.unwrap();
        assert!(!d.path().join("new").exists());
    }

    #[tokio::test]
    async fn approved_write_creates_and_overwrites_atomically() {
        let (d, ctx) = ctx();
        let p = WriteTextFile.prepare(&json!({"path": "new/dir/f.txt", "content": "hello"}), &ctx).await.unwrap();
        let out = WriteTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await.unwrap();
        assert_eq!(out["created"], true);
        assert_eq!(fs::read_to_string(d.path().join("new/dir/f.txt")).unwrap(), "hello");

        let p = WriteTextFile.prepare(&json!({"path": "new/dir/f.txt", "content": "bye"}), &ctx).await.unwrap();
        let out = WriteTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await.unwrap();
        assert_eq!(out["created"], false);
        assert_eq!(fs::read_to_string(d.path().join("new/dir/f.txt")).unwrap(), "bye");
        // No temp files left behind.
        let leftovers: Vec<_> = fs::read_dir(d.path().join("new/dir")).unwrap().filter_map(Result::ok).collect();
        assert_eq!(leftovers.len(), 1);
    }

    #[tokio::test]
    async fn stale_approval_does_not_overwrite_a_changed_file() {
        let (d, ctx) = ctx();
        let p = WriteTextFile.prepare(&json!({"path": "b.txt", "content": "new"}), &ctx).await.unwrap();
        fs::write(d.path().join("b.txt"), "changed meanwhile").unwrap();
        let err = WriteTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await.unwrap_err();
        assert!(matches!(err, ToolError::Failed(_)));
        assert_eq!(fs::read_to_string(d.path().join("b.txt")).unwrap(), "changed meanwhile");

        // A file that appeared after a "create" was approved is also protected.
        let p = WriteTextFile.prepare(&json!({"path": "fresh.txt", "content": "x"}), &ctx).await.unwrap();
        fs::write(d.path().join("fresh.txt"), "appeared").unwrap();
        assert!(WriteTextFile.execute(&p.params, &ctx, &CancellationToken::new()).await.is_err());
        assert_eq!(fs::read_to_string(d.path().join("fresh.txt")).unwrap(), "appeared");
    }

    #[tokio::test]
    async fn write_rejects_escapes_sensitive_targets_and_oversized_content() {
        let (_d, ctx) = ctx();
        for path in ["../x.txt", "docs/../../x.txt", "C:\\Windows\\x.txt", ".env", ".git/config", "docs"] {
            assert!(
                WriteTextFile.prepare(&json!({"path": path, "content": "x"}), &ctx).await.is_err(),
                "should reject {path}"
            );
        }
        let big = "x".repeat(MAX_WRITE_BYTES + 1);
        assert!(WriteTextFile.prepare(&json!({"path": "big.txt", "content": big}), &ctx).await.is_err());
        assert!(WriteTextFile.prepare(&json!({"path": "nul.txt", "content": "a\u{0}b"}), &ctx).await.is_err());
    }

    #[tokio::test]
    async fn cancelled_tools_do_not_execute() {
        let (d, ctx) = ctx();
        let p = WriteTextFile.prepare(&json!({"path": "c.txt", "content": "x"}), &ctx).await.unwrap();
        let token = CancellationToken::new();
        token.cancel();
        assert!(matches!(WriteTextFile.execute(&p.params, &ctx, &token).await, Err(ToolError::Cancelled)));
        assert!(!d.path().join("c.txt").exists());
    }

    #[test]
    fn registry_exposes_schemas_for_every_tool() {
        let reg = super::super::ToolRegistry::builtin();
        assert_eq!(reg.all().len(), 3);
        for t in reg.all() {
            let s = t.spec();
            assert_eq!(s.input_schema["type"], "object", "{}", s.name);
            assert_eq!(s.output_schema["type"], "object", "{}", s.name);
            assert!(!s.description.is_empty());
        }
        assert!(reg.get("write_text_file").is_some());
        assert!(reg.get("run_shell").is_none(), "no shell tool exists");
    }
}
