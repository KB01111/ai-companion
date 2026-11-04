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
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
pub mod browser;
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
    created: Instant,
    token: CancellationToken,
    driver: tokio::sync::Mutex<Box<dyn Driver>>,
    last: Mutex<Option<Observation>>,
    history: Mutex<Vec<String>>,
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
pub struct Registry {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    pending: Mutex<HashMap<String, Pending>>,
    targets: Mutex<Option<(Instant, Vec<NativeTarget>)>>,
    approvals: crate::agent::permissions::ApprovalManager,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            slots: Mutex::default(),
            pending: Mutex::default(),
            targets: Mutex::default(),
            approvals: crate::agent::permissions::ApprovalManager::new(Duration::from_secs(60)),
        }
    }
}
impl Registry {
    pub fn remember_targets(&self, targets: Vec<NativeTarget>) {
        *self.targets.lock().unwrap() = Some((Instant::now(), targets));
    }
    pub fn validate_target(&self, target: &NativeTarget) -> AppResult<()> {
        if self
            .targets
            .lock()
            .unwrap()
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
            .unwrap()
            .get(owner)
            .filter(|s| !s.token.is_cancelled() && s.created.elapsed() < Duration::from_secs(900))
            .cloned()
            .ok_or_else(denied)
    }
    pub fn available(&self, owner: &str) -> bool {
        self.slot(owner).is_ok()
    }
    pub fn view(&self, owner: &str) -> Option<AutomationView> {
        self.slot(owner).ok().map(|s| AutomationView {
            target: s.identity.clone(),
            grant: s.id.clone(),
            observation: s.last.lock().unwrap().clone(),
            history: s.history.lock().unwrap().clone(),
            expires_in_seconds: 900u32.saturating_sub(s.created.elapsed().as_secs() as u32),
        })
    }
    pub async fn grant(&self, owner: &str, identity: String, driver: Box<dyn Driver>) -> AppResult<()> {
        self.drain(Some(owner)).await;
        let browser = driver.browser();
        let slot = Arc::new(Slot {
            id: uuid::Uuid::new_v4().to_string(),
            identity,
            browser,
            created: Instant::now(),
            token: CancellationToken::new(),
            driver: tokio::sync::Mutex::new(driver),
            last: Mutex::new(None),
            history: Mutex::new(vec!["Target granted for 15 minutes".into()]),
        });
        let accepted = {
            let mut slots = self.slots.lock().unwrap();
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
        tokio::spawn(async move {
            tokio::select! {biased;_=token.cancelled()=>{},_=tokio::time::sleep(Duration::from_secs(900))=>{if let Some(slot)=weak.upgrade(){slot.token.cancel();slot.driver.lock().await.close().await;}}}
        });
        Ok(())
    }
    pub async fn drain(&self, owner: Option<&str>) {
        if owner.is_none() {
            *self.targets.lock().unwrap() = None;
        }
        let removed = {
            let mut slots = self.slots.lock().unwrap();
            let keys = slots.keys().filter(|k| owner.is_none_or(|o| o == k.as_str())).cloned().collect::<Vec<_>>();
            keys.into_iter().filter_map(|k| slots.remove(&k)).collect::<Vec<_>>()
        };
        self.pending.lock().unwrap().retain(|_, p| owner.is_some_and(|o| p.owner != o));
        for slot in &removed {
            slot.token.cancel();
            self.approvals.cancel_run(&slot.id);
        }
        for slot in removed {
            slot.driver.lock().await.close().await;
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
        match result {
            Ok(o) => {
                self.slot(owner)?;
                *slot.last.lock().unwrap() = Some(o.clone());
                Ok(o)
            }
            Err(e) => {
                slot.token.cancel();
                driver.close().await;
                Err(e)
            }
        }
    }
    pub fn prepare(&self, owner: &str, action: Action) -> AppResult<(PreparedAction, ApprovalPreview)> {
        let slot = self.slot(owner)?;
        let o = slot.last.lock().unwrap().clone().ok_or_else(denied)?;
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
        let a = self.approvals.request(&prepared.binding.grant, &prepared.binding.grant, &hash);
        let mut pending = self.pending.lock().unwrap();
        pending.retain(|_, p| p.owner != owner);
        if pending.len() >= 8 {
            return Err(failed());
        }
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
        let pending = self.pending.lock().unwrap().remove(id).filter(|p| p.owner == owner).ok_or_else(denied)?;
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
            *slot.last.lock().unwrap() = None;
            let fresh = driver.observe(&op).await?;
            *slot.last.lock().unwrap() = Some(fresh);
            let mut h = slot.history.lock().unwrap();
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
        if result.is_err() {
            slot.token.cancel();
            *slot.last.lock().unwrap() = None;
            driver.close().await;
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
