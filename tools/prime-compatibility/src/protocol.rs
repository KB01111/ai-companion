use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    },
};

const MAX_FRAME: usize = 256 * 1024;
const MAX_REPLY: usize = 512 * 1024;
const QUEUED_FRAMES: usize = 4;

fn account_reply(total: &mut usize, frame: &Value) -> Result<(), String> {
    *total = total.saturating_add(serde_json::to_vec(frame).map_err(|e| e.to_string())?.len());
    if *total > MAX_REPLY {
        return Err("Qualification reply exceeded its aggregate byte budget".into());
    }
    Ok(())
}

fn read_frame<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Option<Value>, String> {
    let mut line = Vec::new();
    let read = reader
        .take(max_bytes.saturating_add(1) as u64)
        .read_until(b'\n', &mut line)
        .map_err(|e| e.to_string())?;
    if read == 0 {
        return Ok(None);
    }
    if read > max_bytes || line.last() != Some(&b'\n') {
        return Err("Oversized or incomplete protocol frame".into());
    }
    let value: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
    if !value.is_object() {
        return Err("Protocol frame is not an object".into());
    }
    Ok(Some(value))
}

pub struct ChildProcess(HANDLE);
impl Drop for ChildProcess {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
impl ChildProcess {
    pub fn assert_owned(&self, job: HANDLE) -> Result<(), String> {
        let mut owned = Default::default();
        unsafe {
            windows::Win32::System::JobObjects::IsProcessInJob(self.0, Some(job), &mut owned)
        }
        .map_err(|e| e.to_string())?;
        if owned.as_bool() {
            Ok(())
        } else {
            Err("Descendant escaped the native host resource-limit Job".into())
        }
    }
    pub fn assert_alive(&self) -> Result<(), String> {
        if unsafe { WaitForSingleObject(self.0, 0) } == WAIT_TIMEOUT {
            Ok(())
        } else {
            Err("Test child exited before contained tree termination".into())
        }
    }
    pub fn assert_stopped(&self) -> Result<(), String> {
        if unsafe { WaitForSingleObject(self.0, 2000) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err("Contained child did not stop with its kernel job".into())
        }
    }
}

struct Protocol {
    input: Box<dyn Write + Send>,
    frames: mpsc::Receiver<Result<Value, String>>,
}
impl Protocol {
    fn send(&mut self, packet: Value) -> Result<(), String> {
        serde_json::to_writer(&mut self.input, &packet).map_err(|e| e.to_string())?;
        self.input
            .write_all(b"\n")
            .and_then(|_| self.input.flush())
            .map_err(|e| e.to_string())
    }
    fn next(&mut self, deadline: Instant) -> Result<Value, String> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("Kernel frame deadline expired")?;
        self.frames
            .recv_timeout(remaining)
            .map_err(|e| format!("Kernel frame did not arrive: {e}"))?
    }
    fn done(&mut self, id: &str) -> Result<Vec<Value>, String> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut result = Vec::new();
        let mut reply_bytes = 0;
        for _ in 0..128 {
            let frame = self.next(deadline)?;
            account_reply(&mut reply_bytes, &frame)?;
            if frame["event"] == "host_request" {
                if frame["data"]["type"] != "helios.compatibility.ping" {
                    return Err("Unexpected host request in fixed qualification program".into());
                }
                self.send(serde_json::json!({"type":"host_reply","id":frame["id"],"data":{"status":"ok","result":{"value":frame["data"]["value"]}}}))?;
            } else if frame["event"] == "done" && frame["id"] == id {
                if frame["status"] != "ok" {
                    return Err(format!(
                        "Kernel request {id} failed: {frame}; events={result:?}"
                    ));
                }
                return Ok(result);
            } else {
                result.push(frame);
            }
        }
        Err("Kernel emitted too many frames for a fixed qualification request".into())
    }
    fn execute(&mut self, id: &str, code: &str) -> Result<Vec<Value>, String> {
        self.send(serde_json::json!({"type":"execute","id":id,"code":code}))?;
        self.done(id)
    }
}

fn connect(input: Box<dyn Write + Send>, output: Box<dyn Read + Send>) -> Result<Protocol, String> {
    let (send, frames) = mpsc::sync_channel(QUEUED_FRAMES);
    thread::spawn(move || {
        let mut reader = BufReader::new(output);
        loop {
            match read_frame(&mut reader, MAX_FRAME) {
                Ok(Some(frame)) => {
                    if send.send(Ok(frame)).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = send.send(Err(error));
                    break;
                }
            }
        }
    });
    let mut wire = Protocol { input, frames };
    let ready = wire.next(Instant::now() + Duration::from_secs(10))?;
    if ready["event"] != "ready" || ready["protocol"] != 3 {
        return Err(format!("Invalid Prime handshake: {ready}"));
    }
    Ok(wire)
}

