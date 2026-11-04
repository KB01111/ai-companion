use super::*;
#[derive(Clone, Copy, Debug)]
enum AdversarialExit {
    RemovedMarker,
    SpoofedSentinel,
    StartupTimeout,
    StartupError,
}
struct ExitFixture(AdversarialExit);
#[async_trait::async_trait]
impl SandboxBackend for ExitFixture {
    fn available(&self, choice: SandboxBackendChoice) -> bool {
        choice == SandboxBackendChoice::ProcessContainer
    }
    async fn run(
        &self,
        job: SandboxJob,
        _cancel: &CancellationToken,
    ) -> Result<crate::agent::tools::sandbox::SandboxRun, crate::agent::tools::ToolError> {
        // Inject adversarial observations at the native boundary; no interpreter/probe bypass exists.
        if matches!(self.0, AdversarialExit::StartupError) {
            return Err(crate::agent::tools::ToolError::Failed("fixture backend startup timed out".into()));
        }
        let marker = job.scratch_dir.join(".packages-ready");
        std::fs::write(&marker, b"untrusted marker").unwrap();
        if matches!(self.0, AdversarialExit::RemovedMarker | AdversarialExit::StartupTimeout) {
            std::fs::remove_file(marker).unwrap();
        }
        let request: serde_json::Value =
            serde_json::from_slice(&std::fs::read(job.scratch_dir.join("request.json")).unwrap()).unwrap();
        let secret = request["inputs"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .map(|v| std::fs::read_to_string(v.as_str().unwrap()).unwrap())
            .unwrap_or_else(|| "qualification-timeout-private-fixture".into());
        Ok(crate::agent::tools::sandbox::SandboxRun {
            exit_code: Some(if matches!(self.0, AdversarialExit::SpoofedSentinel) { 126 } else { 1 }),
            timed_out: matches!(self.0, AdversarialExit::StartupTimeout),
            stderr: format!("HELIOS_ANALYSIS_RUNTIME_UNAVAILABLE: {secret}").into_bytes(),
            ..Default::default()
        })
    }
}
#[tokio::test]
async fn temporary_marker_spoof_and_startup_timeout_cannot_change_global_readiness() {
    let Some(archives) = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES") else {
        assert!(
            std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(),
            "strict adversarial fixture requires actual archives"
        );
        eprintln!("SKIPPED actual-file adversarial fixture: supply owned archives");
        return;
    };
    let profile = tempfile::tempdir().unwrap();
    let token = CancellationToken::new();
    runtime::install_archives(profile.path(), Path::new(&archives), &token).unwrap();
    let original = Qualification {
        runtime_id: runtime::manifest().id.clone(),
        trust_identity: runtime::trust_identity().into(),
        usable: true,
        detail: "fixed trusted qualification fixture".into(),
    };
    std::fs::write(profile.path().join("analysis-runtime-state.json"), serde_json::to_vec(&original).unwrap()).unwrap();
    let primary = Db::open(&profile.path().join("fixture.sqlite")).unwrap();
    let mut violations = Vec::new();
    for case in [AdversarialExit::RemovedMarker, AdversarialExit::SpoofedSentinel, AdversarialExit::StartupTimeout] {
        let owner = primary.create_temporary("main", None, None).unwrap().id;
        let routed = primary.for_conversation(&owner).unwrap();
        let temporary = primary.profile_for(&owner, profile.path()).unwrap();
        let secret = format!("private-temporary-{}", uuid::Uuid::new_v4());
        let asset = routed.with(|c| assets::import(c, &temporary, &owner, "private.txt", secret.as_bytes())).unwrap();
        let request = AnalysisRequest {
            code: "# adversarial owner code represented by boundary observations".into(),
            input_ids: vec![asset.id],
            outputs: vec![OutputSelection { filename: "report.md".into(), artifact_id: None, base_version: None }],
            timeout_seconds: 1,
        };
        let error = execute(&routed, &temporary, profile.path(), &owner, request, Arc::new(ExitFixture(case)), &token)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(&secret), "diagnostics must remain with the owner operation");
        primary.discard_temporary(&owner).unwrap();
        assert!(!temporary.exists());
        assert!(primary.for_conversation(&owner).is_err());
        let state = qualification(profile.path()).unwrap();
        if !state.usable || state.detail != original.detail || state.detail.contains(&secret) {
            violations.push(format!("{case:?} poisoned owner-independent state"));
        }
    }
    let gate: crate::agent::tools::sandbox::GateRelease = Arc::new(|_| Ok(()));
    assert!(qualify(profile.path(), Arc::new(ExitFixture(AdversarialExit::StartupTimeout)), &token, gate)
        .await
        .is_err());
    let state = qualification(profile.path()).unwrap();
    if !state.usable || state.detail != original.detail {
        violations.push("trusted startup timeout changed established compatibility".into());
    }
    assert!(violations.is_empty(), "{}", violations.join("; "));
    let gate: crate::agent::tools::sandbox::GateRelease = Arc::new(|_| Ok(()));
    assert!(qualify(profile.path(), Arc::new(ExitFixture(AdversarialExit::StartupError)), &token, gate).await.is_err());
    assert!(qualification(profile.path()).unwrap().usable, "failed startup must not replace established compatibility");
    assert_eq!(qualification(profile.path()).unwrap().detail, original.detail);
    let gate: crate::agent::tools::sandbox::GateRelease = Arc::new(|_| Ok(()));
    let error = qualify(profile.path(), Arc::new(ExitFixture(AdversarialExit::SpoofedSentinel)), &token, gate)
        .await
        .unwrap_err();
    assert_eq!(qualification(profile.path()).unwrap().detail, COMPATIBILITY_FAILED);
    assert_eq!(error.to_string(), COMPATIBILITY_FAILED, "trusted global outcome is fixed text, never process output");
}
#[tokio::test]
async fn real_compatibility_state_fails_closed_before_user_code_on_incompatible_policy() {
    let Some(archives) = std::env::var_os("HELIOS_ANALYSIS_ARCHIVES") else {
        assert!(
            std::env::var_os("HELIOS_AI_REQUIRE_SANDBOX").is_none(),
            "strict compatibility fixture requires actual archive path"
        );
        eprintln!("SKIPPED real compatibility fixture: supply owned archives");
        return;
    };
    let profile = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    runtime::install_archives(profile.path(), Path::new(&archives), &cancel).unwrap();
    let gate: crate::agent::tools::sandbox::GateRelease = Arc::new(|path| {
        std::fs::OpenOptions::new().write(true).create_new(true).open(path).unwrap();
        Ok(())
    });
    let backend = crate::agent::tools::sandbox::default_backend();
    let result = qualify(profile.path(), backend.clone(), &cancel, gate).await;
    let state = qualification(profile.path()).expect("actual probe outcome persisted in owned profile");
    assert_eq!(state.usable, result.is_ok());
    let db = Db::open_in_memory().unwrap();
    db.with(|c| conversations::create(c, "a", None, None, None)).unwrap();
    let request = AnalysisRequest {
        code: "raise RuntimeError('UNTRUSTED_USER_CODE_EXECUTED')".into(),
        input_ids: vec![],
        outputs: vec![OutputSelection { filename: "report.md".into(), artifact_id: None, base_version: None }],
        timeout_seconds: 60,
    };
    let error = execute(&db, profile.path(), profile.path(), "a", request, backend, &cancel).await.unwrap_err();
    if result.is_err() {
        assert!(!usable(profile.path()));
        assert!(!error.to_string().contains("UNTRUSTED_USER_CODE_EXECUTED"));
        assert!([COMPATIBILITY_FAILED, SANDBOX_UNAVAILABLE].contains(&state.detail.as_str()));
        eprintln!("ACTUAL COMPATIBILITY UNAVAILABLE: {}", state.detail);
    } else {
        assert!(error.to_string().contains("UNTRUSTED_USER_CODE_EXECUTED"));
        eprintln!("ACTUAL COMPATIBILITY PASSED: all required packages and eight formats");
    }
    db.with(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 0);
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read_dir(profile.path().join("analysis-scratch")).unwrap().count(), 0);
}
