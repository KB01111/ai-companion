//! Finding the user's own Pi installation. Only fixed, conventional places are searched: the
//! settings never hold a free-form executable path, so a compromised webview cannot point the app
//! at an arbitrary program.

use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;

/// An installation Helios can run.
#[derive(Debug, Clone, PartialEq)]
pub struct PiInstall {
    /// The `pi` launcher (`pi.cmd` on Windows).
    pub command: PathBuf,
    /// The agent directory holding the user's `settings.json`, extensions and skills.
    pub agent_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PiStatus {
    pub found: bool,
    /// Where the launcher is (a path on the user's own disk, shown so they can verify it).
    pub command: Option<String>,
    pub agent_dir: Option<String>,
    /// The model Pi uses by default, from its own settings.
    pub default_model: Option<String>,
    pub detail: String,
}

fn launcher_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["pi.cmd", "pi.exe"]
    } else {
        &["pi"]
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_dir())
}

fn in_dir(dir: &Path) -> Option<PathBuf> {
    launcher_names().iter().map(|name| dir.join(name)).find(|candidate| candidate.is_file())
}

/// Locate Pi: the managed install under `~/.pi/agent/bin` first, then the system `PATH`.
pub fn locate() -> Option<PiInstall> {
    locate_in(home().as_deref(), std::env::var_os("PATH").as_deref())
}

pub(crate) fn locate_in(home: Option<&Path>, path_var: Option<&std::ffi::OsStr>) -> Option<PiInstall> {
    let default_agent = home.map(|h| h.join(".pi").join("agent"));
    if let Some(agent) = &default_agent {
        if let Some(command) = in_dir(&agent.join("bin")) {
            return Some(PiInstall { command, agent_dir: agent.clone() });
        }
    }
    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if let Some(command) = in_dir(&dir) {
            let agent_dir = default_agent.clone().unwrap_or_else(|| dir.clone());
            return Some(PiInstall { command, agent_dir });
        }
    }
    None
}

/// `provider/model` from Pi's own `settings.json`, if it names one. Never reads credentials.
pub fn default_model(agent_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(agent_dir.join("settings.json")).ok()?;
    if text.len() > 256 * 1024 {
        return None;
    }
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    let model = settings.get("defaultModel")?.as_str()?.trim();
    if model.is_empty() || model.len() > 200 {
        return None;
    }
    match settings.get("defaultProvider").and_then(|p| p.as_str()).map(str::trim).filter(|p| !p.is_empty()) {
        Some(provider) if provider.len() <= 80 => Some(format!("{provider}/{model}")),
        _ => Some(model.to_string()),
    }
}

pub fn status() -> PiStatus {
    match locate() {
        Some(install) => PiStatus {
            found: true,
            command: Some(install.command.display().to_string()),
            default_model: default_model(&install.agent_dir),
            agent_dir: Some(install.agent_dir.display().to_string()),
            detail: "Pi was found. Runs use your own Pi configuration, models and sign-ins.".into(),
        },
        None => PiStatus {
            found: false,
            command: None,
            agent_dir: None,
            default_model: None,
            detail: "Pi was not found. Install it (so that ~/.pi/agent/bin/pi or `pi` on PATH works) and try again."
                .into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_managed_install_over_path() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".pi").join("agent").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let managed = bin.join(launcher_names()[0]);
        std::fs::write(&managed, "x").unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join(launcher_names()[0]), "x").unwrap();

        let found = locate_in(Some(home.path()), Some(elsewhere.path().as_os_str())).unwrap();
        assert_eq!(found.command, managed);
        assert_eq!(found.agent_dir, home.path().join(".pi").join("agent"));
    }

    #[test]
    fn falls_back_to_path_and_reports_absence() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(locate_in(Some(home.path()), Some(dir.path().as_os_str())).is_none());
        let launcher = dir.path().join(launcher_names()[0]);
        std::fs::write(&launcher, "x").unwrap();
        let found = locate_in(Some(home.path()), Some(dir.path().as_os_str())).unwrap();
        assert_eq!(found.command, launcher);
        assert!(locate_in(None, None).is_none());
    }

    #[test]
    fn reads_only_the_default_model_name() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(default_model(dir.path()), None);
        std::fs::write(
            dir.path().join("settings.json"),
            r#"{"defaultProvider":"nvidia","defaultModel":"moonshotai/kimi-k3","apiKey":"secret"}"#,
        )
        .unwrap();
        assert_eq!(default_model(dir.path()).as_deref(), Some("nvidia/moonshotai/kimi-k3"));
        std::fs::write(dir.path().join("settings.json"), r#"{"defaultModel":"m"}"#).unwrap();
        assert_eq!(default_model(dir.path()).as_deref(), Some("m"));
        std::fs::write(dir.path().join("settings.json"), "not json").unwrap();
        assert_eq!(default_model(dir.path()), None);
    }
}
