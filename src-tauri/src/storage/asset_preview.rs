//! Only bounded, static thumbnails are decoded by the webview, never original image payloads.
use crate::error::{AppError, AppResult};
use std::io::Cursor;

pub fn model_image(bytes: &[u8], mime: &str) -> AppResult<Vec<u8>> {
    resize(bytes, mime, 2048, 32 * 1024 * 1024)
}
pub(crate) fn pdf_page(bytes: &[u8]) -> AppResult<Vec<u8>> {
    resize(bytes, "image/png", 1600, 4 * 1024 * 1024)
}

pub fn thumbnail(bytes: &[u8], mime: &str) -> AppResult<Vec<u8>> {
    resize(bytes, mime, 512, 2 * 1024 * 1024)
}
fn resize(bytes: &[u8], mime: &str, side: u32, max_output: usize) -> AppResult<Vec<u8>> {
    let invalid = || {
        AppError::InvalidInput("Image preview is unavailable: damaged image or exceeds 8192 pixels per side / 16 megapixels. Save the original file to view it elsewhere.".into())
    };
    if bytes.len() as u64 > super::assets::MAX_ASSET_BYTES {
        return Err(invalid());
    }
    let format = match mime {
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/webp" => image::ImageFormat::WebP,
        _ => return Err(invalid()),
    };
    let reader = || {
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        reader
    };
    let (width, height) = reader().into_dimensions().map_err(|_| invalid())?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    // decode() reads a single still frame, never AnimationDecoder's unbounded frame iterator.
    let decoded = reader().decode().map_err(|_| invalid())?;
    let preview =
        if width > side || height > side { decoded.thumbnail(side, side).to_rgba8() } else { decoded.to_rgba8() };
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(preview).write_to(&mut output, image::ImageFormat::Png).map_err(|_| invalid())?;
    if output.get_ref().len() > max_output {
        return Err(invalid());
    }
    Ok(output.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(width, height).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }
    #[test]
    fn provider_image_preserves_ordinary_screenshot_resolution_separately_from_ui_thumbnail() {
        let result = model_image(&png(1920, 1080), "image/png").unwrap();
        assert_eq!(image::load_from_memory(&result).unwrap().width(), 1920);
        let result = model_image(&png(4096, 2048), "image/png").unwrap();
        assert_eq!(image::load_from_memory(&result).unwrap().width(), 2048);
    }
    #[test]
    fn produces_small_static_previews_and_rejects_decode_bombs() {
        let result = thumbnail(&png(1024, 256), "image/png").unwrap();
        let dimensions =
            image::ImageReader::new(Cursor::new(result)).with_guessed_format().unwrap().into_dimensions().unwrap();
        assert_eq!(dimensions, (512, 128));
        assert!(thumbnail(&png(8193, 1), "image/png").is_err());
        assert!(thumbnail(&png(4097, 4096), "image/png").is_err());
        assert!(thumbnail(b"\x89PNG\r\n\x1a\ninvalid", "image/png").is_err());
        assert!(thumbnail(b"not jpeg", "image/jpeg").is_err());
        assert!(thumbnail(b"RIFF0000WEBPinvalid", "image/webp").is_err());
    }
}
