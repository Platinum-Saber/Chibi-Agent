//! The studio's backdrop (Saber, 2026-11-15): the wallpaper, sharp, that can be changed (Windows' own by
//! default, or an image picked in Appearance), plus the layers the glass panes need:
//! - `sharp`: the image decoded, at most SHARP_MAX wide (dimming happens when it's drawn);
//! - `frost`: a heavily blurred small copy that each pane shows under itself, cached in
//!   %LOCALAPPDATA%\ChibiAgent\studio-frost.png (key in studio-frost.key);
//! - `soften`: an optional blur of the whole background (Appearance → Background blur, 0 = off).

use std::path::{Path, PathBuf};
use std::time::Instant;

pub const SHARP_MAX: usize = 2560;
pub const FROST_WIDTH: usize = 320;
pub const FROST_RADIUS: usize = 7; // at FROST_WIDTH: ~55 px on a 2560 px wallpaper
pub const SOFT_WIDTH: usize = 960;

pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// The layers of one backdrop, and what the log needs.
pub struct Layers {
    pub sharp: Image,
    pub frost: Image,
    pub source: String,
    pub frost_cached: bool,
    pub ms_sharp: u128,
    pub ms_frost: u128,
}

/// Windows' current wallpaper file (SPI_GETDESKWALLPAPER), else its transcoded copy.
pub fn windows_wallpaper() -> Option<PathBuf> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER};
    let mut buf = [0u16; 520];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as _, 0) } != 0;
    if ok {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let p = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        if n > 0 && p.is_file() {
            return Some(p);
        }
    }
    let t = PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft\\Windows\\Themes\\TranscodedWallpaper");
    t.is_file().then_some(t)
}

/// Decode a JPEG or PNG to RGBA8.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut dec = png::Decoder::new(bytes);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut rd = dec.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; rd.output_buffer_size()];
        let fi = rd.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let ch = match fi.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::Rgb => 3,
            png::ColorType::GrayscaleAlpha => 2,
            _ => 1,
        };
        let (w, h) = (fi.width as usize, fi.height as usize);
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let row = &buf[y * fi.line_size..];
            for x in 0..w {
                let p = &row[x * ch..x * ch + ch];
                let (r, g, b) = if ch >= 3 { (p[0], p[1], p[2]) } else { (p[0], p[0], p[0]) };
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        return Ok(Image { w, h, rgba });
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let mut dec = jpeg_decoder::Decoder::new(bytes);
        let px = dec.decode().map_err(|e| e.to_string())?;
        let info = dec.info().ok_or("no JPEG info")?;
        let (w, h) = (info.width as usize, info.height as usize);
        let mut rgba = Vec::with_capacity(w * h * 4);
        match info.pixel_format {
            jpeg_decoder::PixelFormat::RGB24 => px.chunks_exact(3).for_each(|p| rgba.extend_from_slice(&[p[0], p[1], p[2], 255])),
            jpeg_decoder::PixelFormat::L8 => px.iter().for_each(|&l| rgba.extend_from_slice(&[l, l, l, 255])),
            jpeg_decoder::PixelFormat::CMYK32 => px.chunks_exact(4).for_each(|p| {
                let k = 255 - p[3] as u32;
                let f = |c: u8| ((255 - c as u32) * k / 255) as u8;
                rgba.extend_from_slice(&[f(p[0]), f(p[1]), f(p[2]), 255]);
            }),
            other => return Err(format!("JPEG pixel format {other:?}")),
        }
        return Ok(Image { w, h, rgba });
    }
    Err("not a JPEG or PNG".into())
}

/// Area-average downscale to `width` (keeps the aspect ratio).
pub fn downscale(src: &Image, width: usize) -> Image {
    if src.w <= width {
        return Image { w: src.w, h: src.h, rgba: src.rgba.clone() };
    }
    let (w, h) = (width, (src.h * width / src.w).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let (y0, y1) = (y * src.h / h, ((y + 1) * src.h / h).max(y * src.h / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * src.w / w, ((x + 1) * src.w / w).max(x * src.w / w + 1));
            let mut acc = [0u32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * src.w + sx) * 4;
                    for c in 0..3 {
                        acc[c] += src.rgba[i + c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * w + x) * 4;
            for c in 0..3 {
                out[o + c] = (acc[c] / n) as u8;
            }
            out[o + 3] = 255;
        }
    }
    Image { w, h, rgba: out }
}

/// Three box-blur passes (horizontal then vertical): close to a Gaussian of sigma ~ radius.
pub fn blur(img: &mut Image, radius: usize) {
    if radius == 0 {
        return;
    }
    let (w, h) = (img.w, img.h);
    let mut tmp = vec![0u8; w * h * 4];
    for _ in 0..3 {
        pass(&img.rgba, &mut tmp, w, h, radius, true);
        pass(&tmp, &mut img.rgba, w, h, radius, false);
    }
}

fn pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let at = |line: usize, i: usize| if horizontal { (line * w + i) * 4 } else { (i * w + line) * 4 };
    let n = (2 * r + 1) as u32;
    for line in 0..lines {
        for c in 0..3 {
            let get = |i: isize| src[at(line, i.clamp(0, len as isize - 1) as usize) + c] as u32;
            let mut sum: u32 = (-(r as isize)..=r as isize).map(get).sum();
            for i in 0..len {
                dst[at(line, i) + c] = (sum / n) as u8;
                sum += get(i as isize + r as isize + 1);
                sum -= get(i as isize - r as isize);
            }
        }
        for i in 0..len {
            dst[at(line, i) + 3] = 255;
        }
    }
}


