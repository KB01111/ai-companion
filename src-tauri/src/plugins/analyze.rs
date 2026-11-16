//! Turn a fetched marketplace archive into per-plugin compatibility reports and the exact payload
//! that would be installed. The report and the payload come from the same pass, and the report
//! hash covers both, so what the user reviews is what gets installed.
use super::{
    fetch::Archive, ComponentKind, ComponentReport, ComponentStatus, Payload, PluginPreview, PresetDef, ServerDef,
    SkillDef,
};
use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const MAX_SKILLS: usize = 16;
pub const MAX_COMMANDS: usize = 32;
pub const MAX_SERVERS: usize = 8;
pub const MAX_SKILL_BYTES: usize = 32 * 1024;
pub const MAX_PRESET_BYTES: usize = 16 * 1024;
const MAX_LISTED: usize = 20;
const HEADERS: [&str; 3] = ["authorization", "x-api-key", "api-key"];

pub struct Marketplace {
    pub name: Option<String>,
    pub format: &'static str,
    pub entries: Vec<Value>,
}

pub struct Analysis {
    pub preview: PluginPreview,
    pub payload: Payload,
}

pub fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).take(max).collect::<String>().trim().to_string()
}
fn line(s: &str, max: usize) -> String {
    clean(&s.replace(['\n', '\t'], " "), max)
}

pub fn read_marketplace(a: &Archive) -> AppResult<Marketplace> {
    for (path, format) in
        [(".claude-plugin/marketplace.json", "Claude Code"), (".agents/plugins/marketplace.json", "Codex")]
    {
        let Some(bytes) = a.files.get(path) else { continue };
        let v: Value =
            serde_json::from_slice(bytes).map_err(|_| AppError::InvalidInput(format!("{path} is not valid JSON.")))?;
        let entries = v["plugins"]
            .as_array()
            .ok_or_else(|| AppError::InvalidInput(format!("{path} has no \"plugins\" list.")))?
            .iter()
            .take(200)
            .cloned()
            .collect();
        return Ok(Marketplace {
            name: v["name"].as_str().map(|n| line(n, 100)).filter(|n| !n.is_empty()),
            format,
            entries,
        });
    }
    Err(AppError::NotFound(
        "No marketplace file found. Expected .claude-plugin/marketplace.json (Claude Code) or .agents/plugins/marketplace.json (Codex)."
            .into(),
    ))
}

pub fn entry_name(entry: &Value) -> Option<String> {
    entry["name"].as_str().map(|n| line(n, 100)).filter(|n| !n.is_empty())
}

/// Split `---` YAML-ish front matter from the body. Only flat `key: value` pairs (and `>`/`|` block
/// scalars) are read; anything fancier is ignored rather than guessed at.
pub fn frontmatter(text: &str) -> (HashMap<String, String>, String) {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut map = HashMap::new();
    let Some(rest) = text.strip_prefix("---\n") else { return (map, text.trim().to_string()) };
    let Some(end) = rest.find("\n---") else { return (map, text.trim().to_string()) };
    let (head, tail) = rest.split_at(end);
    let body = tail[4..].trim_start_matches(['\n', '-']).trim().to_string();
    let lines: Vec<&str> = head.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        i += 1;
        if l.starts_with([' ', '\t', '#']) {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else { continue };
        let mut v = v.trim().to_string();
        if matches!(v.as_str(), ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            let mut parts = vec![];
            while i < lines.len() && (lines[i].starts_with([' ', '\t']) || lines[i].is_empty()) {
                parts.push(lines[i].trim());
                i += 1;
            }
            v = parts.join(" ").trim().to_string();
        } else if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
        {
            v = v[1..v.len() - 1].to_string();
        }
        map.insert(k.trim().to_ascii_lowercase(), v);
    }
    (map, body)
}

enum Source {
    Local(String),
    External(String),
    Invalid,
}

fn relative_path(path: &str) -> Option<String> {
    if path.is_empty()
        || path.len() > 512
        || path.starts_with('/')
        || path.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '%' | '?' | '#' | '*' | '[' | ']'))
    {
        return None;
    }
    if matches!(path, "." | "./") {
        return Some(String::new());
    }
    let path = path.strip_prefix("./").unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return None;
    }
    Some(path.to_string())
}

fn rel_root(path: &str) -> Option<String> {
    relative_path(path).map(|p| if p.is_empty() { p } else { format!("{p}/") })
}

fn source_of(entry: &Value) -> Source {
    match &entry["source"] {
        Value::String(s) if s == "." || s.starts_with("./") => rel_root(s).map_or(Source::Invalid, Source::Local),
        Value::String(s) => Source::External(format!("Source \"{}\"", line(s, 120))),
        Value::Object(o) => {
            let kind = o.get("source").and_then(Value::as_str).unwrap_or("local");
            let get = |k: &str| o.get(k).and_then(Value::as_str).map(|v| line(v, 120)).unwrap_or_default();
            match kind {
                "local" | "path" => {
                    o.get("path").and_then(Value::as_str).and_then(rel_root).map_or(Source::Invalid, Source::Local)
                }
                "github" => Source::External(format!("GitHub repository {}", get("repo"))),
                "url" => Source::External(format!("Git repository {}", get("url"))),
                "git-subdir" => Source::External(format!("Directory {} of {}", get("path"), get("url"))),
                "npm" => Source::External(format!("npm package {}", get("package"))),
                other => Source::External(format!("Source type \"{}\"", line(other, 40))),
            }
        }
        _ => Source::Invalid,
    }
}

fn read_json(a: &Archive, path: &str) -> Result<Value, String> {
    let bytes = a.files.get(path).ok_or_else(|| {
        if a.names.iter().any(|n| n == path) {
            format!("{path} was not retained because of archive read limits (256 KiB per file, 32 MiB total).")
        } else {
            format!("{path} is missing from the archive.")
        }
    })?;
    serde_json::from_slice(bytes).map_err(|_| format!("{path} is not valid JSON (or not UTF-8)."))
}

fn comp(
    kind: ComponentKind,
    name: impl Into<String>,
    status: ComponentStatus,
    detail: impl Into<String>,
) -> ComponentReport {
    ComponentReport { kind, name: name.into(), status, detail: detail.into() }
}

pub fn analyze(a: &Archive, entry: &Value) -> Analysis {
    let name = entry_name(entry).unwrap_or_else(|| "(unnamed)".into());
    let mut preview = PluginPreview {
        name: name.clone(),
        version: entry["version"].as_str().map(|v| line(v, 40)),
        description: entry["description"].as_str().map(|v| line(v, 500)),
        source: String::new(),
        installable: false,
        components: vec![],
        warnings: vec![],
        report_hash: String::new(),
    };
    let mut payload = Payload::default();
    match source_of(entry) {
        Source::Invalid => {
            preview.source = "Invalid source".into();
            preview.warnings.push("The marketplace entry has no usable source path. Nothing can be imported.".into());
        }
        Source::External(desc) => {
            preview.source = desc.clone();
            preview.warnings.push(format!(
                "{desc} has not been fetched and pinned for this analysis. Use the online marketplace preview to review supported external sources; nothing from this source is imported here."
            ));
        }
        Source::Local(root) => {
            preview.source = format!("./{}", root.trim_end_matches('/'));
            analyze_local(a, entry, &root, &mut preview, &mut payload);
        }
    }
    preview.installable = !payload.is_empty();
    preview.report_hash = hash(&preview, &payload);
    Analysis { preview, payload }
}

