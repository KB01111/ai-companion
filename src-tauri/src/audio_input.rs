//! Validated imported audio and explicit, identity-bound native audio contracts.
use crate::{
    agent::providers::ProviderId,
    error::{AppError, AppResult},
};
use base64::Engine;
use rig_core::message::{Audio, AudioMediaType, DocumentSourceKind, Message, UserContent};
use sha2::{Digest, Sha256};

pub const MAX_BYTES: usize = 25_000_000;
const MAX_MILLIS: u64 = 30 * 60 * 1000;

pub fn known_model(model: &str) -> bool {
    model == "gpt-audio-1.5"
}

pub fn declaration(provider: ProviderId, model: &str, endpoint: Option<&str>) -> AppResult<String> {
    if provider != ProviderId::OpenAi || endpoint.is_none() || model.trim().is_empty() {
        return Err(AppError::InvalidInput("Declare native audio only for a configured custom OpenAI-compatible endpoint and model. Otherwise use Transcribe with OpenAI on the audio attachment.".into()));
    }
    Ok(hex::encode(Sha256::digest(
        serde_json::to_vec(&(provider.as_str(), model, endpoint)).expect("route serializes"),
    )))
}

pub fn native_route(provider: ProviderId, model: &str, endpoint: Option<&str>, saved: Option<&str>) -> bool {
    if provider != ProviderId::OpenAi {
        return false;
    }
    if endpoint.is_none() {
        return known_model(model);
    }
    declaration(provider, model, endpoint).ok().as_deref().is_some_and(|value| saved == Some(value))
}

fn invalid() -> AppError {
    AppError::InvalidInput("Use a valid PCM16 WAV or MPEG Layer III MP3 up to 25 MB and 30 minutes. Convert unsupported audio before transcribing or sending it.".into())
}

/// Inspect every bounded frame/chunk, without decoding samples or trusting extension/header duration.
pub fn duration_millis(bytes: &[u8], mime: &str) -> AppResult<u64> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(invalid());
    }
    let millis = match mime {
        "audio/wav" => wav_millis(bytes)?,
        "audio/mpeg" => mp3_millis(bytes)?,
        _ => return Err(invalid()),
    };
    if millis == 0 || millis > MAX_MILLIS {
        return Err(invalid());
    }
    Ok(millis)
}

fn wav_millis(bytes: &[u8]) -> AppResult<u64> {
    if bytes.len() < 44
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize != bytes.len() - 8
    {
        return Err(invalid());
    }
    let mut at = 12usize;
    let mut format = None;
    let mut data = 0u64;
    while at < bytes.len() {
        let header = bytes.get(at..at + 8).ok_or_else(invalid)?;
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        at += 8;
        let chunk = bytes.get(at..at.checked_add(size).ok_or_else(invalid)?).ok_or_else(invalid)?;
        match &header[..4] {
            b"fmt " => {
                if format.is_some() || chunk.len() < 16 || u16::from_le_bytes(chunk[..2].try_into().unwrap()) != 1 {
                    return Err(invalid());
                }
                let channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap());
                let rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
                let byte_rate = u32::from_le_bytes(chunk[8..12].try_into().unwrap());
                let align = u16::from_le_bytes(chunk[12..14].try_into().unwrap());
                let bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap());
                if !(1..=2).contains(&channels)
                    || !(8000..=48000).contains(&rate)
                    || bits != 16
                    || align != channels * 2
                    || byte_rate != rate * u32::from(align)
                {
                    return Err(invalid());
                }
                format = Some((byte_rate, align));
            }
            b"data" => {
                data += size as u64;
            }
            _ => {}
        }
        at = at.checked_add(size + size % 2).ok_or_else(invalid)?;
    }
    let (rate, align) = format.ok_or_else(invalid)?;
    if at != bytes.len() || data == 0 || !data.is_multiple_of(u64::from(align)) {
        return Err(invalid());
    }
    Ok((data * 1000).div_ceil(u64::from(rate)))
}

