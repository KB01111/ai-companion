//! Images a tool hands back for the model only (for example a computer-use screenshot).
//!
//! A tool that opts in with [`super::Tool::computer_use`] places them under
//! [`MODEL_IMAGES_KEY`] in its JSON result. The broker always removes that key before the result
//! is persisted, audited or sent to the interface, so image bytes never reach conversation
//! storage. Whether the removed images are then shown to the model is decided per run.
use base64::Engine;
use serde_json::Value;

/// Reserved result key. Removed from every tool result, opted in or not.
pub const MODEL_IMAGES_KEY: &str = "$modelImages";
/// Images one tool call may return to the model.
pub const MAX_IMAGES_PER_RESULT: usize = 2;
/// Longest side sent to the model. Below the 2048-pixel admission bound and close to what
/// vision models downscale to anyway, so the cost stays predictable.
pub const MAX_SIDE: u32 = 1568;
const MAX_ENCODED_INPUT: usize = 24 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelImage {
    pub mime_type: String,
    /// Standard base64 without line breaks.
    pub data: String,
}

/// Removes the reserved key from `value` and returns the images it held, still unvalidated.
/// Anything malformed is dropped. The count of images is left in `value` so the interface and
/// the model can tell a screenshot was taken.
pub fn take(value: &mut Value) -> Vec<ModelImage> {
    let Some(raw) = value.as_object_mut().and_then(|map| map.remove(MODEL_IMAGES_KEY)) else {
        return Vec::new();
    };
    let images: Vec<ModelImage> = raw
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let mime_type = item.get("mimeType")?.as_str()?;
            let data = item.get("data")?.as_str()?;
            (data.len() <= MAX_ENCODED_INPUT).then(|| ModelImage { mime_type: mime_type.into(), data: data.into() })
        })
        .take(MAX_IMAGES_PER_RESULT)
        .collect();
    if let Some(map) = value.as_object_mut() {
        map.insert("screenshots".into(), Value::from(images.len()));
    }
    images
}

/// Decodes, bounds and re-encodes one image. Large captures are downscaled and sent as JPEG;
/// anything that does not decode as PNG, JPEG or WebP is refused.
pub fn normalize(image: &ModelImage) -> Option<ModelImage> {
    if !matches!(image.mime_type.as_str(), "image/png" | "image/jpeg" | "image/webp") {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(image.data.as_bytes()).ok()?;
    let reader = || image::ImageReader::new(std::io::Cursor::new(bytes.as_slice())).with_guessed_format().ok();
    let (width, height) = reader()?.into_dimensions().ok()?;
    // Refuse decompression bombs before allocating pixels.
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 64_000_000 {
        return None;
    }
    let decoded = reader()?.decode().ok()?;
    let decoded = if width.max(height) > MAX_SIDE {
        decoded.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        decoded
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    decoded.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(ModelImage {
        mime_type: "image/jpeg".into(),
        data: base64::engine::general_purpose::STANDARD.encode(out.into_inner()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn png(width: u32, height: u32) -> String {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([10, 20, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image).write_to(&mut out, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }

    #[test]
    fn take_removes_the_reserved_key_and_leaves_a_count() {
        let mut value = json!({"ok":true, MODEL_IMAGES_KEY:[{"mimeType":"image/png","data":"AAAA"}]});
        let images = take(&mut value);
        assert_eq!(images.len(), 1);
        assert_eq!(value, json!({"ok":true,"screenshots":1}));
    }

    #[test]
    fn take_ignores_results_without_images_and_drops_malformed_entries() {
        let mut plain = json!({"ok":true});
        assert!(take(&mut plain).is_empty());
        assert_eq!(plain, json!({"ok":true}));
        let mut odd = json!({MODEL_IMAGES_KEY:[{"mimeType":1},"x",{"mimeType":"image/png","data":"AAAA"}]});
        assert_eq!(take(&mut odd).len(), 1);
    }

    #[test]
    fn take_caps_images_per_result() {
        let item = json!({"mimeType":"image/png","data":"AAAA"});
        let mut value = json!({MODEL_IMAGES_KEY:[item.clone(),item.clone(),item]});
        assert_eq!(take(&mut value).len(), MAX_IMAGES_PER_RESULT);
    }

    #[test]
    fn normalize_downscales_large_captures_to_jpeg() {
        let out = normalize(&ModelImage { mime_type: "image/png".into(), data: png(3000, 1500) }).unwrap();
        assert_eq!(out.mime_type, "image/jpeg");
        let bytes = base64::engine::general_purpose::STANDARD.decode(out.data).unwrap();
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!((w, h), (MAX_SIDE, MAX_SIDE / 2));
    }

    #[test]
    fn normalize_refuses_unsupported_or_corrupt_images() {
        assert!(normalize(&ModelImage { mime_type: "image/gif".into(), data: png(4, 4) }).is_none());
        assert!(normalize(&ModelImage { mime_type: "image/png".into(), data: "not base64".into() }).is_none());
        assert!(normalize(&ModelImage { mime_type: "image/png".into(), data: "AAAA".into() }).is_none());
    }
}