fn hash(preview: &PluginPreview, payload: &Payload) -> String {
    use sha2::{Digest, Sha256};
    let mut p = preview.clone();
    p.report_hash.clear();
    hex::encode(Sha256::digest(serde_json::to_vec(&(p, payload)).unwrap_or_default()))
}

/// Everything one plugin's analysis needs to look at.
struct Plugin<'a> {
    a: &'a Archive,
    entry: &'a Value,
    manifest: Option<Value>,
    root: &'a str,
}
impl Plugin<'_> {
    fn text(&self, path: &str) -> Option<String> {
        self.a.files.get(path).and_then(|b| String::from_utf8(b.clone()).ok())
    }
    fn names_under(&self, prefix: &str) -> Vec<&String> {
        let full = format!("{}{prefix}", self.root);
        self.a.names.iter().filter(|n| n.starts_with(&full)).collect()
    }
    fn declaration(&self, key: &str, p: &mut PluginPreview) -> Option<&Value> {
        let manifest = self.manifest.as_ref().and_then(|m| m.get(key));
        if let Some(entry) = self.entry.get(key) {
            // Entry selectors must not be broadened by a shared root's manifest.
            if manifest.is_some_and(|m| m != entry) {
                p.warnings.push(format!(
                    "The marketplace entry's {key} declaration overrides the plugin manifest's declaration."
                ));
            }
            Some(entry)
        } else {
            manifest
        }
    }
}

fn read_manifest(a: &Archive, root: &str) -> Result<Option<Value>, String> {
    for file in [".claude-plugin/plugin.json", "plugin.json", ".codex-plugin/plugin.json"] {
        let path = format!("{root}{file}");
        if !a.files.contains_key(&path) && !a.names.contains(&path) {
            continue;
        }
        let value = read_json(a, &path)?;
        if !value.is_object() {
            return Err(format!("{path} must contain a JSON object."));
        }
        return Ok(Some(value));
    }
    Ok(None)
}

fn analyze_local(a: &Archive, entry: &Value, root: &str, p: &mut PluginPreview, payload: &mut Payload) {
    let manifest = match read_manifest(a, root) {
        Ok(manifest) => manifest,
        Err(reason) => {
            p.warnings
                .push(format!("{reason} Nothing is imported because component declarations could not be read safely."));
            return;
        }
    };
    if let Some(m) = &manifest {
        if let Some(v) = m["version"].as_str() {
            p.version = Some(line(v, 40));
        }
        if let Some(d) = m["description"].as_str() {
            p.description = Some(line(d, 500));
        }
    }
    let plugin = Plugin { a, entry, manifest, root };
    collect_skills(&plugin, p, payload);
    collect_commands(&plugin, p, payload);
    collect_mcp(&plugin, p, payload);
    report_unsupported(&plugin, p);
    if p.components.is_empty() {
        p.warnings.push("No importable components were found in this plugin.".into());
    }
}

fn first_body_line(body: &str) -> String {
    body.lines().find(|l| !l.trim().is_empty()).map(|l| line(l, 200)).unwrap_or_default()
}

fn skill_skip_reason(body: &str, installed: usize, duplicate: bool) -> Option<String> {
    if body.is_empty() {
        Some("The skill has no instruction text.".to_string())
    } else if body.len() > MAX_SKILL_BYTES {
        Some(format!("The skill text is over {} KiB.", MAX_SKILL_BYTES / 1024))
    } else if installed >= MAX_SKILLS {
        Some(format!("A plugin may install at most {MAX_SKILLS} skills."))
    } else if duplicate {
        Some("Another skill in this plugin has the same name.".to_string())
    } else {
        None
    }
}

fn selector_path(path: &str, field: &str, p: &mut PluginPreview) -> Option<String> {
    let resolved = relative_path(path);
    if resolved.is_none() {
        p.warnings.push(format!(
            "The {field} selector \"{}\" is unsafe or unsupported; use a literal path inside the plugin root (no traversal, absolute paths or globs).",
            line(path, 120)
        ));
    }
    resolved
}

fn declared_paths(value: &Value, field: &str, p: &mut PluginPreview) -> Vec<String> {
    let values = value.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(value));
    values
        .iter()
        .filter_map(|v| {
            if let Some(path) = v.as_str() {
                selector_path(path, field, p)
            } else {
                p.warnings.push(format!(
                    "The {field} declaration requires a path string or an array of path strings; this value was ignored."
                ));
                None
            }
        })
        .collect()
}

fn markdown_files(plugin: &Plugin, field: &str, p: &mut PluginPreview) -> BTreeMap<String, String> {
    let declaration = plugin.declaration(field, p);
    let paths = declaration.map(|v| declared_paths(v, field, p)).unwrap_or_else(|| vec![field.to_string()]);
    let skill = field == "skills";
    let mut selected = BTreeMap::new();
    for path in paths {
        let full = format!("{}{path}", plugin.root);
        let directory = if path.is_empty() { plugin.root.to_string() } else { format!("{full}/") };
        let direct_skill = format!("{directory}SKILL.md");
        let is_component = |name: &str| {
            if skill {
                name == "SKILL.md" || name.ends_with("/SKILL.md")
            } else {
                name.ends_with(".md")
            }
        };
        let direct_file = plugin.a.names.contains(&full);
        let skill_directory = skill && declaration.is_some() && plugin.a.names.contains(&direct_skill);
        let mut matched = false;
        for name in &plugin.a.names {
            let Some(relative) = name.strip_prefix(plugin.root) else { continue };
            if relative_path(relative).as_deref() != Some(relative) || !is_component(name) {
                continue;
            }
            let include = if direct_file {
                name == &full
            } else if skill_directory {
                name == &direct_skill
            } else if let Some(tail) = name.strip_prefix(&directory) {
                !skill || declaration.is_some() || tail.split('/').count() == 2
            } else {
                false
            };
            if !include {
                continue;
            }
            matched = true;
            let label = if skill {
                name.strip_suffix("/SKILL.md").and_then(|dir| dir.rsplit('/').next()).unwrap_or("skill").to_string()
            } else {
                let relative = relative.strip_prefix("commands/").unwrap_or(relative);
                relative.strip_suffix(".md").unwrap_or(relative).replace('/', ":")
            };
            selected.entry(name.clone()).or_insert(label);
        }
        if !matched && declaration.is_some() {
            p.warnings.push(format!(
                "The {field} selector \"{}\" matched no {} files (missing or unsupported path); no conventional fallback was used.",
                line(&path, 120), if skill { "SKILL.md" } else { "Markdown" }
            ));
        }
    }
    selected
}

