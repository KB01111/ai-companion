//! Running a JSON-lines child process (`pi --mode rpc`, or the Helios harness sidecar): spawn, framed
//! reading, writing and teardown.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
};

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::mpsc,
};

use super::protocol::MAX_LINE_BYTES;
use crate::{
    error::{AppError, AppResult},
    security::redact::redact,
};

/// How much of Pi's stderr is kept to explain a failure.
const STDERR_KEEP: usize = 4096;

/// What the reader task saw on Pi's stdout.
#[derive(Debug)]
pub enum PiLine {
    Record(Value),
    /// A record longer than [`MAX_LINE_BYTES`], or one that was not JSON, was dropped.
    Skipped,
    /// Stdout closed: Pi exited.
    Closed,
}

/// What to run.
pub struct SpawnConfig {
    pub command: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
    /// `None` inherits the user's environment minus this app's own variables (the user's own Pi).
    /// `Some` starts from an empty environment with exactly these variables (the contained harness).
    pub env: Option<Vec<(String, String)>>,
    /// Name used in error messages.
    pub label: &'static str,
}

pub struct PiProcess {
    child: Box<dyn ChildWrapper>,
    _ends_with_app: Option<crate::platform::job::EndsWithApp>,
    stdin: Option<ChildStdin>,
    pub lines: mpsc::Receiver<PiLine>,
    stderr_tail: Arc<Mutex<String>>,
    label: &'static str,
}

/// Pi inherits the user's environment (it is their own agent), minus anything that belongs to this
/// app's own configuration, so a Pi extension cannot read Helios's data location or credential
/// namespace.
fn is_app_variable(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["HELIOS_", "TAURI_", "WEBVIEW2_", "AI_COMPANION_"].iter().any(|prefix| upper.starts_with(prefix))
}

pub fn spawn(config: &SpawnConfig) -> AppResult<PiProcess> {
    let mut command = tokio::process::Command::new(&config.command);
    command
        .args(&config.args)
        .current_dir(&config.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match &config.env {
        Some(env) => {
            command.env_clear();
            command.env("NO_COLOR", "1");
            for (name, value) in env {
                command.env(name, value);
            }
        }
        None => {
            command.env("NO_COLOR", "1");
            for (name, _) in std::env::vars_os() {
                if name.to_str().is_some_and(is_app_variable) {
                    command.env_remove(name);
                }
            }
        }
    }
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        use ::windows::Win32::System::Threading::CREATE_NO_WINDOW;
        use process_wrap::tokio::{CreationFlags, JobObject};
        command.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
    }
    let label = config.label;
    let mut child = command.spawn().map_err(|e| AppError::Io(format!("Could not start {label}: {e}")))?;
    let ends_with_app = crate::platform::job::end_with_app(&*child, label);
    let stdin = child.stdin().take();
    let stdout =
        child.stdout().take().ok_or_else(|| AppError::Io(format!("{label} did not provide an output stream.")))?;
    let stderr = child.stderr().take();

    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(read_records(stdout, tx));
    let stderr_tail = Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = stderr {
        let tail = stderr_tail.clone();
        tokio::spawn(async move {
            // Drain stderr all the way to EOF so a noisy sidecar never dies with EPIPE,
            // retaining only the last `STDERR_KEEP` bytes in memory.
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0u8; 2048];
            while let Ok(n) = reader.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                let mut tail = tail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                tail.push_str(&String::from_utf8_lossy(&chunk[..n]));
                if tail.len() > STDERR_KEEP {
                    let mut cut = tail.len() - STDERR_KEEP;
                    while !tail.is_char_boundary(cut) {
                        cut += 1;
                    }
                    tail.drain(..cut);
                }
            }
        });
    }
    Ok(PiProcess { child, _ends_with_app: ends_with_app, stdin, lines: rx, stderr_tail, label })
}

/// Splits Pi's output into records on LF only. U+2028/U+2029 are legal inside JSON strings, so a
/// generic line reader would corrupt records; an over-long record is skipped without being held.
#[derive(Default)]
struct Framer {
    line: Vec<u8>,
    overflow: bool,
}

impl Framer {
    fn feed(&mut self, mut chunk: &[u8], out: &mut Vec<PiLine>) {
        while !chunk.is_empty() {
            let Some(end) = chunk.iter().position(|b| *b == b'\n') else {
                self.extend(chunk);
                return;
            };
            self.extend(&chunk[..end]);
            out.extend(self.finish_line());
            chunk = &chunk[end + 1..];
        }
    }

    fn extend(&mut self, bytes: &[u8]) {
        if self.overflow || self.line.len() + bytes.len() > MAX_LINE_BYTES {
            self.overflow = true;
            self.line.clear();
        } else {
            self.line.extend_from_slice(bytes);
        }
    }

    fn finish_line(&mut self) -> Option<PiLine> {
        let overflow = std::mem::take(&mut self.overflow);
        let mut line = std::mem::take(&mut self.line);
        if overflow {
            return Some(PiLine::Skipped);
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            return None;
        }
        Some(serde_json::from_slice::<Value>(&line).map_or(PiLine::Skipped, PiLine::Record))
    }
}

async fn read_records(mut stdout: ChildStdout, tx: mpsc::Sender<PiLine>) {
    let mut framer = Framer::default();
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        let n = match stdout.read(&mut chunk).await {
            Ok(n) if n > 0 => n,
            _ => break,
        };
        let mut items = Vec::new();
        framer.feed(&chunk[..n], &mut items);
        for item in items {
            if tx.send(item).await.is_err() {
                return;
            }
        }
    }
    let _ = tx.send(PiLine::Closed).await;
}