/// A flat dark gradient for when there's no readable wallpaper.
pub fn fallback() -> Image {
    let (w, h) = (64, 40);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let t = (x + y) as f32 / (w + h) as f32;
            rgba.extend_from_slice(&[(0x1a as f32 + 30.0 * t) as u8, (0x24 as f32 + 10.0 * t) as u8, (0x31 as f32 - 6.0 * t) as u8, 255]);
        }
    }
    Image { w, h, rgba }
}

fn cache_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ChibiAgent"))
}

fn key_for(path: &Path) -> String {
    let meta = std::fs::metadata(path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{}|{}|{}|{FROST_WIDTH}|{FROST_RADIUS}", path.display(), mtime, meta.map(|m| m.len()).unwrap_or(0))
}

fn read_png_rgba(path: &Path) -> Option<Image> {
    decode(&std::fs::read(path).ok()?).ok()
}

fn write_png_rgba(path: &Path, img: &Image) -> std::io::Result<()> {
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut e = png::Encoder::new(f, img.w as u32, img.h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().map_err(std::io::Error::other)?.write_image_data(&img.rgba).map_err(std::io::Error::other)
}

fn frost_of(src: &Image) -> Image {
    let mut f = downscale(src, FROST_WIDTH);
    blur(&mut f, FROST_RADIUS);
    f
}

/// The layers for `picked` (None: Windows' wallpaper).
pub fn build(picked: Option<&Path>) -> Layers {
    let t0 = Instant::now();
    let path = picked.map(Path::to_path_buf).or_else(windows_wallpaper);
    let plain = |why: String| {
        let f = fallback();
        Layers { frost: frost_of(&f), sharp: f, source: why, frost_cached: false, ms_sharp: 0, ms_frost: 0 }
    };
    let Some(path) = path else { return plain("no wallpaper found: a plain gradient".into()) };
    let full = match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| decode(&b)) {
        Ok(img) => img,
        Err(e) => return plain(format!("{}: {e}", path.display())),
    };
    let sharp = downscale(&full, SHARP_MAX);
    drop(full);
    let ms_sharp = t0.elapsed().as_millis();
    let t1 = Instant::now();
    let key = key_for(&path);
    let dir = cache_dir();
    let cached = dir.as_ref().and_then(|d| {
        (std::fs::read_to_string(d.join("studio-frost.key")).ok().as_deref() == Some(key.as_str())).then(|| read_png_rgba(&d.join("studio-frost.png"))).flatten()
    });
    let frost_cached = cached.is_some();
    let frost = cached.unwrap_or_else(|| {
        let f = frost_of(&sharp);
        if let Some(d) = &dir {
            let _ = std::fs::create_dir_all(d);
            if write_png_rgba(&d.join("studio-frost.png"), &f).is_ok() {
                let _ = std::fs::write(d.join("studio-frost.key"), &key);
            }
        }
        f
    });
    Layers { sharp, frost, source: path.display().to_string(), frost_cached, ms_sharp, ms_frost: t1.elapsed().as_millis() }
}

/// Appearance → Background blur: the whole background blurred by `radius` (at SOFT_WIDTH).
pub fn soften(sharp: &Image, radius: usize) -> Image {
    let mut s = downscale(sharp, SOFT_WIDTH);
    blur(&mut s, radius);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: usize, h: usize, cell: usize) -> Image {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = if (x / cell + y / cell) % 2 == 0 { 255 } else { 0 };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        Image { w, h, rgba }
    }

    #[test]
    fn downscale_keeps_aspect_and_averages() {
        let s = downscale(&checker(1920, 1080, 1), 480);
        assert_eq!((s.w, s.h), (480, 270));
        // each output pixel averages a 4 x 4 block of a 1 px checker: grey
        assert!(s.rgba[0].abs_diff(128) <= 1, "{}", s.rgba[0]);
    }

    #[test]
    fn blur_flattens_a_checker() {
        let mut img = checker(64, 64, 4);
        blur(&mut img, 4);
        let mid = img.rgba[(32 * 64 + 32) * 4] as i32;
        assert!((mid - 128).abs() < 20, "{mid}");
    }


    #[test]
    fn decodes_png() {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 2, 1);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        }
        let img = decode(&out).unwrap();
        assert_eq!(img.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    }
}
