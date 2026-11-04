use super::*;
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
        assert!(matches!(error, AppError::NotConfigured(_)), "{error}");
        assert!(!error.to_string().contains("UNTRUSTED_USER_CODE_EXECUTED"));
        assert!(state.detail.contains("Required package preflight failed"));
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
