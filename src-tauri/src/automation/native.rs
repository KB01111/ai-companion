//! Bounded Windows UI Automation helper, started only after an explicit UI action.
use super::*;
use process_wrap::tokio::{CommandWrap, KillOnDrop};
use std::{
    io::{Read, Write},
    process::Stdio,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const LIMIT: u64 = 4 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    List { parent: u32 },
    Observe { parent: u32, target: NativeTarget },
    Act { parent: u32, target: NativeTarget, revision: String, action: Action },
}
pub struct Native {
    pub target: NativeTarget,
}
pub async fn list(token: &CancellationToken) -> AppResult<Vec<NativeTarget>> {
    serde_json::from_value(call(&Request::List { parent: std::process::id() }, token).await?).map_err(|_| failed())
}
async fn call(request: &Request, token: &CancellationToken) -> AppResult<Value> {
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    command
        .arg("--helios-automation-helper")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        use process_wrap::tokio::{CreationFlags, JobObject};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        command.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
    }
    let mut child = command.spawn().map_err(|_| failed())?;
    let mut stdin = child.inner_mut().stdin().take().ok_or_else(failed)?;
    let stdout = child.inner_mut().stdout().take().ok_or_else(failed)?;
    let payload = serde_json::to_vec(request)?;
    let task = async {
        stdin.write_all(&payload).await?;
        stdin.shutdown().await?;
        drop(stdin);
        let mut bytes = vec![];
        stdout.take(LIMIT + 1).read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > LIMIT {
            return Err(failed());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
        if value.get("error").is_some() {
            return Err(denied());
        }
        Ok(value)
    };
    let result = tokio::select! {biased;_=token.cancelled()=>Err(failed()),r=tokio::time::timeout(Duration::from_secs(12),task)=>r.unwrap_or_else(|_|Err(failed()))};
    let _ = Box::into_pin(child.kill()).await;
    let _ = child.wait().await;
    result
}
#[async_trait::async_trait]
impl Driver for Native {
    fn browser(&self) -> bool {
        false
    }
    async fn observe(&mut self, token: &CancellationToken) -> AppResult<Observation> {
        serde_json::from_value(
            call(&Request::Observe { parent: std::process::id(), target: self.target.clone() }, token).await?,
        )
        .map_err(|_| failed())
    }
    async fn act(&mut self, action: &Action, o: &Observation, token: &CancellationToken) -> AppResult<()> {
        call(
            &Request::Act {
                parent: std::process::id(),
                target: self.target.clone(),
                revision: o.revision.clone(),
                action: action.clone(),
            },
            token,
        )
        .await?;
        Ok(())
    }
    async fn close(&mut self) {}
}
/// Called before Tauri initialization. It is never invoked by constructors or tests.
pub fn helper_entry() -> bool {
    if !std::env::args_os().any(|a| a == "--helios-automation-helper") {
        return false;
    }
    let result = (|| -> AppResult<Value> {
        let mut bytes = vec![];
        std::io::stdin().take(32769).read_to_end(&mut bytes)?;
        if bytes.len() > 32768 {
            return Err(denied());
        }
        let request = serde_json::from_slice(&bytes).map_err(|_| denied())?;
        platform(request)
    })();
    let value = result.unwrap_or_else(|_| json!({"error":"unavailableOrProtected"}));
    let _ = std::io::stdout().write_all(value.to_string().as_bytes());
    true
}
#[cfg(not(windows))]
fn platform(_: Request) -> AppResult<Value> {
    Err(failed())
}
#[cfg(windows)]
fn platform(request: Request) -> AppResult<Value> {
    use windows::{
        core::*,
        Win32::{
            Foundation::*,
            System::{Com::*, Ole::*, Threading::*},
            UI::{Accessibility::*, WindowsAndMessaging::*},
        },
    };
    // SAFETY: caller must invoke inside an initialized COM apartment with a valid `IUIAutomationElement`.
    unsafe fn runtime_id(e: &IUIAutomationElement) -> AppResult<String> {
        let a = e.GetRuntimeId().map_err(|_| denied())?;
        if a.is_null() {
            return Err(denied());
        }
        let result = (|| {
            if SafeArrayGetDim(a) != 1 || SafeArrayGetElemsize(a) != 4 {
                return Err(denied());
            }
            let lo = SafeArrayGetLBound(a, 1).map_err(|_| denied())?;
            let hi = SafeArrayGetUBound(a, 1).map_err(|_| denied())?;
            if hi - lo > 32 {
                return Err(denied());
            }
            let mut ids = vec![];
            for i in lo..=hi {
                let mut v = 0i32;
                SafeArrayGetElement(a, &i, (&mut v as *mut i32).cast()).map_err(|_| denied())?;
                ids.push(v)
            }
            Ok(hash_params(&json!(ids)))
        })();
        let _ = SafeArrayDestroy(a);
        result
    }
    // SAFETY: caller must invoke inside an initialized COM apartment with a live `IUIAutomation` reference.
    unsafe fn identity(hwnd: HWND, parent: u32, automation: &IUIAutomation) -> AppResult<NativeTarget> {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return Err(denied());
        }
        let mut class = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut class);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if ["ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS"].contains(&class.as_str()) {
            return Err(denied());
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == parent || pid == std::process::id() {
            return Err(denied());
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|_| denied())?;
        let result = (|| {
            let mut created = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user).map_err(|_| denied())?;
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len)
                .map_err(|_| denied())?;
            let executable = String::from_utf16_lossy(&path[..len as usize]);
            let lower = executable.to_lowercase();
            if protected(&lower)
                || [
                    "chrome.exe",
                    "msedge.exe",
                    "firefox.exe",
                    "brave.exe",
                    "consent.exe",
                    "logonui.exe",
                    "credentialui",
                    "applicationframehost.exe",
                    "systemsettings.exe",
                    "mmc.exe",
                    "taskmgr.exe",
                    "rundll32.exe",
                    "msedgewebview2.exe",
                    "cmd.exe",
                    "powershell.exe",
                    "pwsh.exe",
                    "windowsterminal.exe",
                    "wt.exe",
                    "wscript.exe",
                    "cscript.exe",
                    "python.exe",
                    "pythonw.exe",
                    "code.exe",
                ]
                .iter()
                .any(|n| lower.ends_with(n))
                || std::env::current_exe()?.to_string_lossy().eq_ignore_ascii_case(&executable)
            {
                return Err(denied());
            }
            let mut title = [0u16; 512];
            let n = GetWindowTextW(hwnd, &mut title);
            let title = String::from_utf16_lossy(&title[..n.max(0) as usize]);
            if title.is_empty() || protected(&title) {
                return Err(denied());
            }
            let e = automation.ElementFromHandle(hwnd).map_err(|_| denied())?;
            let root_id = runtime_id(&e)?;
            Ok(NativeTarget {
                window: format!("{}", hwnd.0 as usize),
                pid,
                created: format!("{}:{}", created.dwHighDateTime, created.dwLowDateTime),
                executable,
                title,
                root_id,
            })
        })();
        let _ = CloseHandle(handle);
        result
    }
    // SAFETY: caller must invoke inside an initialized COM apartment with a live `IUIAutomation` reference.
    unsafe fn observation(
        target: &NativeTarget,
        parent: u32,
        a: &IUIAutomation,
    ) -> AppResult<(Observation, Vec<(String, IUIAutomationElement)>)> {
        let hwnd = HWND(target.window.parse::<usize>().map_err(|_| denied())? as *mut _);
        if identity(hwnd, parent, a)? != *target {
            return Err(denied());
        }
        let root = a.ElementFromHandle(hwnd).map_err(|_| denied())?;
        let all =
            root.FindAll(TreeScope_Subtree, &a.CreateTrueCondition().map_err(|_| denied())?).map_err(|_| denied())?;
        let len = all.Length().map_err(|_| denied())?;
        if len > 512 {
            return Err(denied());
        }
        let mut elements = vec![];
        let mut handles = vec![];
        let mut state = vec![];
        for i in 0..len {
            let e = all.GetElement(i).map_err(|_| denied())?;
            if e.CurrentProcessId().map_err(|_| denied())? != target.pid as i32
                || e.CurrentIsPassword().map_err(|_| denied())?.as_bool()
            {
                return Err(denied());
            }
            let label = e.CurrentName().map_err(|_| denied())?.to_string();
            if protected(&label) || label.len() > 240 {
                return Err(denied());
            }
            let id = runtime_id(&e)?;
            let role = format!("{}", e.CurrentControlType().map_err(|_| denied())?.0);
            let rect = e.CurrentBoundingRectangle().map_err(|_| denied())?;
            let enabled = e.CurrentIsEnabled().map_err(|_| denied())?.as_bool();
            let visible = !e.CurrentIsOffscreen().map_err(|_| denied())?.as_bool();
            let focused = e.CurrentHasKeyboardFocus().map_err(|_| denied())?.as_bool();
            let value_pattern = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
            let value = value_pattern
                .as_ref()
                .map(|p| p.CurrentValue().map(|v| v.to_string()).map_err(|_| denied()))
                .transpose()?;
            if value.as_ref().is_some_and(|v| v.len() > 65536) {
                return Err(denied());
            }
            state.push(json!([
                id,
                label,
                role,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                enabled,
                visible,
                focused,
                value
            ]));
            let editable = value_pattern.is_some();
            if enabled && visible {
                elements.push(Element { id: id.clone(), role, label, editable });
                handles.push((id, e));
            }
        }
        let foreground = GetForegroundWindow().0 as usize;
        Ok((
            Observation {
                revision: hash_params(&json!({"target":target,"tree":state,"foreground":foreground})),
                location: target.executable.clone(),
                elements,
                screenshot: None,
            },
            handles,
        ))
    }
    // SAFETY: caller supplies a verified `NativeTarget`; all GDI resources are checked and released on every path.
    unsafe fn capture(target: &NativeTarget) -> Option<String> {
        use windows::Win32::{Graphics::Gdi::*, Storage::Xps::*};
        let hwnd = HWND(target.window.parse::<usize>().ok()? as *mut _);
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).ok()?;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
            return None;
        }
        let dc = GetDC(Some(hwnd));
        if dc.is_invalid() {
            return None;
        }
        let memory = CreateCompatibleDC(Some(dc));
        if memory.is_invalid() {
            ReleaseDC(Some(hwnd), dc);
            return None;
        }
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory);
            ReleaseDC(Some(hwnd), dc);
            return None;
        }
        let original = SelectObject(memory, HGDIOBJ(bitmap.0));
        let printed = PrintWindow(hwnd, memory, PW_CLIENTONLY).as_bool();
        SelectObject(memory, original);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        let lines = if printed {
            GetDIBits(memory, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS)
        } else {
            0
        };
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(Some(hwnd), dc);
        if lines != h || pixels.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]) {
            return None;
        }
        let png = crate::screenshot::encode_bgra(w as u32, h as u32, pixels).ok()?;
        if png.len() > 1024 * 1024 {
            return None;
        }
        use base64::Engine;
        Some(base64::engine::general_purpose::STANDARD.encode(png))
    }
    // SAFETY: dedicated helper process thread initializes COM MTA, releases all COM objects before
    // `Com::drop` calls `CoUninitialize`, and passes a stack `Context` only for the synchronous `EnumWindows` call.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(|_| failed())?;
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                // SAFETY: pairs with the successful `CoInitializeEx` on this thread.
                unsafe { CoUninitialize() }
            }
        }
        let _com = Com;
        let a: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|_| failed())?;
        match request {
            Request::List { parent } => {
                struct Context<'a> {
                    parent: u32,
                    a: &'a IUIAutomation,
                    targets: Vec<NativeTarget>,
                }
                // SAFETY: invoked synchronously by `EnumWindows` with `p` pointing to the stack `Context`.
                unsafe extern "system" fn each(hwnd: HWND, p: LPARAM) -> BOOL {
                    let ctx = &mut *(p.0 as *mut Context);
                    if ctx.targets.len() < 64 {
                        if let Ok(t) = identity(hwnd, ctx.parent, ctx.a) {
                            ctx.targets.push(t)
                        }
                    }
                    BOOL(1)
                }
                let mut ctx = Context { parent, a: &a, targets: vec![] };
                EnumWindows(Some(each), LPARAM((&mut ctx as *mut Context) as isize)).map_err(|_| failed())?;
                Ok(serde_json::to_value(ctx.targets)?)
            }
            Request::Observe { parent, target } => {
                // One tree walk per request: capture first, then observe once. The walk
                // is the cross-process COM cost (up to 512 elements), and the revision it
                // returns is the one `Act` re-checks against its own fresh observation, so
                // that contract is unchanged. The old before/after pair only proved the
                // screenshot did not race the second walk. The screenshot now precedes the
                // walk, so the tree can be newer than the pixels, never older; the
                // revision `Act` verifies comes from the tree, not the screenshot.
                let screenshot = capture(&target);
                let mut o = observation(&target, parent, &a)?.0;
                o.screenshot = screenshot;
                Ok(serde_json::to_value(o)?)
            }
            Request::Act { parent, target, revision, action } => {
                let (o, handles) = observation(&target, parent, &a)?;
                if o.revision != revision {
                    return Err(denied());
                }
                let id = action.element().ok_or_else(denied)?;
                let e = &handles.iter().find(|(k, _)| k == id).ok_or_else(denied)?.1;
                match action {
                    Action::Invoke { .. } => e
                        .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        .map_err(|_| denied())?
                        .Invoke()
                        .map_err(|_| failed())?,
                    Action::Value { text, .. } => e
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .map_err(|_| denied())?
                        .SetValue(&BSTR::from(text))
                        .map_err(|_| failed())?,
                    _ => return Err(denied()),
                }
                Ok(json!({"completed":true}))
            }
        }
    }
}