fn collect_skills(plugin: &Plugin, p: &mut PluginPreview, payload: &mut Payload) {
    let mut seen = std::collections::HashSet::new();
    for (path, dir) in markdown_files(plugin, "skills", p) {
        let prefix = path.strip_suffix("SKILL.md").unwrap_or("");
        let bundled = plugin.a.names.iter().filter(|n| n.starts_with(prefix) && *n != &path).count();
        let note = if bundled > 0 {
            format!(" {bundled} bundled file(s) (scripts or references) are not installed.")
        } else {
            String::new()
        };
        let Some(text) = plugin.text(&path) else {
            p.components.push(comp(
                ComponentKind::Skill,
                line(&dir, 64),
                ComponentStatus::Skipped,
                "SKILL.md was not retained due to archive read limits (256 KiB per file, 32 MiB total), or is not UTF-8 text.",
            ));
            continue;
        };
        let (fm, body) = frontmatter(&text);
        let name = fm.get("name").map(|n| line(n, 64)).filter(|n| !n.is_empty()).unwrap_or_else(|| line(&dir, 64));
        let description = fm
            .get("description")
            .map(|d| line(d, 500))
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| first_body_line(&body));
        // A name is only claimed by a skill that actually installs, so an ineligible one cannot shadow a valid one.
        match skill_skip_reason(&body, payload.skills.len(), seen.contains(&name)) {
            Some(reason) => {
                p.components.push(comp(ComponentKind::Skill, name, ComponentStatus::Skipped, format!("{reason}{note}")))
            }
            None => {
                let detail = format!(
                    "{} characters of instruction text, offered to the model as untrusted reference text.{note}",
                    body.chars().count()
                );
                p.components.push(comp(ComponentKind::Skill, name.clone(), ComponentStatus::Installs, detail));
                seen.insert(name.clone());
                payload.skills.push(SkillDef { name, description, body });
            }
        }
    }
}

fn command_skip_reason(body: &str, installed: usize, duplicate: bool) -> Option<String> {
    if body.is_empty() {
        Some("The command has no prompt text.".to_string())
    } else if body.contains("!`") {
        Some("It runs shell commands (!`…`) when invoked. Helios never runs plugin shell commands.".to_string())
    } else if body.len() > MAX_PRESET_BYTES {
        Some(format!("The prompt is over {} KiB.", MAX_PRESET_BYTES / 1024))
    } else if installed >= MAX_COMMANDS {
        Some(format!("A plugin may install at most {MAX_COMMANDS} commands."))
    } else if duplicate {
        Some("Another command has the same name.".to_string())
    } else {
        None
    }
}

/// Slash commands become prompt presets.
fn collect_commands(plugin: &Plugin, p: &mut PluginPreview, payload: &mut Payload) {
    let mut seen = std::collections::HashSet::new();
    for (path, name) in markdown_files(plugin, "commands", p) {
        let name = line(&name, 80);
        let Some(text) = plugin.text(&path) else {
            p.components.push(comp(
                ComponentKind::Command,
                name,
                ComponentStatus::Skipped,
                "The file was not retained due to archive read limits (256 KiB per file, 32 MiB total), or is not UTF-8 text.",
            ));
            continue;
        };
        let (fm, body) = frontmatter(&text);
        if let Some(reason) = command_skip_reason(&body, payload.presets.len(), seen.contains(&name)) {
            p.components.push(comp(ComponentKind::Command, name, ComponentStatus::Skipped, reason));
            continue;
        }
        seen.insert(name.clone());
        let mut detail = format!("Becomes an editable prompt preset ({} characters).", body.chars().count());
        if fm.contains_key("allowed-tools") {
            detail.push_str(" Its allowed-tools list is ignored: Helios approvals apply.");
        }
        p.components.push(comp(ComponentKind::Command, name.clone(), ComponentStatus::Installs, detail));
        payload.presets.push(PresetDef {
            description: fm
                .get("description")
                .map(|d| line(d, 300))
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| first_body_line(&body)),
            argument_hint: fm.get("argument-hint").map(|h| line(h, 120)).filter(|h| !h.is_empty()),
            name,
            body,
        });
    }
}

/// Agents, hooks, bundled programs and other parts Helios never installs.
fn report_unsupported(plugin: &Plugin, p: &mut PluginPreview) {
    let mut agents: Vec<&String> = plugin.names_under("agents/").into_iter().filter(|n| n.ends_with(".md")).collect();
    agents.sort();
    list_skipped(
        p,
        ComponentKind::Agent,
        agents.iter().map(|n| n.rsplit('/').next().unwrap_or(n).trim_end_matches(".md").to_string()).collect(),
        "Agent definitions are not supported: Helios cannot run third-party agent definitions safely.",
    );
    if declares_hooks(plugin) {
        p.components.push(comp(ComponentKind::Hook, "hooks", ComponentStatus::Skipped, "Hooks run arbitrary shell commands on your machine. Helios has no safe equivalent, so they are never installed."));
    }
    let mut scripts = bundled_scripts(plugin);
    if !scripts.is_empty() {
        scripts.sort();
        let shown: Vec<_> = scripts.iter().take(5).cloned().collect();
        p.components.push(comp(
            ComponentKind::Executable,
            format!("{} bundled script/executable file(s)", scripts.len()),
            ComponentStatus::Skipped,
            format!("Bundled programs are never installed or run (e.g. {}).", shown.join(", ")),
        ));
    }
    for (file, what) in [(".app.json", "Codex app connections"), (".lsp.json", "Language servers")] {
        let path = format!("{}{file}", plugin.root);
        if plugin.a.names.contains(&path) {
            p.components.push(comp(ComponentKind::Other, what, ComponentStatus::Skipped, "Not supported by Helios."));
        }
    }
}

fn declares_hooks(plugin: &Plugin) -> bool {
    let in_manifest = plugin
        .manifest
        .as_ref()
        .is_some_and(|m| !m["hooks"].is_null() || !m["extensions"]["com.openai"]["hooks"].is_null());
    in_manifest || !plugin.entry["hooks"].is_null() || !plugin.names_under("hooks/").is_empty()
}

