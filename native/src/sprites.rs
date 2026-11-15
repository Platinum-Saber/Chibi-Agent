//! Sprite-pack image loading in Rust (branch rust/everything), for overlay/chibi_overlay/sprites.py:
//! decode a pose PNG outside the GIL and find its opaque bounds and hair dome (`_bounds`, `_head`)
//! on the alpha channel. The pixels go back as BGRA (QImage.Format_ARGB32 in memory), so Qt's own
//! scaling still makes the stored image: PNG decoding is lossless, the result is bit-identical.
//! The work itself lives in the `sprites-core` crate, shared with Raphael Studio's 2D preview.

use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// (width, height, BGRA bytes, bounds or None, head or None, has alpha) for a sprite PNG; no alpha
/// means Qt would load it as Format_RGB32, which it scales differently.
#[pyfunction]
#[pyo3(signature = (path, figure = true))]
pub fn sprite_decode(py: Python<'_>, path: String, figure: bool)
    -> PyResult<(usize, usize, Py<PyBytes>, Option<(usize, usize, usize, usize)>, Option<(f64, f64, f64)>, bool)> {
    let (w, h, px, bb, hd, alpha) = py.allow_threads(|| sprites_core::decode(&path, figure)).map_err(PyOSError::new_err)?;
    Ok((w, h, PyBytes::new(py, &px).unbind(), bb, hd, alpha))
}

/// One walk frame of sprites.Pack._build_walk (sprites_core::walk_blend_of has the details).
#[pyfunction]
#[allow(clippy::too_many_arguments)]
pub fn walk_blend(py: Python<'_>, a: Vec<u8>, rf: Vec<u8>, w: usize, h: usize, sx: i64, sy: i64, seam: f64,
                  feather: f64, grow: i64) -> PyResult<Py<PyBytes>> {
    if a.len() != w * h * 4 || rf.len() != w * h * 4 {
        return Err(PyOSError::new_err("walk_blend: buffers don't match w x h x 4"));
    }
    let out = py.allow_threads(|| sprites_core::walk_blend_of(&a, &rf, w, h, sx, sy, seam, feather, grow));
    Ok(PyBytes::new(py, &out).unbind())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sprite_decode, m)?)?;
    m.add_function(wrap_pyfunction!(walk_blend, m)?)?;
    Ok(())
}
