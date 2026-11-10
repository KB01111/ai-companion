//! Host-selected repository preparation. No model code runs with the source read grant.
use super::{
    host::{ExecutionBudget, HostAuthority},
    MxcKernelLauncher, PrimeRunContext, PrimeRunIdentity, VerifiedPrimeAssets,
};
use anyhow::{Context, Result};
use base64::Engine;
use pa_core::kernel::{
    manager::ReplKernelManager,
    shared::{ExecuteOptions, ExecuteStatus, KernelManagerOptions},
    AbortSignal,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

const PROGRAM: &str = include_str!("checkout_prepare.py");

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PreparationEvidence {
    pub base_revision: String,
    pub file_count: u32,
    pub copied_object_bytes: u64,
    pub uncommitted_changes_included: bool,
}

pub(crate) struct PreparedCheckout {
    pub id: String,
    pub conversation_id: String,
    pub original: PathBuf,
    pub root: PathBuf,
    pub checkout: PathBuf,
    pub evidence: PreparationEvidence,
    pub baseline_hash: String,
    pub revision: i64,
}

struct PreparationOwner {
    id: uuid::Uuid,
    conversation: String,
    branch: String,
    profile_revision: u64,
    revision: i64,
}

/// The runtime supplies a freshly reserved authoritative row and keeps this work
/// owned until the Job, inventory worker, sealing worker and pipes have drained.
pub(crate) async fn prepare_registered(
    assets: Arc<VerifiedPrimeAssets>,
    private_parent: &Path,
    record: &crate::storage::coding_workspaces::CodingWorkspace,
    cancel: CancellationToken,
) -> Result<PreparedCheckout> {
    let id = uuid::Uuid::parse_str(&record.id)?;
    anyhow::ensure!(
        id.to_string() == record.id
            && record.branch_id == format!("coding:{id}")
            && record.status == crate::storage::coding_workspaces::CheckoutStatus::Preparing,
        "Coding checkout reservation is invalid"
    );
    anyhow::ensure!(
        record.runtime_identity == assets.identity(),
        "Coding checkout reservation belongs to another runtime"
    );
    let revision = u64::try_from(record.profile_revision)?;
    anyhow::ensure!(revision > 0, "Coding checkout profile revision is invalid");
    prepare_inner(
        assets,
        private_parent,
        Path::new(&record.original_path),
        PreparationOwner {
            id,
            conversation: record.conversation_id.clone(),
            branch: record.branch_id.clone(),
            profile_revision: revision,
            revision: record.revision,
        },
        cancel,
    )
    .await
}

async fn prepare_inner(
    assets: Arc<VerifiedPrimeAssets>,
    private_parent: &Path,
    original: &Path,
    owner: PreparationOwner,
    cancel: CancellationToken,
) -> Result<PreparedCheckout> {
    super::assets::check(&cancel)?;
    let original = dunce::canonicalize(original)?;
    let parent_leases = super::assets::lock_private_ancestors(private_parent)?;
    let private_parent = dunce::canonicalize(private_parent)?;
    anyhow::ensure!(
        !super::assets::within(&private_parent, &original) && !super::assets::within(&original, &private_parent),
        "Private checkout storage overlaps the original repository"
    );
    let id = owner.id.to_string();
    let root = private_parent.join(&id);
    std::fs::create_dir(&root)?;
    super::checkout_lifecycle::initialize(&root, owner.id, &owner.conversation)?;
    let checkout = root.join("checkout");
    let scratch = root.join("preparation");
    std::fs::create_dir(&checkout)?;
    std::fs::create_dir(&scratch)?;
    let internal_run = format!("checkout-{id}");
    let identity = PrimeRunIdentity {
        run_id: internal_run.clone(),
        profile_id: "coding".into(),
        conversation_id: owner.conversation.clone(),
        prime_session_id: internal_run.clone(),
        branch_id: owner.branch,
        workspace_id: id.clone(),
        grants_revision: owner.profile_revision,
        budget_id: internal_run.clone(),
    };
    let (inventory_scratch, inventory_checkout, inventory_original, inventory_cancel) =
        (scratch.clone(), checkout.clone(), original.clone(), cancel.clone());
    let context = match tokio::task::spawn_blocking(move || {
        PrimeRunContext::for_checkout_preparation(
            identity,
            assets,
            &inventory_scratch,
            &inventory_checkout,
            &inventory_original,
            inventory_cancel,
        )
    })
    .await
    {
        Ok(context) => context,
        Err(error) => Err(anyhow::anyhow!("Repository inventory task failed: {error}")),
    };
    let context = match context {
        Ok(context) => context,
        Err(error) => {
            std::fs::remove_dir_all(&root)?;
            return Err(error);
        }
    };
    let outcome: Result<PreparationEvidence> = async {
        let authority =
            HostAuthority::new(context.clone(), ExecutionBudget::new(internal_run, 1), HashSet::new(), "", false)?;
        let payload = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(
            &serde_json::json!({"source":context.preparation_source(),"target":checkout,"scratch":scratch}),
        )?);
        let code = format!("{PROGRAM}\n_prepare_checkout(json.loads(base64.b64decode({payload:?})))\n");
        // The native selection authorizes this fixed preparation, not arbitrary kernel work.
        let receipt = authority.after_broker_approval(&format!("prepare-{id}"), &code, cancel.clone())?;
        let kernel = ReplKernelManager::new(KernelManagerOptions {
            launcher: Some(Arc::new(MxcKernelLauncher::new(context.clone()))),
            host_request_authorizer: Some(authority.clone()),
            system_authority: Some(authority),
            cwd: Some(checkout.clone()),
            session_id: Some(context.identity().prime_session_id.clone()),
            ..Default::default()
        });
        let result = kernel
            .execute(
                &code,
                ExecuteOptions {
                    host_receipt: Some(receipt),
                    signal: Some(AbortSignal::from_token(cancel.clone())),
                    cell_timeout_ms: Some(60_000),
                    max_output_chars: Some(8192),
                    ..Default::default()
                },
            )
            .await;
        kernel.dispose_sync();
        let result = result?;
        anyhow::ensure!(
            result.status == ExecuteStatus::Ok,
            "Contained repository preparation failed: {}",
            result.error.map(|error| error.evalue).unwrap_or_else(|| "cancelled or interrupted".into())
        );
        let evidence: PreparationEvidence =
            serde_json::from_str(result.stdout.trim()).context("Invalid contained preparation evidence")?;
        anyhow::ensure!(
            evidence.base_revision.len() == 40
                && evidence.base_revision.bytes().all(|byte| byte.is_ascii_hexdigit())
                && evidence.file_count <= 20000
                && evidence.copied_object_bytes <= 512 * 1024 * 1024
                && !evidence.uncommitted_changes_included,
            "Repository preparation evidence exceeds the host policy"
        );
        super::assets::check(&cancel)?;
        Ok(evidence)
    }
    .await;
    // This preparation grant can never be lent to a model, snapshot or child agent.
    let drained = context.revoke_and_drain().await;
    drop(context);
    drop(parent_leases);
    require_preparation_drain(&outcome, drained)?;
    std::fs::remove_dir_all(&scratch)?;
    match outcome {
        Ok(evidence) => {
            let mut prepared = PreparedCheckout {
                id,
                conversation_id: owner.conversation,
                original,
                root,
                checkout,
                evidence,
                baseline_hash: String::new(),
                revision: owner.revision,
            };
            tokio::task::spawn_blocking(move || match super::checkout_patch::seal(&prepared, &cancel) {
                Ok(hash) => {
                    prepared.baseline_hash = hash;
                    Ok(prepared)
                }
                Err(error) => {
                    std::fs::remove_dir_all(&prepared.root)?;
                    Err(error)
                }
            })
            .await?
        }
        Err(error) => {
            std::fs::remove_dir_all(&root)?;
            Err(error)
        }
    }
}