fn mp3_millis(bytes: &[u8]) -> AppResult<u64> {
    let mut at = 0usize;
    if bytes.starts_with(b"ID3") {
        let tag = bytes.get(..10).ok_or_else(invalid)?;
        if ![2, 3, 4].contains(&tag[3]) || tag[5] & 0x0f != 0 || tag[6..10].iter().any(|b| b & 0x80 != 0) {
            return Err(invalid());
        }
        let size = tag[6..10].iter().fold(0usize, |n, b| (n << 7) | usize::from(*b));
        at = 10 + size + if tag[3] == 4 && tag[5] & 0x10 != 0 { 10 } else { 0 };
        if at > bytes.len() {
            return Err(invalid());
        }
    }
    let mut frames = 0u64;
    let mut micros = 0u64;
    while at < bytes.len() {
        if bytes.len() - at == 128 && &bytes[at..at + 3] == b"TAG" {
            at += 128;
            break;
        }
        let h = bytes.get(at..at + 4).ok_or_else(invalid)?;
        let version = (h[1] >> 3) & 3;
        let layer = (h[1] >> 1) & 3;
        let bitrate = (h[2] >> 4) as usize;
        let sample = (h[2] >> 2) & 3;
        if h[0] != 255
            || h[1] & 0xe0 != 0xe0
            || version == 1
            || layer != 1
            || bitrate == 0
            || bitrate == 15
            || sample == 3
        {
            return Err(invalid());
        }
        let rate = [44100u64, 48000, 32000][sample as usize]
            / match version {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let kbps = if version == 3 {
            [0u64, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320][bitrate]
        } else {
            [0u64, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bitrate]
        };
        let size = ((if version == 3 { 144 } else { 72 }) * kbps * 1000 / rate + u64::from((h[2] >> 1) & 1)) as usize;
        if size < 4 || at + size > bytes.len() {
            return Err(invalid());
        }
        micros += ((if version == 3 { 1152u64 } else { 576 }) * 1_000_000).div_ceil(rate);
        at += size;
        frames += 1;
        if micros > MAX_MILLIS * 1000 {
            return Err(invalid());
        }
    }
    if at != bytes.len() || frames < 2 {
        return Err(invalid());
    }
    Ok(micros.div_ceil(1000))
}

pub fn tokens(audio: &Audio) -> AppResult<u64> {
    let DocumentSourceKind::Base64(encoded) = &audio.data else {
        return Err(invalid());
    };
    let mime = match audio.media_type {
        Some(AudioMediaType::WAV) => "audio/wav",
        Some(AudioMediaType::MP3) => "audio/mpeg",
        _ => return Err(invalid()),
    };
    Ok(encoded_tokens(encoded, mime)?.0)
}

pub(crate) fn encoded_tokens(encoded: &str, mime: &str) -> AppResult<(u64, u64)> {
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err(invalid());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| invalid())?;
    // OpenAI input audio tariff: one token per100ms. Only admitted native contracts use it;
    // common framing, output reserve and25% context margin remain separate.
    Ok((duration_millis(&bytes, mime)?.div_ceil(100) + 12, bytes.len() as u64))
}

