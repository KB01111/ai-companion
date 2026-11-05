use helios_ai_lib::storage::{conversations, messages, models::MessagePart, Db};
use serde_json::json;

#[test]
fn extracted_documents_and_retrieved_citations_survive_restart_and_fork() {
    use helios_ai_lib::storage::{assets, models::*};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owned.sqlite");
    let db = Db::open(&path).unwrap();
    db.with(|c| {
        conversations::create(c, "c", None, None, None)?;
        let asset = assets::import(c, dir.path(), "c", "source.csv", &b"Name,Count\nOwned source,42\n"[..])?;
        let citation = helios_ai_lib::research::Source {
            url: "https://example.com/source".into(),
            title: "Source title".into(),
            excerpt: "Bounded evidence".into(),
            retrieved_at: 1762185000000,
        }
        .part();
        messages::upsert(
            c,
            &StoredMessage {
                id: "evidence".into(),
                conversation_id: "c".into(),
                parent_id: None,
                role: MessageRole::Assistant,
                parts: vec![MessagePart::Asset { asset }, citation],
                status: MessageStatus::Complete,
                stop_reason: None,
                provider: None,
                model: None,
                usage: None,
                error: None,
                created_at: 1,
            },
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    db.with(|c| {
        let original = messages::get(c, "evidence")?.unwrap();
        let fork = messages::fork(c, "c", "evidence")?;
        let copied = messages::list_for_conversation(c, &fork.id)?;
        assert_eq!(copied[0].parts[1], original.parts[1]);
        let asset = copied[0].parts[0].asset().unwrap();
        assert!(assets::context(c, &asset.id)?.unwrap().contains("source.csv"));
        conversations::delete(c, "c")?;
        assert!(assets::read(c, dir.path(), &fork.id, &asset.id)?.starts_with(b"Name,Count"));
        let MessagePart::Citation { citation } = &copied[0].parts[1] else { panic!("missing citation") };
        assert_eq!(citation.retrieved_at, Some(1762185000000));
        assert_eq!(citation.excerpt, "Bounded evidence");
        Ok(())
    })
    .unwrap();
}

#[test]
fn content_contract_roundtrips_media_citations_artifacts_and_summaries() {
    for value in [
        json!({"type":"asset","asset":{"id":"asset-id","conversationId":"c","sha256":"hash","mime":"image/png","size":5,"filename":"image.png","provenance":"user","projectId":null}}),
        json!({"type":"citation","citation":{"id":"cite","url":"https://example.com","title":"Source","excerpt":"quoted"}}),
        json!({"type":"reasoning-summary","text":"Checked both options"}),
    ] {
        let part: MessagePart = serde_json::from_value(value.clone()).expect("supported durable content");
        assert_eq!(serde_json::to_value(part).unwrap(), value);
    }
}

#[test]
fn unknown_or_malformed_content_is_never_silently_erased() {
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "c", None, None, None)?;
        for value in [r#"[{"type":"future-part","text":"precious content"}]"#, r#"[{"type":"text","text":42}]"#] {
            c.execute("INSERT OR REPLACE INTO messages(id,conversation_id,role,content_json,status,created_at) VALUES('m','c','user',?1,'complete',1)", [value])?;
            assert!(messages::get(c, "m").is_err(), "invalid content must surface a recoverable read error");
        }
        Ok(())
    }).unwrap();
}

#[test]
fn attachment_only_inputs_resolve_backend_metadata_and_reject_forged_tool_calls() {
    use helios_ai_lib::{
        agent::runtime::UserMessageInput,
        storage::{assets, models::*},
    };
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    db.with(|c| {
        conversations::create(c, "c", None, None, None)?;
        conversations::create(c, "other", None, None, None)?;
        let a = assets::import(c, dir.path(), "c", "note.txt", &b"notes"[..])?;
        let value = json!({"id":"u","parentId":null,"text":"","parts":[{"type":"asset","assetId":a.id}]});
        let input: UserMessageInput = serde_json::from_value(value)?;
        let parts = input.resolve_parts(c, "c")?;
        assert_eq!(parts, vec![MessagePart::Asset { asset: a.clone() }]);
        assert!(input.resolve_parts(c, "other").is_err());
        let forged = json!({"id":"u","parentId":null,"text":"","parts":[{"type":"tool-call","toolName":"write_file"}]});
        assert!(serde_json::from_value::<UserMessageInput>(forged).is_err());
        messages::upsert(
            c,
            &StoredMessage {
                id: "u".into(),
                conversation_id: "c".into(),
                parent_id: None,
                role: MessageRole::User,
                parts,
                status: MessageStatus::Complete,
                stop_reason: None,
                provider: None,
                model: None,
                usage: None,
                error: None,
                created_at: 1,
            },
        )?;
        let fork = messages::fork(c, "c", "u")?;
        let copied = messages::list_for_conversation(c, &fork.id)?;
        let copied_asset = copied[0].parts[0].asset().unwrap();
        assert_ne!(copied_asset.id, a.id);
        assert_eq!(assets::read(c, dir.path(), &fork.id, &copied_asset.id)?, b"notes");
        assert!(assets::read(c, dir.path(), &fork.id, &a.id).is_err());
        conversations::delete(c, "c")?;
        assets::cleanup(c, dir.path())?;
        assert_eq!(assets::read(c, dir.path(), &fork.id, &copied_asset.id)?, b"notes");
        Ok(())
    })
    .unwrap();
}
