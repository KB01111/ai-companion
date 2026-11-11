//! Fetch a GitHub marketplace repository pinned to a commit SHA.
//!
//! Only `https://github.com/<owner>/<repo>` is accepted. The ref is resolved to a full commit SHA
//! and the archive is then downloaded *by SHA*, so what is reviewed is exactly what is installed.
//! The archive is read in memory; nothing is extracted to disk.
use crate::error::{AppError, AppResult};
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

/// Every file path in the archive (repository-relative) and the contents of the few the importer reads.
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

fn client(endpoints: &Endpoints) -> AppResult<reqwest::Client> {
    let hosts: Vec<String> = [&endpoints.api, &endpoints.codeload]
        .iter()
        .filter_map(|u| url::Url::parse(u).ok())
        .filter_map(|u| u.host_str().map(str::to_owned))
        .collect();
    reqwest::Client::builder()
        .user_agent("helios-plugin-market")
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let allowed = attempt.url().host_str().is_some_and(|h| hosts.iter().any(|a| a == h));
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
    let resp = client(endpoints)?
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
    let body = resp.text().await.map_err(|_| network("Could not read GitHub's reply."))?;
    let sha = body.trim().to_ascii_lowercase();
    if !valid_sha(&sha) {
        return Err(AppError::InvalidInput("GitHub returned an unexpected commit identifier.".into()));
    }
    Ok(sha)
}

/// Predicate for the files whose contents the importer needs. Everything else is only counted.
pub fn wanted(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if matches!(name, "marketplace.json" | "plugin.json" | "mcp.json" | ".mcp.json" | "SKILL.md") {
        return true;
    }
    (path.starts_with("commands/") || path.contains("/commands/")) && name.ends_with(".md")
}

pub async fn download(repo: &RepoRef, sha: &str, endpoints: &Endpoints) -> AppResult<Archive> {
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
    read_archive(sha, bytes)
}

pub fn read_archive(sha: &str, bytes: Vec<u8>) -> AppResult<Archive> {
    let bad = || AppError::InvalidInput("The repository archive could not be read.".into());
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| bad())?;
    if zip.len() > MAX_ENTRIES {
        return Err(AppError::InvalidInput("The repository has more than 20,000 files, so it was not read.".into()));
    }
    let mut archive = Archive { sha: sha.into(), ..Default::default() };
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|_| bad())?;
        if file.is_dir() {
            continue;
        }
        let Some(enclosed) = file.enclosed_name() else { continue };
        let full = enclosed.to_string_lossy().replace('\\', "/");
        // The first component is the `<repo>-<sha>` wrapper directory.
        let Some((_, path)) = full.split_once('/') else { continue };
        if path.is_empty() {
            continue;
        }
        let path = path.to_string();
        if wanted(&path) && file.size() <= MAX_FILE_BYTES && total + file.size() <= MAX_TOTAL_READ {
            let mut data = Vec::with_capacity(file.size() as usize);
            file.by_ref().take(MAX_FILE_BYTES + 1).read_to_end(&mut data).map_err(|_| bad())?;
            if data.len() as u64 <= MAX_FILE_BYTES {
                total += data.len() as u64;
                archive.files.insert(path.clone(), data);
            }
        }
        archive.names.push(path);
    }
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
