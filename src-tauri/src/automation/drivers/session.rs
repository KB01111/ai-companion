//! One driver process per run, started on first use and killed (with everything it spawned) when
//! the run's tools are dropped.
use super::*;
use crate::{agent::tools::ToolError, integrations::transport::Connection};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

/// Screenshots arrive inline as base64; allow a large frame on the wire.
const WIRE_LIMIT: usize = 24 * 1024 * 1024;
/// Text a single result may hand the model.
const TEXT_LIMIT: usize = 48 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

pub struct DriverSession {
    id: DriverId,
    profile: PathBuf,
    connection: tokio::sync::Mutex<Option<Connection>>,
    stopped: CancellationToken,
    starting: Mutex<Option<CancellationToken>>,
}

impl DriverSession {
    pub fn new(profile: PathBuf, id: DriverId) -> Arc<Self> {
        Arc::new(Self {
            id,
            profile,
            connection: tokio::sync::Mutex::new(None),
            stopped: CancellationToken::new(),
            starting: Mutex::new(None),
        })
    }

    async fn start(&self, parent: &CancellationToken) -> AppResult<Connection> {
        if self.stopped.is_cancelled() {
            return Err(failed());
        }
        let token = parent.child_token();
        {
            let mut starting = self.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.stopped.is_cancelled() {
                token.cancel();
                return Err(failed());
            }
            *starting = Some(token.clone());
        }
        let result = self.start_with_token(&token).await;
        self.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        match result {
            Ok(mut connection) if self.stopped.is_cancelled() => {
                connection.close_with_timeout(Duration::from_secs(2)).await;
                Err(failed())
            }
            result => result,
        }
    }

    async fn start_with_token(&self, token: &CancellationToken) -> AppResult<Connection> {
        let (profile, id, check) = (self.profile.clone(), self.id, token.clone());
        let program = tokio::task::spawn_blocking(move || install::verify(&profile, id, &check))
            .await
            .map_err(|_| failed())??;
        if self.id == DriverId::AgentBrowser {
            // The browser it will launch is checked file by file, not just found.
            let (profile, check) = (self.profile.clone(), token.clone());
            tokio::task::spawn_blocking(move || crate::automation::runtime::verify(&profile, &check))
                .await
                .map_err(|_| failed())??;
        }
        let env = environment(&self.profile, self.id)?;
        if self.id == DriverId::CuaDriver {
            tokio::select! {
                biased;
                _ = token.cancelled() => return Err(failed()),
                r = disable_cua_telemetry(&program, &env) => r?,
            }
        }
        crate::integrations::transport::spawn_stdio(&program, &manifest(self.id).args, &env, WIRE_LIMIT, token).await
    }

    pub async fn force_exit(&self) {
        self.stopped.cancel();
        if let Some(starting) = self.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
            starting.cancel();
        }
        let mut connection = self.connection.lock().await;
        if let Some(mut connection) = connection.take() {
            connection.close_with_timeout(Duration::from_secs(2)).await;
        }
    }

    pub async fn call(&self, remote: &str, arguments: Value, token: &CancellationToken) -> Result<Value, ToolError> {
        if self.stopped.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let mut guard = tokio::select! {biased;_=token.cancelled()=>return Err(ToolError::Cancelled),_=self.stopped.cancelled()=>return Err(ToolError::Cancelled),g=self.connection.lock()=>g};
        if guard.is_none() {
            let connection = self.start(token).await.map_err(ToolError::from)?;
            if self.stopped.is_cancelled() {
                let mut connection = connection;
                connection.close_with_timeout(Duration::from_secs(2)).await;
                return Err(ToolError::Cancelled);
            }
            *guard = Some(connection);
        }
        let connection = guard.as_ref().expect("started above");
        let arguments = arguments.as_object().cloned().unwrap_or_default();
        let request = CallToolRequestParams::new(remote.to_string()).with_arguments(arguments);
        let result = tokio::select! {
            biased;
            _ = token.cancelled() => Err(ToolError::Cancelled),
            _ = self.stopped.cancelled() => Err(ToolError::Cancelled),
            r = tokio::time::timeout(CALL_TIMEOUT, connection.call_tool(request)) => match r {
                Err(_) => Err(ToolError::Failed(format!("{} did not answer in time. Observe again before repeating.", self.id.label()))),
                Ok(Err(_)) => Err(ToolError::Failed(format!("{} stopped responding. Observe again before repeating.", self.id.label()))),
                Ok(Ok(result)) => Ok(result),
            },
        };
        if result.is_err() {
            // A driver in an unknown state is restarted on the next call rather than reused.
            if let Some(mut connection) = guard.take() {
                connection.close_with_timeout(Duration::from_secs(2)).await;
            }
        }
        convert(result?)
    }
}

