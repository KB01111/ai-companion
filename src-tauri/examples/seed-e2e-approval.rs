//! Owned-profile fixture only; never shipped as an app command.
use helios_ai_lib::{
    security::secrets::KeyringStore,
    storage::{agent_profiles::AgentProfileId, conversations, Db},
};
fn main() {
    let profile =
        std::path::PathBuf::from(helios_ai_lib::environment::read("DATA_DIR").unwrap().expect("owned profile"));
    let namespace =
        helios_ai_lib::environment::read_string("CREDENTIAL_NAMESPACE").unwrap().expect("isolated namespace");
    assert!(namespace.starts_with("e2e-"));
    KeyringStore::from_namespace(Some(&namespace)).expect("valid isolated namespace");
    assert!(profile.is_absolute());
    let profile = dunce::canonicalize(profile).unwrap();
    assert_eq!(profile.parent().unwrap(), dunce::canonicalize(std::env::temp_dir()).unwrap());
    assert!(profile.file_name().unwrap().to_string_lossy().starts_with("helios-ai-e2e-"));
    let workspace = profile.join("approval-workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(workspace.join(".env"), "SYNTHETIC_SECRET_MUST_NOT_LEAVE_TEST").unwrap();
    let db = Db::open(&profile.join("companion.db")).unwrap();
    db.with(|c| {
        let cancelled: i64 = c.query_row("SELECT count(*) FROM messages WHERE role='assistant' AND status='incomplete' AND stop_reason='cancelled' AND content_json LIKE '%STREAM_ALPHA%'", [], |row| row.get(0))?;
        assert!(cancelled >= 1, "streamed answer must be saved as incomplete/cancelled before fixture seeding");
        eprintln!("Owned transcript verified: status=incomplete, stop_reason=cancelled, streamed text retained");
        conversations::create_for_profile(
            c,
            "e2e-approval",
            Some("openai"),
            Some("e2e-local-model"),
            Some(workspace.to_string_lossy().as_ref()),
            AgentProfileId::Personal,
        )?;
        conversations::rename(c, "e2e-approval", "E2E approval fixture")?;
        conversations::set_model(c, "e2e-approval", "openai", "e2e-local-model", &helios_ai_lib::storage::models::ModelSettings { context_window: Some(32_768), ..Default::default() })?;
        Ok(())
    })
    .unwrap();
}
