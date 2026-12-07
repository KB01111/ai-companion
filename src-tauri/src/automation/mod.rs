//! Conversation-scoped volatile automation authority. Construction never touches the desktop.
use crate::{
    agent::tools::{hash_params, ApprovalPreview, PreviewField},
    error::{AppError, AppResult},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
pub mod browser;
pub mod drivers;
pub mod native;
#[cfg(test)]
#[path = "tests.rs"]
mod provider_tests;
pub mod runtime;

pub fn denied() -> AppError {
    AppError::Security("Automation access changed, expired, stopped, or targets a protected surface. Select the target and observe again; handle sign-in and security prompts yourself.".into())
}
pub fn failed() -> AppError {
    AppError::InvalidInput(
        "Automation stopped or the selected target is unavailable. Inspect external state before repeating an action."
            .into(),
    )
}
pub fn protected(text: &str) -> bool {
    let text = text.to_lowercase().replace(['-', '_'], " ");
    [
        "password",
        "passwd",
        "sign in",
        "signin",
        "sign on",
        "log in",
        "login",
        "logout",
        "log out",
        "credential",
        "security",
        "authenticat",
        "authorize",
        "oauth",
        "two factor",
        "2fa",
        "passkey",
        "one time",
        "verification code",
        "recovery code",
        "bitwarden",
        "1password",
        "lastpass",
        "keepass",
        "helios",
        "ai companion",
        "approve",
        "permission",
        "consent",
        "uac",
        "certificate",
        "payment",
        "credit card",
        "checkout",
    ]
    .iter()
    .any(|p| text.contains(p))
}
pub fn allowed_url(raw: &str) -> AppResult<String> {
    let u = url::Url::parse(raw).map_err(|_| denied())?;
    let host = u.host_str().ok_or_else(denied)?.trim_end_matches('.');
    if raw.len() > 2048
        || u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || protected(raw)
        || host == "localhost"
        || !host.contains('.')
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.parse::<std::net::IpAddr>().is_ok()
    {
        return Err(denied());
    }
    Ok(u.to_string())
}

#[derive(Clone, serde::Serialize, serde::Deserialize, PartialEq, Debug)]
pub struct Binding {
    pub grant: String,
    pub target: String,
    pub observation: String,
}
fn check_boundary(prepared: &Binding, current: &Binding, revoked: bool, cancelled: bool) -> AppResult<()> {
    if prepared != current || revoked || cancelled {
        Err(denied())
    } else {
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Type, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: String,
    pub role: String,
    pub label: String,
    pub editable: bool,
}
#[derive(Clone, Serialize, Deserialize, Type, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub revision: String,
    pub location: String,
    pub elements: Vec<Element>,
    pub screenshot: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Type, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeTarget {
    pub window: String,
    pub pid: u32,
    pub created: String,
    pub executable: String,
    pub title: String,
    pub root_id: String,
}
#[derive(Clone, Serialize, Deserialize, Type, schemars::JsonSchema, Debug)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Navigate { url: String },
    Click { element: String },
    Fill { element: String, text: String },
    Invoke { element: String },
    Value { element: String, text: String },
}
impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Navigate { .. } => "Navigate",
            Self::Click { .. } => "Click",
            Self::Fill { .. } => "Fill",
            Self::Invoke { .. } => "Invoke",
            Self::Value { .. } => "Set value",
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Fill { text, .. } | Self::Value { text, .. } => Some(text),
            _ => None,
        }
    }
    pub fn element(&self) -> Option<&str> {
        match self {
            Self::Click { element }
            | Self::Fill { element, .. }
            | Self::Invoke { element }
            | Self::Value { element, .. } => Some(element),
            _ => None,
        }
    }
}
#[async_trait::async_trait]
pub trait Driver: Send {
    async fn observe(&mut self, token: &CancellationToken) -> AppResult<Observation>;
    async fn act(&mut self, action: &Action, observation: &Observation, token: &CancellationToken) -> AppResult<()>;
    async fn close(&mut self);
    fn browser(&self) -> bool;
}
struct Slot {
    id: String,
    identity: String,
    browser: bool,
    created: tokio::time::Instant,
    token: CancellationToken,
    driver: tokio::sync::Mutex<Box<dyn Driver>>,
    last: Mutex<Option<Observation>>,
    history: Mutex<Vec<String>>,
    retiring: AtomicBool,
    retain_history: AtomicBool,
    closed: CancellationToken,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct PreparedAction {
    binding: Binding,
    action: Action,
}
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AutomationView {
    pub target: String,
    pub grant: String,
    pub observation: Option<Observation>,
    pub history: Vec<String>,
    pub expires_in_seconds: u32,
}
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ActionPreview {
    pub id: String,
    pub hash: String,
    pub preview: ApprovalPreview,
}
struct Pending {
    owner: String,
    prepared: PreparedAction,
}
type WindowInventory = Option<(Instant, Vec<NativeTarget>)>;
#[derive(Clone)]
pub struct Registry {
    slots: Arc<Mutex<HashMap<String, Arc<Slot>>>>,
    pending: Arc<Mutex<HashMap<String, Pending>>>,
    targets: Arc<Mutex<WindowInventory>>,
    approvals: Arc<crate::agent::permissions::ApprovalManager>,
    retired: Arc<Mutex<HashMap<String, AutomationView>>>,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            slots: Arc::default(),
            pending: Arc::default(),
            targets: Arc::default(),
            approvals: Arc::new(crate::agent::permissions::ApprovalManager::new(Duration::from_secs(60))),
            retired: Arc::default(),
        }
    }
}
impl Registry {
    pub fn remember_targets(&self, targets: Vec<NativeTarget>) {
        *self.targets.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), targets));
    }
    pub fn validate_target(&self, target: &NativeTarget) -> AppResult<()> {
        if self
            .targets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(time, targets)| time.elapsed() < Duration::from_secs(60) && targets.contains(target))
        {
            Ok(())
        } else {
            Err(denied())
        }
    }
    fn slot(&self, owner: &str) -> AppResult<Arc<Slot>> {
        self.slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(owner)
            .filter(|s| !s.token.is_cancelled() && s.created.elapsed() < Duration::from_secs(900))
            .cloned()
            .ok_or_else(denied)
    }
    pub fn available(&self, owner: &str) -> bool {
        self.slot(owner).is_ok()
    }
    pub fn view(&self, owner: &str) -> Option<AutomationView> {
        let slot = self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(owner).cloned();
        slot.map(|s| AutomationView {
            target: s.identity.clone(),
            grant: s.id.clone(),
            observation: if !s.token.is_cancelled() && s.created.elapsed() < Duration::from_secs(900) {
                s.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
            } else {
                None
            },
            history: s.history.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),
            expires_in_seconds: if s.token.is_cancelled() {
                0
            } else {
                900u32.saturating_sub(s.created.elapsed().as_secs() as u32)
            },
        })
        .or_else(|| self.retired.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(owner).cloned())
    }
    fn begin_retire(&self, owner: &str, slot: Arc<Slot>, retain_history: bool, reason: &'static str) {
        if !retain_history {
            slot.retain_history.store(false, Ordering::SeqCst);
        }
        slot.token.cancel();
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, p| !(p.owner == owner && p.prepared.binding.grant == slot.id));
        self.approvals.cancel_run(&slot.id);
        self.approvals.forget_run(&slot.id);
        if slot.retiring.swap(true, Ordering::SeqCst) {
            return;
        }
        *slot.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let registry = self.clone();
        let owner = owner.to_string();
        tokio::spawn(async move {
            // Keep the exact entry reserved until the real process/transport has drained.
            slot.driver.lock().await.close().await;
            let mut slots = registry.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if slots.get(&owner).is_some_and(|current| Arc::ptr_eq(current, &slot)) {
                slots.remove(&owner);
                if slot.retain_history.load(Ordering::SeqCst) {
                    let mut history = slot.history.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                    history.push(reason.into());
                    if history.len() > 40 {
                        history.remove(0);
                    }
                    let mut retired = registry.retired.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if retired.len() >= 16 && !retired.contains_key(&owner) {
                        if let Some(key) = retired.keys().next().cloned() {
                            retired.remove(&key);
                        }
                    }
                    retired.insert(
                        owner,
                        AutomationView {
                            target: slot.identity.clone(),
                            grant: slot.id.clone(),
                            observation: None,
                            history,
                            expires_in_seconds: 0,
                        },
                    );
                }
            }
            slot.closed.cancel();
        });
    }
    async fn retire(&self, owner: &str, slot: Arc<Slot>, retain_history: bool, reason: &'static str) {
        self.begin_retire(owner, slot.clone(), retain_history, reason);
        slot.closed.cancelled().await;
    }
    pub async fn grant(&self, owner: &str, identity: String, driver: Box<dyn Driver>) -> AppResult<()> {
        self.drain(Some(owner)).await;
        let browser = driver.browser();
        let slot = Arc::new(Slot {
            id: uuid::Uuid::new_v4().to_string(),
            identity,
            browser,
            created: tokio::time::Instant::now(),
            token: CancellationToken::new(),
            driver: tokio::sync::Mutex::new(driver),
            last: Mutex::new(None),
            history: Mutex::new(vec!["Target granted for 15 minutes".into()]),
            retiring: AtomicBool::new(false),
            retain_history: AtomicBool::new(true),
            closed: CancellationToken::new(),
        });
        let accepted = {
            let mut slots = self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if slots.len() < 8 {
                slots.insert(owner.into(), slot.clone());
                true
            } else {
                false
            }
        };
        if !accepted {
            slot.token.cancel();
            slot.driver.lock().await.close().await;
            return Err(failed());
        }
        let token = slot.token.clone();
        let weak = Arc::downgrade(&slot);
        let registry = self.clone();
        let owner = owner.to_string();
        let deadline = slot.created + Duration::from_secs(900);
        tokio::spawn(async move {
            tokio::select! {biased;_=token.cancelled()=>{},_=tokio::time::sleep_until(deadline)=>{if let Some(slot)=weak.upgrade(){registry.retire(&owner,slot,true,"Target expired; select a target again").await;}}}
        });
        Ok(())
    }
    pub async fn drain(&self, owner: Option<&str>) {
        if owner.is_none() {
            *self.targets.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        let removed = {
            let slots = self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            slots
                .iter()
                .filter(|(k, _)| owner.is_none_or(|o| o == k.as_str()))
                .map(|(k, s)| {
                    s.retain_history.store(false, Ordering::SeqCst);
                    (k.clone(), s.clone())
                })
                .collect::<Vec<_>>()
        };
        self.retired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|id, _| owner.is_some_and(|o| id != o));
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, p| owner.is_some_and(|o| p.owner != o));
        for (id, slot) in &removed {
            self.begin_retire(id, slot.clone(), false, "Target stopped");
        }
        for (_, slot) in removed {
            slot.closed.cancelled().await;
        }
    }
    pub async fn observe(&self, owner: &str, cancel: &CancellationToken) -> AppResult<Observation> {
        let slot = self.slot(owner)?;
        let mut driver = slot.driver.lock().await;
        let op = slot.token.child_token();
        let result = {
            let operation = driver.observe(&op);
            tokio::pin!(operation);
            tokio::select! { biased;_=cancel.cancelled()=>{op.cancel();let _=operation.await;slot.token.cancel();Err(failed())},r=&mut operation=>r }
        };
        let result = result.and_then(|o| {
            if !self.slot(owner).is_ok_and(|current| Arc::ptr_eq(&current, &slot)) {
                return Err(denied());
            }
            *slot.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(o.clone());
            Ok(o)
        });
        drop(driver);
        if result.is_err() {
            self.retire(owner, slot, true, "Target stopped or unavailable; select a target again").await;
        }
        result
    }
    pub fn prepare(&self, owner: &str, action: Action) -> AppResult<(PreparedAction, ApprovalPreview)> {
        let slot = self.slot(owner)?;
        let o = slot.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().ok_or_else(denied)?;
        if slot.browser != matches!(action, Action::Navigate { .. } | Action::Click { .. } | Action::Fill { .. }) {
            return Err(denied());
        }
        if let Action::Navigate { url } = &action {
            allowed_url(url)?;
        }
        if let Some(text) = action.text() {
            if text.is_empty()
                || text.len() > 4096
                || text.chars().any(|c| c.is_control() && c != '\n')
                || protected(text)
            {
                return Err(denied());
            }
        }
        let element =
            action.element().map(|id| o.elements.iter().find(|e| e.id == id).ok_or_else(denied)).transpose()?;
        if element.is_some_and(|e| protected(&e.label))
            || (action.text().is_some() && element.is_none_or(|e| !e.editable))
        {
            return Err(denied());
        }
        let mut fields = vec![
            PreviewField { label: "Observation".into(), value: o.revision.clone() },
            PreviewField {
                label: "Element".into(),
                value: element.map(|e| format!("{}: {}", e.id, e.label)).unwrap_or_default(),
            },
        ];
        if let Some(text) = action.text() {
            fields.push(PreviewField { label: "Exact text".into(), value: text.into() });
        }
        if let Action::Navigate { url } = &action {
            fields.push(PreviewField { label: "URL".into(), value: url.clone() });
        }
        let preview=ApprovalPreview{action:action.name().into(),target:slot.identity.clone(),params:fields,effect:"Act only on this selected target. This may submit data, change or delete external state; inspect the exact action before approving.".into(),diff:None};
        Ok((
            PreparedAction {
                binding: Binding { grant: slot.id.clone(), target: slot.identity.clone(), observation: o.revision },
                action,
            },
            preview,
        ))
    }
    pub fn preview(&self, owner: &str, action: Action) -> AppResult<ActionPreview> {
        let (prepared, preview) = self.prepare(owner, action)?;
        let hash = hash_params(&serde_json::to_value(&prepared)?);
        let mut pending = self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.slot(owner)?.id != prepared.binding.grant {
            return Err(denied());
        }
        pending.retain(|_, p| p.owner != owner);
        if pending.len() >= 8 {
            return Err(failed());
        }
        self.approvals.forget_run(&prepared.binding.grant);
        let a = self.approvals.request(&prepared.binding.grant, &prepared.binding.grant, &hash);
        pending.insert(a.id.clone(), Pending { owner: owner.into(), prepared });
        Ok(ActionPreview { id: a.id, hash, preview })
    }
    pub async fn decide(
        &self,
        owner: &str,
        id: &str,
        hash: &str,
        approve: bool,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        let slot = self.slot(owner)?;
        self.approvals.resolve(
            id,
            &slot.id,
            hash,
            if approve {
                crate::agent::permissions::Decision::Approve
            } else {
                crate::agent::permissions::Decision::Reject
            },
        )?;
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)
            .filter(|p| p.owner == owner)
            .ok_or_else(denied)?;
        if !approve {
            return Ok(());
        }
        self.approvals.consume(id, &slot.id, &slot.id, hash)?;
        self.execute(owner, &pending.prepared, cancel).await
    }
    pub async fn execute(&self, owner: &str, prepared: &PreparedAction, cancel: &CancellationToken) -> AppResult<()> {
        let slot = self.slot(owner)?;
        let mut driver = slot.driver.lock().await;
        let op = slot.token.child_token();
        let result = async {
            let fresh = driver.observe(&op).await?;
            let current =
                Binding { grant: slot.id.clone(), target: slot.identity.clone(), observation: fresh.revision.clone() };
            check_boundary(
                &prepared.binding,
                &current,
                self.slot(owner).is_err(),
                cancel.is_cancelled() || slot.token.is_cancelled(),
            )?;
            driver.act(&prepared.action, &fresh, &op).await?;
            *slot.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            let fresh = driver.observe(&op).await?;
            *slot.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
            let mut h = slot.history.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            h.push(format!("{} completed; target reobserved", prepared.action.name()));
            if h.len() > 40 {
                h.remove(0);
            }
            Ok(())
        };
        let result = {
            tokio::pin!(result);
            tokio::select! { biased;_=cancel.cancelled()=>{op.cancel();let _=result.await;slot.token.cancel();Err(failed())},r=&mut result=>r }
        };
        drop(driver);
        if result.is_err() {
            self.retire(owner, slot, true, "Action stopped or target changed; select a target again").await;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_creation_identity_survives_json_without_js_number_precision() {
        let filetime = 134_000_123_456_789_123u64;
        assert!(filetime > 9_007_199_254_740_991);
        let target = NativeTarget {
            window: "1049284".into(),
            pid: 41234,
            created: format!("{}:{}", filetime >> 32, filetime as u32),
            executable: "C:\\Owned\\fixture.exe".into(),
            title: "Owned fixture".into(),
            root_id: "opaque-root".into(),
        };
        let registry = Registry::default();
        registry.remember_targets(vec![target.clone()]);
        let json = serde_json::to_value(&target).unwrap();
        assert!(json["created"].is_string());
        assert!(json["window"].is_string());
        let mut returned: NativeTarget = serde_json::from_value(json).unwrap();
        assert_eq!(target, returned);
        registry.validate_target(&returned).unwrap();
        returned.created.push('0');
        assert!(registry.validate_target(&returned).is_err());
    }
    #[test]
    fn automation_rejects_local_internal_auth_and_credential_urls() {
        for url in [
            "file:///C:/secrets",
            "javascript:alert(1)",
            "data:text/html,x",
            "chrome://settings",
            "https://user:pass@example.com",
            "https://example.com/login",
            "https://example.com/?token=secret",
            "http://127.0.0.1:1420",
            "https://localhost",
            "https://example.com/#password",
        ] {
            assert!(allowed_url(url).is_err(), "accepted {url}");
        }
        assert_eq!(allowed_url("https://example.com/docs").unwrap(), "https://example.com/docs");
    }
    #[test]
    fn automation_blocks_auth_security_and_self_approval_surfaces() {
        for text in [
            "Password",
            "Sign in",
            "Log in",
            "Windows Security",
            "Credential",
            "Helios AI",
            "Approve",
            "Two-factor",
            "Authenticator",
            "Bitwarden",
            "1Password",
            "UAC",
        ] {
            assert!(protected(text), "accepted {text}");
        }
        assert!(!protected("Save document"));
    }
    #[test]
    fn automation_exact_observation_grant_target_and_stop_are_required() {
        let original =
            Binding { grant: "grant-1".into(), target: "pid+creation+hwnd".into(), observation: "revision-1".into() };
        for changed in [
            Binding { grant: "grant-2".into(), ..original.clone() },
            Binding { target: "reused-pid".into(), ..original.clone() },
            Binding { observation: "revision-2".into(), ..original.clone() },
        ] {
            assert!(check_boundary(&original, &changed, false, false).is_err());
        }
        assert!(check_boundary(&original, &original, true, false).is_err());
        assert!(check_boundary(&original, &original, false, true).is_err());
        assert!(check_boundary(&original, &original, false, false).is_ok());
    }
}