#[derive(Default)]
struct RegistryState {
    sessions: HashMap<DriverId, Vec<Weak<DriverSession>>>,
    blocked: HashSet<DriverId>,
}

/// Tracks the external driver processes owned by active chats so Settings can stop one driver
/// without interrupting unrelated chats or computer-use drivers.
#[derive(Clone, Default)]
pub struct Registry {
    state: Arc<Mutex<RegistryState>>,
    operations: Arc<Mutex<HashMap<DriverId, Arc<tokio::sync::Mutex<()>>>>>,
}

impl Registry {
    pub async fn lock_driver(&self, id: DriverId) -> tokio::sync::OwnedMutexGuard<()> {
        let operation = {
            let mut operations = self.operations.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            operations.entry(id).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone()
        };
        operation.lock_owned().await
    }

    pub fn register(&self, session: &Arc<DriverSession>) {
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.blocked.contains(&session.id) {
            session.stopped.cancel();
            return;
        }
        let sessions = state.sessions.entry(session.id).or_default();
        sessions.retain(|session| session.strong_count() > 0);
        sessions.push(Arc::downgrade(session));
    }

    pub fn is_blocked(&self, id: DriverId) -> bool {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).blocked.contains(&id)
    }

    pub async fn force_exit(&self, id: DriverId) {
        let _resume = self.begin_removal(id).await;
    }

    /// Prevents new sessions from starting, then closes every existing process before deletion.
    pub async fn begin_removal(&self, id: DriverId) -> RemovalGuard {
        let sessions = {
            let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            state.blocked.insert(id);
            state.sessions.remove(&id).unwrap_or_default().iter().filter_map(Weak::upgrade).collect::<Vec<_>>()
        };
        let removal = RemovalGuard { state: self.state.clone(), id, keep_blocked: false };
        for session in sessions {
            session.force_exit().await;
        }
        removal
    }

    /// A successfully installed driver can be offered to newly started chats again.
    pub fn allow(&self, id: DriverId) {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).blocked.remove(&id);
    }
}

pub struct RemovalGuard {
    state: Arc<Mutex<RegistryState>>,
    id: DriverId,
    keep_blocked: bool,
}

impl RemovalGuard {
    /// Keep the driver blocked after its files are removed. Installing it again clears the block.
    pub fn keep_blocked(mut self) {
        self.keep_blocked = true;
    }
}

impl Drop for RemovalGuard {
    fn drop(&mut self) {
        if !self.keep_blocked {
            self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).blocked.remove(&self.id);
        }
    }
}

fn failed() -> AppError {
    AppError::InvalidInput("The computer-use driver could not start.".into())
}

