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

/// One walk frame of sprites.Pack._build_walk, from "head = np.roll(...)" to the uint8 result:
/// frame 01's head (rolled by sx, sy, wrapping like np.roll) blended in above the scarf seam,
/// this frame's cream scarf (grown by `grow`, softened) kept in front. `a`, `rf`: BGRA bytes of
/// equal size. The float32 operations run in numpy's order, so the bytes match it exactly.
fn walk_blend_of(a: &[u8], rf: &[u8], w: usize, h: usize, sx: i64, sy: i64, seam: f64, feather: f64, grow: i64) -> Vec<u8> {
    let idx = |y: usize, x: usize| (y * w + x) * 4;
    let wrap = |v: i64, n: usize| v.rem_euclid(n as i64) as usize;
    // m: one value per row, then per pixel (scarf rows lowered below)
    let s32 = (seam + sy as f64 + feather) as f32;
    let d32 = (2.0 * feather) as f32;
    let mut m = vec![0f32; w * h];
    for y in 0..h {
        let v = ((s32 - y as f32) / d32).clamp(0.0, 1.0);
        m[y * w..(y + 1) * w].iter_mut().for_each(|e| *e = v);
    }
    let low = (0.41 * h as f64) as usize;
    let hh = h - low;
    let mut cream = vec![0f32; hh * w];
    for y in 0..hh {
        for x in 0..w {
            let p = &a[idx(low + y, x)..idx(low + y, x) + 4];
            let (b, g, r, al) = (p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32);
            if al > 200.0 && r > 190.0 && g > 160.0 && r - b > 45.0 {
                cream[y * w + x] = 1.0;
            }
        }
    }
    // _grow: max over the (2g+1)^2 rolls, then the mean of the 3x3 rolls, clipped (rolls wrap
    // inside the scarf rows, as np.roll on the slice does). A max over a square is the max over
    // rows of the max over columns, and the 3x3 sum adds whole numbers (0..9): both are exact
    // done separably, with wrapped index tables instead of a modulo per pixel.
    let xs = |d: i64| -> Vec<usize> { (0..w).map(|x| wrap(x as i64 - d, w)).collect() };
    let ys = |d: i64| -> Vec<usize> { (0..hh).map(|y| wrap(y as i64 - d, hh)).collect() };
    let mut rowmax = cream.clone();
    for dx in -grow..=grow {
        let t = xs(dx);
        for y in 0..hh {
            let (src, dst) = (&cream[y * w..(y + 1) * w], y * w);
            for x in 0..w { let v = src[t[x]]; if v > rowmax[dst + x] { rowmax[dst + x] = v; } }
        }
    }
    let mut out = rowmax.clone();
    for dy in -grow..=grow {
        let t = ys(dy);
        for y in 0..hh {
            let src = t[y] * w;
            for x in 0..w { let v = rowmax[src + x]; if v > out[y * w + x] { out[y * w + x] = v; } }
        }
    }
    let mut rows3 = vec![0f32; hh * w];
    for dx in -1i64..=1 {
        let t = xs(dx);
        for y in 0..hh { for x in 0..w { rows3[y * w + x] += out[y * w + t[x]]; } }
    }
    let mut soft = vec![0f32; hh * w];
    for dy in -1i64..=1 {
        let t = ys(dy);
        for y in 0..hh { let src = t[y] * w; for x in 0..w { soft[y * w + x] += rows3[src + x]; } }
    }
    for y in 0..hh {
        for x in 0..w {
            let c = (soft[y * w + x] / 9.0).clamp(0.0, 1.0);
            m[(low + y) * w + x] *= 1.0 - c;
        }
    }
    let hx = xs(sx);
    let mut res = vec![0u8; w * h * 4];
    for y in 0..h {
        let hy = wrap(y as i64 - sy, h);
        for x in 0..w {
            let hp = idx(hy, hx[x]);
            let ap = idx(y, x);
            let mm = m[y * w + x];
            let a1 = rf[hp + 3] as f32 / 255.0;
            let a2 = a[ap + 3] as f32 / 255.0;
            let one = 1.0 - mm;
            let alpha = mm * a1 + one * a2;
            let den = alpha.max(1e-6);
            for c in 0..3 {
                let v = (mm * rf[hp + c] as f32 * a1 + one * a[ap + c] as f32 * a2) / den;
                res[ap + c] = v.clamp(0.0, 255.0) as u8;
            }
            res[ap + 3] = (alpha * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    res
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub fn walk_blend(py: Python<'_>, a: Vec<u8>, rf: Vec<u8>, w: usize, h: usize, sx: i64, sy: i64, seam: f64,
                  feather: f64, grow: i64) -> PyResult<Py<PyBytes>> {
    if a.len() != w * h * 4 || rf.len() != w * h * 4 {
        return Err(PyOSError::new_err("walk_blend: buffers don't match w x h x 4"));
    }
    let out = py.allow_threads(|| walk_blend_of(&a, &rf, w, h, sx, sy, seam, feather, grow));
    Ok(PyBytes::new(py, &out).unbind())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sprite_decode, m)?)?;
    m.add_function(wrap_pyfunction!(walk_blend, m)?)?;
    Ok(())
}
