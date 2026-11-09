//! look_at_screen's capture (tools/screen.py): the monitor under the cursor, through GDI,
//! downscaled to 1280 px on its long side, as base64 PNG. Never written to disk.

use std::mem::{size_of, zeroed};

use image::{imageops::FilterType, RgbImage};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW,
    MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

pub fn capture_png_b64() -> anyhow::Result<String> {
    let (w, h, bgra) = unsafe { grab()? };
    let mut rgb = RgbImage::new(w as u32, h as u32);
    for (i, px) in rgb.pixels_mut().enumerate() {
        *px = image::Rgb([bgra[i * 4 + 2], bgra[i * 4 + 1], bgra[i * 4]]);
    }
    let max = w.max(h) as f64;
    let img = if max > 1280.0 {
        let k = 1280.0 / max;
        image::imageops::resize(&rgb, (w as f64 * k).round() as u32, (h as f64 * k).round() as u32, FilterType::Triangle)
    } else {
        rgb
    };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(crate::tools::b64(&png))
}

unsafe fn grab() -> anyhow::Result<(usize, usize, Vec<u8>)> {
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        anyhow::bail!("no monitor info");
    }
    let r = mi.rcMonitor;
    let (w, h) = ((r.right - r.left) as i32, (r.bottom - r.top) as i32);
    let screen = GetDC(std::ptr::null_mut());
    let mem = CreateCompatibleDC(screen);
    let bmp = CreateCompatibleBitmap(screen, w, h);
    let old = SelectObject(mem, bmp);
    let ok = BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY) != 0;
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1,
                                      biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(mem, bmp, 0, h as u32, buf.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(std::ptr::null_mut(), screen);
    if !ok || lines == 0 {
        anyhow::bail!("the screen copy failed");
    }
    Ok((w as usize, h as usize, buf))
}

#[cfg(test)]
mod tests {
    /// Saves one capture where SCREEN_PNG says (DPI-aware like main.rs), to compare with screen.py:
    /// SCREEN_PNG=... cargo test --release capture_to_file -- --ignored
    #[test]
    #[ignore]
    fn capture_to_file() {
        unsafe {
            windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let b64 = super::capture_png_b64().unwrap();
        let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
        std::fs::write(std::env::var("SCREEN_PNG").unwrap(), png).unwrap();
    }
}