/// Cua Driver's product telemetry is on by default. Turn it off in the driver's private home and
/// refuse to run unless the driver itself reports it off.
async fn disable_cua_telemetry(program: &Path, env: &[(OsString, OsString)]) -> AppResult<()> {
    async fn run(program: &Path, env: &[(OsString, OsString)], args: &[&str]) -> AppResult<String> {
        let mut command = tokio::process::Command::new(program);
        command.args(args).env_clear().envs(env.iter().map(|(k, v)| (k, v))).kill_on_drop(true);
        command.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
        let output = tokio::time::timeout(Duration::from_secs(20), command.output())
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
    run(program, env, &["telemetry", "disable"]).await?;
    let status = run(program, env, &["telemetry", "status"]).await?;
    if !status.lines().any(|line| line.trim_start().starts_with("Telemetry: disabled")) {
        return Err(AppError::Security(
            "Cua Driver did not confirm that its telemetry is off, so it was not started.".into(),
        ));
    }
    Ok(())
}

fn truncate(mut text: String) -> String {
    if text.len() > TEXT_LIMIT {
        let mut cut = TEXT_LIMIT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n[Output truncated. Narrow the request, for example with a root ref, query or app filter.]");
    }
    text
}

/// Text becomes the model-visible result; images go under the reserved key the broker strips and
/// only forwards when screenshots are allowed.
pub(crate) fn convert(result: CallToolResult) -> Result<Value, ToolError> {
    let mut text = String::new();
    let mut images = Vec::new();
    for content in result.content {
        match content {
            ContentBlock::Text(t) => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&t.text);
            }
            ContentBlock::Image(i) => images.push(json!({"mimeType": i.mime_type, "data": i.data})),
            _ => {}
        }
    }
    let text = truncate(crate::security::redact::redact(&text));
    if result.is_error == Some(true) {
        return Err(ToolError::Failed(format!(
            "The driver refused or failed: {}",
            text.chars().take(600).collect::<String>()
        )));
    }
    let mut value = match serde_json::from_str::<Value>(&text) {
        Ok(parsed @ Value::Object(_)) => json!({ "result": parsed }),
        _ => json!({ "output": text }),
    };
    if !images.is_empty() {
        value[crate::agent::tools::model_images::MODEL_IMAGES_KEY] = Value::Array(images);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ContentBlock;

    #[test]
    fn text_is_kept_images_are_set_aside_and_errors_explain_themselves() {
        let ok = CallToolResult::success(vec![
            ContentBlock::text(r#"{"ok":true,"data":{"ref":"@s1:e2"}}"#),
            ContentBlock::image("AAAA", "image/png"),
        ]);
        let value = convert(ok).unwrap();
        assert_eq!(value["result"]["data"]["ref"], "@s1:e2");
        assert_eq!(value[crate::agent::tools::model_images::MODEL_IMAGES_KEY][0]["mimeType"], "image/png");

        let plain = convert(CallToolResult::success(vec![ContentBlock::text("Found 2 windows")])).unwrap();
        assert_eq!(plain, json!({"output":"Found 2 windows"}));

        let error =
            convert(CallToolResult::error(vec![ContentBlock::text("STALE_REF: take a new snapshot")])).unwrap_err();
        assert!(error.to_string().contains("STALE_REF"));
    }

    /// Real host qualification: downloads the pinned releases and reads the live desktop.
    #[tokio::test]
    #[ignore = "downloads the pinned drivers from GitHub and reads the real desktop"]
    async fn live_desktop_drivers_install_verify_and_answer() {
        let profile = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        for (id, remote, args) in [
            (DriverId::AgentDesktop, "desktop_list_windows", json!({})),
            (DriverId::CuaDriver, "list_windows", json!({})),
        ] {
            install::install(profile.path(), id, &token).await.unwrap();
            let session = DriverSession::new(profile.path().into(), id);
            let value = session.call(remote, args, &token).await.unwrap();
            let text = value.to_string();
            assert!(text.len() > 20, "{} returned windows: {text:.200}", id.key());
            // Driver state stays in its private home, never the user's profile.
            assert!(home(profile.path(), id).read_dir().unwrap().next().is_some(), "{} wrote state", id.key());
        }
        let cua_config = home(profile.path(), DriverId::CuaDriver).join(".cua-driver/config.json");
        assert!(std::fs::read_to_string(cua_config).unwrap().contains("false"), "telemetry persisted off");
    }

    #[test]
    fn huge_text_is_truncated_on_a_character_boundary() {
        let big = "é".repeat(TEXT_LIMIT);
        let value = convert(CallToolResult::success(vec![ContentBlock::text(big)])).unwrap();
        let out = value["output"].as_str().unwrap();
        assert!(out.len() < TEXT_LIMIT + 200 && out.ends_with("app filter.]"));
    }
}
