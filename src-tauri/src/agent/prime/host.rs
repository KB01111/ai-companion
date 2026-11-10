//! Execution receipts are minted only by the host broker. JSON carries no authority.
use super::PrimeRunContext;
use anyhow::{bail, ensure, Result};
use pa_core::kernel::{
    process::{
        KernelExecutionGuard, KernelExecutionOrigin, KernelExecutionReceipt, KernelHostLease,
        KernelHostRequestAuthorizer, KernelHostRequestContext, KernelSystemAuthority, KernelSystemOperation,
    },
    protocol::Request,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex, Weak,
    },
};
use tokio_util::sync::CancellationToken;

type OriginKey = (u64, String, String);
mod state;
pub(crate) use state::PythonStatePlan;
const MAX_ACTIVE_ORIGINS: usize = 64;
const MAX_HOST_REQUESTS: usize = 512;

pub(crate) struct ExecutionBudget {
    id: String,
    remaining: AtomicU32,
}
impl ExecutionBudget {
    pub(crate) fn new(id: String, executions: u32) -> Arc<Self> {
        Arc::new(Self { id, remaining: AtomicU32::new(executions) })
    }
    pub(crate) fn check_available(&self) -> Result<()> {
        ensure!(self.remaining.load(Ordering::SeqCst) > 0, "The shared Prime execution budget is exhausted");
        Ok(())
    }
    pub(crate) fn reserve(&self) -> Result<()> {
        self.remaining
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| remaining.checked_sub(1))
            .map_err(|_| anyhow::anyhow!("The shared Prime execution budget is exhausted"))?;
        Ok(())
    }
}

#[derive(Clone)]
struct Origin {
    tool_call_id: String,
    alive: CancellationToken,
    operations: Arc<HashSet<String>>,
    seen: Arc<Mutex<HashSet<String>>>,
}
#[derive(Default)]
struct Origins {
    active: Mutex<HashMap<OriginKey, Origin>>,
    claimed_calls: Mutex<HashSet<String>>,
}

#[derive(Clone)]
pub(crate) struct HostAuthority {
    context: Arc<PrimeRunContext>,
    budget: Arc<ExecutionBudget>,
    origins: Arc<Origins>,
    operations: Arc<HashSet<String>>,
    bootstrap_hash: String,
    state_execution_allowed: bool,
}
impl HostAuthority {
    pub(crate) fn cancellation(&self) -> &CancellationToken {
        self.context.cancel()
    }
    /// Called with resolved host policy, never settings or permissions supplied by the model.
    pub(crate) fn new(
        context: Arc<PrimeRunContext>,
        budget: Arc<ExecutionBudget>,
        operations: HashSet<String>,
        bootstrap_code: &str,
        state_execution_allowed: bool,
    ) -> Result<Arc<Self>> {
        context.check(None, None)?;
        ensure!(budget.id == context.identity().budget_id, "Execution budget belongs to another run family");
        ensure!(
            operations.len() <= 128
                && operations
                    .iter()
                    .all(|name| !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)),
            "Invalid host operation grants"
        );
        Ok(Arc::new(Self {
            context,
            budget,
            origins: Arc::new(Origins::default()),
            operations: Arc::new(operations),
            bootstrap_hash: request_hash(&Request::Execute { code: bootstrap_code.into() }),
            state_execution_allowed,
        }))
    }

    /// The broker calls this inside its approved execution body, after revalidation.
    pub(crate) fn after_broker_approval(
        &self,
        tool_call_id: &str,
        code: &str,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn KernelExecutionReceipt>> {
        ensure!(
            !tool_call_id.is_empty() && tool_call_id.len() <= 200 && !tool_call_id.chars().any(char::is_control),
            "Invalid originating tool call ID"
        );
        self.context.check(None, None)?;
        let mut claimed = self.origins.claimed_calls.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(
            claimed.len() < 256 && claimed.insert(tool_call_id.into()),
            "Originating tool call was replayed or its ledger is full"
        );
        self.issue(tool_call_id.into(), &Request::Execute { code: code.into() }, self.operations.clone(), cancel)
    }

    fn issue(
        &self,
        tool_call_id: String,
        request: &Request,
        operations: Arc<HashSet<String>>,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn KernelExecutionReceipt>> {
        self.context.check(None, Some(request))?;
        Ok(Arc::new(Receipt {
            owner: self.clone(),
            tool_call_id,
            request_hash: request_hash(request),
            operations,
            cancel,
            spent: AtomicBool::new(false),
        }))
    }

    fn host_lease(&self, context: &KernelHostRequestContext, data: &Value) -> Result<Arc<dyn KernelHostLease>> {
        self.context.check(None, None)?;
        let execution_id = context
            .execution_id
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Host request has no originating execution"))?;
        ensure!(!context.request_id.is_empty() && context.request_id.len() <= 200, "Invalid host request ID");
        let key = (context.process.generation, context.process.nonce.clone(), execution_id.clone());
        let origins = self.origins.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let origin = origins
            .get(&key)
            .ok_or_else(|| anyhow::anyhow!("Host request belongs to an unknown or retired execution"))?;
        ensure!(!origin.alive.is_cancelled(), "Originating execution ended");
        let operation =
            data.get("type").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("Missing host operation"))?;
        ensure!(origin.operations.contains(operation), "Host operation is outside the originating execution grants");
        let mut seen = origin.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(
            seen.len() < MAX_HOST_REQUESTS && seen.insert(context.request_id.clone()),
            "Host request was replayed or its execution budget is exhausted"
        );
        let lease = Arc::new(HostLease {
            context: context.clone(),
            owner: self.context.clone(),
            alive: origin.alive.clone(),
            _tool_call_id: origin.tool_call_id.clone(),
        });
        lease.check()?;
        Ok(lease)
    }
}