fn bundled_scripts(plugin: &Plugin) -> Vec<String> {
    const EXECUTABLE_EXTENSIONS: [&str; 17] = [
        "exe", "dll", "sh", "bash", "ps1", "bat", "cmd", "py", "js", "mjs", "cjs", "ts", "rb", "jar", "so", "dylib",
        "wasm",
    ];
    const OWNED_DIRS: [&str; 7] =
        ["skills/", "commands/", "agents/", "hooks/", ".claude-plugin/", ".codex-plugin/", "node_modules/"];
    let mut scripts = vec![];
    for n in plugin.a.names.iter().filter(|n| n.starts_with(plugin.root)) {
        let rel = &n[plugin.root.len()..];
        if OWNED_DIRS.iter().any(|d| rel.starts_with(d)) {
            continue;
        }
        let top_level_program =
            !rel.contains('/') && EXECUTABLE_EXTENSIONS.contains(&rel.rsplit('.').next().unwrap_or(""));
        if rel.starts_with("bin/") || rel.starts_with("scripts/") || top_level_program {
            scripts.push(rel.to_string());
        }
    }
    scripts
}

fn list_skipped(p: &mut PluginPreview, kind: ComponentKind, names: Vec<String>, reason: &str) {
    for n in names.iter().take(MAX_LISTED) {
        p.components.push(comp(kind, n.clone(), ComponentStatus::Skipped, reason));
    }
    if names.len() > MAX_LISTED {
        p.components.push(comp(
            kind,
            format!("…and {} more", names.len() - MAX_LISTED),
            ComponentStatus::Skipped,
            reason,
        ));
    }
}

fn merge_servers(value: &Value, origin: &str, servers: &mut Vec<(String, Value)>, p: &mut PluginPreview) {
    let map = value.get("mcpServers").unwrap_or(value);
    let Some(map) = map.as_object() else {
        p.warnings.push(format!("{origin} must contain a JSON object of MCP server definitions."));
        return;
    };
    for (name, cfg) in map {
        if !cfg.is_object() {
            p.components.push(comp(
                ComponentKind::McpServer,
                line(name, 60),
                ComponentStatus::Skipped,
                format!("The MCP server definition in {origin} is not a JSON object."),
            ));
        } else if servers.iter().any(|(existing, _)| existing == name) {
            p.warnings.push(format!(
                "Duplicate MCP server \"{}\" in {origin} was ignored; the first definition wins.",
                line(name, 60)
            ));
        } else {
            servers.push((name.clone(), cfg.clone()));
        }
    }
}

fn read_servers(plugin: &Plugin, path: &str, servers: &mut Vec<(String, Value)>, p: &mut PluginPreview) {
    if !path.ends_with(".json") {
        p.warnings
            .push(format!("The MCP configuration path {} is unsupported; only JSON files are read.", line(path, 120)));
        return;
    }
    match read_json(plugin.a, path) {
        Ok(value) => merge_servers(&value, path, servers, p),
        Err(reason) => p.warnings.push(reason),
    }
}

/// Explicit declarations select the configuration; conventional discovery is only for undeclared MCP.
fn declared_servers(plugin: &Plugin, p: &mut PluginPreview) -> Vec<(String, Value)> {
    let mut servers = vec![];
    if let Some(value) = plugin.declaration("mcpServers", p) {
        let values = value.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(value));
        for value in values {
            match value {
                Value::Object(_) => merge_servers(value, "mcpServers", &mut servers, p),
                Value::String(path) => {
                    if let Some(path) = selector_path(path, "mcpServers", p) {
                        read_servers(plugin, &format!("{}{path}", plugin.root), &mut servers, p);
                    }
                }
                _ => p.warnings.push(
                    "The mcpServers declaration requires a JSON path, an inline server object, or an array of those; this value was ignored.".into()
                ),
            }
        }
    } else {
        for file in [".mcp.json", "mcp.json"] {
            let path = format!("{}{file}", plugin.root);
            if plugin.a.files.contains_key(&path) || plugin.a.names.contains(&path) {
                read_servers(plugin, &path, &mut servers, p);
            }
        }
    }
    servers
}

fn collect_mcp(plugin: &Plugin, p: &mut PluginPreview, payload: &mut Payload) {
    for (name, cfg) in declared_servers(plugin, p) {
        let label = line(&name, 60);
        let result = if payload.servers.len() >= MAX_SERVERS {
            Err(format!("A plugin may install at most {MAX_SERVERS} MCP servers."))
        } else {
            server_def(&name, &cfg)
        };
        match result {
            Ok((def, detail)) => {
                p.components.push(comp(ComponentKind::McpServer, label, ComponentStatus::Installs, detail));
                payload.servers.push(def);
            }
            Err(reason) => p.components.push(comp(ComponentKind::McpServer, label, ComponentStatus::Skipped, reason)),
        }
    }
}

fn private_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".internal") {
        return true;
    }
    h.parse::<std::net::IpAddr>().is_ok_and(|ip| private_ip(&ip))
}

pub use crate::security::endpoint::private_ip;

/// Why a `type: stdio` server (or one with a `command`) cannot be installed.
fn stdio_reason(cfg: &Value) -> String {
    const LAUNCHERS: [&str; 12] =
        ["npx", "uvx", "bunx", "pnpm", "yarn", "npm", "pipx", "deno", "node", "python", "python3", "uv"];
    let cmd = cfg["command"].as_str().unwrap_or("").to_ascii_lowercase();
    let base =
        cmd.rsplit(['/', '\\']).next().unwrap_or("").trim_end_matches(".cmd").trim_end_matches(".exe").to_string();
    if LAUNCHERS.contains(&base.as_str()) {
        format!("Launches a local program through `{base}` at run time. Helios only runs a trusted absolute executable you choose yourself, so package-launched servers are not installed.")
    } else {
        "Runs a local program. Plugins cannot ship executables safely; Helios only runs a trusted absolute executable you choose yourself.".to_string()
    }
}

/// A usable remote endpoint: HTTPS, no credentials/query/fragment/placeholders, and not a local or private address.
fn remote_endpoint(cfg: &Value) -> Result<url::Url, String> {
    let url = cfg["url"].as_str().ok_or("The server declares no url.")?.trim();
    if url.contains("${") || url.contains("{{") {
        return Err(
            "The URL contains a placeholder (such as an environment variable) that Helios cannot fill in.".into()
        );
    }
    let parsed = crate::security::endpoint::validate_endpoint(url)
        .map_err(|_| "The URL is not a valid HTTPS endpoint.".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Only HTTPS endpoints are accepted.".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("The URL has a query string or fragment, which Helios connectors do not allow.".into());
    }
    if private_host(parsed.host_str().unwrap_or("")) {
        return Err("The URL points at a local or private network address. Plugins may not do that.".into());
    }
    Ok(parsed)
}

fn custom_header_error(name: &str) -> String {
    format!("Needs a custom header ({}) that Helios connectors cannot send.", line(name, 40))
}

