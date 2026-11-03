//! Capture is reachable only from the explicit composer action. Never called during tests.
use crate::error::{AppError, AppResult};
pub fn encode_bgra(width: u32, height: u32, mut pixels: Vec<u8>) -> AppResult<Vec<u8>> {
    if width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || u64::from(width) * u64::from(height) > 16 * 1024 * 1024
        || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4
    {
        return Err(AppError::InvalidInput(
            "Screenshot exceeds 8192 pixels per side or 16 megapixels, or contains invalid pixels.".into(),
        ));
    }
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    let image = image::RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| AppError::Internal("Could not encode screenshot.".into()))?;
    let mut output = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut output, image::ImageFormat::Png)
        .map_err(|_| AppError::Internal("Could not encode screenshot.".into()))?;
    if output.get_ref().len() as u64 > crate::storage::assets::MAX_ASSET_BYTES {
        return Err(AppError::InvalidInput("Screenshot exceeds the attachment size limit.".into()));
    }
    Ok(output.into_inner())
}

#[cfg(windows)]
pub fn capture_primary() -> AppResult<Vec<u8>> {
    use windows::Win32::{
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN},
    };
    let failed = || {
        AppError::InvalidInput(
            "Could not capture the primary display. Check that the desktop is available and retry.".into(),
        )
    };
    unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0
            || height <= 0
            || width > 8192
            || height > 8192
            || i64::from(width) * i64::from(height) > 16 * 1024 * 1024
        {
            return Err(failed());
        }
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err(failed());
        }
        let memory = CreateCompatibleDC(Some(screen));
        if memory.is_invalid() {
            ReleaseDC(None, screen);
            return Err(failed());
        }
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err(failed());
        }
        let original = SelectObject(memory, HGDIOBJ(bitmap.0));
        if original.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err(failed());
        }
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), 0, 0, SRCCOPY | CAPTUREBLT);
        SelectObject(memory, original);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = if copied.is_ok() {
            GetDIBits(memory, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS)
        } else {
            0
        };
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if lines != height {
            return Err(failed());
        }
        encode_bgra(width as u32, height as u32, pixels)
    }
}
#[cfg(not(windows))]
pub fn capture_primary() -> AppResult<Vec<u8>> {
    Err(AppError::NotConfigured("Screenshot capture requires Windows.".into()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owned_pixel_fixture_encodes_correctly_and_rejects_overflow_or_dimensions() {
        let png = encode_bgra(2, 1, vec![255, 0, 0, 0, 0, 0, 255, 0]).unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [255, 0, 0, 255]);
        assert!(encode_bgra(u32::MAX, 2, vec![]).is_err());
        assert!(encode_bgra(8193, 1, vec![]).is_err());
        assert!(encode_bgra(2, 2, vec![0; 4]).is_err());
    }
}