pub fn validate_messages(messages: &[Message], native: bool) -> AppResult<()> {
    for message in messages {
        if let Message::User { content } = message {
            for part in content {
                if let UserContent::Audio(audio) = part {
                    if !native {
                        return Err(AppError::InvalidInput("This model/endpoint has no declared native audio support. Use Transcribe with OpenAI on the attachment (explicit upload using Settings > Providers > Capability services), then retry with its saved transcript. A compatible custom endpoint can instead be declared in model Parameters.".into()));
                    }
                    tokens(audio)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) struct TranscriptionInput {
    db: crate::storage::Db,
    profile: std::path::PathBuf,
    asset: crate::storage::models::AssetRef,
    key: String,
    #[cfg(test)]
    endpoint: Option<String>,
}
pub(crate) fn prepare_transcription(
    db: crate::storage::Db,
    profile: std::path::PathBuf,
    secrets: &dyn crate::security::secrets::SecretStore,
    owner: &str,
    id: &str,
) -> AppResult<TranscriptionInput> {
    let asset = db.with(|c| crate::storage::assets::get(c, owner, id))?;
    if !["audio/wav", "audio/mpeg"].contains(&asset.mime.as_str()) || asset.size > MAX_BYTES as u64 {
        return Err(invalid());
    }
    let key = crate::capabilities::credential(secrets, crate::capabilities::CapabilityService::Openai)?;
    Ok(TranscriptionInput {
        db,
        profile,
        asset,
        key,
        #[cfg(test)]
        endpoint: None,
    })
}
pub(crate) async fn transcribe_owned(
    ctx: crate::agent::runtime::jobs::JobContext,
    input: TranscriptionInput,
) -> AppResult<crate::agent::runtime::jobs::CapabilityResult> {
    let TranscriptionInput {
        db,
        profile,
        asset,
        key,
        #[cfg(test)]
        endpoint,
    } = input;
    ctx.progress(10).await?;
    let owner = asset.conversation_id.clone();
    let id = asset.id.clone();
    let mime = asset.mime.clone();
    let bytes = ctx
        .blocking(move || {
            db.with(|c| {
                let bytes = crate::storage::assets::read(c, &profile, &owner, &id)?;
                duration_millis(&bytes, &mime)?;
                Ok(bytes)
            })
        })
        .await?;
    let service_endpoint = "https://api.openai.com/v1/audio/transcriptions";
    #[cfg(test)]
    let service_endpoint = endpoint.as_deref().unwrap_or(service_endpoint);
    let text =
        crate::media_http::transcribe_file_at(&key, bytes, &asset.mime, &asset.filename, &ctx.token, service_endpoint)
            .await?;
    let text =
        format!("[Generated audio transcript — {}; OpenAI gpt-transcribe; may contain errors]\n{text}", asset.filename);
    Ok(crate::agent::runtime::jobs::CapabilityResult::Transcription { asset_id: asset.id, text })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codec_duration_size_and_identity_are_bounded() {
        let wav = crate::media_audio::wav(&vec![0; 240_000]);
        assert_eq!(duration_millis(&wav, "audio/wav").unwrap(), 10_000);
        let mut bad = wav.clone();
        bad[32] = 1;
        assert!(duration_millis(&bad, "audio/wav").is_err());
        assert!(duration_millis(&wav[..wav.len() - 1], "audio/wav").is_err());
        assert!(duration_millis(&vec![0; MAX_BYTES + 1], "audio/wav").is_err());
        let mut mp3 = vec![0u8; 417 * 383];
        for frame in mp3.chunks_exact_mut(417) {
            frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        }
        assert!((10_000..10_010).contains(&duration_millis(&mp3, "audio/mpeg").unwrap()));
        mp3.pop();
        assert!(duration_millis(&mp3, "audio/mpeg").is_err());
        let endpoint = Some("http://127.0.0.1:1234/v1");
        let saved = declaration(ProviderId::OpenAi, "local-audio", endpoint).unwrap();
        assert!(native_route(ProviderId::OpenAi, "local-audio", endpoint, Some(&saved)));
        assert!(!native_route(ProviderId::OpenAi, "other", endpoint, Some(&saved)));
        assert!(!native_route(ProviderId::OpenAi, "local-audio", Some("http://127.0.0.1:5678/v1"), Some(&saved)));
        assert!(!native_route(ProviderId::OpenRouter, "local-audio", endpoint, Some(&saved)));
        assert!(!native_route(ProviderId::OpenAi, "gpt-audio-1.5", endpoint, None));
        assert!(native_route(ProviderId::OpenAi, "gpt-audio-1.5", None, None));
    }

    #[tokio::test]
    async fn explicit_transcription_uses_separate_service_key_owned_context_and_no_assistant_append() {
        use crate::{
            agent::{
                runtime::{
                    jobs::{CapabilityResult, JobStatus},
                    AgentRuntime, RuntimeConfig,
                },
                tools::ToolRegistry,
            },
            security::secrets::{MemoryStore, SecretStore},
            storage::{assets, conversations, Db},
        };
        use std::{sync::Arc, time::Duration};
        use wiremock::{
            matchers::{header, method},
            Mock, MockServer, ResponseTemplate,
        };
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Bearer fixture-capability-only"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"text":"Owned imported transcript"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        let wav = crate::media_audio::wav(&vec![0; 240_000]);
        let asset = db
            .with(|c| {
                conversations::create(c, "audio", Some("openai"), Some("local-text"), None)?;
                conversations::create(c, "foreign", None, None, None)?;
                assets::import(c, dir.path(), "audio", "source.wav", wav.as_slice())
            })
            .unwrap();
        let secrets = Arc::new(MemoryStore::default());
        assert!(prepare_transcription(db.clone(), dir.path().into(), &*secrets, "audio", &asset.id)
            .err()
            .unwrap()
            .to_string()
            .contains("Capability services"));
        secrets.set(crate::capabilities::CapabilityService::Openai.account(), "fixture-capability-only").unwrap();
        secrets.set(&crate::security::secrets::provider_account("openai"), "fixture-chat-never-upload").unwrap();
        assert!(prepare_transcription(db.clone(), dir.path().into(), &*secrets, "foreign", &asset.id).is_err());
        let mut input = prepare_transcription(db.clone(), dir.path().into(), &*secrets, "audio", &asset.id).unwrap();
        input.endpoint = Some(server.uri());
        db.with(|c|{c.execute_batch("CREATE TRIGGER fail_transcript BEFORE INSERT ON asset_context BEGIN SELECT RAISE(FAIL,'fixture disk failure'); END;")?;Ok(())}).unwrap();
        let rt =
            AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
        let id = rt
            .start_capability_job("audio-transcription", Some("audio".into()), None, move |ctx| {
                transcribe_owned(ctx, input)
            })
            .await
            .unwrap();
        let job = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let job = rt.capability_jobs().await.unwrap().into_iter().find(|j| j.id == id).unwrap();
                if job.status != JobStatus::Running {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(job.status, JobStatus::Completed, "{job:?}");
        assert!(matches!(job.result,Some(CapabilityResult::Transcription {asset_id,..}) if asset_id==asset.id));
        assert!(job.error.as_deref().unwrap().starts_with("Result not saved"));
        db.with(|c| {
            assert!(assets::context(c, &asset.id)?.is_none());
            c.execute_batch("DROP TRIGGER fail_transcript")?;
            Ok(())
        })
        .unwrap();
        rt.resolve_capability_save(&id, false).await.unwrap();
        db.with(|c| {
            let text = assets::context(c, &asset.id)?.unwrap();
            assert!(
                text.contains("Generated audio transcript")
                    && text.contains("OpenAI gpt-transcribe")
                    && text.contains("Owned imported transcript")
            );
            assert_eq!(c.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?, 0);
            assert!(assets::get(c, "foreign", &asset.id).is_err());
            Ok(())
        })
        .unwrap();
        let calls = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&calls[0].body);
        assert!(body.contains("gpt-transcribe") && body.contains("source.wav") && body.contains("audio/wav"));
        assert!(!body.contains("fixture-chat-never-upload"));
    }

    #[tokio::test]
    async fn cancelled_imported_transcription_never_persists_context_or_retries() {
        use crate::{
            agent::{
                runtime::{jobs::JobStatus, AgentRuntime, RuntimeConfig},
                tools::ToolRegistry,
            },
            security::secrets::{MemoryStore, SecretStore},
            storage::{assets, conversations, Db},
        };
        use std::{sync::Arc, time::Duration};
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_secs(30))
                    .set_body_json(serde_json::json!({"text":"Must not persist"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("companion.db")).unwrap();
        let wav = crate::media_audio::wav(&vec![0; 2400]);
        let asset = db
            .with(|c| {
                conversations::create(c, "cancel-audio", None, None, None)?;
                assets::import(c, dir.path(), "cancel-audio", "cancel.wav", wav.as_slice())
            })
            .unwrap();
        let secrets = Arc::new(MemoryStore::default());
        secrets.set(crate::capabilities::CapabilityService::Openai.account(), "fixture-only").unwrap();
        let mut input =
            prepare_transcription(db.clone(), dir.path().into(), &*secrets, "cancel-audio", &asset.id).unwrap();
        input.endpoint = Some(server.uri());
        let rt =
            AgentRuntime::new(db.clone(), secrets, Arc::new(ToolRegistry::builtin()), None, RuntimeConfig::default());
        let id = rt
            .start_capability_job("audio-transcription", Some("cancel-audio".into()), None, move |ctx| {
                transcribe_owned(ctx, input)
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while server.received_requests().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        rt.cancel_capability_job(&id);
        let job = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let job = rt.capability_jobs().await.unwrap().into_iter().find(|j| j.id == id).unwrap();
                if job.status != JobStatus::Running {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(job.status, JobStatus::Cancelled);
        assert!(job.result.is_none());
        assert!(db.with(|c| assets::context(c, &asset.id)).unwrap().is_none());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
