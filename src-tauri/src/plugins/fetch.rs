//! Fetch a GitHub marketplace repository pinned to a commit SHA.
//!
//! Only `https://github.com/<owner>/<repo>` is accepted. The ref is resolved to a full commit SHA
//! and the archive is then downloaded *by SHA*, so what is reviewed is exactly what is installed.
//! The archive is read in memory; nothing is extracted to disk.
use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::{collections::HashMap, io::Read};

pub const MAX_ARCHIVE_BYTES: usize = 40 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 20_000;
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_TOTAL_READ: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub api: String,
    pub codeload: String,
}
impl Default for Endpoints {
    fn default() -> Self {
        Self { api: "https://api.github.com".into(), codeload: "https://codeload.github.com".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRef {
    pub owner: String,
    pub repo: String,
}
impl RepoRef {
    pub fn canonical_url(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.repo)
    }
}

/// Repository-relative file paths and bounded Markdown/JSON contents for component analysis.
#[derive(Debug, Default)]
pub struct Archive {
    pub sha: String,
    pub names: Vec<String>,
    pub files: HashMap<String, Vec<u8>>,
}

fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn parse_repo_url(raw: &str) -> AppResult<RepoRef> {
    let bad = || {
        AppError::InvalidInput(
            "Enter a GitHub repository URL such as https://github.com/owner/repo. Other hosts are not supported yet."
                .into(),
        )
    };
    let url = url::Url::parse(raw.trim()).map_err(|_| bad())?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad());
    }
    let parts: Vec<&str> = url.path().trim_matches('/').split('/').collect();
    if parts.len() != 2 {
        return Err(bad());
    }
    let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
    if !segment_ok(parts[0]) || !segment_ok(repo) {
        return Err(bad());
    }
    Ok(RepoRef { owner: parts[0].into(), repo: repo.into() })
}

pub fn valid_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn valid_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.contains("..")
        && !s.starts_with('/')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSource {
    pub repo: RepoRef,
    pub reference: Option<String>,
    pub sha: Option<String>,
    pub subdir: String,
}

pub enum PluginSource {
    Local,
    External(ExternalSource),
    Unsupported(&'static str),
}

fn relative_path(path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    let path = path.strip_prefix("./").unwrap_or(path).trim_end_matches('/');
    if path.is_empty() || path == "." {
        return Some(String::new());
    }
    if path.len() > 512
        || path.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '%' | '?' | '#'))
        || path.split('/').any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(path.to_string())
}

/// External source parsing never returns untrusted URLs or credentials in errors.
pub fn plugin_source(entry: &Value) -> AppResult<PluginSource> {
    let invalid = || AppError::InvalidInput("The external GitHub source, ref, SHA or subdirectory is invalid.".into());
    let source = &entry["source"];
    let (repo, reference, sha, subdir) = match source {
        Value::String(s) if s == "." || s.starts_with("./") => return Ok(PluginSource::Local),
        Value::String(s) => (parse_repo_url(s)?, None, None, String::new()),
        Value::Object(o) => {
            let kind = o.get("source").and_then(Value::as_str).unwrap_or("local");
            match kind {
                "local" | "path" => return Ok(PluginSource::Local),
                "npm" => {
                    return Ok(PluginSource::Unsupported(
                        "npm packages are not supported; no package code is downloaded or run.",
                    ))
                }
                "github" | "url" | "git-subdir" => {}
                _ => {
                    return Ok(PluginSource::Unsupported(
                        "This source type is not supported. Only local paths and public GitHub HTTPS repositories can be imported.",
                    ))
                }
            }
            let repo = if kind == "github" {
                let slug = o.get("repo").and_then(Value::as_str).ok_or_else(invalid)?;
                let parts: Vec<_> = slug.split('/').collect();
                if parts.len() != 2 || !parts.iter().all(|part| segment_ok(part)) {
                    return Err(invalid());
                }
                parse_repo_url(&format!("https://github.com/{slug}"))?
            } else {
                parse_repo_url(o.get("url").and_then(Value::as_str).ok_or_else(invalid)?)?
            };
            let string = |key: &str| -> AppResult<Option<String>> {
                match o.get(key) {
                    None => Ok(None),
                    Some(Value::String(s)) => Ok(Some(s.clone())),
                    _ => Err(invalid()),
                }
            };
            let reference = string("ref")?;
            if reference.as_deref().is_some_and(|r| !valid_ref(r)) {
                return Err(invalid());
            }
            let sha = string("sha")?.map(|s| s.to_ascii_lowercase());
            if sha.as_deref().is_some_and(|s| !valid_sha(s)) {
                return Err(invalid());
            }
            let path = string("path")?;
            if kind == "git-subdir" && path.as_deref().is_none_or(str::is_empty) {
                return Err(invalid());
            }
            let subdir = relative_path(path.as_deref().unwrap_or(".")).ok_or_else(invalid)?;
            (repo, reference, sha, subdir)
        }
        _ => return Err(invalid()),
    };
    Ok(PluginSource::External(ExternalSource { repo, reference, sha, subdir }))
}

