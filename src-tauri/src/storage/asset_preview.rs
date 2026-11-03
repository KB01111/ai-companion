//! Only bounded, static thumbnails are decoded by the webview, never original image payloads.
use crate::error::{AppError, AppResult};
use std::io::Cursor;

pub fn thumbnail(bytes: &[u8], mime: &str) -> AppResult<Vec<u8>> {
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
    let preview = reader().decode().map_err(|_| invalid())?.thumbnail(512, 512).to_rgba8();
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(preview).write_to(&mut output, image::ImageFormat::Png).map_err(|_| invalid())?;
    if output.get_ref().len() > 2 * 1024 * 1024 {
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
