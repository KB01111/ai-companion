//! The tools the model may use from each driver. Everything else a driver offers (raw mouse and
//! key events, clipboard, scripting, file upload/download, recording, its own settings and
//! updates) is never exposed. Descriptions and schemas are ours: driver metadata never reaches the
//! model. Arguments are rebuilt from the allowlisted names only, so a driver flag such as `force`
//! or an output file path cannot be smuggled in.
use super::DriverId;
use crate::agent::tools::PermissionLevel;
use serde_json::{json, Map, Value};

pub struct ToolDef {
    pub driver: DriverId,
    /// The driver's own tool name.
    pub remote: &'static str,
    /// The name the model sees.
    pub name: &'static str,
    pub description: &'static str,
    pub permission: PermissionLevel,
    /// Allowed arguments: (name, JSON schema, required).
    pub params: Vec<(&'static str, Value, bool)>,
    /// Arguments we always set ourselves.
    pub fixed: Vec<(&'static str, Value)>,
}

impl ToolDef {
    pub fn input_schema(&self) -> Value {
        let properties: Map<String, Value> =
            self.params.iter().map(|(n, s, _)| ((*n).to_string(), s.clone())).collect();
        let required: Vec<&str> = self.params.iter().filter(|(_, _, r)| *r).map(|(n, _, _)| *n).collect();
        json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
    }
}

fn s(description: &str) -> Value {
    json!({"type":"string","description":description})
}
fn n(description: &str) -> Value {
    json!({"type":"integer","description":description})
}
fn b(description: &str) -> Value {
    json!({"type":"boolean","description":description})
}

const REF: &str = "Element ref from the latest desktop_snapshot or desktop_find, such as @s1abc:e4. Refs go stale after the screen changes.";
const CUA_TOKEN: &str = "element_token from the latest cua_get_window_state for this window.";
const SELECTOR: &str = "Element ref from browser_snapshot (such as @e3) or a CSS selector.";

pub fn all() -> Vec<ToolDef> {
    use DriverId::*;
    use PermissionLevel::{Read, Write};
    let t = |driver, remote, name, description, permission, params: Vec<(&'static str, Value, bool)>| ToolDef {
        driver,
        remote,
        name,
        description,
        permission,
        params,
        fixed: vec![],
    };
    let reff = || ("ref_id", s(REF), true);
    let mut tools = vec![
        // agent-desktop: native apps through Windows UI Automation, refs from snapshots.
        t(AgentDesktop, "desktop_list_windows", "desktop_list_windows", "List visible windows on the user's desktop, optionally for one app.", Read, vec![("app", s("App name filter, such as Notepad."), false)]),
        t(AgentDesktop, "desktop_snapshot", "desktop_snapshot", "Read an app window's accessibility tree with element refs. Start every task with this, and take a fresh one after anything changes.", Read, vec![
            ("app", s("App name, such as Notepad."), false),
            ("window_id", s("Window ID from desktop_list_windows."), false),
            ("root", s("Start from this ref to read one part of a large window."), false),
            ("max_depth", n("Tree depth, default 10."), false),
            ("skeleton", b("Shallow overview of a large window; then read parts with root."), false),
        ]),
        t(AgentDesktop, "desktop_find", "desktop_find", "Find elements in an app window by role, name, text or value. Returns refs.", Read, vec![
            ("app", s("App name."), false),
            ("window_id", s("Window ID."), false),
            ("role", s("Role, such as button, textfield, menuitem."), false),
            ("name", s("Accessible name."), false),
            ("text", s("Visible text."), false),
            ("limit", n("Maximum matches."), false),
        ]),
        t(AgentDesktop, "desktop_get", "desktop_get", "Read one property of an element, such as its value or state.", Read, vec![reff(), ("property", s("Property name, such as value or name."), false)]),
        t(AgentDesktop, "desktop_screenshot", "desktop_screenshot", "Capture a window. The image is shown to you only if the user allowed screenshots; otherwise rely on snapshots.", Read, vec![("app", s("App name."), false), ("window_id", s("Window ID."), false)]),
        t(AgentDesktop, "desktop_click", "desktop_click", "Click an element by ref, without moving the user's mouse.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_double_click", "desktop_double_click", "Double-click an element by ref.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_set_value", "desktop_set_value", "Replace the text or value of an input. Prefer this over typing.", Write, vec![reff(), ("value", s("The new value."), true)]),
        t(AgentDesktop, "desktop_clear", "desktop_clear", "Clear an input.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_select", "desktop_select", "Choose an option in a list or combo box.", Write, vec![reff(), ("value", s("Option to select."), true)]),
        t(AgentDesktop, "desktop_toggle", "desktop_toggle", "Toggle a checkbox or switch.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_expand", "desktop_expand", "Expand a menu, tree item or combo box.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_collapse", "desktop_collapse", "Collapse a menu, tree item or combo box.", Write, vec![reff()]),
        t(AgentDesktop, "desktop_scroll", "desktop_scroll", "Scroll a scrollable element.", Write, vec![reff(), ("direction", json!({"type":"string","enum":["up","down","left","right"]}), false), ("amount", n("Scroll steps."), false)]),
        t(AgentDesktop, "desktop_press", "desktop_press", "Press a key or shortcut, such as Enter or ctrl+s, in an app.", Write, vec![("combo", s("Key or combination."), true), ("app", s("App to send it to."), false), ("window_id", s("Window ID."), false)]),
        t(AgentDesktop, "desktop_launch", "desktop_launch", "Start or bring up an installed app by name.", Write, vec![("app", s("App name, such as Notepad or Calculator."), true)]),
        t(AgentDesktop, "desktop_focus_window", "desktop_focus_window", "Bring a window to the front.", Write, vec![("app", s("App name."), false), ("title", s("Window title."), false), ("window_id", s("Window ID."), false)]),
        // Cua Driver: accessibility tree plus screenshot per window, element tokens.
        t(CuaDriver, "list_windows", "cua_list_windows", "List windows with their pid and window_id.", Read, vec![("app", s("App name filter."), false), ("on_screen_only", b("Only visible windows."), false)]),
        t(CuaDriver, "get_window_state", "cua_get_window_state", "Read a window's accessibility tree with element tokens (and a screenshot, if the user allowed screenshots). Call again after every action.", Read, vec![
            ("pid", n("Process ID from cua_list_windows."), true),
            ("window_id", n("Window ID from cua_list_windows."), true),
            ("query", s("Only elements matching this text."), false),
            ("max_depth", n("Tree depth."), false),
        ]),
        t(CuaDriver, "zoom", "cua_zoom", "Capture a region of a window at full resolution (needs screenshots allowed).", Read, vec![
            ("pid", n("Process ID."), false),
            ("window_id", n("Window ID."), true),
            ("x1", n("Left."), true),
            ("y1", n("Top."), true),
            ("x2", n("Right."), true),
            ("y2", n("Bottom."), true),
        ]),
        t(CuaDriver, "click", "cua_click", "Click an element (by element_token) or a point in a window, in the background.", Write, vec![
            ("pid", n("Process ID."), true),
            ("window_id", n("Window ID."), true),
            ("element_token", s(CUA_TOKEN), false),
            ("x", n("Window x, when there is no token."), false),
            ("y", n("Window y, when there is no token."), false),
            ("count", n("2 for a double click."), false),
        ]),
        t(CuaDriver, "set_value", "cua_set_value", "Replace the value of an input. Prefer this over typing.", Write, vec![("pid", n("Process ID."), true), ("window_id", n("Window ID."), true), ("element_token", s(CUA_TOKEN), true), ("value", s("The new value."), true)]),
        t(CuaDriver, "type_text", "cua_type_text", "Type text into the focused element or the given element.", Write, vec![("pid", n("Process ID."), true), ("window_id", n("Window ID."), true), ("element_token", s(CUA_TOKEN), false), ("text", s("Text to type."), true)]),
        t(CuaDriver, "press_key", "cua_press_key", "Press one key, optionally with modifiers.", Write, vec![
            ("pid", n("Process ID."), true),
            ("window_id", n("Window ID."), true),
            ("key", s("Key, such as enter or tab."), true),
            ("modifiers", json!({"type":"array","items":{"type":"string","enum":["ctrl","shift","alt"]}}), false),
        ]),
        t(CuaDriver, "scroll", "cua_scroll", "Scroll in a window.", Write, vec![("pid", n("Process ID."), true), ("window_id", n("Window ID."), true), ("element_token", s(CUA_TOKEN), false), ("direction", json!({"type":"string","enum":["up","down","left","right"]}), true), ("amount", n("Scroll steps."), false)]),
        t(CuaDriver, "invoke_menu", "cua_invoke_menu", "Choose a menu item by path, such as [\"File\",\"Save\"].", Write, vec![("pid", n("Process ID."), true), ("window_id", n("Window ID."), true), ("path", json!({"type":"array","items":{"type":"string"}}), true)]),
        t(CuaDriver, "launch_app", "cua_launch_app", "Start an installed app by name.", Write, vec![("name", s("App name."), true)]),
        t(CuaDriver, "bring_to_front", "cua_bring_to_front", "Bring a window to the front.", Write, vec![("pid", n("Process ID."), true), ("window_id", n("Window ID."), false)]),
        // agent-browser: the app's own Chrome for Testing, isolated profile, refs from snapshots.
        t(AgentBrowser, "agent_browser_open", "browser_open", "Open a web page (http or https) in the assistant's own browser. It has no access to the user's Chrome profile, logins or cookies.", Write, vec![("url", s("Page URL."), true)]),
        t(AgentBrowser, "agent_browser_snapshot", "browser_snapshot", "Read the page as an accessibility tree with element refs. Take a fresh one after every action.", Read, vec![("interactive", b("Only interactive elements."), false), ("selector", s("Limit to this part of the page."), false)]),
        t(AgentBrowser, "agent_browser_screenshot", "browser_screenshot", "Capture the page (shown to you only if the user allowed screenshots).", Read, vec![("fullPage", b("The whole page, not just the viewport."), false)]),
        t(AgentBrowser, "agent_browser_get_text", "browser_get_text", "Read the text of an element.", Read, vec![("selector", s(SELECTOR), true)]),
        t(AgentBrowser, "agent_browser_get_url", "browser_get_url", "The current page URL.", Read, vec![]),
        t(AgentBrowser, "agent_browser_tab_list", "browser_tab_list", "List open tabs.", Read, vec![]),
        t(AgentBrowser, "agent_browser_wait_for_text", "browser_wait_for_text", "Wait until text appears on the page.", Read, vec![("text", s("Text to wait for."), true), ("timeoutMs", n("Maximum wait in milliseconds."), false)]),
        t(AgentBrowser, "agent_browser_click", "browser_click", "Click an element.", Write, vec![("selector", s(SELECTOR), true)]),
        t(AgentBrowser, "agent_browser_fill", "browser_fill", "Replace the text of an input.", Write, vec![("selector", s(SELECTOR), true), ("text", s("Text."), true)]),
        t(AgentBrowser, "agent_browser_press", "browser_press", "Press a key, such as Enter.", Write, vec![("key", s("Key."), true)]),
        t(AgentBrowser, "agent_browser_check", "browser_check", "Check a checkbox.", Write, vec![("selector", s(SELECTOR), true)]),
        t(AgentBrowser, "agent_browser_select", "browser_select", "Choose options in a select element.", Write, vec![("selector", s(SELECTOR), true), ("values", json!({"type":"array","items":{"type":"string"}}), true)]),
        t(AgentBrowser, "agent_browser_scroll", "browser_scroll", "Scroll the page or an element.", Write, vec![("direction", json!({"type":"string","enum":["up","down","left","right"]}), false), ("amount", n("Pixels."), false), ("selector", s(SELECTOR), false)]),
        t(AgentBrowser, "agent_browser_back", "browser_back", "Go back.", Write, vec![]),
        t(AgentBrowser, "agent_browser_tab_switch", "browser_tab_switch", "Switch to a tab from browser_tab_list.", Write, vec![("tab", s("Tab ID or index."), true)]),
    ];
    // agent-browser keeps a daemon per session name; give the assistant its own.
    for tool in tools.iter_mut().filter(|t| t.driver == AgentBrowser) {
        tool.fixed.push(("session", json!("helios")));
    }
    tools
}

/// Apps the assistant must never start: shells and script hosts would turn a launch into
/// arbitrary code execution.
const BLOCKED_LAUNCH: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "wt",
    "windowsterminal",
    "conhost",
    "bash",
    "wsl",
    "wscript",
    "cscript",
    "mshta",
    "rundll32",
    "regsvr32",
    "regedit",
    "python",
    "pythonw",
    "py",
    "node",
    "msiexec",
    "certutil",
    "bitsadmin",
];

fn normal(text: &str) -> String {
    text.trim().trim_end_matches(".exe").to_ascii_lowercase().replace([' ', '-', '_'], "")
}

/// Text that names Helios itself. The assistant may not read or drive its own windows.
fn names_helios(text: &str) -> bool {
    let t = normal(text);
    t.contains("helios") || t.contains("aicompanion")
}

/// Rebuilds the arguments from the allowlist, applies our fixed values and refuses targets that
/// are off limits. Returns a short reason on refusal.
pub fn prepare(def: &ToolDef, args: &Value) -> Result<Value, String> {
    let mut out = allowlisted(def, args)?;
    refuse_helios(&out)?;
    match def.name {
        "desktop_launch" | "cua_launch_app" => refuse_unsafe_launch(&out)?,
        "browser_open" => refuse_unsafe_url(&out)?,
        "desktop_press" => refuse_system_shortcut(&out)?,
        _ => {}
    }
    for (key, value) in &def.fixed {
        out.insert((*key).to_string(), value.clone());
    }
    Ok(Value::Object(out))
}

/// Keeps only declared arguments; unknown or missing required ones are refused.
fn allowlisted(def: &ToolDef, args: &Value) -> Result<Map<String, Value>, String> {
    let given = args.as_object().ok_or("Arguments must be an object.")?;
    if args.to_string().len() > 16 * 1024 {
        return Err("Arguments are too large.".into());
    }
    if let Some(unknown) = given.keys().find(|k| !def.params.iter().any(|(n, _, _)| n == k)) {
        return Err(format!("Unknown argument: {unknown}."));
    }
    let mut out = Map::new();
    for (name, _, required) in &def.params {
        match given.get(*name).filter(|v| !v.is_null()) {
            Some(value) => {
                out.insert((*name).to_string(), value.clone());
            }
            None if *required => return Err(format!("Missing argument: {name}.")),
            None => {}
        }
    }
    Ok(out)
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn refuse_helios(args: &Map<String, Value>) -> Result<(), String> {
    let by_name = ["app", "title", "name"].iter().any(|key| names_helios(text(args, key)));
    let own = std::process::id();
    let by_pid = args.get("pid").and_then(Value::as_u64).is_some_and(|pid| pid == u64::from(own));
    let by_window = args.get("window_id").and_then(window_handle).and_then(window_process) == Some(own);
    if by_name || by_pid || by_window {
        return Err("Helios's own windows are off limits.".into());
    }
    Ok(())
}

/// A window id as either driver writes it: a number, or agent-desktop's "w-<handle>".
fn window_handle(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.trim_start_matches("w-").parse().ok())
}

/// The process that owns a window handle, if the handle is a live window.
#[cfg(windows)]
fn window_process(handle: u64) -> Option<u32> {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: an arbitrary handle is safe to query; an invalid one returns thread id 0.
    let thread = unsafe { GetWindowThreadProcessId(HWND(handle as usize as *mut _), Some(&mut pid)) };
    (thread != 0).then_some(pid)
}
#[cfg(not(windows))]
fn window_process(_: u64) -> Option<u32> {
    None
}

fn refuse_unsafe_launch(args: &Map<String, Value>) -> Result<(), String> {
    let app = if args.contains_key("app") { text(args, "app") } else { text(args, "name") };
    let base = normal(app.rsplit(['\\', '/']).next().unwrap_or(app));
    if app.contains(['\\', '/', ':']) || BLOCKED_LAUNCH.contains(&base.as_str()) {
        return Err("Only installed apps can be started by name; shells and script hosts are blocked.".into());
    }
    Ok(())
}

fn refuse_unsafe_url(args: &Map<String, Value>) -> Result<(), String> {
    if !url::Url::parse(text(args, "url")).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
        return Err("Only http and https pages can be opened.".into());
    }
    Ok(())
}