impl Archive {
    /// Rebase a subdirectory before analysis so selectors cannot read its siblings or parent.
    pub fn confined(&self, subdir: &str) -> AppResult<Self> {
        let root = relative_path(subdir)
            .ok_or_else(|| AppError::InvalidInput("The plugin subdirectory is invalid.".into()))?;
        let prefix = if root.is_empty() { root } else { format!("{root}/") };
        let rebase = |name: &str| -> Option<String> {
            let relative = name.strip_prefix(prefix.as_str())?;
            if relative.is_empty() || relative_path(relative).as_deref() != Some(relative) {
                return None;
            }
            Some(relative.to_string())
        };
        Ok(Self {
            sha: self.sha.clone(),
            names: self.names.iter().filter_map(|n| rebase(n)).collect(),
            files: self.files.iter().filter_map(|(n, b)| rebase(n).map(|n| (n, b.clone()))).collect(),
        })
    }
}

fn client(endpoints: &Endpoints) -> AppResult<reqwest::Client> {
    let origins: Vec<url::Origin> = [&endpoints.api, &endpoints.codeload]
        .iter()
        .filter_map(|u| url::Url::parse(u).ok())
        .map(|u| u.origin())
        .collect();
    reqwest::Client::builder()
        .user_agent("helios-plugin-market")
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let allowed = origins.contains(&attempt.url().origin());
            if attempt.previous().len() >= 3 || !allowed {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| AppError::Internal("Could not start the plugin downloader.".into()))
}

fn network(what: &str) -> AppError {
    AppError::InvalidInput(format!("{what} Check your connection and the repository URL, then try again."))
}

/// Resolve `reference` (a branch, tag, or SHA; `None` means the default branch) to a 40-hex SHA.
pub async fn resolve_sha(repo: &RepoRef, reference: Option<&str>, endpoints: &Endpoints) -> AppResult<String> {
    let reference = reference.map(str::trim).filter(|r| !r.is_empty()).unwrap_or("HEAD");
    if valid_sha(&reference.to_ascii_lowercase()) {
        return Ok(reference.to_ascii_lowercase());
    }
    if !valid_ref(reference) {
        return Err(AppError::InvalidInput("The branch, tag or commit contains unsupported characters.".into()));
    }
    let url = format!("{}/repos/{}/{}/commits/{}", endpoints.api, repo.owner, repo.repo, reference);
    let mut resp = client(endpoints)?
        .get(url)
        .header("Accept", "application/vnd.github.sha")
        .send()
        .await
        .map_err(|_| network("Could not reach GitHub."))?;
    match resp.status().as_u16() {
        200 => {}
        404 | 422 => {
            return Err(AppError::NotFound(
                "Repository or ref not found. Private repositories are not supported.".into(),
            ))
        }
        403 | 429 => {
            return Err(AppError::InvalidInput("GitHub rate limit reached. Try again in a few minutes.".into()))
        }
        _ => return Err(network("GitHub returned an error.")),
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| network("Could not read GitHub's reply."))? {
        if body.len() + chunk.len() > 128 {
            return Err(AppError::InvalidInput("GitHub returned an unexpected commit identifier.".into()));
        }
        body.extend_from_slice(&chunk);
    }
    let sha = String::from_utf8_lossy(&body).trim().to_ascii_lowercase();
    if !valid_sha(&sha) {
        return Err(AppError::InvalidInput("GitHub returned an unexpected commit identifier.".into()));
    }
    Ok(sha)
}

