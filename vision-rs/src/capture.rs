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

/// `--camera`: an index, or a device name (exact, then a part of one, case ignored): names
/// survive a camera being plugged in or out, indices don't.
pub fn resolve(arg: &str) -> anyhow::Result<u32> {
    if let Ok(i) = arg.trim().parse() {
        return Ok(i);
    }
    let want = arg.trim().to_lowercase();
    let cams: Vec<(u32, String)> = nokhwa::query(ApiBackend::Auto)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| match c.index() {
            CameraIndex::Index(i) => Some((*i, c.human_name())),
            _ => None,
        })
        .collect();
    cams.iter()
        .find(|(_, n)| n.to_lowercase() == want)
        .or_else(|| cams.iter().find(|(_, n)| n.to_lowercase().contains(&want)))
        .map(|(i, _)| *i)
        .ok_or_else(|| anyhow!("no camera named {arg:?}; connected: {:?}", cams.iter().map(|c| &c.1).collect::<Vec<_>>()))
}

pub struct Cam {
    cam: Camera,
    pub w: usize,
    pub h: usize,
}

impl Cam {
    /// Opens camera `index` at the format closest to `w`×`h`@`fps`.
    pub fn open(index: u32, w: u32, h: u32, fps: u32) -> anyhow::Result<Cam> {
        // MSMF only accepts a format the camera lists: try the usual ones, then anything fast
        let mut tries: Vec<RequestedFormatType> = [FrameFormat::MJPEG, FrameFormat::YUYV, FrameFormat::NV12]
            .into_iter()
            .map(|f| RequestedFormatType::Exact(CameraFormat::new(Resolution::new(w, h), f, fps)))
            .collect();
        tries.push(RequestedFormatType::HighestResolution(Resolution::new(w, h)));
        tries.push(RequestedFormatType::AbsoluteHighestFrameRate);
        let mut last = None;
        let mut opened = None;
        for t in tries {
            match Camera::new(CameraIndex::Index(index), RequestedFormat::new::<RgbFormat>(t)) {
                Ok(c) => {
                    opened = Some(c);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let mut cam = opened
            .ok_or_else(|| anyhow!("{}", last.map(|e| e.to_string()).unwrap_or_default()))
            .context("opening the webcam")?;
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
