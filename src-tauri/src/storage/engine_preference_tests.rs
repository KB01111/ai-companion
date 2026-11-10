use super::{kv, Db, MIGRATIONS};

#[test]
fn primary_engine_migration_preserves_the_last_saved_choice_and_other_settings() {
    for engine in ["piDurable", "rig"] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.sqlite");
        let old = Db::open_with_migrations(&path, &MIGRATIONS[..18]).unwrap();
        old.with(|conn| {
            let settings = serde_json::json!({"agentHarness":engine,"theme":"light","defaultModel":"chosen"});
            conn.execute("INSERT INTO settings(key,value_json,updated_at) VALUES('appSettings',?1,42)", [settings.to_string()])?;
            conn.execute("INSERT INTO engine_preference_migrations VALUES('appSettings.agentHarness','earlier-choice','prime','pending',10,NULL)", [])?;
            Ok(())
        }).unwrap();
        drop(old);
        let db = Db::open(&path).unwrap();
        let applied = db.with(|conn| {
            let settings: serde_json::Value = kv::get(conn, "appSettings")?.unwrap();
            assert!(settings.get("agentHarness").is_none());
            assert_eq!(settings["theme"], "light");
            assert_eq!(settings["defaultModel"], "chosen");
            let record = conn.query_row("SELECT legacy_engine,target_engine,state,source_updated_at,applied_at FROM engine_preference_migrations", [], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,i64>(3)?,row.get::<_,i64>(4)?)))?;
            assert_eq!((&*record.0,&*record.1,&*record.2,record.3), (engine,"prime","applied",42));
            assert!(record.4 > 0);
            Ok(record.4)
        }).unwrap();
        drop(db);
        let reopened = Db::open(&path).unwrap();
        reopened
            .with(|conn| {
                assert_eq!(
                    conn.query_row("SELECT applied_at FROM engine_preference_migrations", [], |row| row
                        .get::<_, i64>(0))?,
                    applied
                );
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn primary_engine_migration_does_not_invent_a_legacy_choice() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite");
    let old = Db::open_with_migrations(&path, &MIGRATIONS[..18]).unwrap();
    old.with(|conn| kv::set(conn, "appSettings", &serde_json::json!({"theme":"light"}))).unwrap();
    drop(old);
    let db = Db::open(&path).unwrap();
    db.with(|conn| {
        assert_eq!(
            conn.query_row("SELECT count(*) FROM engine_preference_migrations", [], |row| row.get::<_, i64>(0))?,
            0
        );
        assert_eq!(kv::get::<serde_json::Value>(conn, "appSettings")?.unwrap()["theme"], "light");
        Ok(())
    })
    .unwrap();
}