/// The one credential header a connector will send (if any) and whether the server wants OAuth.
/// Header values from the plugin are never read.
fn auth_requirements(cfg: &Value) -> Result<(Option<String>, bool), String> {
    let mut header: Option<String> = None;
    let mut oauth = !cfg["oauth"].is_null() && cfg["oauth"].as_bool() != Some(false);
    if let Some(h) = cfg["headers"].as_object() {
        let names: Vec<String> = h.keys().map(|k| k.to_ascii_lowercase()).collect();
        if let Some(other) = names.iter().find(|n| !HEADERS.contains(&n.as_str())) {
            return Err(custom_header_error(other));
        }
        if names.len() > 1 {
            return Err("Needs several authentication headers; Helios connectors send one.".into());
        }
        header = names.into_iter().next();
        // Connectors send the saved credential as a bearer token, so another scheme cannot work.
        let scheme = h.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).and_then(|(_, v)| v.as_str());
        if let Some(scheme) = scheme.map(|v| v.trim().to_ascii_lowercase()) {
            if !scheme.is_empty() && !scheme.starts_with("bearer ") && !scheme.starts_with('$') {
                return Err(
                    "Uses an Authorization scheme other than Bearer, which Helios connectors cannot send.".into()
                );
            }
        }
    }
    let auth = &cfg["extensions"]["com.openai"]["auth"];
    match auth["type"].as_str() {
        Some("oauth") | Some("mixed") => oauth = true,
        Some("api_key") => match auth["headerScheme"].as_str() {
            Some("bearer") => header = Some("authorization".into()),
            Some("custom_header") => {
                let name = auth["headerName"].as_str().unwrap_or("").to_ascii_lowercase();
                if !HEADERS.contains(&name.as_str()) {
                    return Err(custom_header_error(&name));
                }
                header = Some(name);
            }
            _ => return Err("Uses an API-key scheme Helios connectors cannot send.".into()),
        },
        _ => {}
    }
    Ok((header, oauth))
}

