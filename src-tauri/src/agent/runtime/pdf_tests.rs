//! Upgrade fixtures deliberately install old owned blobs/rows without using the new importer.
use super::*;
use crate::{
    agent::events::VecSink,
    security::secrets::MemoryStore,
    storage::{assets, models::AssetRef},
};
use sha2::{Digest, Sha256};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn pdf(text: bool) -> Vec<u8> {
    let content = if text {
        "BT /F1 28 Tf 40 200 Td (HELLO LOCAL PAGE) Tj ET\nBT /F1 14 Tf 40 120 Td (No local text recognized.) Tj ET"
    } else {
        ""
    };
    let objects=["<< /Type /Catalog /Pages 2 0 R >>".to_string(),"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),format!("<< /Length {} >>\nstream\n{content}\nendstream",content.len())];
    let mut out = format!("%PDF-1.4\n% {}\n", uuid::Uuid::new_v4());
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n{xref}\n%%EOF\n"));
    out.into_bytes()
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Db,
    runtime: AgentRuntime,
    sink: Arc<VecSink>,
    server: MockServer,
    pdf: Vec<u8>,
}
impl Fixture {
    async fn legacy(text: bool, model: &str) -> Self {
        Self::legacy_cached(text, model, None).await
    }
    async fn legacy_cached(text: bool, model: &str, context: Option<&str>) -> Self {
        let server = MockServer::start().await;
        let stream = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":"legacy","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":{"role":"assistant","content":"legacy accepted"},"finish_reason":null}]}),
            json!({"id":"legacy","object":"chat.completion.chunk","created":1,"model":model,"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
        );
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(stream, "text/event-stream"))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("legacy.sqlite");
        let db = Db::open_with_migrations(&file, &crate::storage::MIGRATIONS[..6]).unwrap();
        let bytes = pdf(text);
        let hash = hex::encode(Sha256::digest(&bytes));
        std::fs::write(assets::blob_path(dir.path(), &hash).unwrap(), &bytes).unwrap();
        db.with(|c|{
            c.execute("INSERT INTO conversations(id,provider,model,model_settings_json,created_at,updated_at) VALUES('legacy','openai',?1,?2,1,1)",rusqlite::params![model,serde_json::to_string(&ModelSettings {context_window:Some(16_384),..Default::default()})?])?;
            kv::set(c,"providerEndpoints",&json!({"openai":format!("{}/v1",server.uri())}))?;
            let asset=AssetRef {id:"legacy-pdf".into(),conversation_id:"legacy".into(),project_id:None,sha256:hash,mime:"application/pdf".into(),size:bytes.len() as u64,filename:"legacy.pdf".into(),provenance:"user".into()};
            c.execute("INSERT INTO assets(id,conversation_id,sha256,mime,size,filename,provenance,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,1)",rusqlite::params![asset.id,asset.conversation_id,asset.sha256,asset.mime,asset.size as i64,asset.filename,asset.provenance])?;
            for (id,parent,role,parts) in [("legacy-user",None,MessageRole::User,vec![MessagePart::Asset {asset}]),("legacy-answer",Some("legacy-user"),MessageRole::Assistant,vec![MessagePart::Text {text:"Earlier reply".into()}])] {
                let search = parts.iter().map(MessagePart::readable).collect::<Vec<_>>().join("\n");
                c.execute("INSERT INTO messages(id,conversation_id,parent_id,role,content_json,search_text,status,created_at) VALUES(?1,'legacy',?2,?3,?4,?5,'complete',1)",rusqlite::params![id,parent,role.as_str(),serde_json::to_string(&parts)?,search])?;
            }
            c.execute("UPDATE conversations SET head_message_id='legacy-answer' WHERE id='legacy'",[])?;
            if let Some(context)=context {c.execute("INSERT INTO asset_context(asset_id,observation) VALUES('legacy-pdf',?1)",[context])?;}
            assert_eq!(assets::context(c,"legacy-pdf")?.as_deref(),context);Ok(())
        }).unwrap();
        drop(db);
        let db = Db::open(&file).unwrap();
        assert_eq!(db.with(|c| assets::context(c, "legacy-pdf")).unwrap().as_deref(), context);
        let secrets = Arc::new(MemoryStore::default());
        secrets.set(&provider_account("openai"), "chat-only-fixture").unwrap();
        let runtime =
            AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
        Self { _dir: dir, db, runtime, sink: Arc::new(VecSink::default()), server, pdf: bytes }
    }
    fn request() -> StartRunRequest {
        StartRunRequest {
            run_id: "legacy-run".into(),
            conversation_id: "legacy".into(),
            user_message: UserMessageInput {
                id: "new-user".into(),
                parent_id: Some("legacy-answer".into()),
                text: "Use the earlier PDF".into(),
                parts: None,
            },
            assistant_message_id: "new-answer".into(),
            frontend_tools: vec![],
            context: vec![],
        }
    }
    async fn terminal(&self) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.runtime.is_running("legacy") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    fn assert_completed(&self) {
        assert!(
            self.sink.events().iter().any(|e| matches!(e.payload, AgentEventPayload::RunCompleted { .. })),
            "{:?}",
            self.sink.events()
        );
    }
}

#[tokio::test]
async fn legacy_text_pdf_backfills_locally_even_when_it_quotes_the_no_text_marker() {
    let f = Fixture::legacy(true, "legacy-text-model").await;
    f.runtime.start_run(Fixture::request(), f.sink.clone()).await.unwrap();
    f.terminal().await;
    f.assert_completed();
    let text = f.db.with(|c| assets::context(c, "legacy-pdf")).unwrap().expect("saved local backfill");
    assert!(
        text.contains("local Windows OCR") && text.contains("HELLO") && text.contains("No local text recognized."),
        "{text}"
    );
    let requests = f.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8(requests[0].body.clone()).unwrap();
    assert!(body.contains("HELLO") && !body.contains("image_url"));
    f.db.with(|c| {
        assert_eq!(assets::pdf_state(c, "legacy-pdf")?, Some(assets::PdfState::Text));
        assert_eq!(messages::get(c, "legacy-user")?.unwrap().parent_id, None);
        assert_eq!(messages::get(c, "new-user")?.unwrap().parent_id.as_deref(), Some("legacy-answer"));
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn legacy_scanned_pdf_uses_native_chat_without_vision_service() {
    let f = Fixture::legacy(false, "gpt-4.1").await;
    f.runtime.start_run(Fixture::request(), f.sink.clone()).await.unwrap();
    f.terminal().await;
    f.assert_completed();
    assert!(f.db.with(|c| assets::context(c, "legacy-pdf")).unwrap().unwrap().contains("No local text recognized."));
    assert_eq!(f.db.with(|c| assets::pdf_state(c, "legacy-pdf")).unwrap(), Some(assets::PdfState::Visual));
    let requests = f.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8(requests[0].body.clone()).unwrap();
    assert!(body.contains("Native PDF page image") && body.contains("image_url"));
}

#[tokio::test]
async fn pending_legacy_pdf_materialization_still_checks_its_message_owner() {
    let f = Fixture::legacy(false, "gpt-4.1").await;
    f.db.with(|c| {
        conversations::create(c, "unrelated", None, None, None)?;
        let mut forged = messages::get(c, "legacy-user")?.unwrap();
        forged.conversation_id = "unrelated".into();
        assert!(history::to_messages_with_assets(c, Some(f._dir.path()), &[forged]).is_err());
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn legacy_pdf_cancellation_reaches_real_work_and_never_promotes_cache_or_result() {
    let f = Fixture::legacy(true, "gpt-4.1").await;
    let (entered, release) = crate::documents::pdf::testing::pause_next(&f.pdf);
    let runtime = f.runtime.clone();
    let sink = f.sink.clone();
    let start = tokio::spawn(async move { runtime.start_run(Fixture::request(), sink).await });
    let work_token = tokio::time::timeout(Duration::from_secs(3), entered).await.unwrap().unwrap();
    let started_outside_transaction = start.is_finished();
    assert!(f.runtime.is_running("legacy"));
    f.runtime.cancel_run("legacy-run");
    assert!(f.runtime.is_running("legacy"), "admission must remain held until real PDF work drains");
    assert!(f.db.with(|c| assets::context(c, "legacy-pdf")).unwrap().is_none());
    let cancellation_reached_work = work_token.is_cancelled();
    let _ = release.send(());
    start.await.unwrap().unwrap();
    f.terminal().await;
    assert!(started_outside_transaction, "initial history transaction must not run PDF decoding");
    assert!(cancellation_reached_work, "PDF work must use the admitted run token");
    assert!(f.db.with(|c| assets::context(c, "legacy-pdf")).unwrap().is_none());
    assert!(f.db.with(|c| assets::pdf_state(c, "legacy-pdf")).unwrap().is_none());
    assert!(!f.sink.events().iter().any(|e| matches!(e.payload, AgentEventPayload::RunCompleted { .. })));
    assert!(f.server.received_requests().await.unwrap().is_empty());
    f.db.with(|c| {
        let answer = messages::get(c, "new-answer")?.unwrap();
        assert!(answer.parts.is_empty());
        assert_eq!(answer.status, MessageStatus::Incomplete);
        assert_eq!(conversations::head(c, "legacy")?.as_deref(), Some("new-answer"));
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn schema6_generated_pdf_description_survives_migration_and_fork_without_new_service_call() {
    let description="[Generated vision observation — legacy.pdf; model gpt-4.1; may contain errors]\nEarlier approved visual context.";
    let f = Fixture::legacy_cached(false, "legacy-text-model", Some(description)).await;
    assert_eq!(f.db.with(|c| assets::pdf_state(c, "legacy-pdf")).unwrap(), Some(assets::PdfState::Described));
    f.runtime.start_run(Fixture::request(), f.sink.clone()).await.unwrap();
    f.terminal().await;
    f.assert_completed();
    assert_eq!(f.db.with(|c| assets::context(c, "legacy-pdf")).unwrap().as_deref(), Some(description));
    let requests = f.server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(String::from_utf8(requests[0].body.clone()).unwrap().contains("Earlier approved visual context"));
    f.db.with(|c| {
        let fork = messages::fork(c, "legacy", "legacy-user")?;
        let copied = messages::list_for_conversation(c, &fork.id)?;
        let asset = copied[0].parts[0].asset().unwrap();
        assert_ne!(asset.id, "legacy-pdf");
        assert_eq!(assets::pdf_state(c, &asset.id)?, Some(assets::PdfState::Described));
        assert_eq!(assets::context(c, &asset.id)?.as_deref(), Some(description));
        Ok(())
    })
    .unwrap();
}