/// Retain bounded text candidates even when a manifest selects a nonstandard component path.
pub fn wanted(path: &str) -> bool {
    path.ends_with(".md") || path.ends_with(".json")
}

pub async fn download(repo: &RepoRef, sha: &str, endpoints: &Endpoints) -> AppResult<Archive> {
    download_scoped(repo, sha, endpoints, None).await
}

pub async fn download_external(
    source: &ExternalSource,
    sha: &str,
    entry: &Value,
    endpoints: &Endpoints,
) -> AppResult<Archive> {
    download_scoped(&source.repo, sha, endpoints, Some((&source.subdir, entry))).await
}

async fn download_scoped(
    repo: &RepoRef,
    sha: &str,
    endpoints: &Endpoints,
    context: Option<(&str, &Value)>,
) -> AppResult<Archive> {
    if !valid_sha(sha) {
        return Err(AppError::InvalidInput("A full 40-character commit SHA is required.".into()));
    }
    let url = format!("{}/{}/{}/zip/{}", endpoints.codeload, repo.owner, repo.repo, sha);
    let mut resp =
        client(endpoints)?.get(url).send().await.map_err(|_| network("Could not download the repository."))?;
    if !resp.status().is_success() {
        return Err(AppError::NotFound("The pinned commit could not be downloaded.".into()));
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| network("The download was interrupted."))? {
        if bytes.len() + chunk.len() > MAX_ARCHIVE_BYTES {
            return Err(AppError::InvalidInput(
                "The repository archive is larger than 40 MiB, so it was not read.".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    read_archive_scoped(sha, bytes, context)
}

pub fn read_archive(sha: &str, bytes: Vec<u8>) -> AppResult<Archive> {
    read_archive_scoped(sha, bytes, None)
}

const MARKETPLACES: [&str; 2] = [".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json"];
const MANIFESTS: [&str; 3] = [".claude-plugin/plugin.json", "plugin.json", ".codex-plugin/plugin.json"];

fn retain_files(
    zip: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
    archive: &mut Archive,
    candidates: &[(usize, String, u64)],
    total: &mut u64,
    include: impl Fn(&str) -> bool,
) -> AppResult<()> {
    for (index, path, size) in candidates {
        if !include(path)
            || archive.files.contains_key(path)
            || *size > MAX_FILE_BYTES
            || *total + *size > MAX_TOTAL_READ
        {
            continue;
        }
        let mut file = zip
            .by_index(*index)
            .map_err(|_| AppError::InvalidInput("The repository archive could not be read.".into()))?;
        let mut data = Vec::with_capacity(*size as usize);
        file.by_ref()
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|_| AppError::InvalidInput("The repository archive could not be read.".into()))?;
        if data.len() as u64 <= MAX_FILE_BYTES && *total + data.len() as u64 <= MAX_TOTAL_READ {
            *total += data.len() as u64;
            archive.files.insert(path.clone(), data);
        }
    }
    Ok(())
}

fn read_archive_scoped(sha: &str, bytes: Vec<u8>, context: Option<(&str, &Value)>) -> AppResult<Archive> {
    let bad = || AppError::InvalidInput("The repository archive could not be read.".into());
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(bad());
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| bad())?;
    if zip.len() > MAX_ENTRIES {
        return Err(AppError::InvalidInput("The repository has more than 20,000 files, so it was not read.".into()));
    }
    let root = context.map(|(path, _)| relative_path(path).ok_or_else(bad)).transpose()?.map(|path| {
        if path.is_empty() {
            path
        } else {
            format!("{path}/")
        }
    });
    let mut archive = Archive { sha: sha.into(), ..Default::default() };
    let mut candidates = vec![];
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|_| bad())?;
        if file.is_dir() || file.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            continue;
        }
        if file.enclosed_name().is_none() {
            continue;
        }
        let full = file.name().map_err(|_| bad())?;
        if full.contains('\\') || full.split('/').any(|part| part == "." || part == "..") {
            continue;
        }
        // The first component is the `<repo>-<sha>` wrapper directory.
        let Some((_, path)) = full.split_once('/') else { continue };
        if path.is_empty()
            || relative_path(path).as_deref() != Some(path)
            || root.as_ref().is_some_and(|root| !path.starts_with(root.as_str()))
        {
            continue;
        }
        if wanted(path) {
            candidates.push((i, path.to_string(), file.size()));
        }
        archive.names.push(path.to_string());
    }

    // ZIP order must not let unrelated documentation consume the analysis budget first.
    let mut total = 0;
    retain_files(&mut zip, &mut archive, &candidates, &mut total, |p| MARKETPLACES.contains(&p))?;
    let scopes: Vec<(String, Value)> = if let Some((_, entry)) = context {
        vec![(root.unwrap_or_default(), entry.clone())]
    } else if let Ok(market) = super::analyze::read_marketplace(&archive) {
        market
            .entries
            .into_iter()
            .filter_map(|entry| {
                if !matches!(plugin_source(&entry), Ok(PluginSource::Local)) {
                    return None;
                }
                let path = entry["source"].as_str().or_else(|| entry["source"]["path"].as_str())?;
                let root = relative_path(path)?;
                Some((if root.is_empty() { root } else { format!("{root}/") }, entry))
            })
            .collect()
    } else {
        let mut roots = std::collections::BTreeSet::from([String::new()]);
        for path in &archive.names {
            for manifest in MANIFESTS {
                if let Some(root) = path.strip_suffix(manifest) {
                    if root.is_empty() || root.ends_with('/') {
                        roots.insert(root.to_string());
                        break;
                    }
                }
            }
        }
        roots.into_iter().map(|root| (root, Value::Null)).collect()
    };
    let manifests: std::collections::HashSet<String> =
        scopes.iter().flat_map(|(root, _)| MANIFESTS.map(|path| format!("{root}{path}"))).collect();
    retain_files(&mut zip, &mut archive, &candidates, &mut total, |p| manifests.contains(p))?;
    let mut selectors = vec![];
    for (root, entry) in &scopes {
        let manifest = MANIFESTS
            .iter()
            .find_map(|path| archive.files.get(&format!("{root}{path}")))
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
        for field in ["skills", "commands", "mcpServers"] {
            let Some(value) = entry.get(field).or_else(|| manifest.as_ref().and_then(|m| m.get(field))) else {
                continue;
            };
            let values = value.as_array().map(Vec::as_slice).unwrap_or_else(|| std::slice::from_ref(value));
            for value in values {
                if let Some(path) = value.as_str().and_then(relative_path) {
                    selectors.push(format!("{root}{path}").trim_end_matches('/').to_string());
                }
            }
        }
    }
    retain_files(&mut zip, &mut archive, &candidates, &mut total, |p| {
        selectors.iter().any(|s| {
            s.is_empty() || p == s.as_str() || p.strip_prefix(s.as_str()).is_some_and(|tail| tail.starts_with('/'))
        })
    })?;
    retain_files(&mut zip, &mut archive, &candidates, &mut total, |p| {
        (p.ends_with(".md") && p.split('/').any(|part| matches!(part, "skills" | "commands")))
            || matches!(p.rsplit('/').next(), Some(".mcp.json" | "mcp.json"))
    })?;
    retain_files(&mut zip, &mut archive, &candidates, &mut total, |_| true)?;
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_plain_github_repo_urls() {
        assert_eq!(parse_repo_url("https://github.com/a/b").unwrap().canonical_url(), "https://github.com/a/b");
        assert_eq!(parse_repo_url("https://github.com/a/b.git/").unwrap().repo, "b");
        for bad in [
            "http://github.com/a/b",
            "https://gitlab.com/a/b",
            "https://github.com/a",
            "https://github.com/a/b/tree/main",
            "https://user@github.com/a/b",
            "https://github.com/a/b?x=1",
            "https://github.com:444/a/b",
            "https://github.com/../b",
            "git@github.com:a/b.git",
        ] {
            assert!(parse_repo_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sha_and_ref_validation() {
        assert!(valid_sha(&"a".repeat(40)));
        assert!(!valid_sha(&"A".repeat(40)));
        assert!(!valid_sha("abc"));
        assert!(valid_ref("feature/x-1.2"));
        assert!(!valid_ref("a/../b") && !valid_ref("a b") && !valid_ref(""));
    }
}