pub fn restore_fresh(
    input: Box<dyn Write + Send>,
    output: Box<dyn Read + Send>,
    scratch: &Path,
) -> Result<(), String> {
    let mut wire = connect(input, output)?;
    let output = wire.execute("clean", "'answer' in globals()")?;
    if !output
        .iter()
        .any(|f| f["event"] == "result" && f["text"] == "False")
    {
        return Err("Recovery fixture was not a fresh kernel namespace".into());
    }
    wire.send(serde_json::json!({"type":"restore","id":"recover","path":scratch.join("namespace.snapshot"),"max_bytes":1048576,"max_variable_bytes":4096}))?;
    wire.done("recover")?;
    let output = wire.execute("recovered", "answer")?;
    if !output
        .iter()
        .any(|f| f["event"] == "result" && f["text"] == "41")
    {
        return Err("Fresh kernel failed to recover the prior snapshot".into());
    }
    println!("prime_fresh_kernel_snapshot_recovery=true");
    wire.send(serde_json::json!({"type":"shutdown","id":"shutdown"}))?;
    Ok(())
}

pub fn exercise(
    input: Box<dyn Write + Send>,
    output: Box<dyn Read + Send>,
    scratch: &Path,
) -> Result<Vec<ChildProcess>, String> {
    let mut wire = connect(input, output)?;
    println!("prime_handshake_protocol_3=true");
    wire.execute("imports", "import ctypes, ssl, dill, tyro, mcp\nfrom mcp import ClientSession\nfrom mcp.client.stdio import stdio_client")?;
    println!("prime_required_modules=true");
    wire.execute(
        "real-windows-security",
        "import pywin32_smoke\npywin32_smoke.exercise()",
    )?;
    println!("prime_real_windows_security_and_nested_jobs=true");
    wire.execute("mcp-native-job", "pywin32_smoke.exercise_mcp()")?;
    println!("prime_mcp_real_nested_job=true");
    let shell = wire.execute("shell", "from rlm import bash\nshell_result = await bash(\"'HELIOS_PRIME_SHELL_OK'\")\nassert shell_result.exit_code == 0\nassert shell_result.output.strip() == 'HELIOS_PRIME_SHELL_OK'")?;
    if shell.iter().any(|f| f["event"] == "error") {
        return Err("Managed PowerShell nested job failed".into());
    }
    println!("prime_managed_powershell_nested_job=true");
    wire.execute("native-git", "import git_smoke\ngit_smoke.exercise()")?;
    println!("prime_native_git_private_checkout_diff_apply=true");
    wire.execute("wakeup", "import asyncio, threading\nloop = asyncio.get_running_loop()\nwake_done = loop.create_future()\nwake_count = [0]\ndef wake_record():\n    wake_count[0] += 1\n    if wake_count[0] == 10000:\n        wake_done.set_result(wake_count[0])\ndef wake_producer():\n    for _ in range(10000):\n        loop.call_soon_threadsafe(wake_record)\nwake_thread = threading.Thread(target=wake_producer)\nwake_thread.start()\nassert await asyncio.wait_for(wake_done, 5) == 10000\nwake_thread.join()")?;
    wire.execute("loop-close", "def cycle_loops():\n    for _ in range(8):\n        candidate_loop = asyncio.new_event_loop()\n        try:\n            for _ in range(3):\n                candidate_loop.run_until_complete(asyncio.sleep(0.001))\n        finally:\n            candidate_loop.close()\nawait asyncio.to_thread(cycle_loops)")?;
    println!("prime_iocp_wakeup_and_close=true");
    wire.execute("set", "answer = 41")?;
    let output = wire.execute("get", "answer + 1")?;
    if !output
        .iter()
        .any(|f| f["event"] == "result" && f["text"] == "42")
    {
        return Err("Kernel did not retain its variable across executions".into());
    }
    println!("prime_variable_persistent=true");
    let output = wire.execute("bridge", "from rlm.repl import host_request\nreply = await host_request({'type':'helios.compatibility.ping','value':answer})\nreply['result']['value']")?;
    if !output
        .iter()
        .any(|f| f["event"] == "result" && f["text"] == "41")
    {
        return Err("Kernel host bridge did not return the correlated response".into());
    }
    println!("prime_host_bridge=true");
    let snapshot = scratch.join("namespace.snapshot");
    wire.send(serde_json::json!({"type":"snapshot","id":"snapshot","path":snapshot,"manifest_path":scratch.join("namespace.json"),"max_bytes":1048576,"max_variable_bytes":4096}))?;
    wire.done("snapshot")?;
    wire.execute("replace", "answer = -1")?;
    wire.send(serde_json::json!({"type":"restore","id":"restore","path":snapshot,"max_bytes":1048576,"max_variable_bytes":4096}))?;
    wire.done("restore")?;
    let output = wire.execute("restored", "answer")?;
    if !output
        .iter()
        .any(|f| f["event"] == "result" && f["text"] == "41")
    {
        return Err("Snapshot did not restore the namespace".into());
    }
    println!("prime_snapshot_restore=true");
    wire.send(serde_json::json!({"type":"execute","id":"interrupt","code":"import asyncio\nprint('HELIOS_INTERRUPT_STARTED', flush=True)\nawait asyncio.sleep(60)"}))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut started = String::new();
    while !started.contains("HELIOS_INTERRUPT_STARTED\n") {
        let frame = wire.next(deadline)?;
        if frame["event"] == "stdout" && frame["id"] == "interrupt" {
            started.push_str(frame["text"].as_str().unwrap_or_default());
        }
        if frame["event"] == "error" || frame["event"] == "done" {
            return Err(format!(
                "Interrupt fixture failed before reaching its await: {frame}"
            ));
        }
        if started.len() > MAX_REPLY {
            return Err("Interrupt start marker exceeded output budget".into());
        }
    }
    wire.send(serde_json::json!({"type":"interrupt","id":"interrupt"}))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut keyboard_interrupt = false;
    loop {
        let frame = wire.next(deadline)?;
        if frame["event"] == "error" && frame["id"] == "interrupt" {
            keyboard_interrupt = frame["ename"] == "KeyboardInterrupt";
        }
        if frame["event"] == "done" && frame["id"] == "interrupt" {
            if frame["status"] != "error" || !keyboard_interrupt {
                return Err("Running cell did not report a targeted KeyboardInterrupt".into());
            }
            break;
        }
    }
    println!("prime_async_interrupt=true");
    let tree_code = r#"
import asyncio
from rlm import bash
tree_script = """
$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = $env:HELIOS_PRIME_KERNEL_PYTHON
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.ArgumentList.Add('-I')
$start.ArgumentList.Add('-B')
$start.ArgumentList.Add('-c')
$start.ArgumentList.Add('import time; time.sleep(120)')
$child = [System.Diagnostics.Process]::Start($start)
[Console]::WriteLine('HELIOS_CHILD_PID=' + $child.Id)
[System.Threading.Thread]::Sleep(120000)
"""
tree_handle = bash(tree_script)
print('HELIOS_SHELL_PID=' + str(tree_handle.pid), flush=True)
while True:
    tree_output = tree_handle.output()
    if 'HELIOS_CHILD_PID=' in tree_output:
        print(tree_output, flush=True)
        break
    if tree_handle.poll() is not None:
        raise RuntimeError('Shell descendant fixture failed: ' + tree_output)
    await asyncio.sleep(0.02)
await asyncio.sleep(120)
"#;
    wire.send(serde_json::json!({"type":"execute","id":"tree","code":tree_code}))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut text = String::new();
    let mut children = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let frame = wire.next(deadline)?;
        if frame["event"] == "stdout" {
            text.push_str(frame["text"].as_str().unwrap_or_default());
        }
        if frame["event"] == "error" || frame["event"] == "done" {
            return Err(format!(
                "Shell descendant fixture ended before teardown: {frame}"
            ));
        }
        if text.len() > MAX_REPLY {
            return Err("Child marker exceeded output budget".into());
        }
        for marker in ["HELIOS_SHELL_PID=", "HELIOS_CHILD_PID="] {
            if let Some(value) = text
                .split(marker)
                .nth(1)
                .filter(|s| s.contains('\n'))
                .and_then(|s| s.lines().next())
                .and_then(|s| s.trim().parse::<u32>().ok())
                .filter(|_| !seen.contains(marker))
            {
                // Hold the actual process object so PID reuse cannot satisfy the stop assertion.
                let handle = unsafe {
                    OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                        false,
                        value,
                    )
                }
                .map_err(|e| e.to_string())?;
                let child = ChildProcess(handle);
                child.assert_alive()?;
                children.push(child);
                seen.insert(marker);
            }
        }
        if children.len() == 2 {
            println!("prime_shell_and_grandchild_alive=true");
            return Ok(children);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn accepts_one_complete_object_and_preserves_the_next_frame() {
        let mut reader = Cursor::new(b"{\"x\":1}\n{\"x\":2}\n");
        assert_eq!(read_frame(&mut reader, 8).unwrap().unwrap()["x"], 1);
        assert_eq!(read_frame(&mut reader, 8).unwrap().unwrap()["x"], 2);
        assert!(read_frame(&mut reader, 8).unwrap().is_none());
    }

    #[test]
    fn rejects_oversized_torn_and_non_object_frames() {
        for data in [
            b"{\"x\":12345}\n".as_slice(),
            b"{\"x\":1}",
            b"[]\n",
            b"notjson\n",
        ] {
            assert!(read_frame(&mut Cursor::new(data), 8).is_err());
        }
    }

    #[test]
    fn bounds_aggregate_reply_bytes_across_valid_frames() {
        let frame = serde_json::json!({"text": "x".repeat(MAX_FRAME / 2)});
        let mut bytes = 0;
        for _ in 0..3 {
            account_reply(&mut bytes, &frame).unwrap();
        }
        assert!(account_reply(&mut bytes, &frame).is_err());
        assert!(QUEUED_FRAMES * MAX_FRAME <= 1024 * 1024);
    }

    #[test]
    fn expired_deadline_rejects_even_a_queued_frame() {
        let (sender, frames) = mpsc::channel();
        sender
            .send(Ok(serde_json::json!({"event":"stdout", "text":"noise"})))
            .unwrap();
        let mut wire = Protocol {
            input: Box::new(std::io::sink()),
            frames,
        };
        assert!(wire
            .next(Instant::now() - Duration::from_millis(1))
            .is_err());
    }
}
