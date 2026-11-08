//! Sprite-pack image loading in Rust (branch rust/everything), for overlay/chibi_overlay/sprites.py:
//! decode a pose PNG outside the GIL and find its opaque bounds and hair dome (`_bounds`, `_head`)
//! on the alpha channel. The pixels go back as BGRA (QImage.Format_ARGB32 in memory), so Qt's own
//! scaling still makes the stored image: PNG decoding is lossless, the result is bit-identical.

use std::fs::File;
use std::io::BufReader;

use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// x0, y0, x1, y1 of the pixels with alpha > 128 (sprites._bounds), or None.
fn bounds(a: &[u8], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        if let Some(first) = row.iter().position(|&v| v > 128) {
            let last = row.iter().rposition(|&v| v > 128).unwrap_or(first);
            if y0 == usize::MAX { y0 = y; }
            y1 = y;
            x0 = x0.min(first);
            x1 = x1.max(last);
        }
    }
    if y0 == usize::MAX { None } else { Some((x0, y0, x1, y1)) }
}

/// sprites._head: the hair dome (x0, x1, top row) or None.
fn head(a: &[u8], w: usize, h: usize) -> Option<(f64, f64, f64)> {
    let b0 = (0.38 * w as f64) as usize;
    let b1 = (0.62 * w as f64) as usize;
    let top = (0..h).find(|&y| a[y * w + b0..y * w + b1].iter().any(|&v| v > 128))?;
    if top as f64 > 0.4 * h as f64 {
        return None;
    }
    let idx: Vec<usize> = (b0..b1).filter(|&x| a[top * w + x] > 128).collect();
    let mean = idx.iter().sum::<usize>() as f64 / idx.len() as f64;
    let cx = b0 + (mean - b0 as f64) as usize;
    let r = (h - 1).min(top + (0.1 * h as f64) as usize);
    let row = &a[r * w..(r + 1) * w];
    if row[cx] <= 128 {
        return None;
    }
    let mut x0 = cx;
    while x0 > 0 && row[x0 - 1] > 128 { x0 -= 1; }
    let mut x1 = cx;
    while x1 < w - 1 && row[x1 + 1] > 128 { x1 += 1; }
    Some((x0 as f64, x1 as f64, top as f64))
}

type Decoded = (usize, usize, Vec<u8>, Option<(usize, usize, usize, usize)>, Option<(f64, f64, f64)>, bool);

fn decode(path: &str, figure: bool) -> Result<Decoded, String> {
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut dec = png::Decoder::new(BufReader::new(file));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| format!("{path}: {e}"))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("{path}: {e}"))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let chans = match info.color_type {
        png::ColorType::Rgba => 4, png::ColorType::Rgb => 3, png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1, png::ColorType::Indexed => return Err(format!("{path}: indexed after expand")),
    };
    let src = &buf[..w * h * chans];
    let mut bgra = vec![0u8; w * h * 4];
    let mut alpha = vec![0u8; w * h];
    for (i, px) in src.chunks_exact(chans).enumerate() {
        let (r, g, b, a) = match chans { 4 => (px[0], px[1], px[2], px[3]), 3 => (px[0], px[1], px[2], 255),
                                          2 => (px[0], px[0], px[0], px[1]), _ => (px[0], px[0], px[0], 255) };
        bgra[i * 4..i * 4 + 4].copy_from_slice(&[b, g, r, a]);
        alpha[i] = a;
    }
    let bb = bounds(&alpha, w, h);
    let hd = if figure { head(&alpha, w, h) } else { None };
    Ok((w, h, bgra, bb, hd, chans == 4 || chans == 2))
}

/// (width, height, BGRA bytes, bounds or None, head or None, has alpha) for a sprite PNG; no alpha
/// means Qt would load it as Format_RGB32, which it scales differently.
#[pyfunction]
#[pyo3(signature = (path, figure = true))]
pub fn sprite_decode(py: Python<'_>, path: String, figure: bool)
    -> PyResult<(usize, usize, Py<PyBytes>, Option<(usize, usize, usize, usize)>, Option<(f64, f64, f64)>, bool)> {
    let (w, h, px, bb, hd, alpha) = py.allow_threads(|| decode(&path, figure)).map_err(PyOSError::new_err)?;
    Ok((w, h, PyBytes::new(py, &px).unbind(), bb, hd, alpha))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sprite_decode, m)?)?;
    Ok(())
}
