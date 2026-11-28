//! The optional managed account server: a pinned CLIProxyAPI the app installs and runs for the
//! Accounts provider when the user asks for it.
//!
//! Nothing here runs until the user chooses "Set up for me". The release archive and the two files
//! taken from it are pinned by SHA-256 in `account-proxy.lock.json`, which is compiled in; the
//! program is checked against it again before every start. The server listens on this PC only and
//! accepts one client key, which this app generates and keeps in the Windows Credential Manager.
//! Account sign-ins happen in the user's own browser and stay in CLIProxyAPI's files.
use crate::error::{AppError, AppResult};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

#[cfg(test)]
mod tests;

pub const EXECUTABLE: &str = "cli-proxy-api.exe";
pub const DEFAULT_PORT: u16 = 8317;
/// GitHub serves release assets by redirecting to its asset host. No other host is followed.
const DOWNLOAD_HOSTS: [&str; 3] =
    ["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"];
const READY_ATTEMPTS: u32 = 80;
const SIGN_IN_LIMIT: Duration = Duration::from_secs(10 * 60);

#[derive(Deserialize)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub files: BTreeMap<String, FileHash>,
}
#[derive(Deserialize)]
pub struct FileHash {
    pub sha256: String,
    pub size: u64,
}
pub fn manifest() -> &'static Manifest {
    static M: std::sync::LazyLock<Manifest> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../account-proxy.lock.json")).expect("pinned account server")
    });
    &M
}

/// The pinned build is the Windows x64 one.
pub fn supported() -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
}

fn root(profile: &Path) -> PathBuf {
    profile.join("account-proxy")
}
fn program(profile: &Path, m: &Manifest) -> PathBuf {
    root(profile).join(&m.version)
}
fn config_path(profile: &Path) -> PathBuf {
    root(profile).join("config.yaml")
}
fn state_path(profile: &Path) -> PathBuf {
    root(profile).join("state.json")
}
/// Where CLIProxyAPI keeps the account sign-ins. The app never sends these anywhere.
fn sign_in_directory(profile: &Path) -> PathBuf {
    root(profile).join("accounts")
}

fn integrity(message: &str) -> AppError {
    AppError::Security(format!(
        "The account server did not pass its integrity check ({message}). Remove it and set it up again."
    ))
}
fn download_failed() -> AppError {
    AppError::Io("Could not download the account server. Check your connection and try again.".into())
}
fn plain(path: &Path) -> AppResult<std::fs::Metadata> {
    crate::analysis::runtime::plain_metadata(path).map_err(|_| integrity("linked path"))
}
fn digest(path: &Path) -> AppResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}

/// Check the installed program against the pin. Returns the executable to start.
fn verify_with(profile: &Path, m: &Manifest) -> AppResult<PathBuf> {
    if !m.files.contains_key(EXECUTABLE) || m.sha256.len() != 64 {
        return Err(integrity("pin"));
    }
    let directory = program(profile, m);
    if !directory.is_dir() {
        return Err(AppError::NotConfigured("The account server is not installed.".into()));
    }
    for path in [root(profile), directory.clone()] {
        if !plain(&path)?.is_dir() {
            return Err(integrity("program folder"));
        }
    }
    let mut installed = BTreeSet::new();
    for entry in std::fs::read_dir(&directory)? {
        let path = entry?.path();
        if !plain(&path)?.is_file() {
            return Err(integrity("unexpected entry"));
        }
        installed.insert(path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    }
    if installed != m.files.keys().cloned().collect() {
        return Err(integrity("unexpected or missing file"));
    }
    for (name, hash) in &m.files {
        let path = directory.join(name);
        if std::fs::metadata(&path)?.len() != hash.size || digest(&path)? != hash.sha256 {
            return Err(integrity("changed file"));
        }
    }
    Ok(directory.join(EXECUTABLE))
}

fn download_client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let allowed = attempt.previous().len() <= 3
                && attempt.url().scheme() == "https"
                && attempt.url().host_str().is_some_and(|host| DOWNLOAD_HOSTS.contains(&host));
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| download_failed())
}

