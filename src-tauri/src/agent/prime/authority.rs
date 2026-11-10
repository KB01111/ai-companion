//! Host-only immutable authority. A running interpreter can never be retargeted to another run.
use super::assets::{self, VerifiedPrimeAssets};
use anyhow::{bail, Context, Result};
use pa_core::kernel::{
    process::{KernelProcessControl, KernelProcessExit},
    protocol::Request,
};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrimeRunIdentity {
    pub(crate) run_id: String,
    pub(crate) profile_id: String,
    pub(crate) conversation_id: String,
    pub(crate) prime_session_id: String,
    pub(crate) branch_id: String,
    pub(crate) workspace_id: String,
    pub(crate) grants_revision: u64,
    pub(crate) budget_id: String,
}

pub(crate) struct PrimeRunContext {
    identity: PrimeRunIdentity,
    scope_id: uuid::Uuid,
    parent_scope_id: Option<uuid::Uuid>,
    parent: Option<Weak<PrimeRunContext>>,
    assets: Arc<VerifiedPrimeAssets>,
    scratch: PathBuf,
    checkout: Option<PathBuf>,
    // Exists only during the fixed host checkout preparation; never inherited by agents.
    preparation_source: Option<PathBuf>,
    preparation_files: Vec<PathBuf>,
    preparation_directories: Vec<PathBuf>,
    cancel: CancellationToken,
    processes: Mutex<Vec<ProcessRecord>>,
    starting: AtomicUsize,
    starts_settled: tokio::sync::Notify,
    directory_leases: Mutex<Vec<File>>,
}
type Completion = tokio::sync::watch::Receiver<Option<std::result::Result<KernelProcessExit, String>>>;
struct ProcessRecord {
    control: Weak<dyn KernelProcessControl>,
    completion: Completion,
}

