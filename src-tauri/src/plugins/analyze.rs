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

fn rel_root(path: &str) -> Option<String> {
    let p = path.trim().trim_start_matches("./").trim_end_matches('/');
    if p == "." || p.is_empty() {
        return Some(String::new());
    }
    if p.starts_with('/') || p.contains("..") || p.contains('\\') || p.contains(':') {
        return None;
    }
    Some(format!("{p}/"))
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

fn first_text(a: &Archive, paths: &[String]) -> Option<(String, String)> {
    paths.iter().find_map(|p| a.files.get(p).and_then(|b| String::from_utf8(b.clone()).ok()).map(|t| (p.clone(), t)))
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
                "{desc} lives outside this marketplace repository. Version 1 only imports plugins stored inside the marketplace repository, so nothing from this plugin can be installed."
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
}

fn read_manifest(a: &Archive, root: &str, p: &mut PluginPreview) -> Option<Value> {
    let paths: Vec<String> = [".claude-plugin/plugin.json", "plugin.json", ".codex-plugin/plugin.json"]
        .iter()
        .map(|m| format!("{root}{m}"))
        .collect();
    let (path, text) = first_text(a, &paths)?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(_) => {
            p.warnings.push(format!("{path} is not valid JSON; the marketplace entry's metadata is used instead."));
            None
        }
    }
}

fn analyze_local(a: &Archive, entry: &Value, root: &str, p: &mut PluginPreview, payload: &mut Payload) {
    let manifest = read_manifest(a, root, p);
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

fn collect_skills(plugin: &Plugin, p: &mut PluginPreview, payload: &mut Payload) {
    let skills_dir = format!("{}skills/", plugin.root);
    let mut files_per_dir: BTreeMap<String, usize> = BTreeMap::new();
    let mut with_skill_file: Vec<String> = vec![];
    for n in plugin.a.names.iter().filter(|n| n.starts_with(&skills_dir)) {
        let Some((dir, file)) = n[skills_dir.len()..].split_once('/') else { continue };
        if file == "SKILL.md" {
            with_skill_file.push(dir.to_string());
        }
        *files_per_dir.entry(dir.to_string()).or_default() += 1;
    }
    with_skill_file.sort();
    let mut seen = std::collections::HashSet::new();
    for dir in &with_skill_file {
        let bundled = files_per_dir.get(dir).copied().unwrap_or(1).saturating_sub(1);
        let note = if bundled > 0 {
            format!(" {bundled} bundled file(s) (scripts or references) are not installed.")
        } else {
            String::new()
        };
        let Some(text) = plugin.text(&format!("{skills_dir}{dir}/SKILL.md")) else {
            p.components.push(comp(
                ComponentKind::Skill,
                dir.clone(),
                ComponentStatus::Skipped,
                "SKILL.md is missing, too large (over 256 KiB) or not UTF-8 text.",
            ));
            continue;
        };
        let (fm, body) = frontmatter(&text);
        let name = fm.get("name").map(|n| line(n, 64)).filter(|n| !n.is_empty()).unwrap_or_else(|| line(dir, 64));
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
    let commands_dir = format!("{}commands/", plugin.root);
    let mut commands: Vec<&String> =
        plugin.names_under("commands/").into_iter().filter(|n| n.ends_with(".md")).collect();
    commands.sort();
    let mut seen = std::collections::HashSet::new();
    for path in commands {
        let name = line(&path[commands_dir.len()..path.len() - 3].replace('/', ":"), 80);
        let Some(text) = plugin.text(path) else {
            p.components.push(comp(
                ComponentKind::Command,
                name,
                ComponentStatus::Skipped,
                "The file is too large (over 256 KiB) or not UTF-8 text.",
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

/// Server definitions from `.mcp.json`, `mcp.json`, and inline `mcpServers` (first definition of a name wins).
fn declared_servers(plugin: &Plugin, p: &mut PluginPreview) -> Vec<(String, Value)> {
    let mut servers: Vec<(String, Value)> = vec![];
    let mut collect = |v: &Value| {
        for (n, c) in server_map(v) {
            if !servers.iter().any(|(e, _)| *e == n) {
                servers.push((n, c));
            }
        }
    };
    for f in [".mcp.json", "mcp.json"] {
        if let Some(b) = plugin.a.files.get(&format!("{}{f}", plugin.root)) {
            match serde_json::from_slice::<Value>(b) {
                Ok(v) => collect(&v),
                Err(_) => p.warnings.push(format!("{f} is not valid JSON.")),
            }
        }
    }
    for holder in [plugin.manifest.as_ref(), Some(plugin.entry)].into_iter().flatten() {
        match &holder["mcpServers"] {
            Value::Object(_) => collect(&holder["mcpServers"]),
            Value::String(path) => {
                let file = format!("{}{}", plugin.root, path.trim_start_matches("./"));
                match plugin.a.files.get(&file).and_then(|b| serde_json::from_slice::<Value>(b).ok()) {
                    Some(v) => collect(&v),
                    None => p.warnings.push(format!(
                        "The MCP configuration file {} could not be read; only .mcp.json and mcp.json are supported.",
                        line(path, 80)
                    )),
                }
            }
            _ => {}
        }
    }
    servers
}

fn collect_mcp(plugin: &Plugin, p: &mut PluginPreview, payload: &mut Payload) {
    for (i, (name, cfg)) in declared_servers(plugin, p).into_iter().enumerate() {
        let label = line(&name, 60);
        let result = if i >= MAX_SERVERS {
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

fn server_map(v: &Value) -> Vec<(String, Value)> {
    let Some(obj) = v.get("mcpServers").and_then(Value::as_object).or_else(|| v.as_object()) else {
        return vec![];
    };
    obj.iter().filter(|(_, c)| c.is_object()).map(|(n, c)| (n.clone(), c.clone())).collect()
}

fn private_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".internal") {
        return true;
    }
    h.parse::<std::net::IpAddr>().is_ok_and(|ip| private_ip(&ip))
}

/// Loopback, private, link-local and unspecified addresses (including IPv4-mapped IPv6 forms).
pub fn private_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified(),
        std::net::IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return private_ip(&std::net::IpAddr::V4(v4));
            }
            let first = ip.segments()[0];
            ip.is_loopback() || ip.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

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
    let mut oauth = !cfg["oauth"].is_null();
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
    let (mut header, oauth) = auth_requirements(cfg)?;
    let mut detail = format!(
        "Remote MCP server at {}{}. Tools are discovered disabled; every call needs your approval.",
        endpoint.host_str().unwrap_or(""),
        endpoint.path().trim_end_matches('/')
    );
    if oauth {
        detail.push_str(" It uses OAuth: set its issuer and client ID in MCP integrations before it can connect.");
        header = None;
    } else if let Some(h) = &header {
        detail.push_str(&format!(
            " It needs a credential for the {h} header; the plugin's own value is discarded and you enter it yourself."
        ));
    }
    Ok((ServerDef { name: line(name, 60), endpoint: endpoint.to_string(), header }, detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        let oauth = server_def("a", &json!({"type":"streamable-http","url":"https://a.example.com/mcp","extensions":{"com.openai":{"auth":{"type":"oauth"}}}})).unwrap();
        assert!(oauth.1.contains("OAuth") && oauth.0.header.is_none());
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