/// Download the pinned archive, check it, and install only the pinned files from it.
async fn install_with(profile: &Path, m: &Manifest, client: &reqwest::Client) -> AppResult<()> {
    let root = root(profile);
    std::fs::create_dir_all(&root)?;
    plain(&root)?;
    let stage = root.join(format!("pending-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage)?;
    let result = async {
        let mut response = client.get(&m.url).send().await.map_err(|_| download_failed())?;
        if !response.status().is_success() || response.content_length().is_some_and(|n| n != m.size) {
            return Err(download_failed());
        }
        let archive = stage.join("download.zip");
        let mut file = std::fs::File::create(&archive)?;
        let mut hash = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|_| download_failed())? {
            size += chunk.len() as u64;
            if size > m.size {
                return Err(integrity("download size"));
            }
            hash.update(&chunk);
            file.write_all(&chunk)?;
        }
        file.sync_all()?;
        drop(file);
        if size != m.size || hex::encode(hash.finalize()) != m.sha256 {
            return Err(integrity("download checksum"));
        }
        let files = stage.join("files");
        std::fs::create_dir(&files)?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive)?).map_err(|_| integrity("archive"))?;
        for (name, expected) in &m.files {
            let relative = crate::analysis::runtime::safe_relative(name)?;
            if relative.components().count() != 1 {
                return Err(integrity("pin"));
            }
            let mut entry = zip.by_name(name).map_err(|_| integrity("archive entry"))?;
            if entry.size() != expected.size {
                return Err(integrity("archive entry size"));
            }
            let path = files.join(relative);
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
            std::io::copy(&mut (&mut entry).take(expected.size + 1), &mut out)?;
            out.sync_all()?;
            drop(out);
            if digest(&path)? != expected.sha256 {
                return Err(integrity("archive entry checksum"));
            }
        }
        let destination = program(profile, m);
        if destination.exists() {
            plain(&destination)?;
            std::fs::remove_dir_all(&destination)?;
        }
        std::fs::rename(&files, &destination)?;
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&stage);
    result
}

/// The whole configuration the managed server runs with. It is rewritten before every start, so
/// the server can only ever listen on this PC, with the management interface, its downloaded
/// control panel, plugins and request logging off.
fn render_config(port: u16, client_key: &str, sign_ins: &Path) -> AppResult<String> {
    // A JSON string is also a valid YAML double-quoted string, which takes care of quoting.
    let quoted = |value: &str| serde_json::to_string(value).map_err(|e| AppError::Internal(e.to_string()));
    Ok(format!(
        "# Written by Helios AI before every start. Changes made here are replaced.\n\
         config-version: 8\n\
         server:\n  host: \"127.0.0.1\"\n  port: {port}\n  discovery:\n    enabled: false\n\
         management:\n  allow-remote: false\n  secret-key: \"\"\n  disable-control-panel: true\n\
         access:\n  api-keys:\n    - {key}\n\
         oauth:\n  auth-dir: {auth}\n\
         observability:\n  logs:\n    debug: false\n    logging-to-file: false\n    request-log: false\n  \
         usage:\n    usage-statistics-enabled: false\n\
         plugins:\n  enabled: false\n",
        key = quoted(client_key)?,
        auth = quoted(&sign_ins.to_string_lossy())?,
    ))
}