/// Owned by the blocking launcher, including an unclaimed/dropped async launch.
/// Every ancestor keeps its startup admission until native ownership is settled.
pub(super) struct StartingProcess {
    owners: Vec<Arc<PrimeRunContext>>,
}
impl Drop for StartingProcess {
    fn drop(&mut self) {
        for owner in &self.owners {
            let previous = owner.starting.fetch_sub(1, Ordering::SeqCst);
            debug_assert!(previous > 0);
            owner.starts_settled.notify_waiters();
        }
    }
}
impl PrimeRunContext {
    /// Called only by the host authorization/broker layer with host-created private directories.
    /// No Serde/Tauri constructor exists. The original repository is used only as a deny boundary.
    pub(crate) fn from_host_authorization(
        identity: PrimeRunIdentity,
        assets: Arc<VerifiedPrimeAssets>,
        scratch: &Path,
        private_checkout: Option<&Path>,
        original_repository: Option<&Path>,
        run_cancel: CancellationToken,
    ) -> Result<Arc<Self>> {
        if [
            &identity.run_id,
            &identity.profile_id,
            &identity.conversation_id,
            &identity.prime_session_id,
            &identity.branch_id,
            &identity.workspace_id,
            &identity.budget_id,
        ]
        .iter()
        .any(|id| id.is_empty() || id.len() > 256 || id.chars().any(char::is_control))
        {
            bail!("Prime requires a complete host execution identity");
        }
        assets::check(&run_cancel)?;
        let mut directory_leases = assets::lock_private_ancestors(scratch)?;
        let scratch = dunce::canonicalize(scratch)?;
        let checkout = private_checkout.map(dunce::canonicalize).transpose()?;
        if let Some(checkout) = &checkout {
            directory_leases.extend(assets::lock_private_ancestors(checkout)?);
        }
        let original = original_repository.map(dunce::canonicalize).transpose()?;
        for writable in std::iter::once(&scratch).chain(checkout.iter()) {
            if assets::within(writable, assets.root()) || assets::within(assets.root(), writable) {
                bail!("Prime private directories overlap the immutable runtime");
            }
            if original
                .as_ref()
                .is_some_and(|original| assets::within(writable, original) || assets::within(original, writable))
            {
                bail!("An arbitrary Prime kernel cannot receive the original repository; prepare a separate private checkout");
            }
        }
        Ok(Arc::new(Self {
            identity,
            scope_id: uuid::Uuid::new_v4(),
            parent_scope_id: None,
            parent: None,
            assets,
            scratch,
            checkout,
            preparation_source: None,
            preparation_files: vec![],
            preparation_directories: vec![],
            cancel: run_cancel.child_token(),
            processes: Mutex::new(Vec::new()),
            starting: AtomicUsize::new(0),
            starts_settled: tokio::sync::Notify::new(),
            directory_leases: Mutex::new(directory_leases),
        }))
    }
    pub(super) fn for_checkout_preparation(
        identity: PrimeRunIdentity,
        assets: Arc<VerifiedPrimeAssets>,
        scratch: &Path,
        target: &Path,
        original: &Path,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>> {
        let mut context =
            Self::from_host_authorization(identity, assets, scratch, Some(target), Some(original), cancel)?;
        let source = original.join(".git");
        let leases = assets::lock_private_ancestors(&source)
            .context("Coding requires a standalone repository with a plain .git directory")?;
        let source = dunce::canonicalize(source)?;
        anyhow::ensure!(
            !source.join("objects/info/alternates").exists(),
            "Shared Git object stores require a standalone repository"
        );
        let mut source_leases = leases;
        let mut files = Vec::new();
        let mut directories = vec![source.clone()];
        let mut pending = vec![source.join("refs"), source.join("objects")];
        let mut total = 0u64;
        let mut entries = 0usize;
        let started = std::time::Instant::now();
        for name in ["HEAD", "packed-refs"] {
            let path = source.join(name);
            if path.try_exists()? {
                let file = assets::open_plain(&path)?;
                anyhow::ensure!(file.metadata()?.is_file(), "Git reference is not an ordinary file");
                anyhow::ensure!(file.metadata()?.len() <= 4 * 1024 * 1024, "Git reference exceeds its byte limit");
                total += file.metadata()?.len();
                files.push(path);
                source_leases.push(file);
            }
        }
        anyhow::ensure!(source.join("HEAD").exists(), "Coding requires a repository with committed HEAD");
        while let Some(directory) = pending.pop() {
            assets::check(context.cancel())?;
            anyhow::ensure!(
                started.elapsed() < std::time::Duration::from_secs(50),
                "Repository inventory exceeded its time limit"
            );
            let lease = assets::open_plain(&directory)?;
            anyhow::ensure!(lease.metadata()?.is_dir(), "Git object/reference parent is not an ordinary directory");
            source_leases.push(lease);
            directories.push(directory.clone());
            anyhow::ensure!(directories.len() <= 20000, "Repository directory inventory exceeds its limit");
            for entry in std::fs::read_dir(&directory)? {
                assets::check(context.cancel())?;
                entries += 1;
                anyhow::ensure!(
                    entries <= 120000 && started.elapsed() < std::time::Duration::from_secs(50),
                    "Repository inventory exceeds its entry/time limit"
                );
                let entry = entry?;
                if entry.file_name().to_string_lossy().ends_with(".lock") {
                    continue;
                }
                let path = entry.path();
                let metadata = crate::analysis::runtime::plain_metadata(&path)?;
                if metadata.is_dir() {
                    pending.push(path);
                    continue;
                }
                let file = assets::open_plain(&path)?;
                anyhow::ensure!(
                    file.metadata()?.is_file() && file.metadata()?.len() <= 128 * 1024 * 1024,
                    "Git object exceeds the ordinary-file limit"
                );
                total += file.metadata()?.len();
                anyhow::ensure!(
                    total <= 512 * 1024 * 1024 && files.len() < 100000,
                    "Repository source inventory exceeds its byte/file limit"
                );
                files.push(path);
                source_leases.push(file);
            }
        }
        let prepared = Arc::get_mut(&mut context).expect("new private preparation context");
        prepared.directory_leases.get_mut().unwrap().extend(source_leases);
        prepared.preparation_source = Some(source);
        prepared.preparation_files = files;
        prepared.preparation_directories = directories;
        Ok(context)
    }
    pub(super) fn preparation_source(&self) -> Option<&Path> {
        self.preparation_source.as_deref()
    }
    pub(super) fn preparation_files(&self) -> &[PathBuf] {
        &self.preparation_files
    }
    pub(super) fn preparation_directories(&self) -> &[PathBuf] {
        &self.preparation_directories
    }
    pub(crate) fn identity(&self) -> &PrimeRunIdentity {
        &self.identity
    }
    pub(crate) fn child_session(self: &Arc<Self>, prime_session_id: String, scratch: &Path) -> Result<Arc<Self>> {
        self.check(None, None)?;
        anyhow::ensure!(self.preparation_source.is_none(), "Repository preparation cannot create agent sessions");
        let scratch = dunce::canonicalize(scratch)?;
        anyhow::ensure!(
            scratch != self.scratch && assets::within(&scratch, &self.scratch),
            "Child scratch must be inside the original private session"
        );
        let mut identity = self.identity.clone();
        anyhow::ensure!(
            prime_session_id != identity.prime_session_id,
            "A child requires its own Prime session identity"
        );
        identity.prime_session_id = prime_session_id;
        let mut child = Self::from_host_authorization(
            identity,
            self.assets.clone(),
            &scratch,
            Some(self.cwd()),
            None,
            self.cancel.clone(),
        )?;
        let child_scope = Arc::get_mut(&mut child).expect("new private child scope");
        child_scope.parent_scope_id = Some(self.scope_id);
        child_scope.parent = Some(Arc::downgrade(self));
        Ok(child)
    }
    pub(crate) fn is_child_of(&self, parent: &Self) -> bool {
        let mut expected = parent.identity.clone();
        expected.prime_session_id = self.identity.prime_session_id.clone();
        self.parent_scope_id == Some(parent.scope_id)
            && self.parent.as_ref().and_then(Weak::upgrade).is_some_and(|owner| std::ptr::eq(owner.as_ref(), parent))
            && self.identity == expected
            && Arc::ptr_eq(&self.assets, &parent.assets)
    }
    pub(crate) fn scope_id(&self) -> uuid::Uuid {
        self.scope_id
    }
    pub(crate) fn assets(&self) -> &Arc<VerifiedPrimeAssets> {
        &self.assets
    }
    pub(crate) fn scratch(&self) -> &Path {
        &self.scratch
    }
    pub(crate) fn cwd(&self) -> &Path {
        self.checkout.as_deref().unwrap_or(&self.scratch)
    }
    pub(super) fn writable(&self) -> Vec<PathBuf> {
        std::iter::once(self.scratch.clone()).chain(self.checkout.clone()).collect()
    }
    pub(crate) fn cancel(&self) -> &CancellationToken {
        &self.cancel
    }
    pub(super) fn check(&self, session_id: Option<&str>, request: Option<&Request>) -> Result<()> {
        assets::check(&self.cancel)?;
        if session_id.is_some_and(|id| id != self.identity.prime_session_id) {
            bail!("Prime kernel belongs to another runtime session");
        }
        match request {
            Some(Request::Restore { path, .. }) => self.check_state_path(Path::new(path))?,
            Some(Request::Snapshot { path, manifest_path, .. }) => {
                self.check_state_path(Path::new(path))?;
                self.check_state_path(Path::new(manifest_path))?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn check_state_path(&self, path: &Path) -> Result<()> {
        // Restoring dill and serializing user objects both execute code. The lease must remain
        // live, and their files belong to this private session, never a project prompt path.
        assets::check(&self.cancel)?;
        let parent = path.parent().context("Prime checkpoint has no private parent")?;
        let _leases = assets::lock_private_ancestors(parent)?;
        let parent = dunce::canonicalize(parent)?;
        let name = path.file_name().context("Prime checkpoint has no file name")?.to_string_lossy();
        crate::analysis::runtime::safe_relative(&name)?;
        if !assets::within(&parent, &self.scratch) {
            bail!("Prime checkpoint is outside the authorized session scratch");
        }
        if path.exists() {
            let _file = assets::open_plain(path)?;
        }
        Ok(())
    }
    pub(super) fn register(&self, process: Arc<dyn KernelProcessControl>, completion: Completion) -> Result<()> {
        let mut processes = self.processes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.cancel.is_cancelled() || processes.len() >= 64 {
            process.terminate_tree();
            bail!("Prime execution lease is revoked or its retained process ledger is full");
        }
        if let Some(parent) = &self.parent {
            let Some(parent) = parent.upgrade() else {
                process.terminate_tree();
                bail!("The originating Prime parent run no longer exists");
            };
            // Retain a completion witness at every ancestor, without retaining
            // Control/context cycles. A local failed drain cannot hide from the run.
            parent.register(process.clone(), completion.clone())?;
        }
        // The completion channel survives Control/supervisor release without keeping an
        // Arc<Control> -> Arc<context> cycle. Never discard an unacknowledged failure.
        processes.push(ProcessRecord { control: Arc::downgrade(&process), completion });
        Ok(())
    }
    pub(super) fn reserve_start(self: &Arc<Self>) -> Result<StartingProcess> {
        let mut reservation = StartingProcess { owners: vec![] };
        let mut next = Some(self.clone());
        while let Some(owner) = next {
            // The same gate serializes reservation with registration/revocation.
            let records = owner.processes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if owner.cancel.is_cancelled() || records.len().saturating_add(owner.starting.load(Ordering::SeqCst)) >= 64
            {
                bail!("Prime startup lease is revoked or its process ledger is full");
            }
            next = owner
                .parent
                .as_ref()
                .map(|parent| parent.upgrade().context("The originating Prime parent run no longer exists"))
                .transpose()?;
            owner.starting.fetch_add(1, Ordering::SeqCst);
            drop(records);
            reservation.owners.push(owner);
        }
        Ok(reservation)
    }
    pub(crate) fn revoke(&self) {
        self.cancel.cancel();
        let processes = self.processes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for process in processes.iter().filter_map(|record| record.control.upgrade()) {
            process.terminate_tree();
        }
    }
    pub(crate) async fn revoke_and_drain(&self) -> Result<()> {
        self.revoke();
        let drain = async {
            // A start may still be queued before its native process/control exists.
            // Revocation closes new admission; wait for those starts before taking
            // the final ledger snapshot or releasing any directory namespace.
            loop {
                let settled = self.starts_settled.notified();
                tokio::pin!(settled);
                settled.as_mut().enable();
                if self.starting.load(Ordering::SeqCst) == 0 {
                    break;
                }
                settled.await;
            }
            let processes = self
                .processes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|record| record.completion.clone())
                .collect::<Vec<_>>();
            #[cfg(all(test, feature = "prime-runtime-mxc-tests"))]
            eprintln!("prime_revoke_drain_registered_waiters={}", processes.len());
            for mut completion in processes {
                loop {
                    if let Some(result) = completion.borrow().clone() {
                        result.map_err(anyhow::Error::msg)?;
                        break;
                    }
                    completion.changed().await.context("Prime lost its owned process completion record")?;
                }
            }
            Ok::<(), anyhow::Error>(())
        };
        tokio::time::timeout(std::time::Duration::from_secs(4), drain)
            .await
            .context("Prime process tree did not drain within the host cleanup bound")??;
        self.processes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        // Revocation closes admission before the ledger is drained. Retained
        // manager/supervisor objects cannot reuse this authority, but may still
        // hold its Arc after successful process/pipe completion. Release private
        // namespace pins now so cleanup does not race those objects' destruction.
        // Failures above retain these leases and all immutable asset leases.
        self.directory_leases.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        Ok(())
    }
}
impl Drop for PrimeRunContext {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(in crate::agent::prime) fn identity() -> PrimeRunIdentity {
        PrimeRunIdentity {
            run_id: "run".into(),
            profile_id: "coding".into(),
            conversation_id: "conversation".into(),
            prime_session_id: "conversation".into(),
            branch_id: "branch".into(),
            workspace_id: "workspace".into(),
            grants_revision: 1,
            budget_id: "budget".into(),
        }
    }
    #[test]
    fn prime_scope_does_not_grant_original_or_runtime_and_revocation_stops_restore() {
        let (root, manifest) = super::super::assets::tests::fixture();
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let original = tempfile::tempdir().unwrap();
        assert!(PrimeRunContext::from_host_authorization(
            identity(),
            assets.clone(),
            root.path(),
            None,
            None,
            CancellationToken::new()
        )
        .is_err());
        assert!(PrimeRunContext::from_host_authorization(
            identity(),
            assets.clone(),
            scratch.path(),
            Some(original.path()),
            Some(original.path()),
            CancellationToken::new()
        )
        .is_err());
        let context = PrimeRunContext::from_host_authorization(
            identity(),
            assets,
            scratch.path(),
            None,
            Some(original.path()),
            CancellationToken::new(),
        )
        .unwrap();
        assert!(context.check(Some("another-conversation"), None).is_err());
        let restore = Request::Restore {
            path: scratch.path().join("state.dill").to_string_lossy().into(),
            max_bytes: 1024,
            max_variable_bytes: 1024,
        };
        context.check(Some("conversation"), Some(&restore)).unwrap();
        context.revoke();
        assert!(context.check(Some("conversation"), Some(&restore)).is_err());
    }

    #[test]
    fn prime_session_identity_is_distinct_from_its_visible_conversation_owner() {
        let (root, manifest) = super::super::assets::tests::fixture();
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let mut owner = identity();
        owner.prime_session_id = "prime-internal-session".into();
        let context = PrimeRunContext::from_host_authorization(
            owner,
            assets,
            scratch.path(),
            None,
            None,
            CancellationToken::new(),
        )
        .unwrap();
        assert_eq!(context.identity().conversation_id, "conversation");
        assert!(context.check(Some("prime-internal-session"), None).is_ok());
        assert!(context.check(Some("conversation"), None).is_err());
    }

    #[tokio::test]
    async fn prime_private_namespace_is_released_after_successful_drain_even_with_retained_context() {
        let (root, manifest) = super::super::assets::tests::fixture();
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let parent = PrimeRunContext::from_host_authorization(
            identity(),
            assets,
            scratch.path(),
            None,
            None,
            CancellationToken::new(),
        )
        .unwrap();
        let directory = scratch.path().join("finished-command");
        std::fs::create_dir(&directory).unwrap();
        let child = parent.child_session("finished-command".into(), &directory).unwrap();
        let retained = child.clone();
        assert!(std::fs::remove_dir(&directory).is_err(), "a live run must pin its private namespace");
        child.revoke_and_drain().await.unwrap();
        drop(child);
        assert!(retained.check(None, None).is_err(), "retained host objects cannot revive drained authority");
        std::fs::remove_dir(&directory)
            .expect("a drained context must release private directory leases before cleanup");
        assert!(parent.check(None, None).is_ok());
    }

    #[test]
    fn prime_private_directory_lease_allows_checkpoint_replace_but_prevents_namespace_rename() {
        let (root, manifest) = super::super::assets::tests::fixture();
        let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let context = PrimeRunContext::from_host_authorization(
            identity(),
            assets,
            scratch.path(),
            None,
            None,
            CancellationToken::new(),
        )
        .unwrap();
        let temporary = scratch.path().join("namespace.dill.tmp");
        let checkpoint = scratch.path().join("namespace.dill");
        std::fs::write(&checkpoint, b"previous checkpoint").unwrap();
        std::fs::write(&temporary, b"authorized checkpoint").unwrap();
        std::fs::rename(&temporary, &checkpoint).expect("private child replace must remain authorized");
        assert_eq!(std::fs::read(&checkpoint).unwrap(), b"authorized checkpoint");
        assert!(
            std::fs::rename(scratch.path(), scratch.path().with_extension("moved")).is_err(),
            "the leased directory identity must stay pinned"
        );
        drop(context);
    }

    #[tokio::test]
    async fn prime_revocation_keeps_owned_control_until_drain_result() {
        use pa_core::kernel::process::{KernelProcessExit, KernelProcessIdentity, ProcessFuture};
        struct FinishingControl {
            identity: KernelProcessIdentity,
            retained: Mutex<Option<Arc<FinishingControl>>>,
            completion: tokio::sync::watch::Sender<Option<std::result::Result<KernelProcessExit, String>>>,
        }
        impl KernelProcessControl for FinishingControl {
            fn identity(&self) -> &KernelProcessIdentity {
                &self.identity
            }
            fn diagnostic_pid(&self) -> Option<u32> {
                None
            }
            fn interrupt(&self) -> Result<()> {
                Ok(())
            }
            fn terminate_tree(&self) {
                // Simulate the supervisor/manager releasing its last control immediately
                // when revocation is delivered. The caller still must observe its drain.
                let _ = self.completion.send(Some(Err("owned cleanup failed".into())));
                self.retained.lock().unwrap().take();
            }
            fn wait(self: Arc<Self>) -> ProcessFuture<KernelProcessExit> {
                Box::pin(async move { bail!("owned cleanup failed") })
            }
        }
        for nested in [false, true] {
            let (root, manifest) = super::super::assets::tests::fixture();
            let assets = VerifiedPrimeAssets::verify(root.path(), manifest, &CancellationToken::new()).unwrap();
            let scratch = tempfile::tempdir().unwrap();
            let context = PrimeRunContext::from_host_authorization(
                identity(),
                assets,
                scratch.path(),
                None,
                None,
                CancellationToken::new(),
            )
            .unwrap();
            let authority = if nested {
                let path = scratch.path().join("nested-command");
                std::fs::create_dir(&path).unwrap();
                context.child_session("nested-command".into(), &path).unwrap()
            } else {
                context.clone()
            };
            let (completion, completed) = tokio::sync::watch::channel(None);
            let control = Arc::new(FinishingControl {
                identity: KernelProcessIdentity { generation: 1, nonce: "owned".into() },
                retained: Mutex::new(None),
                completion,
            });
            *control.retained.lock().unwrap() = Some(control.clone());
            let retired = Arc::downgrade(&control);
            authority.register(control.clone(), completed).unwrap();
            drop(control);
            context.revoke();
            assert!(retired.upgrade().is_none(), "the finished control need not retain the context");
            let error = context.revoke_and_drain().await.expect_err("the owned cleanup result must not disappear");
            assert!(error.to_string().contains("owned cleanup failed"));
            assert!(
                std::fs::remove_dir(authority.scratch()).is_err(),
                "a failed drain must retain its namespace lease"
            );
        }
    }
}