fn request_hash(request: &Request) -> String {
    crate::agent::tools::hash_params(&request.to_json())
}

struct Receipt {
    owner: HostAuthority,
    tool_call_id: String,
    request_hash: String,
    operations: Arc<HashSet<String>>,
    spent: AtomicBool,
    cancel: CancellationToken,
}
impl KernelExecutionReceipt for Receipt {
    fn validate(&self, request: &Request) -> Result<()> {
        self.owner.context.check(None, Some(request))?;
        ensure!(!self.cancel.is_cancelled(), "Originating tool execution was cancelled");
        ensure!(self.request_hash == request_hash(request), "Execution differs from its reviewed operation");
        Ok(())
    }
    fn bind(&self, origin: KernelExecutionOrigin, request: &Request) -> Result<Box<dyn KernelExecutionGuard>> {
        self.validate(request)?;
        ensure!(
            !origin.execution_id.is_empty() && !origin.process.nonce.is_empty(),
            "Incomplete owned execution origin"
        );
        ensure!(!self.spent.swap(true, Ordering::SeqCst), "Execution receipt was already consumed");
        let mut active = self.owner.origins.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.validate(request)?;
        let key = (origin.process.generation, origin.process.nonce, origin.execution_id);
        ensure!(
            active.len() < MAX_ACTIVE_ORIGINS && !active.contains_key(&key),
            "Execution origin registry is full or already claimed"
        );
        self.owner.budget.reserve()?;
        let alive = self.cancel.child_token();
        active.insert(
            key.clone(),
            Origin {
                tool_call_id: self.tool_call_id.clone(),
                alive: alive.clone(),
                operations: self.operations.clone(),
                seen: Arc::new(Mutex::new(HashSet::new())),
            },
        );
        Ok(Box::new(ExecutionGuard { origins: Arc::downgrade(&self.owner.origins), key, alive }))
    }
}
struct ExecutionGuard {
    origins: Weak<Origins>,
    key: OriginKey,
    alive: CancellationToken,
}
impl KernelExecutionGuard for ExecutionGuard {}
impl Drop for ExecutionGuard {
    fn drop(&mut self) {
        self.alive.cancel();
        if let Some(origins) = self.origins.upgrade() {
            origins.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.key);
        }
    }
}
struct HostLease {
    context: KernelHostRequestContext,
    owner: Arc<PrimeRunContext>,
    alive: CancellationToken,
    _tool_call_id: String,
}
impl KernelHostLease for HostLease {
    fn context(&self) -> &KernelHostRequestContext {
        &self.context
    }
    fn check(&self) -> Result<()> {
        self.owner.check(None, None)?;
        ensure!(!self.alive.is_cancelled(), "Originating execution ended while the host request was waiting");
        Ok(())
    }
}
impl KernelHostRequestAuthorizer for HostAuthority {
    fn authorize(&self, context: &KernelHostRequestContext, data: &Value) -> Result<()> {
        self.host_lease(context, data).map(|_| ())
    }
    fn authorize_lease(
        &self,
        context: &KernelHostRequestContext,
        data: &Value,
    ) -> Result<Option<Arc<dyn KernelHostLease>>> {
        Ok(Some(self.host_lease(context, data)?))
    }
}
impl KernelSystemAuthority for HostAuthority {
    fn receipt(&self, operation: KernelSystemOperation, request: &Request) -> Result<Arc<dyn KernelExecutionReceipt>> {
        match (operation, request) {
            (KernelSystemOperation::Bootstrap, Request::Execute { .. }) => {
                ensure!(request_hash(request) == self.bootstrap_hash, "Bootstrap differs from the trusted host runtime")
            }
            (KernelSystemOperation::Snapshot, Request::Snapshot { .. })
            | (KernelSystemOperation::Restore, Request::Restore { .. }) => ensure!(
                self.state_execution_allowed,
                "Runtime serialization/restoration requires a current contained execution grant"
            ),
            (KernelSystemOperation::Inspect, Request::ListNames | Request::McpStatus { .. }) => {
                ensure!(self.state_execution_allowed, "Kernel inspection requires a current contained execution grant")
            }
            _ => bail!("Invalid host system operation"),
        }
        // User reducers/imports cannot use a system operation to acquire host tools or models.
        self.issue(
            format!("system:{operation:?}"),
            request,
            Arc::new(HashSet::new()),
            self.context.cancel().child_token(),
        )
    }
}