impl PiProcess {
    /// Read until Pi reports that it has settled or its output ends.
    pub async fn until_settled(&mut self) {
        while let Some(line) = self.lines.recv().await {
            match line {
                PiLine::Closed => return,
                PiLine::Record(record) if record.get("type").and_then(Value::as_str) == Some("agent_settled") => {
                    return;
                }
                _ => {}
            }
        }
    }

    pub async fn send(&mut self, line: &str) -> AppResult<()> {
        let label = self.label;
        let stdin =
            self.stdin.as_mut().ok_or_else(|| AppError::Io(format!("{label} is no longer accepting input.")))?;
        stdin.write_all(line.as_bytes()).await.map_err(|e| AppError::Io(format!("Could not write to {label}: {e}")))?;
        stdin.flush().await.map_err(|e| AppError::Io(format!("Could not write to {label}: {e}")))
    }

    /// What Pi wrote to stderr, redacted, for an error message.
    pub fn stderr_summary(&self) -> String {
        let tail = self.stderr_tail.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let text = redact(tail.trim());
        let last: Vec<&str> = text.lines().rev().take(6).collect();
        last.into_iter().rev().collect::<Vec<_>>().join("\n")
    }

    /// Orderly shutdown (close stdin), then end the whole process tree.
    pub async fn shutdown(mut self) {
        self.stdin.take();
        let wait = tokio::time::timeout(std::time::Duration::from_millis(500), self.child.wait());
        if wait.await.is_err() {
            let _ = Box::into_pin(self.child.kill()).await;
        }
    }
}

/// The Pi arguments for a run. `append_system_prompt` is a file the app wrote itself.
pub fn rpc_args(read_only: bool, append_system_prompt: Option<&Path>) -> Vec<String> {
    let mut args: Vec<String> = ["--mode", "rpc", "--no-session", "--no-approve"].map(String::from).to_vec();
    if read_only {
        // Read-only tools, and none of the user's extensions (which can add tools of their own).
        args.extend(["--tools", "read,grep,find,ls", "--no-extensions", "--no-mcp"].map(String::from));
    }
    if let Some(file) = append_system_prompt {
        args.push("--append-system-prompt".into());
        args.push(file.display().to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_runs_restrict_tools_and_extensions() {
        let args = rpc_args(true, Some(Path::new("C:/tmp/p.md")));
        let joined = args.join(" ");
        assert!(joined.starts_with("--mode rpc --no-session --no-approve"));
        assert!(joined.contains("--tools read,grep,find,ls"));
        assert!(joined.contains("--no-extensions") && joined.contains("--no-mcp"));
        assert!(joined.ends_with("--append-system-prompt C:/tmp/p.md"));
    }

    #[test]
    fn full_access_uses_the_users_own_configuration() {
        let args = rpc_args(false, None);
        assert_eq!(args, ["--mode", "rpc", "--no-session", "--no-approve"]);
    }

    #[test]
    fn app_variables_are_not_passed_to_pi() {
        for name in
            ["HELIOS_AI_DATA_DIR", "helios_ai_credential_namespace", "TAURI_DEV_HOST", "WEBVIEW2_USER_DATA_FOLDER"]
        {
            assert!(is_app_variable(name), "{name}");
        }
        for name in ["PATH", "USERPROFILE", "OPENAI_API_KEY", "HELIOSX"] {
            assert!(!is_app_variable(name), "{name}");
        }
    }

    fn framed(chunks: &[&[u8]]) -> Vec<PiLine> {
        let mut framer = Framer::default();
        let mut out = Vec::new();
        for chunk in chunks {
            framer.feed(chunk, &mut out);
        }
        out
    }

    #[test]
    fn records_split_across_chunks_are_reassembled_and_blank_lines_ignored() {
        let out = framed(&[b"{\"a\"", b":1}\r\n\n  \n{\"b\":", b"2}\nnot json\n"]);
        assert!(matches!(&out[0], PiLine::Record(v) if v["a"] == 1));
        assert!(matches!(&out[1], PiLine::Record(v) if v["b"] == 2));
        assert!(matches!(out[2], PiLine::Skipped));
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn an_oversized_record_is_skipped_and_the_next_one_still_parses() {
        let big = vec![b'x'; MAX_LINE_BYTES + 10];
        let out = framed(&[&big[..1000], &big[1000..], b"\n{\"ok\":true}\n"]);
        assert!(matches!(out[0], PiLine::Skipped));
        assert!(matches!(&out[1], PiLine::Record(v) if v["ok"] == true));
    }

    #[tokio::test]
    async fn frames_records_on_lf_only_and_skips_garbage() {
        // A child that prints three lines: a record with U+2028 inside, junk, then a record.
        let script = if cfg!(windows) {
            None
        } else {
            Some(("sh", vec!["-c".to_string(), "printf '{\"a\":\"x\\u2028y\"}\\nnot json\\n{\"b\":2}\\n'".to_string()]))
        };
        let Some((program, args)) = script else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut process = spawn(&SpawnConfig {
            command: PathBuf::from(program),
            cwd: dir.path().to_path_buf(),
            args,
            env: None,
            label: "Pi",
        })
        .unwrap();
        let mut seen = Vec::new();
        while let Some(line) = process.lines.recv().await {
            let done = matches!(line, PiLine::Closed);
            seen.push(line);
            if done {
                break;
            }
        }
        assert!(matches!(&seen[0], PiLine::Record(v) if v["a"].as_str().unwrap().contains('\u{2028}')));
        assert!(matches!(seen[1], PiLine::Skipped));
        assert!(matches!(&seen[2], PiLine::Record(v) if v["b"] == 2));
        assert!(matches!(seen[3], PiLine::Closed));
        process.shutdown().await;
    }
}