fn refuse_system_shortcut(args: &Map<String, Value>) -> Result<(), String> {
    let combo = text(args, "combo").to_ascii_lowercase();
    let system = ["win", "meta", "super"].iter().any(|key| combo.contains(key))
        || (combo.contains("delete") && combo.contains("alt"));
    if system {
        return Err("System shortcuts are blocked.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str) -> ToolDef {
        all().into_iter().find(|t| t.name == name).unwrap()
    }

    #[test]
    fn model_names_are_unique_and_every_required_param_is_declared() {
        let tools = all();
        let mut names: Vec<_> = tools.iter().map(|t| t.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tools.len());
        for t in &tools {
            let schema = t.input_schema();
            assert_eq!(schema["additionalProperties"], false);
            assert!(t.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{}", t.name);
        }
    }

    #[test]
    fn dangerous_driver_tools_are_never_exposed() {
        let remote: Vec<_> = all().iter().map(|t| t.remote).collect();
        for banned in [
            "desktop_clipboard_get",
            "desktop_mouse_down",
            "desktop_key_down",
            "desktop_batch",
            "desktop_sandbox_exec",
            "run_script",
            "run_steps",
            "clipboard_read",
            "set_config",
            "browser_set_input_files",
            "browser_download",
            "agent_browser_eval",
            "agent_browser_flow_run",
            "agent_browser_tools_profiles",
            "kill_app",
        ] {
            assert!(!remote.contains(&banned), "{banned} must stay hidden");
        }
    }

    #[test]
    fn arguments_are_rebuilt_from_the_allowlist() {
        let shot = def("desktop_screenshot");
        assert!(prepare(&shot, &json!({"app":"Notepad","output_path":"C:\\x.png"})).is_err());
        assert_eq!(prepare(&shot, &json!({"app":"Notepad"})).unwrap(), json!({"app":"Notepad"}));
        assert!(prepare(&def("desktop_press"), &json!({"combo":"ctrl+s","force":true})).is_err());
        assert!(prepare(&def("desktop_set_value"), &json!({"ref_id":"@s:e1"})).is_err(), "value is required");
        assert_eq!(
            prepare(&def("browser_open"), &json!({"url":"https://example.com"})).unwrap(),
            json!({"url":"https://example.com","session":"helios"})
        );
    }

    #[test]
    fn helios_shells_system_shortcuts_and_odd_urls_are_refused() {
        assert!(prepare(&def("desktop_snapshot"), &json!({"app":"Helios AI"})).is_err());
        assert!(prepare(&def("desktop_focus_window"), &json!({"title":"helios-ai"})).is_err());
        let own = std::process::id();
        assert!(prepare(&def("cua_get_window_state"), &json!({"pid":own,"window_id":1})).is_err());
        assert!(prepare(&def("cua_get_window_state"), &json!({"pid":own + 1,"window_id":0})).is_ok());
        assert_eq!(window_handle(&json!("w-460350")), Some(460350));
        for app in ["powershell", "cmd.exe", "C:\\Windows\\System32\\notepad.exe", "Windows Terminal"] {
            assert!(prepare(&def("desktop_launch"), &json!({ "app": app })).is_err(), "{app}");
        }
        assert!(prepare(&def("desktop_launch"), &json!({"app":"Notepad"})).is_ok());
        assert!(prepare(&def("cua_launch_app"), &json!({"name":"pwsh"})).is_err());
        assert!(prepare(&def("desktop_press"), &json!({"combo":"win+r"})).is_err());
        assert!(prepare(&def("desktop_press"), &json!({"combo":"ctrl+alt+delete"})).is_err());
        assert!(prepare(&def("desktop_press"), &json!({"combo":"enter"})).is_ok());
        for url in ["file:///C:/secret.txt", "javascript:alert(1)", "chrome://settings", "not a url"] {
            assert!(prepare(&def("browser_open"), &json!({ "url": url })).is_err(), "{url}");
        }
    }
}
