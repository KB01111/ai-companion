//! Non-GUI qualification sample. Timings are descriptive, never a hardware/UI latency gate.
use helios_ai_lib::storage::{conversations, messages, models::*, Db};
#[test]
fn owned_large_history_page_sample() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("qualification.db");
    let db = Db::open(&path).unwrap();
    db.with(|c|{let tx=c.transaction()?;conversations::create(&tx,"qualification",None,None,None)?;
 for n in 0..5000 {messages::insert_if_absent(&tx,&StoredMessage{id:format!("m{n}"),conversation_id:"qualification".into(),parent_id:(n>0).then(||format!("m{}",n-1)),role:if n%2==0{MessageRole::User}else{MessageRole::Assistant},parts:vec![MessagePart::Text{text:"x".repeat(1024)}],status:MessageStatus::Complete,stop_reason:None,provider:None,model:None,usage:None,error:None,created_at:n})?;}
 conversations::set_head(&tx,"qualification","m4999")?;tx.commit()?;
 let mut micros=vec![];let mut bytes=0;for _ in 0..50{let start=std::time::Instant::now();let page=messages::branch_page(c,"qualification",None,None,50)?;micros.push(start.elapsed().as_micros());assert_eq!(page.messages.len(),50);assert!(page.next_cursor.is_some());bytes=serde_json::to_vec(&page)?.len();}
 micros.sort_unstable();println!("history_sample messages=5000 text_bytes=5120000 samples=50 page_messages=50 page_json_bytes={bytes} p50_us={} p95_us={}",micros[25],micros[47]);Ok(())}).unwrap();
}
