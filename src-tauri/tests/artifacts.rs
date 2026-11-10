use helios_ai_lib::storage::artifacts;
use helios_ai_lib::storage::{assets, conversations, messages, models::*, Db};
use tokio_util::sync::CancellationToken;

#[test]
fn artifact_versions_are_indexed_without_loading_transcript_bodies() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "owner", None, None, None)?;
        let asset = assets::import(c, dir.path(), "owner", "report.md", &b"original"[..])?;
        let msg = StoredMessage {
            id: "m".into(),
            conversation_id: "owner".into(),
            parent_id: None,
            role: MessageRole::Assistant,
            parts: vec![MessagePart::Artifact {
                artifact: ArtifactVersion { id: "artifact".into(), version: 1, title: "Report".into(), asset },
            }],
            status: MessageStatus::Complete,
            stop_reason: None,
            provider: None,
            model: None,
            usage: None,
            error: None,
            created_at: 1,
        };
        messages::upsert(c, &msg)?;
        let indexed: bool =
            c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='artifact_versions')", [], |r| r.get(0))?;
        assert!(indexed, "artifact versions must have a bounded independent index");
        let count: i64 = c.query_row(
            "SELECT count(*) FROM artifact_versions WHERE conversation_id='owner' AND id='artifact'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(count, 1);
        let mut changed = msg.clone();
        if let MessagePart::Artifact { artifact } = &mut changed.parts[0] {
            artifact.title = "Changed immutable version".into();
        }
        assert!(messages::upsert(c, &changed).is_err());
        assert_eq!(
            messages::get(c, "m")?.unwrap(),
            msg,
            "failed immutable-version write must not alter the original message"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn edits_conflict_atomically_restore_immutably_and_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    let db = Db::open(&path).unwrap();
    db.with(|c| {
        conversations::create(c, "a", None, None, None)?;
        conversations::create(c, "b", None, None, None)?;
        let asset = assets::import(c, dir.path(), "a", "original.md", &b"original"[..])?;
        artifacts::record(c, "a", &ArtifactVersion { id: "doc".into(), version: 1, title: "Original".into(), asset })
    })
    .unwrap();
    let second = artifacts::revise(
        &db,
        dir.path(),
        "a",
        "doc",
        1,
        artifacts::Revision::Text("changed".into()),
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(second.version, 2);
    db.with(|c| artifacts::record(c, "a", &second)).unwrap();
    assert!(artifacts::revise(
        &db,
        dir.path(),
        "a",
        "doc",
        1,
        artifacts::Revision::Text("stale".into()),
        &CancellationToken::new()
    )
    .is_err());
    assert!(artifacts::revise(
        &db,
        dir.path(),
        "b",
        "doc",
        2,
        artifacts::Revision::Restore(1),
        &CancellationToken::new()
    )
    .is_err());
    let restored =
        artifacts::revise(&db, dir.path(), "a", "doc", 2, artifacts::Revision::Restore(1), &CancellationToken::new())
            .unwrap();
    assert_eq!(restored.version, 3);
    db.with(|c| artifacts::record(c, "a", &restored)).unwrap();
    drop(db);
    let reopened = Db::open(&path).unwrap();
    reopened
        .with(|c| {
            assert_eq!(artifacts::versions(c, "a", "doc", None)?.len(), 3);
            assert_eq!(assets::read(c, dir.path(), "a", &restored.asset.id)?, b"original");
            assert_eq!(assets::read(c, dir.path(), "a", &second.asset.id)?, b"changed");
            assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn bounded_artifact_pages_ignore_damaged_long_transcripts_and_allocate_old_ids() {
    let db = Db::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    db.with(|c| {
        conversations::create(c,"a",None,None,None)?;
        let asset=assets::import(c,dir.path(),"a","note.md",&b"text"[..])?;
        for n in 0..105 {
            artifacts::record(c,"a",&ArtifactVersion{id:format!("doc-{n:03}"),version:1,title:"Document".into(),asset:asset.clone()})?;
        }
        c.execute("INSERT INTO messages(id,conversation_id,role,content_json,search_text,status,created_at) VALUES('broken','a','assistant','not valid JSON','', 'complete',1)",[])?;
        let page=artifacts::page(c,"a",None,false)?;
        assert_eq!(page.items.len(),40);
        assert_eq!(page.next_cursor.as_deref(),Some("doc-039"));
        let next=artifacts::page(c,"a",page.next_cursor.as_deref(),false)?;
        assert_eq!(next.items[0].id,"doc-040");
        assert_eq!(artifacts::check_base(c,"a","doc-000",1)?,2);
        Ok(())
    }).unwrap();
}

#[test]
fn pptx_artifacts_are_bounded_validated_downloads_without_remote_relationships() {
    use std::io::Write;
    let db = Db::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name,text) in [("[Content_Types].xml","<Types/>"),("ppt/presentation.xml","<presentation/>"),("ppt/_rels/presentation.xml.rels","<Relationships><Relationship TargetMode='External' Target='https://unreachable.invalid/'/></Relationships>")] {
        zip.start_file(name,zip::write::SimpleFileOptions::default()).unwrap();zip.write_all(text.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    db.with(|c| {
        conversations::create(c, "a", None, None, None)?;
        let asset = assets::import(c, dir.path(), "a", "slides.pptx", &bytes[..])?;
        assert_eq!(asset.mime, "application/vnd.openxmlformats-officedocument.presentationml.presentation");
        assert_eq!(assets::read(c, dir.path(), "a", &asset.id)?, bytes);
        assert!(assets::context(c, &asset.id)?.is_none());
        assert!(assets::import(c, dir.path(), "a", "invalid.pptx", &b"PK\x03\x04junk"[..]).is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn output_collection_rejects_escapes_hardlinks_oversize_and_stale_batch_atomically() {
    use helios_ai_lib::analysis::{promote, OutputSelection};
    let db = Db::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("outputs");
    std::fs::create_dir(&out).unwrap();
    db.with(|c| conversations::create(c, "a", None, None, None)).unwrap();
    std::fs::write(out.join("report.md"), b"valid").unwrap();
    for name in ["../escape.md", "C:/escape.md", "report.md:stream", "nested/report.md"] {
        assert!(promote(
            &db,
            dir.path(),
            "a",
            &out,
            &[OutputSelection { filename: name.into(), artifact_id: None, base_version: None }],
            &CancellationToken::new()
        )
        .is_err());
    }
    std::fs::hard_link(out.join("report.md"), out.join("linked.md")).unwrap();
    assert!(promote(
        &db,
        dir.path(),
        "a",
        &out,
        &[OutputSelection { filename: "report.md".into(), artifact_id: None, base_version: None }],
        &CancellationToken::new()
    )
    .is_err());
    std::fs::remove_file(out.join("linked.md")).unwrap();
    let selected = |id, base| OutputSelection { filename: "report.md".into(), artifact_id: id, base_version: base };
    let original = promote(&db, dir.path(), "a", &out, &[selected(None, None)], &CancellationToken::new()).unwrap();
    let MessagePart::Artifact { artifact } = original[0].clone() else { panic!() };
    db.with(|c| artifacts::record(c, "a", &artifact)).unwrap();
    std::fs::write(out.join("second.md"), b"valid second").unwrap();
    let batch = [
        OutputSelection { filename: "second.md".into(), artifact_id: None, base_version: None },
        selected(Some(artifact.id.clone()), Some(0)),
    ];
    assert!(promote(&db, dir.path(), "a", &out, &batch, &CancellationToken::new()).is_err());
    db.with(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 1);
        Ok(())
    })
    .unwrap();
    let file = std::fs::File::create(out.join("huge.md")).unwrap();
    file.set_len(32 * 1024 * 1024 + 1).unwrap();
    assert!(promote(&db, dir.path(), "a", &out, &[selected(None, None)], &CancellationToken::new()).is_err());
}

#[test]
fn migration_backfills_versions_and_forks_keep_independent_ancestry_and_owners() {
    use sha2::Digest;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let db = Db::open_with_migrations(&path, &helios_ai_lib::storage::MIGRATIONS[..8]).unwrap();
    db.with(|c| {
        // Seed the historical schema directly; today's APIs require migrated profile columns.
        c.execute("INSERT INTO conversations(id,created_at,updated_at) VALUES('a',1,1)",[])?;
        let hash=hex::encode(sha2::Sha256::digest(b"original"));
        std::fs::write(assets::blob_path(dir.path(),&hash)?,b"original")?;
        let asset=AssetRef{id:"old-asset".into(),conversation_id:"a".into(),project_id:None,sha256:hash.clone(),mime:"text/plain".into(),size:8,filename:"report.txt".into(),provenance:"user".into()};
        c.execute("INSERT INTO assets(id,conversation_id,sha256,mime,size,filename,provenance,created_at) VALUES('old-asset','a',?1,'text/plain',8,'report.txt','user',1)",[&hash])?;
        let parts=vec![MessagePart::Artifact{artifact:ArtifactVersion{id:"doc".into(),version:1,title:"Report".into(),asset}}];
        c.execute("INSERT INTO messages(id,conversation_id,role,content_json,search_text,status,created_at) VALUES('m','a','assistant',?1,'report','complete',1)",[serde_json::to_string(&parts)?])?;
        c.execute("UPDATE conversations SET head_message_id='m' WHERE id='a'",[])?;Ok(())
    }).unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    let fork = db.with(|c| messages::fork(c, "a", "m")).unwrap();
    let original = db.with(|c| artifacts::get(c, "a", "doc", None)).unwrap();
    let copy = db.with(|c| artifacts::get(c, &fork.id, "doc", None)).unwrap();
    assert_ne!(copy.asset.id, original.asset.id);
    assert_eq!(copy.asset.sha256, original.asset.sha256);
    let edited = artifacts::revise(
        &db,
        dir.path(),
        "a",
        "doc",
        1,
        artifacts::Revision::Text("changed".into()),
        &CancellationToken::new(),
    )
    .unwrap();
    db.with(|c| {
        artifacts::record(c, "a", &edited)?;
        assert_eq!(artifacts::get(c, &fork.id, "doc", None)?.version, 1);
        conversations::delete(c, "a")?;
        assert_eq!(assets::read(c, dir.path(), &fork.id, &copy.asset.id)?, b"original");
        Ok(())
    })
    .unwrap();
}

#[test]
fn temporary_artifact_outputs_never_write_primary_and_closed_owners_cannot_promote() {
    use helios_ai_lib::analysis::{promote, OutputSelection};
    let dir = tempfile::tempdir().unwrap();
    let primary = Db::open(&dir.path().join("primary.sqlite")).unwrap();
    let owner = primary.create_temporary("main", None, None).unwrap().id;
    let routed = primary.for_conversation(&owner).unwrap();
    let profile = primary.profile_for(&owner, dir.path()).unwrap();
    let out = dir.path().join("owned-output");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("note.md"), b"private").unwrap();
    let output = OutputSelection { filename: "note.md".into(), artifact_id: None, base_version: None };
    promote(&routed, &profile, &owner, &out, std::slice::from_ref(&output), &CancellationToken::new()).unwrap();
    primary
        .with(|c| {
            assert_eq!(c.query_row("SELECT count(*) FROM assets", [], |r| r.get::<_, i64>(0))?, 0);
            assert_eq!(c.query_row("SELECT count(*) FROM artifact_versions", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
    primary.discard_temporary(&owner).unwrap();
    assert!(!profile.exists());
    assert!(primary.for_conversation(&owner).is_err());
    assert!(promote(&routed, &profile, &owner, &out, &[output], &CancellationToken::new()).is_err());
    assert!(!profile.exists());
}
