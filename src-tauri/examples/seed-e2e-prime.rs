//! Read/seed only the launcher's disposable acceptance profile. No app IPC or test hook ships.
use helios_ai_lib::{
    security::secrets::KeyringStore,
    storage::{conversations, models::ModelSettings, Db},
};
use std::{path::PathBuf, process::Command};

const SAVE_FAILURE_TRIGGER: &str = "CREATE TRIGGER e2e_fail_prime_save BEFORE UPDATE ON messages WHEN NEW.status='complete' AND NEW.role='assistant' AND NEW.content_json LIKE '%UNSAVED_E2E%' BEGIN SELECT RAISE(ABORT,'owned acceptance save failure'); END";

fn main() {
    let profile = PathBuf::from(helios_ai_lib::environment::read("DATA_DIR").unwrap().expect("owned profile"));
    let namespace = helios_ai_lib::environment::read_string("CREDENTIAL_NAMESPACE").unwrap().unwrap();
    assert!(namespace.starts_with("e2e-"));
    KeyringStore::from_namespace(Some(&namespace)).unwrap();
    let profile = dunce::canonicalize(profile).unwrap();
    assert_eq!(profile.parent().unwrap(), dunce::canonicalize(std::env::temp_dir()).unwrap());
    assert!(profile.file_name().unwrap().to_string_lossy().starts_with("helios-ai-e2e-"));
    let database = profile.join("companion.db");
    let action = std::env::args().nth(1);
    if action.as_deref() == Some("allow-save") {
        // Normal startup correctly rejects our deliberately modified schema.
        // Remove only the exact fixture trigger before using normal validation.
        let mut conn =
            rusqlite::Connection::open_with_flags(&database, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let tx = conn.transaction().unwrap();
        let sql: String = tx
            .query_row("SELECT sql FROM sqlite_master WHERE type='trigger' AND name='e2e_fail_prime_save'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(sql, SAVE_FAILURE_TRIGGER);
        tx.execute_batch("DROP TRIGGER e2e_fail_prime_save;").unwrap();
        tx.commit().unwrap();
        drop(conn);
        Db::open(&database).unwrap();
        return;
    }
    let db = Db::open(&database).unwrap();
    match action.as_deref() {
        Some("seed") => {
            let binary_dir = dunce::canonicalize(std::env::args().nth(2).expect("built binary directory")).unwrap();
            let assets = binary_dir.join("prime-runtime");
            let source = profile.join("coding-source");
            std::fs::create_dir(&source).unwrap();
            std::fs::write(source.join("value.py"), "def answer():\n    return 41\n").unwrap();
            std::fs::write(source.join("test_value.py"), "import importlib.util\nfrom pathlib import Path\nspec = importlib.util.spec_from_file_location('value', Path('value.py'))\nmodule = importlib.util.module_from_spec(spec)\nspec.loader.exec_module(module)\nassert module.answer() == 42\nprint('CONTAINED_TEST_PASS')\n").unwrap();
            std::fs::write(
                source.join("AGENTS.md"),
                "Use the private checkout. Run test_value.py after changing answer().\n",
            )
            .unwrap();
            for args in [
                vec!["init", "--quiet"],
                vec!["add", "."],
                vec![
                    "-c",
                    "user.name=Owned E2E",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "commit",
                    "--quiet",
                    "-m",
                    "Committed acceptance base",
                ],
            ] {
                let output = Command::new(assets.join("git/bin/git.exe"))
                    .args(args)
                    .current_dir(&source)
                    .env_clear()
                    .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
                    .env("TEMP", &source)
                    .env("TMP", &source)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", assets.join("git/helios-empty.gitconfig"))
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            }
            // Source changes must not appear in the contained checkout.
            std::fs::write(source.join("uncommitted-secret.txt"), "EXCLUDE_DIRTY_SOURCE_E2E").unwrap();
            db.with(|conn| {
                for (id, title, workspace) in [
                    ("e2e-prime-coding", "Prime Coding acceptance", Some(source.to_string_lossy().to_string())),
                    ("e2e-prime-personal", "Prime Personal acceptance", None),
                ] {
                    conversations::create(conn, id, Some("openai"), Some("e2e-local-model"), workspace.as_deref())?;
                    conversations::rename(conn, id, title)?;
                    conversations::set_model(
                        conn,
                        id,
                        "openai",
                        "e2e-local-model",
                        &ModelSettings { context_window: Some(65536), ..Default::default() },
                    )?;
                }
                Ok(())
            })
            .unwrap();
            // The Helios harness is the default engine; this suite qualifies Prime, so the profile
            // opts into Prime the way a person does in Settings > Agent > Engine.
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                helios_ai_lib::settings::SettingsStore::load(db.clone())
                    .unwrap()
                    .patch(helios_ai_lib::settings::SettingsPatch {
                        agent_engine: Some(helios_ai_lib::settings::AgentEngine::Prime),
                        ..Default::default()
                    })
                    .await
                    .unwrap();
            });
        }
        Some("fail-save") => db
            .with(|conn| {
                conn.execute_batch(SAVE_FAILURE_TRIGGER)?;
                Ok(())
            })
            .unwrap(),
        Some("inspect") => {
            let rows = db.with(|conn| {
                let mut statement = conn.prepare("SELECT r.id,r.status,p.profile_id,p.state FROM runs r LEFT JOIN prime_runtime_sessions p ON p.run_id=r.id ORDER BY r.started_at")?;
                let rows = statement.query_map([], |row| Ok(serde_json::json!({"run":row.get::<_,String>(0)?,"status":row.get::<_,String>(1)?,"profile":row.get::<_,Option<String>>(2)?,"checkpoint":row.get::<_,Option<String>>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
                Ok(rows)
            }).unwrap();
            println!("{}", serde_json::to_string(&rows).unwrap());
        }
        _ => panic!("seed, inspect, fail-save or allow-save required"),
    }
}
