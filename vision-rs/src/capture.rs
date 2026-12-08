//! Webcam frames through nokhwa (Media Foundation on Windows).

use anyhow::{anyhow, Context};
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
use nokhwa::Camera;

use crate::geom::Rgb;

pub fn list() -> Vec<String> {
    nokhwa::query(ApiBackend::Auto)
        .map(|v| v.into_iter().map(|c| format!("{}: {}", c.index(), c.human_name())).collect())
        .unwrap_or_default()
}

pub struct Cam {
    cam: Camera,
    pub w: usize,
    pub h: usize,
}

impl Cam {
    /// Opens camera `index` at the format closest to `w`×`h`@`fps`.
    pub fn open(index: u32, w: u32, h: u32, fps: u32) -> anyhow::Result<Cam> {
        let want = CameraFormat::new(Resolution::new(w, h), FrameFormat::MJPEG, fps);
        let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(want));
        let mut cam = Camera::new(CameraIndex::Index(index), req).map_err(|e| anyhow!("{e}")).context("opening the webcam")?;
        cam.open_stream().map_err(|e| anyhow!("{e}")).context("starting the webcam stream")?;
        let r = cam.resolution();
        Ok(Cam { cam, w: r.width() as usize, h: r.height() as usize })
    }

    pub fn describe(&self) -> String {
        format!("{} {}", self.cam.info().human_name(), self.cam.camera_format())
    }

    /// The next frame, decoded to RGB (blocks until the camera delivers one).
    pub fn frame(&mut self) -> anyhow::Result<Rgb> {
        let buf = self.cam.frame().map_err(|e| anyhow!("{e}"))?;
        let img = buf.decode_image::<RgbFormat>().map_err(|e| anyhow!("{e}"))?;
        let (w, h) = (img.width() as usize, img.height() as usize);
        Ok(Rgb::new(w, h, img.into_raw()))
    }
}

impl Drop for Cam {
    fn drop(&mut self) {
        let _ = self.cam.stop_stream();
    }
}
