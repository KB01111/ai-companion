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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MonitorRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    primary: bool,
}

/// `None` captures the primary monitor (or the only one); an index picks the monitor at
/// that position in the enumeration order.
#[cfg(windows)]
fn select_monitor(monitors: &[MonitorRect], requested: Option<usize>) -> Option<MonitorRect> {
    match requested {
        None => monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).copied(),
        Some(index) => monitors.get(index).copied(),
    }
}

#[cfg(windows)]
fn enumerate_monitors() -> Vec<MonitorRect> {
    use windows::{
        core::BOOL,
        Win32::{
            Foundation::{LPARAM, RECT},
            Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
            UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
        },
    };

    struct Collector {
        handles: Vec<HMONITOR>,
    }
    // SAFETY: invoked synchronously by `EnumDisplayMonitors` with `data` pointing to the stack `Collector`.
    unsafe extern "system" fn each(monitor: HMONITOR, _dc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: the LPARAM carries the collector reference, alive for the whole call.
        let collector = unsafe { &mut *(data.0 as *mut Collector) };
        collector.handles.push(monitor);
        BOOL(1)
    }

    let mut collector = Collector { handles: Vec::new() };
    // SAFETY: the callback data is a stack reference that EnumDisplayMonitors does not
    // retain; enumeration failures leave an empty list for the caller's error path.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut collector as *mut _ as isize)) };
    collector
        .handles
        .iter()
        .filter_map(|&m| {
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            // SAFETY: MONITORINFO is a plain output struct of the documented size.
            unsafe { GetMonitorInfoW(m, &mut info) }.as_bool().then(|| MonitorRect {
                x: info.rcMonitor.left,
                y: info.rcMonitor.top,
                w: info.rcMonitor.right - info.rcMonitor.left,
                h: info.rcMonitor.bottom - info.rcMonitor.top,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            })
        })
        .collect()
}

#[cfg(windows)]
fn display_unavailable() -> AppError {
    AppError::InvalidInput("Could not capture the display. Check that the desktop is available and retry.".into())
}

/// Copy one monitor's full rectangle to PNG bytes. `CAPTUREBLT` is deliberately omitted:
/// layered windows (some tooltips and overlays) are excluded, but the desktop no longer
/// flickers while capturing.
#[cfg(windows)]
fn blit_monitor_to_png(area: MonitorRect) -> AppResult<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
    };
    let (x, y, width, height) = (area.x, area.y, area.w, area.h);
    if width <= 0
        || height <= 0
        || width > 8192
        || height > 8192
        || i64::from(width) * i64::from(height) > 16 * 1024 * 1024
    {
        return Err(display_unavailable());
    }
    // SAFETY: GDI handles (`screen`, `memory`, `bitmap`, `original`) are checked for validity and
    // released in reverse order on every path; `pixels` is sized for `width * height * 4` BGRA bytes.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err(display_unavailable());
        }
        let memory = CreateCompatibleDC(Some(screen));
        if memory.is_invalid() {
            ReleaseDC(None, screen);
            return Err(display_unavailable());
        }
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err(display_unavailable());
        }
        let original = SelectObject(memory, HGDIOBJ(bitmap.0));
        if original.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return Err(display_unavailable());
        }
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), x, y, SRCCOPY);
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
            return Err(display_unavailable());
        }
        encode_bgra(width as u32, height as u32, pixels)
    }
}

/// Capture a whole monitor as PNG bytes: the primary monitor by default, or the monitor
/// at `index` in enumeration order.
#[cfg(windows)]
pub fn capture_monitor(index: Option<usize>) -> AppResult<Vec<u8>> {
    let monitors = enumerate_monitors();
    let Some(area) = select_monitor(&monitors, index) else {
        return Err(display_unavailable());
    };
    blit_monitor_to_png(area)
}

#[cfg(windows)]
pub fn capture_primary() -> AppResult<Vec<u8>> {
    capture_monitor(None)
}
#[cfg(not(windows))]
pub fn capture_primary() -> AppResult<Vec<u8>> {
    Err(AppError::NotConfigured("Screenshot capture requires Windows.".into()))
}
#[cfg(not(windows))]
pub fn capture_monitor(_index: Option<usize>) -> AppResult<Vec<u8>> {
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
    #[cfg(windows)]
    #[test]
    fn monitor_selection_defaults_to_primary_and_indexes_enumeration_order() {
        let secondary = MonitorRect { x: -1920, y: 0, w: 1920, h: 1080, primary: false };
        let primary = MonitorRect { x: 0, y: 0, w: 2560, h: 1440, primary: true };
        let monitors = [secondary, primary];
        assert_eq!(select_monitor(&monitors, None), Some(primary), "the default capture is the primary monitor");
        assert_eq!(select_monitor(&monitors, Some(0)), Some(secondary));
        assert_eq!(select_monitor(&monitors, Some(1)), Some(primary));
        assert_eq!(select_monitor(&monitors, Some(2)), None, "an out-of-range index is refused");
        let lone = [MonitorRect { x: 512, y: 0, w: 1024, h: 768, primary: false }];
        assert_eq!(select_monitor(&lone, None), Some(lone[0]), "a lone monitor serves the default");
        assert_eq!(select_monitor(&[], None), None);
    }
}