#[derive(Serialize, Deserialize)]
struct SavedState {
    port: u16,
}
fn saved_port(profile: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(state_path(profile)).ok()?;
    serde_json::from_str::<SavedState>(&text).ok().map(|s| s.port).filter(|p| *p >= 1024)
}
/// The usual CLIProxyAPI port when it is free, otherwise one Windows hands out.
fn choose_port() -> AppResult<u16> {
    if std::net::TcpListener::bind(("127.0.0.1", DEFAULT_PORT)).is_ok() {
        return Ok(DEFAULT_PORT);
    }
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// The services the account server can sign in to, as CLIProxyAPI names them in its sign-in files.
fn signed_in(profile: &Path) -> Vec<String> {
    #[derive(Deserialize)]
    struct Kind {
        r#type: String,
    }
    let mut kinds = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(sign_in_directory(profile)) else {
        return Vec::new();
    };
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).take(200) {
        // Only the service name is kept. The rest of the file is the account's sign-in.
        if let Some(kind) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Kind>(&b).ok()) {
            if !kind.r#type.is_empty() && kind.r#type.len() <= 40 {
                kinds.insert(kind.r#type.to_ascii_lowercase());
            }
        }
    }
    kinds.into_iter().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AccountService {
    ChatGpt,
    Claude,
    Grok,
    Meta,
}
impl AccountService {
    /// CLIProxyAPI's own sign-in switch for the service.
    fn flag(self) -> &'static str {
        match self {
            Self::ChatGpt => "-codex-login",
            Self::Claude => "-claude-login",
            Self::Grok => "-xai-login",
            Self::Meta => "-meta-login",
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountProxyStatus {
    /// False on anything but Windows x64, where there is no pinned build.
    pub supported: bool,
    pub version: String,
    pub download_bytes: u64,
    pub installed: bool,
    /// The program is there but does not match the pin. Repair downloads it again and keeps the sign-ins.
    pub damaged: bool,
    /// Set up by this app (a port was chosen and a client key saved).
    pub configured: bool,
    pub running: bool,
    pub port: Option<u16>,
    /// Service names that have a saved sign-in, for example `codex`, `claude`, `xai`.
    pub signed_in: Vec<String>,
}

struct Running {
    child: Box<dyn ChildWrapper>,
    /// Ends the server if the app ends without stopping it. Dropped with the server.
    _ends_with_app: Option<crate::platform::job::EndsWithApp>,
}

/// The one managed server process. `running` protects server lifecycle; `signing_in` serializes
/// interactive browser sign-in without blocking status/stop/reset for up to ten minutes.
#[derive(Default)]
pub struct AccountProxy {
    running: tokio::sync::Mutex<Option<Running>>,
    signing_in: tokio::sync::Mutex<()>,
}

impl AccountProxy {
    pub async fn status(&self, profile: &Path) -> AccountProxyStatus {
        let mut running = self.running.lock().await;
        let mut status = self.status_locked(profile, &mut running);
        if status.installed {
            let profile = profile.to_path_buf();
            let intact =
                tokio::task::spawn_blocking(move || verify_with(&profile, manifest()).is_ok()).await.unwrap_or(false);
            status.damaged = !intact;
        }
        status
    }
    fn status_locked(&self, profile: &Path, running: &mut Option<Running>) -> AccountProxyStatus {
        let m = manifest();
        if running.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
            *running = None;
        }
        let port = saved_port(profile);
        AccountProxyStatus {
            supported: supported(),
            version: m.version.clone(),
            download_bytes: m.size,
            installed: program(profile, m).join(EXECUTABLE).is_file(),
            damaged: false,
            configured: port.is_some(),
            running: running.is_some(),
            port,
            signed_in: signed_in(profile),
        }
    }

    /// Install (when missing or changed), choose a port and start. Returns the port.
    pub async fn set_up(&self, profile: &Path, client_key: &str) -> AppResult<u16> {
        if !supported() {
            return Err(AppError::InvalidInput("The managed account server is available on Windows x64 only.".into()));
        }
        let mut running = self.running.lock().await;
        stop_locked(&mut running).await;
        let m = manifest();
        let checked = {
            let profile = profile.to_path_buf();
            tokio::task::spawn_blocking(move || verify_with(&profile, manifest()).is_ok()).await.unwrap_or(false)
        };
        if !checked {
            let url = url::Url::parse(&m.url).map_err(|_| integrity("pin"))?;
            if url.scheme() != "https" || url.host_str() != Some("github.com") {
                return Err(integrity("pin"));
            }
            install_with(profile, m, &download_client()?).await?;
        }
        let port = choose_port()?;
        // The port is recorded only once the server answers, so a failed setup leaves nothing
        // behind that makes the panel look set up.
        start_locked(profile, port, client_key, &mut running).await?;
        if let Err(error) =
            crate::storage::recovery::atomic_write(&state_path(profile), &serde_json::to_vec(&SavedState { port })?)
        {
            stop_locked(&mut running).await;
            return Err(error);
        }
        Ok(port)
    }

    /// Undo a setup whose client key could not be kept: stop the server and forget its port.
    pub async fn abandon_setup(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.running.lock().await;
        stop_locked(&mut running).await;
        match std::fs::remove_file(state_path(profile)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::Io(format!("Could not clear the account server's setup: {e}"))),
        }
    }

