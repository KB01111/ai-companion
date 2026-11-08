use super::*;

#[test]
fn embedded_context_counts_utf8_and_native_metadata_even_after_small_billed_usage() {
    let user: AgentMessage = serde_json::from_value(serde_json::json!({
        "role":"user","content":"é".repeat(25_000),"timestamp":1,
    })).unwrap();
    let assistant: AgentMessage = serde_json::from_value(serde_json::json!({
        "role":"assistant","content":[{"type":"text","text":"ok"}],
        "api":"host","provider":"host","model":"host",
        "usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},
        "stopReason":"stop","timestamp":2,
        "diagnostics":[{"type":"helios_native_turn","timestamp":2,"details":{"retained":"x".repeat(1024)}}],
    })).unwrap();
    let messages=vec![user,assistant];
    let serialized=messages.iter().map(|message|serde_json::to_vec(message).unwrap().len() as u64).sum::<u64>();
    assert!(estimate_context_tokens(&messages).tokens>=serialized,"physical request exposure cannot shrink to the latest billed count");
    assert!(threshold_compaction_due(&messages,65_536,1024,&CompactionSettings::default()));
}