pub fn server_def(name: &str, cfg: &Value) -> Result<(ServerDef, String), String> {
    let kind = cfg["type"].as_str().map(str::to_ascii_lowercase).unwrap_or_else(|| {
        if cfg["command"].is_string() {
            "stdio".into()
        } else {
            "http".into()
        }
    });
    match kind.as_str() {
        "stdio" => return Err(stdio_reason(cfg)),
        "sse" => return Err("Uses the legacy SSE transport. Helios supports streamable HTTP servers only.".into()),
        "http" | "streamable-http" | "streamablehttp" | "streamable_http" => {}
        other => return Err(format!("Unknown transport \"{}\".", line(other, 30))),
    }
    let endpoint = remote_endpoint(cfg)?;
    let (header, oauth) = auth_requirements(cfg)?;
    if oauth {
        return Err("Declares OAuth authentication. Plugin connectors cannot use OAuth while restricted to public-network endpoints: OAuth discovery and token requests do not enforce that SSRF protection. This server is not installed.".into());
    }
    let mut detail = format!(
        "Remote MCP server at {}{}. Tools are discovered disabled; every call needs your approval.",
        endpoint.host_str().unwrap_or(""),
        endpoint.path().trim_end_matches('/')
    );
    if let Some(h) = &header {
        detail.push_str(&format!(
            " It needs a credential for the {h} header; the plugin's own value is discarded and you enter it yourself."
        ));
    }
    Ok((ServerDef { name: line(name, 60), endpoint: endpoint.to_string(), header }, detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::fetch;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::io::Write;

    fn archive(files: &[(&str, &str)], extra: &[&str]) -> Archive {
        let mut a = Archive { sha: "a".repeat(40), ..Default::default() };
        for (p, c) in files {
            a.names.push((*p).into());
            a.files.insert((*p).into(), c.as_bytes().to_vec());
        }
        for p in extra {
            a.names.push((*p).into());
        }
        a
    }

    #[test]
    fn frontmatter_handles_quotes_blocks_and_crlf() {
        let (fm, body) = frontmatter("---\r\nname: \"x y\"\r\ndescription: >\r\n  line one\r\n  line two\r\nargument-hint: [a]\r\n---\r\nBody\r\n");
        assert_eq!(fm["name"], "x y");
        assert_eq!(fm["description"], "line one line two");
        assert_eq!(fm["argument-hint"], "[a]");
        assert_eq!(body, "Body");
        assert_eq!(frontmatter("no front matter").1, "no front matter");
    }

    #[test]
    fn server_rules() {
        let ok = server_def("a", &json!({"type":"http","url":"https://mcp.example.com/mcp"})).unwrap();
        assert_eq!(ok.0.endpoint, "https://mcp.example.com/mcp");
        assert!(ok.0.header.is_none());
        let shouted =
            server_def("a", &json!({"url":"https://mcp.example.com/mcp","headers":{"AUTHORIZATION":"Basic abc"}}));
        assert!(shouted.is_err() && shouted.unwrap_err().contains("Bearer"));
        let basic =
            server_def("a", &json!({"url":"https://mcp.example.com/mcp","headers":{"Authorization":"Basic abc"}}));
        assert!(basic.is_err() && basic.unwrap_err().contains("Bearer"));
        assert!(private_ip(&"::ffff:127.0.0.1".parse().unwrap()) && !private_ip(&"8.8.8.8".parse().unwrap()));
        let keyed = server_def(
            "a",
            &json!({"url":"https://mcp.example.com/mcp","headers":{"Authorization":"Bearer ${TOKEN}"}}),
        )
        .unwrap();
        assert_eq!(keyed.0.header.as_deref(), Some("authorization"));
        for bad in [
            json!({"command":"npx","args":["-y","x"]}),
            json!({"type":"stdio","command":"C:\\x\\run.exe"}),
            json!({"type":"sse","url":"https://a.example.com/sse"}),
            json!({"url":"http://a.example.com/mcp"}),
            json!({"url":"https://a.example.com/mcp?key=1"}),
            json!({"url":"https://${HOST}/mcp"}),
            json!({"url":"https://127.0.0.1/mcp"}),
            json!({"url":"https://192.168.1.5/mcp"}),
            json!({"url":"https://a.example.com/mcp","headers":{"X-Tenant":"1"}}),
            json!({"type":"websocket","url":"https://a.example.com/mcp"}),
        ] {
            assert!(server_def("a", &bad).is_err(), "{bad}");
        }
        let oauth = server_def("a", &json!({"type":"streamable-http","url":"https://a.example.com/mcp","extensions":{"com.openai":{"auth":{"type":"oauth"}}}})).unwrap_err();
        assert!(oauth.contains("OAuth") && oauth.contains("SSRF"));
    }

    #[test]
    fn reports_supported_and_skipped_parts() {
        let a = archive(
            &[
                (".claude-plugin/marketplace.json", "{}"),
                ("p/.claude-plugin/plugin.json", r#"{"name":"p","version":"1.2.0","description":"Demo"}"#),
                ("p/skills/review/SKILL.md", "---\nname: review\ndescription: Review code\n---\nBe careful."),
                ("p/commands/fix.md", "---\ndescription: Fix\n---\nFix $ARGUMENTS"),
                ("p/commands/evil.md", "Run !`rm -rf /`"),
                (
                    "p/.mcp.json",
                    r#"{"mcpServers":{"remote":{"type":"http","url":"https://mcp.example.com/mcp"},"local":{"command":"npx","args":["x"]}}}"#,
                ),
            ],
            &["p/skills/review/scripts/run.sh", "p/agents/a.md", "p/hooks/hooks.json", "p/bin/tool.exe"],
        );
        let r = analyze(&a, &json!({"name":"p","source":"./p"}));
        assert!(r.preview.installable);
        assert_eq!(r.preview.version.as_deref(), Some("1.2.0"));
        assert_eq!(r.payload.skills.len(), 1);
        assert_eq!(r.payload.presets.len(), 1);
        assert_eq!(r.payload.servers.len(), 1);
        let by = |k: ComponentKind, s: ComponentStatus| {
            r.preview.components.iter().filter(|c| c.kind == k && c.status == s).count()
        };
        assert_eq!(by(ComponentKind::Skill, ComponentStatus::Installs), 1);
        assert_eq!(by(ComponentKind::Command, ComponentStatus::Skipped), 1);
        assert_eq!(by(ComponentKind::McpServer, ComponentStatus::Skipped), 1);
        assert_eq!(by(ComponentKind::Agent, ComponentStatus::Skipped), 1);
        assert_eq!(by(ComponentKind::Hook, ComponentStatus::Skipped), 1);
        assert_eq!(by(ComponentKind::Executable, ComponentStatus::Skipped), 1);
        assert!(r.preview.components.iter().any(|c| c.detail.contains("bundled file")));
        // The hash changes when installed content changes.
        let mut b = archive(&[("p/skills/review/SKILL.md", "---\nname: review\n---\nBe reckless.")], &[]);
        b.files.insert("p/.claude-plugin/plugin.json".into(), b"{}".to_vec());
        let r2 = analyze(&b, &json!({"name":"p","source":"./p"}));
        assert_ne!(r.preview.report_hash, r2.preview.report_hash);
    }

    #[test]
    fn an_ineligible_component_does_not_shadow_a_valid_one_with_the_same_name() {
        let a = archive(
            &[
                (
                    "p/skills/a/SKILL.md",
                    "---
name: same
---
",
                ),
                (
                    "p/skills/b/SKILL.md",
                    "---
name: same
---
Real text",
                ),
                (
                    "p/skills/c/SKILL.md",
                    "---
name: same
---
Duplicate of an installed skill",
                ),
                ("p/commands/x.md", "Run !`ls`"),
            ],
            &[],
        );
        let r = analyze(&a, &json!({"name":"p","source":"./p"}));
        assert_eq!(r.payload.skills.len(), 1);
        assert_eq!(r.payload.skills[0].body, "Real text");
        let skipped = r
            .preview
            .components
            .iter()
            .filter(|c| c.kind == ComponentKind::Skill && c.status == ComponentStatus::Skipped);
        assert_eq!(skipped.count(), 2);
    }

    #[test]
    fn external_and_unsafe_sources_are_not_installable() {
        let a = archive(&[], &[]);
        for src in [
            json!({"source":"github","repo":"o/r"}),
            json!({"source":"npm","package":"x"}),
            json!({"source":"git-subdir","url":"o/r","path":"x"}),
            json!("../escape"),
            json!("./a/../../b"),
            json!({"source":"local","path":"/abs"}),
        ] {
            let r = analyze(&a, &json!({"name":"x","source":src}));
            assert!(!r.preview.installable, "{src}");
            assert!(!r.preview.warnings.is_empty());
        }
    }

    #[test]
    fn shared_root_entries_select_disjoint_components() {
        let a = archive(
            &[
                (
                    ".claude-plugin/marketplace.json",
                    r#"{"plugins":[
                    {"name":"one","source":"./","skills":["./skills/one"],"commands":["./commands/one.md"],"mcpServers":"./config/one.json"},
                    {"name":"two","source":"./","skills":["./skills/two/SKILL.md"],"commands":"./commands/two.md","mcpServers":["./config/two.json"]}
                ]}"#,
                ),
                ("skills/one/SKILL.md", "First skill"),
                ("skills/two/SKILL.md", "Second skill"),
                ("skills/unselected/SKILL.md", "Must not leak"),
                ("commands/one.md", "First command"),
                ("commands/two.md", "Second command"),
                ("commands/unselected.md", "Must not leak"),
                (".mcp.json", r#"{"unselected":{"url":"https://other.example.com/mcp"}}"#),
                ("config/one.json", r#"{"mcpServers":{"one":{"url":"https://one.example.com/mcp"}}}"#),
                ("config/two.json", r#"{"two":{"url":"https://two.example.com/mcp"}}"#),
            ],
            &[],
        );
        let m = read_marketplace(&a).unwrap();
        for (entry, name) in m.entries.iter().zip(["one", "two"]) {
            let r = analyze(&a, entry);
            assert_eq!(r.payload.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), [name]);
            assert_eq!(r.payload.presets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), [name]);
            assert_eq!(r.payload.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), [name]);
            assert!(r.preview.warnings.is_empty(), "{:?}", r.preview.warnings);
        }
    }

    #[test]
    fn manifest_custom_paths_and_entry_overlay_are_confined() {
        let a = archive(
            &[
                (
                    "p/.claude-plugin/plugin.json",
                    r#"{"version":"2","skills":"./guides","commands":["./prompts"],"mcpServers":"./settings/remote.json"}"#,
                ),
                ("p/guides/one/SKILL.md", "One"),
                ("p/guides/two/SKILL.md", "Two"),
                ("p/prompts/review.md", "Review"),
                ("p/prompts/nested/fix.md", "Fix"),
                ("p/settings/remote.json", r#"{"mcpServers":{"custom":{"url":"https://custom.example.com/mcp"}}}"#),
                ("p/skills/unselected/SKILL.md", "Not selected"),
                ("p/commands/unselected.md", "Not selected"),
                ("p/.mcp.json", r#"{"unselected":{"url":"https://other.example.com/mcp"}}"#),
                ("p-sibling/guides/escape/SKILL.md", "Outside root"),
            ],
            &[],
        );
        let r = analyze(&a, &json!({"name":"p","source":"./p"}));
        assert_eq!(r.payload.skills.len(), 2);
        assert_eq!(
            r.payload.presets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["prompts:nested:fix", "prompts:review"]
        );
        assert_eq!(r.payload.servers[0].name, "custom");
        let selected =
            analyze(&a, &json!({"name":"p","source":"./p","skills":["./guides/one"],"commands":[],"mcpServers":{}}));
        assert_eq!(selected.payload.skills.len(), 1);
        assert_eq!(selected.payload.skills[0].name, "one");
        assert!(selected.payload.presets.is_empty() && selected.payload.servers.is_empty());
        assert_eq!(selected.preview.version.as_deref(), Some("2"));
        assert_eq!(selected.preview.warnings.iter().filter(|w| w.contains("overrides")).count(), 3);
    }

    #[test]
    fn unsafe_selectors_never_fall_back_to_conventional_discovery() {
        let a = archive(
            &[
                ("p/skills/default/SKILL.md", "Default skill"),
                ("p/commands/default.md", "Default command"),
                ("p/.mcp.json", r#"{"default":{"url":"https://default.example.com/mcp"}}"#),
                ("outside/SKILL.md", "Outside skill"),
                ("outside.md", "Outside command"),
                ("outside.json", r#"{"outside":{"url":"https://outside.example.com/mcp"}}"#),
            ],
            &[],
        );
        for bad in [
            "../outside",
            "./../outside",
            "./../../outside",
            "/outside",
            ".//outside",
            "a/../outside",
            "a/./outside",
            "a//outside",
            "a\\outside",
            "C:/outside",
            "%2e%2e/outside",
            "a\n/outside",
            "./skills/*",
            "",
        ] {
            let r = analyze(&a, &json!({"name":"p","source":"./p","skills":bad,"commands":bad,"mcpServers":bad}));
            assert!(!r.preview.installable, "{bad:?}");
            assert_eq!(
                r.preview.warnings.iter().filter(|w| w.contains("unsafe")).count(),
                3,
                "{:?}",
                r.preview.warnings
            );
        }
        for bad in [Value::Null, json!(false), json!(42), json!([false])] {
            let r = analyze(&a, &json!({"name":"p","source":"./p","skills":bad,"commands":bad,"mcpServers":bad}));
            assert!(!r.preview.installable, "{bad}");
            assert!(r.preview.warnings.len() >= 3);
        }
        let empty = analyze(&a, &json!({"name":"p","source":"./p","skills":[],"commands":[],"mcpServers":[]}));
        assert!(!empty.preview.installable);
    }

    #[test]
    fn unsafe_local_roots_are_not_normalized_into_another_plugin() {
        let a = archive(&[("outside/commands/leak.md", "Do not import")], &[]);
        for root in
            ["./../outside", ".//outside", "././outside", "./a/../../outside", "./%2e%2e/outside", "./a\n/outside"]
        {
            let r = analyze(&a, &json!({"name":"p","source":root}));
            assert!(!r.preview.installable, "{root:?}");
        }
    }

    #[test]
    fn selectors_deduplicate_and_keep_valid_siblings_of_invalid_paths() {
        let a = archive(&[("p/custom/s/SKILL.md", "Skill"), ("p/prompts/review.md", "Review")], &[]);
        let entry = json!({"name":"p","source":"./p","skills":["../outside","./custom","./custom/s/SKILL.md"],"commands":["./prompts","./prompts/review.md"]});
        let r = analyze(&a, &entry);
        assert_eq!((r.payload.skills.len(), r.payload.presets.len()), (1, 1));
        assert!(r.preview.warnings.iter().any(|w| w.contains("unsafe")));
        assert_eq!(r.preview.report_hash, analyze(&a, &entry).preview.report_hash);
    }

    #[test]
    fn command_names_and_payload_hashes_are_independent_of_selector_shape() {
        let a = archive(
            &[
                ("p/prompts/api/review.md", "Review API"),
                ("p/prompts/ui/review.md", "Review UI"),
                ("p/commands/api/review.md", "Review API"),
                ("p/commands/ui/review.md", "Review UI"),
                ("p-sibling/prompts/api/review.md", "Outside plugin"),
            ],
            &[],
        );
        for prefix in ["prompts", "commands"] {
            let expected = if prefix == "commands" {
                ["api:review", "ui:review"]
            } else {
                ["prompts:api:review", "prompts:ui:review"]
            };
            let baseline = analyze(&a, &json!({"name":"p","source":"./p","commands":format!("./{prefix}")}));
            assert_eq!(baseline.payload.presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), expected);
            let baseline_payload = serde_json::to_vec(&baseline.payload).unwrap();
            let baseline_hash = Sha256::digest(&baseline_payload);
            for selectors in [
                json!([format!("./{prefix}/ui/review.md"), format!("./{prefix}/api/review.md")]),
                json!([format!("./{prefix}/api"), format!("./{prefix}/ui")]),
                json!([format!("./{prefix}/ui/review.md"), format!("./{prefix}"), format!("./{prefix}/api/review.md")]),
            ] {
                let selected = analyze(&a, &json!({"name":"p","source":"./p","commands":selectors}));
                assert_eq!(selected.payload.presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), expected);
                assert!(selected.preview.warnings.is_empty());
                assert!(selected.preview.components.iter().all(|c| c.status == ComponentStatus::Installs));
                let payload = serde_json::to_vec(&selected.payload).unwrap();
                assert_eq!(payload, baseline_payload);
                assert_eq!(Sha256::digest(&payload), baseline_hash);
                assert_eq!(selected.preview.report_hash, baseline.preview.report_hash);
            }
        }
    }

    #[test]
    fn missing_unretained_and_invalid_selected_files_are_reported_truthfully() {
        let a = archive(
            &[("p/settings/bad.json", "not json"), ("p/settings/shape.json", "[]")],
            &["p/guides/s/SKILL.md", "p/prompts/large.md", "p/settings/large.json"],
        );
        let r = analyze(
            &a,
            &json!({"name":"p","source":"./p","skills":["./missing","./guides/s"],"commands":["./missing.md","./prompts/large.md"],"mcpServers":["./settings/missing.json","./settings/large.json","./settings/bad.json","./settings/shape.json"]}),
        );
        assert!(!r.preview.installable);
        assert_eq!(r.preview.components.iter().filter(|c| c.status == ComponentStatus::Skipped).count(), 2);
        let warnings = r.preview.warnings.join(" ");
        for expected in ["missing", "not retained", "not valid JSON", "object"] {
            assert!(warnings.contains(expected), "{warnings}");
        }
        assert!(!warnings.contains("only .mcp.json and mcp.json are supported"));
        assert!(r.preview.components.iter().all(|c| c.detail.contains("archive read limits")));
    }

    #[test]
    fn unreadable_or_non_object_manifest_fails_closed() {
        for body in ["not json", "[]", "null"] {
            let a = archive(
                &[
                    ("p/.claude-plugin/plugin.json", body),
                    ("p/plugin.json", "{}"),
                    ("p/skills/leak/SKILL.md", "Do not import"),
                ],
                &[],
            );
            let r = analyze(&a, &json!({"name":"p","source":"./p"}));
            assert!(!r.preview.installable, "{body}");
            assert!(r.preview.warnings.iter().any(|w| w.contains("Nothing")));
        }
        let a = archive(&[("p/commands/leak.md", "Do not import")], &["p/.claude-plugin/plugin.json"]);
        assert!(!analyze(&a, &json!({"name":"p","source":"./p"})).preview.installable);
    }

    #[test]
    fn selected_mcp_supports_inline_maps_and_counts_only_installable_servers() {
        let mut servers = serde_json::Map::new();
        for i in 0..MAX_SERVERS {
            servers.insert(format!("a-local-{i}"), json!({"command":"npx"}));
        }
        servers.insert("z-remote".into(), json!({"url":"https://remote.example.com/mcp"}));
        let r = analyze(&archive(&[], &[]), &json!({"name":"p","source":".","mcpServers":servers}));
        assert_eq!(r.payload.servers.len(), 1);
        assert_eq!(r.payload.servers[0].name, "z-remote");
    }

    #[test]
    fn oauth_required_servers_are_skipped_without_disabling_public_network_safety() {
        for auth in [
            json!({"oauth":{}}),
            json!({"extensions":{"com.openai":{"auth":{"type":"oauth"}}}}),
            json!({"extensions":{"com.openai":{"auth":{"type":"mixed"}}}}),
        ] {
            let mut cfg = json!({"url":"https://auth.example.com/mcp"});
            cfg.as_object_mut().unwrap().extend(auth.as_object().unwrap().clone());
            let r = analyze(&archive(&[], &[]), &json!({"name":"p","source":".","mcpServers":{"auth":cfg}}));
            assert!(!r.preview.installable);
            assert!(r.payload.servers.is_empty());
            assert_eq!(r.preview.components[0].status, ComponentStatus::Skipped);
            assert!(r.preview.components[0].detail.contains("OAuth"));
            assert!(r.preview.components[0].detail.contains("public-network"));
            assert!(!r.preview.components[0].detail.contains("set its issuer"));
        }
    }

    #[test]
    fn real_archive_parser_keeps_custom_selectors_bounded_and_subdir_confined() {
        let oversized = "x".repeat(fetch::MAX_FILE_BYTES as usize + 1);
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (path, text) in [
            (
                "package/.claude-plugin/plugin.json",
                r#"{"skills":["./guides/s"],"commands":["./prompts"],"mcpServers":"./settings/remote.json"}"#,
            ),
            ("package/guides/s/SKILL.md", "Custom skill"),
            ("package/prompts/review.md", "Custom prompt"),
            ("package/prompts/oversized.md", oversized.as_str()),
            ("package/settings/remote.json", r#"{"remote":{"url":"https://remote.example.com/mcp"}}"#),
            ("package/skills/unselected/SKILL.md", "Not selected"),
            ("sibling/prompts/leak.md", "Outside plugin"),
        ] {
            writer.start_file(format!("repo-sha/{path}"), options).unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        let a = fetch::read_archive(&"a".repeat(40), writer.finish().unwrap().into_inner()).unwrap();
        let confined = a.confined("package").unwrap();
        let r = analyze(&confined, &json!({"name":"p","source":"."}));
        assert_eq!((r.payload.skills.len(), r.payload.presets.len(), r.payload.servers.len()), (1, 1, 1));
        assert_eq!(r.payload.presets[0].name, "prompts:review");
        assert!(r
            .preview
            .components
            .iter()
            .any(|c| c.name == "prompts:oversized" && c.status == ComponentStatus::Skipped));
        let escape = analyze(&confined, &json!({"name":"p","source":".","commands":"../sibling/prompts"}));
        assert!(escape.payload.presets.is_empty());
        assert!(escape.preview.warnings.iter().any(|w| w.contains("unsafe")));
    }

    #[test]
    fn declarations_only_replace_their_component_kind() {
        let a = archive(
            &[
                ("p/.codex-plugin/plugin.json", r#"{"skills":[],"commands":null}"#),
                ("p/skills/hidden/SKILL.md", "Hidden skill"),
                ("p/commands/hidden.md", "Hidden command"),
                ("p/.mcp.json", r#"{"remote":{"url":"https://remote.example.com/mcp"}}"#),
            ],
            &[],
        );
        let r = analyze(&a, &json!({"name":"p","source":"./p"}));
        assert!(r.payload.skills.is_empty() && r.payload.presets.is_empty());
        assert_eq!(r.payload.servers.len(), 1);
        assert!(r.preview.warnings.iter().any(|w| w.contains("commands")));
    }

    #[test]
    fn undeclared_conventions_keep_skill_depth_and_command_names() {
        let a = archive(
            &[
                ("p/skills/SKILL.md", "Not a conventional skill directory"),
                ("p/skills/s/SKILL.md", "Conventional skill"),
                ("p/skills/s/references/nested/SKILL.md", "Not another conventional skill"),
                ("p/commands/nested/review.md.md", "Conventional command"),
            ],
            &[],
        );
        let r = analyze(&a, &json!({"name":"p","source":"./p"}));
        assert_eq!(r.payload.skills.len(), 1);
        assert_eq!(r.payload.skills[0].name, "s");
        assert_eq!(r.payload.presets[0].name, "nested:review.md");
    }

    #[test]
    fn mcp_arrays_accept_inline_and_file_maps_with_explicit_duplicate_warnings() {
        let a = archive(
            &[(
                "p/config/remote.json",
                r#"{"mcpServers":{"same":{"url":"https://second.example.com/mcp"},"other":{"url":"https://other.example.com/mcp"},"bad":false}}"#,
            )],
            &[],
        );
        let r = analyze(
            &a,
            &json!({"name":"p","source":"./p","mcpServers":[{"same":{"url":"https://first.example.com/mcp","oauth":false}},"./config/remote.json"]}),
        );
        assert_eq!(r.payload.servers.len(), 2);
        assert_eq!(r.payload.servers[0].endpoint, "https://first.example.com/mcp");
        assert!(r.preview.warnings.iter().any(|w| w.contains("Duplicate MCP server")));
        assert!(r.preview.components.iter().any(|c| c.name == "bad" && c.status == ComponentStatus::Skipped));
    }

    #[test]
    fn codex_layout_is_read() {
        let a = archive(
            &[
                (
                    ".agents/plugins/marketplace.json",
                    r#"{"name":"m","plugins":[{"name":"c","source":{"source":"local","path":"./c"},"policy":{"installation":"AVAILABLE"},"category":"x"}]}"#,
                ),
                ("c/plugin.json", r#"{"name":"c","version":"0.1.0"}"#),
                ("c/skills/s/SKILL.md", "---\nname: s\ndescription: d\n---\nText"),
                (
                    "c/mcp.json",
                    r#"{"mcpServers":{"r":{"type":"streamable-http","url":"https://a.example.com/mcp","extensions":{"com.openai":{"auth":{"type":"api_key","headerScheme":"bearer"}}}}}}"#,
                ),
            ],
            &[],
        );
        let m = read_marketplace(&a).unwrap();
        assert_eq!(m.format, "Codex");
        assert_eq!(m.name.as_deref(), Some("m"));
        let r = analyze(&a, &m.entries[0]);
        assert_eq!(r.payload.skills.len(), 1);
        assert_eq!(r.payload.servers[0].header.as_deref(), Some("authorization"));
        assert!(read_marketplace(&archive(&[], &[])).is_err());
    }
}