    pub async fn start(&self, profile: &Path, client_key: &str) -> AppResult<()> {
        let mut running = self.running.lock().await;
        if running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None))) {
            return Ok(());
        }
        let port = saved_port(profile).ok_or_else(not_set_up)?;
        start_locked(profile, port, client_key, &mut running).await
    }

    /// Download the pinned files again over a missing or changed program and start it. Saved
    /// sign-ins and settings are kept.
    pub async fn repair(&self, profile: &Path, client_key: &str) -> AppResult<()> {
        if !supported() {
            return Err(AppError::InvalidInput("The managed account server is available on Windows x64 only.".into()));
        }
        let mut running = self.running.lock().await;
        stop_locked(&mut running).await;
        let port = saved_port(profile).ok_or_else(not_set_up)?;
        install_with(profile, manifest(), &download_client()?).await?;
        start_locked(profile, port, client_key, &mut running).await
    }

    pub async fn stop(&self) {
        stop_locked(&mut *self.running.lock().await).await;
    }

    /// Open CLIProxyAPI's own sign-in for one service in a console window. It opens the user's
    /// browser; the app sees neither the password nor the resulting sign-in.
    pub async fn sign_in(&self, profile: &Path, client_key: &str, service: AccountService) -> AppResult<()> {
        let _sign_in = self.signing_in.try_lock().map_err(|_| {
            AppError::InvalidInput("A sign-in window is already open. Finish or close it first.".into())
        })?;
        let (port, executable) = {
            let _running = self.running.lock().await;
            let port = saved_port(profile).ok_or_else(not_set_up)?;
            let executable = verified(profile).await?;
            write_config(profile, port, client_key)?;
            (port, executable)
        };
        let mut command = tokio::process::Command::new(executable);
        command
            .arg("-config")
            .arg(config_path(profile))
            .arg(service.flag())
            .current_dir(root(profile))
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let mut command = CommandWrap::from(command);
        command.wrap(KillOnDrop);
        #[cfg(windows)]
        {
            use ::windows::Win32::System::Threading::CREATE_NEW_CONSOLE;
            use process_wrap::tokio::CreationFlags;
            command.wrap(CreationFlags(CREATE_NEW_CONSOLE));
        }
        let mut child = command.spawn().map_err(|e| AppError::Io(format!("Could not open the sign-in window: {e}")))?;
        let _ends_with_app = crate::platform::job::end_with_app(&*child, "account sign-in");
        let finished = tokio::time::timeout(SIGN_IN_LIMIT, child.wait()).await;
        let outcome = match finished {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(_) => Err(AppError::InvalidInput(
                "The sign-in window closed before the sign-in finished. Try again when you are ready.".into(),
            )),
            Err(_) => {
                let _ = Box::into_pin(child.kill()).await;
                let _ = child.wait().await;
                Err(AppError::InvalidInput("The sign-in was not finished within ten minutes.".into()))
            }
        };
        // A restart makes the server read the new sign-in whether or not it watches the folder.
        if outcome.is_ok() {
            let mut running = self.running.lock().await;
            if running.is_some() {
                stop_locked(&mut running).await;
                start_locked(profile, port, client_key, &mut running).await?;
            }
        }
        outcome
    }

    /// Stop the server and delete the program, its configuration and every saved sign-in.
    pub async fn remove(&self, profile: &Path) -> AppResult<()> {
        let mut running = self.running.lock().await;
        stop_locked(&mut running).await;
        let root = root(profile);
        if root.exists() {
            plain(&root)?;
            std::fs::remove_dir_all(&root)?;
        }
        Ok(())
    }
}

fn not_set_up() -> AppError {
    AppError::NotConfigured("The account server is not set up. Choose Set up for me first.".into())
}
async fn verified(profile: &Path) -> AppResult<PathBuf> {
    let profile = profile.to_path_buf();
    tokio::task::spawn_blocking(move || verify_with(&profile, manifest()))
        .await
        .map_err(|_| AppError::Internal("The account server check stopped.".into()))?
}
fn write_config(profile: &Path, port: u16, client_key: &str) -> AppResult<()> {
    let sign_ins = sign_in_directory(profile);
    std::fs::create_dir_all(&sign_ins)?;
    plain(&sign_ins)?;
    crate::storage::recovery::atomic_write(
        &config_path(profile),
        render_config(port, client_key, &sign_ins)?.as_bytes(),
    )
}
async fn stop_locked(running: &mut Option<Running>) {
    if let Some(mut current) = running.take() {
        let _ = Box::into_pin(current.child.kill()).await;
    }
}
async fn start_locked(profile: &Path, port: u16, client_key: &str, running: &mut Option<Running>) -> AppResult<()> {
    let executable = verified(profile).await?;
    write_config(profile, port, client_key)?;
    let mut command = tokio::process::Command::new(executable);
    command
        .arg("-config")
        .arg(config_path(profile))
        .current_dir(root(profile))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        use ::windows::Win32::System::Threading::CREATE_NO_WINDOW;
        use process_wrap::tokio::CreationFlags;
        command.wrap(CreationFlags(CREATE_NO_WINDOW));
    }
    let mut child = command.spawn().map_err(|e| AppError::Io(format!("Could not start the account server: {e}")))?;
    // Ends the server with the app, even if the app is killed.
    let ends_with_app = crate::platform::job::end_with_app(child.as_ref(), "the account server");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let url = format!("http://127.0.0.1:{port}/v1/models");
    for _ in 0..READY_ATTEMPTS {
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(AppError::Io(format!(
                "The account server stopped right after starting. Port {port} may be in use by another program."
            )));
        }
        if client.get(&url).bearer_auth(client_key).send().await.is_ok_and(|r| r.status().is_success()) {
            *running = Some(Running { child, _ends_with_app: ends_with_app });
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ = Box::into_pin(child.kill()).await;
    Err(AppError::Io("The account server did not answer after starting. Try Start again.".into()))
}

/// The address the Accounts provider should use for a managed server on `port`. `None` means the
/// provider's default address already matches.
pub fn endpoint_override(port: u16) -> Option<String> {
    (port != DEFAULT_PORT).then(|| format!("http://127.0.0.1:{port}/v1"))
}

/// A client key only this app and its managed server know.
pub fn new_client_key() -> String {
    format!("helios-{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}