fn require_preparation_drain<T>(outcome: &Result<T>, drained: Result<()>) -> Result<()> {
    drained.map_err(|cleanup| match outcome.as_ref().err() {
        Some(failure) => anyhow::anyhow!("{failure:#}; process cleanup remains unconfirmed: {cleanup:#}"),
        None => cleanup,
    })
}

/// Resolve filesystem locations from the authoritative UUID, never renderer paths.
/// Callers separately require Ready for execution/apply; interrupted data remains inspectable.
pub(crate) fn load_registered(
    private_parent: &Path,
    record: &crate::storage::coding_workspaces::CodingWorkspace,
) -> Result<PreparedCheckout> {
    let id = uuid::Uuid::parse_str(&record.id)?;
    anyhow::ensure!(
        id.to_string() == record.id && record.branch_id == format!("coding:{id}"),
        "Coding checkout ownership is invalid"
    );
    let parent_lease = super::assets::lock_private_ancestors(private_parent)?;
    let parent = dunce::canonicalize(private_parent)?;
    let root = parent.join(&record.id);
    let root_lease = super::assets::lock_private_ancestors(&root)?;
    super::checkout_lifecycle::verify(&root, id, Some(&record.conversation_id))?;
    let checkout = root.join("checkout");
    let checkout_lease = super::assets::lock_private_ancestors(&checkout)?;
    let original = dunce::canonicalize(&record.original_path)?;
    anyhow::ensure!(
        !super::assets::within(&original, &parent) && !super::assets::within(&parent, &original),
        "Original repository overlaps private checkout storage"
    );
    let prepared = PreparedCheckout {
        id: record.id.clone(),
        conversation_id: record.conversation_id.clone(),
        original,
        root,
        checkout,
        revision: record.revision,
        evidence: PreparationEvidence {
            base_revision: record.base_revision.clone().context("Coding preparation did not finish")?,
            file_count: record.file_count,
            copied_object_bytes: 0,
            uncommitted_changes_included: false,
        },
        baseline_hash: record.baseline_hash.clone().context("Coding preparation did not seal a baseline")?,
    };
    super::checkout_patch::verify_baseline(&prepared)?;
    drop((parent_lease, root_lease, checkout_lease));
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_failure_keeps_its_cause_without_approving_unconfirmed_cleanup() {
        let outcome = Err::<(), _>(anyhow::anyhow!("host kernel launch timed out"));
        let error =
            require_preparation_drain(&outcome, Err(anyhow::anyhow!("cleanup deadline"))).unwrap_err().to_string();
        assert!(error.contains("host kernel launch timed out"));
        assert!(error.contains("cleanup deadline"));
        assert!(require_preparation_drain(&Ok(()), Err(anyhow::anyhow!("cleanup deadline"))).is_err());
        assert!(require_preparation_drain(&outcome, Ok(())).is_ok());
        assert!(outcome.is_err());
    }

    #[cfg(feature = "prime-runtime-mxc-tests")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires immutable packaged runtime and a real Windows MXC host"]
    async fn committed_checkout_is_independent_and_source_configuration_and_dirty_files_are_excluded() {
        let assets = VerifiedPrimeAssets::verify(
            &PathBuf::from(std::env::var("HELIOS_PRIME_MXC_TEST_ROOT").unwrap()),
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/prime-runtime.lock.json")),
            &CancellationToken::new(),
        )
        .unwrap();
        let original = tempfile::tempdir().unwrap();
        let private = tempfile::tempdir().unwrap();
        let git = assets.file("git/bin/git.exe");
        let hooks = private.path().join("empty-hooks");
        std::fs::create_dir(&hooks).unwrap();
        let run = |args: &[&str]| {
            let output = std::process::Command::new(&git)
                .args(["-c", "core.autocrlf=false", "-c"])
                .arg(format!("core.hooksPath={}", hooks.display()))
                .arg("-C")
                .arg(original.path())
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", assets.file("git/helios-empty.gitconfig"))
                .output()
                .unwrap();
            assert!(output.status.success(), "fixture Git failed: {}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap()
        };
        run(&["init", "--quiet"]);
        std::fs::write(original.path().join("hello.txt"), b"committed\n").unwrap();
        std::fs::write(original.path().join(".gitattributes"), b"hello.txt filter=untrusted\n").unwrap();
        run(&["add", "--all"]);
        run(&["-c", "user.name=Fixture", "-c", "user.email=fixture@invalid", "commit", "--quiet", "-m", "baseline"]);
        let head = run(&["rev-parse", "HEAD"]).trim().to_string();
        std::fs::write(original.path().join("hello.txt"), b"uncommitted source edit\n").unwrap();
        run(&["add", "hello.txt"]);
        let staged_blob = run(&["rev-parse", ":hello.txt"]).trim().to_string();
        run(&["update-ref", "refs/stash", &staged_blob]);
        std::fs::write(original.path().join("untracked.txt"), b"uncommitted new file\n").unwrap();
        let config = original.path().join(".git/config");
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(config).unwrap().write_all(b"\n[filter \"untrusted\"]\nsmudge = definitely-missing-host-filter\nrequired = true\n[core]\nfsmonitor = definitely-missing-host-monitor\n").unwrap();
        let db = crate::storage::Db::open_in_memory().unwrap();
        let reservation = db
            .with(|conn| {
                crate::storage::conversations::create_for_profile(
                    conn,
                    "coding-fixture",
                    None,
                    None,
                    Some(&dunce::canonicalize(original.path())?.to_string_lossy()),
                    crate::storage::agent_profiles::AgentProfileId::Coding,
                )?;
                crate::storage::coding_workspaces::reserve(conn, "coding-fixture", assets.identity())
            })
            .unwrap();
        let prepared =
            prepare_registered(assets.clone(), private.path(), &reservation, CancellationToken::new()).await.unwrap();
        assert_eq!(prepared.id, reservation.id);
        let ready = db
            .with(|conn| {
                crate::storage::coding_workspaces::complete_preparation(
                    conn,
                    &reservation,
                    crate::storage::coding_workspaces::CheckoutReady {
                        base_revision: prepared.evidence.base_revision.clone(),
                        baseline_hash: prepared.baseline_hash.clone(),
                        file_count: prepared.evidence.file_count,
                    },
                )
            })
            .unwrap();
        assert_eq!(ready.status, crate::storage::coding_workspaces::CheckoutStatus::Ready);
        assert_eq!(
            db.with(|conn| crate::storage::coding_workspaces::current(conn, "coding-fixture")).unwrap().unwrap().id,
            prepared.id
        );
        assert_eq!(prepared.evidence.base_revision, head);
        assert_eq!(prepared.evidence.file_count, 2);
        assert_eq!(std::fs::read(prepared.checkout.join("hello.txt")).unwrap(), b"committed\n");
        assert!(!prepared.checkout.join("untracked.txt").exists());
        assert!(!prepared.checkout.join(".git/objects/info/alternates").exists());
        assert!(!prepared.checkout.join(".git/refs/stash").exists());
        assert_eq!(std::fs::read_to_string(prepared.checkout.join(".git/HEAD")).unwrap().trim(), head);
        let staged = std::process::Command::new(&git)
            .arg("-C")
            .arg(&prepared.checkout)
            .args(["cat-file", "-e", &staged_blob])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", assets.file("git/helios-empty.gitconfig"))
            .output()
            .unwrap();
        assert!(!staged.status.success(), "Uncommitted/stashed object leaked into the private repository");
        assert!(!std::fs::read_to_string(prepared.checkout.join(".git/config")).unwrap().contains("untrusted"));
        assert_eq!(std::fs::read(original.path().join("hello.txt")).unwrap(), b"uncommitted source edit\n");
        let scratch = private.path().join("model-scratch");
        std::fs::create_dir(&scratch).unwrap();
        let normal = PrimeRunContext::from_host_authorization(
            PrimeRunIdentity {
                run_id: "model".into(),
                profile_id: "coding".into(),
                conversation_id: "coding-fixture".into(),
                prime_session_id: "model".into(),
                branch_id: "branch".into(),
                workspace_id: prepared.id,
                budget_id: "model".into(),
                grants_revision: 1,
            },
            assets,
            &scratch,
            Some(&prepared.checkout),
            Some(original.path()),
            CancellationToken::new(),
        )
        .unwrap();
        assert!(normal.preparation_source().is_none());
        normal.revoke_and_drain().await.unwrap();
    }
}
