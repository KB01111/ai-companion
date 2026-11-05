//! Bounded OpenAI media HTTP transport. Endpoint overrides are private fixture seams only.
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequest {
    pub prompt: String,
    pub size: String,
    pub quality: String,
    pub reference_ids: Vec<String>,
    pub previous_artifact_id: Option<String>,
}

pub async fn transcribe(key: &str, wav: Vec<u8>, cancel: &CancellationToken) -> AppResult<String> {
    transcribe_at(key, wav, cancel, "https://api.openai.com/v1/audio/transcriptions").await
}
pub(crate) async fn transcribe_at(
    key: &str,
    wav: Vec<u8>,
    cancel: &CancellationToken,
    endpoint: &str,
) -> AppResult<String> {
    transcribe_file_at(key, wav, "audio/wav", "recording.wav", cancel, endpoint).await
}
pub(crate) async fn transcribe_file_at(
    key: &str,
    bytes: Vec<u8>,
    mime: &str,
    filename: &str,
    cancel: &CancellationToken,
    endpoint: &str,
) -> AppResult<String> {
    crate::audio_input::duration_millis(&bytes, mime)?;
    let form = reqwest::multipart::Form::new().text("model", "gpt-transcribe").part(
        "file",
        reqwest::multipart::Part::bytes(bytes)
            .file_name(filename.to_string())
            .mime_str(mime)
            .map_err(|_| AppError::Internal("Invalid audio type.".into()))?,
    );
    let value = send(client()?.post(endpoint).bearer_auth(key).multipart(form), cancel, 256 * 1024).await?;
    value["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 199_000)
        .map(str::to_owned)
        .ok_or_else(|| AppError::InvalidInput("Transcription returned no usable text. Record again.".into()))
}
pub async fn images(
    key: &str,
    request: &ImageRequest,
    references: Vec<(String, String, Vec<u8>)>,
    cancel: &CancellationToken,
) -> AppResult<Vec<u8>> {
    images_at(key, request, references, cancel, "https://api.openai.com/v1/images").await
}
pub fn validate_image_request(request: &ImageRequest) -> AppResult<()> {
    if request.prompt.trim().is_empty()
        || request.prompt.len() > 16_000
        || request.reference_ids.len() > 4
        || !["auto", "low", "medium", "high", "xhigh", "max"].contains(&request.quality.as_str())
        || !["auto", "1024x1024", "1536x1024", "1024x1536"].contains(&request.size.as_str())
    {
        return Err(AppError::InvalidInput(
            "Enter an image prompt up to 16000 bytes, up to four references, and a supported size/quality.".into(),
        ));
    }
    Ok(())
}
pub(crate) async fn images_at(
    key: &str,
    request: &ImageRequest,
    references: Vec<(String, String, Vec<u8>)>,
    cancel: &CancellationToken,
    endpoint: &str,
) -> AppResult<Vec<u8>> {
    use base64::Engine;
    validate_image_request(request)?;
    let client = client()?;
    let builder = if references.is_empty() {
        client.post(format!("{endpoint}/generations")).json(&serde_json::json!({"model":"gpt-image-2.5-sunburst","prompt":request.prompt,"size":request.size,"quality":request.quality,"output_format":"png","n":1}))
    } else {
        if references.len() > 4
            || references.iter().any(|(_, mime, bytes)| {
                !["image/png", "image/jpeg", "image/webp"].contains(&mime.as_str())
                    || bytes.len() > crate::storage::assets::MAX_ASSET_BYTES as usize
            })
        {
            return Err(AppError::InvalidInput(
                "Use up to four PNG, JPEG or WebP references, each up to 32 MiB.".into(),
            ));
        }
        let mut form = reqwest::multipart::Form::new()
            .text("model", "gpt-image-2.5-sunburst")
            .text("prompt", request.prompt.clone())
            .text("size", request.size.clone())
            .text("quality", request.quality.clone())
            .text("output_format", "png")
            .text("n", "1");
        for (name, mime, bytes) in references {
            form = form.part(
                "image[]",
                reqwest::multipart::Part::bytes(bytes)
                    .file_name(name)
                    .mime_str(&mime)
                    .map_err(|_| AppError::InvalidInput("Unsupported reference image type.".into()))?,
            );
        }
        client.post(format!("{endpoint}/edits")).multipart(form)
    };
    let value = send(builder.bearer_auth(key), cancel, 46 * 1024 * 1024).await?;
    let encoded = value["data"]
        .as_array()
        .filter(|v| v.len() == 1)
        .and_then(|v| v[0]["b64_json"].as_str())
        .ok_or_else(|| AppError::InvalidInput("Image service returned no image. Retry generation.".into()))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| AppError::InvalidInput("Image service returned invalid image data.".into()))?;
    if bytes.len() > crate::storage::assets::MAX_ASSET_BYTES as usize {
        return Err(AppError::InvalidInput("Generated image exceeds 32 MiB.".into()));
    }
    // Decode with the same bounded preview path before persisting or displaying the image.
    crate::storage::asset_preview::model_image(&bytes, "image/png")?;
    Ok(bytes)
}
fn client() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|_| AppError::Internal("Could not start media transport.".into()))
}
async fn send(
    request: reqwest::RequestBuilder,
    cancel: &CancellationToken,
    limit: usize,
) -> AppResult<serde_json::Value> {
    // Paid media operations never retry automatically after uncertain delivery.
    tokio::select! {biased; _=cancel.cancelled()=>Err(AppError::InvalidInput("Media operation cancelled.".into())), result=async {
        let mut response=request.send().await.map_err(|_|AppError::InvalidInput("Media connection failed. Check your connection before retrying.".into()))?;
        if !response.status().is_success(){return Err(AppError::InvalidInput(format!("Media service HTTP {}. Check the capability service key and account access in Settings > Providers.",response.status().as_u16())));}
        let mut bytes=Vec::new();while let Some(chunk)=response.chunk().await.map_err(|_|AppError::InvalidInput("Media response interrupted. Retry explicitly if needed.".into()))? {if bytes.len()+chunk.len()>limit{return Err(AppError::InvalidInput("Media response exceeded the size limit.".into()));}bytes.extend_from_slice(&chunk);}
        serde_json::from_slice(&bytes).map_err(|_|AppError::InvalidInput("Media service returned malformed JSON.".into()))
    }=>result}
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use wiremock::{
        matchers::{header, method, path},
        Mock, MockServer, ResponseTemplate,
    };
    fn request() -> ImageRequest {
        ImageRequest {
            prompt: "A blue lake".into(),
            size: "1024x1024".into(),
            quality: "high".into(),
            reference_ids: vec![],
            previous_artifact_id: None,
        }
    }
    fn png() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }
    #[tokio::test]
    async fn transcription_posts_wav_with_exact_model_and_no_automatic_retry() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/transcriptions"))
            .and(header("authorization", "Bearer fixture-media"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"text":"Please explain the lake."})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let text = transcribe_at(
            "fixture-media",
            crate::media_audio::wav(&vec![0; 2400]),
            &CancellationToken::new(),
            &format!("{}/transcriptions", server.uri()),
        )
        .await
        .unwrap();
        assert_eq!(text, "Please explain the lake.");
        let calls = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&calls[0].body);
        assert!(body.contains("gpt-transcribe") && body.contains("recording.wav"));
    }
    #[tokio::test]
    async fn generation_and_edit_use_base64_png_and_multipart_references() {
        let server = MockServer::start().await;
        let png = png();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"data":[{"b64_json":base64::engine::general_purpose::STANDARD.encode(&png)}]}),
            ))
            .expect(2)
            .mount(&server)
            .await;
        let cancel = CancellationToken::new();
        assert_eq!(images_at("fixture-media", &request(), vec![], &cancel, &server.uri()).await.unwrap(), png);
        assert_eq!(
            images_at(
                "fixture-media",
                &request(),
                vec![("source.png".into(), "image/png".into(), png.clone())],
                &cancel,
                &server.uri()
            )
            .await
            .unwrap(),
            png
        );
        let calls = server.received_requests().await.unwrap();
        assert_eq!(calls[0].url.path(), "/generations");
        assert_eq!(calls[1].url.path(), "/edits");
        let first: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
        assert_eq!(first["model"], "gpt-image-2.5-sunburst");
        assert!(first.get("response_format").is_none());
        let body = String::from_utf8_lossy(&calls[1].body);
        assert!(body.contains("image[]") && body.contains("source.png") && body.contains("gpt-image-2.5-sunburst"));
    }
    #[tokio::test]
    async fn malformed_media_http_permission_denial_cancel_and_retry_boundaries() {
        let server = MockServer::start().await;
        Mock::given(path("/denied"))
            .respond_with(ResponseTemplate::new(403).set_body_string("fixture-media secret"))
            .expect(1)
            .mount(&server)
            .await;
        let error = transcribe_at(
            "fixture-media",
            crate::media_audio::wav(&vec![0; 2400]),
            &CancellationToken::new(),
            &format!("{}/denied", server.uri()),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("403") && !error.contains("fixture-media"));
        Mock::given(path("/malformed"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"text":null})))
            .mount(&server)
            .await;
        assert!(transcribe_at(
            "fixture-media",
            crate::media_audio::wav(&vec![0; 2400]),
            &CancellationToken::new(),
            &format!("{}/malformed", server.uri())
        )
        .await
        .is_err());
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(images_at("fixture-media", &request(), vec![], &cancel, &server.uri()).await.is_err());
        let mut invalid = request();
        invalid.size = "100000x100000".into();
        assert!(images_at("fixture-media", &invalid, vec![], &CancellationToken::new(), &server.uri()).await.is_err());
    }
}
