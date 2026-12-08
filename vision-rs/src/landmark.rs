//! Hand landmarks: opencv_zoo's `handpose_estimation_mediapipe_2023feb.onnx` (MediaPipe's hand
//! landmark model), post-processing ported from its `mp_handpose.py` (Apache-2.0), and the
//! landmarks → next-frame crop from MediaPipe's HandLandmarksToRectCalculator (tracking: no palm
//! detection while the hand stays in view).

use ort::session::Session;
use ort::value::Tensor;

use crate::geom::{upright_angle, warp, Rgb, Roi};

pub const SIZE: usize = 224;

/// MediaPipe's 21 points: 0 wrist; thumb 1–4; index 5–8; middle 9–12; ring 13–16; pinky 17–20.
pub const FINGER_TIPS: [usize; 5] = [4, 8, 12, 16, 20];
pub const BONES: [(usize, usize); 21] = [
    (0, 1), (1, 2), (2, 3), (3, 4), (0, 5), (5, 6), (6, 7), (7, 8), (5, 9), (9, 10), (10, 11),
    (11, 12), (9, 13), (13, 14), (14, 15), (15, 16), (13, 17), (0, 17), (17, 18), (18, 19), (19, 20),
];

#[derive(Clone, Debug, serde::Serialize)]
pub struct Hand {
    /// stable while the hand stays tracked
    pub id: u32,
    /// x, y in frame pixels; z relative to the wrist, same scale
    pub pts: [[f32; 3]; 21],
    /// > 0.5: right hand (as the model sees it: a mirrored, selfie frame)
    pub right: f32,
    pub score: f32,
    /// the crop these came from
    pub roi: Roi,
}

impl Hand {
    pub fn xy(&self, i: usize) -> [f32; 2] {
        [self.pts[i][0], self.pts[i][1]]
    }

    /// The crop for the next frame: upright on wrist → (mean of index/ring bases + middle base)/2,
    /// boxed on wrist + the bases and middle joints, shifted 0.1 up, 2× the longer side.
    pub fn next_roi(&self) -> Roi {
        let p = |i| self.xy(i);
        let ir = [(p(5)[0] + p(13)[0]) / 2.0, (p(5)[1] + p(13)[1]) / 2.0];
        let mid = [(ir[0] + p(9)[0]) / 2.0, (ir[1] + p(9)[1]) / 2.0];
        let angle = upright_angle(p(0), mid);
        let pts: Vec<[f32; 2]> = [0, 1, 2, 3, 5, 6, 9, 10, 13, 14, 17, 18].iter().map(|&i| p(i)).collect();
        Roi::around(&pts, p(0), angle, [0.0, -0.1], 2.0)
    }

    /// Palm size: wrist to middle-finger base, a scale for every distance threshold.
    pub fn palm_len(&self) -> f32 {
        let (a, b) = (self.xy(0), self.xy(9));
        (a[0] - b[0]).hypot(a[1] - b[1]).max(1.0)
    }
}

pub struct HandLm {
    session: Session,
    input: String,
    buf: Vec<f32>,
}

impl HandLm {
    pub fn new(session: Session) -> HandLm {
        let input = session.inputs()[0].name().to_string();
        HandLm { session, input, buf: Vec::new() }
    }

    /// Landmarks inside `roi`, or None when the model says no hand is there (score < `min`).
    pub fn infer(&mut self, frame: &Rgb, roi: Roi, min: f32) -> anyhow::Result<Option<Hand>> {
        let to_frame = roi.to_frame(SIZE);
        warp(frame, to_frame, SIZE, SIZE, &mut self.buf);
        let input = Tensor::from_array((vec![1i64, SIZE as i64, SIZE as i64, 3], std::mem::take(&mut self.buf)))?;
        let out = self.session.run(ort::inputs![self.input.as_str() => input])?;
        // landmarks [1, 63], presence [1, 1], handedness [1, 1], world landmarks [1, 63]
        let (_, lm) = out[0].try_extract_tensor::<f32>()?;
        let (_, conf) = out[1].try_extract_tensor::<f32>()?;
        let (_, hd) = out[2].try_extract_tensor::<f32>()?;
        let score = conf[0];
        if score < min {
            return Ok(None);
        }
        let k = roi.side / SIZE as f32;
        let mut pts = [[0.0f32; 3]; 21];
        for (i, p) in pts.iter_mut().enumerate() {
            let (x, y) = to_frame.apply(lm[i * 3], lm[i * 3 + 1]);
            *p = [x, y, lm[i * 3 + 2] * k];
        }
        Ok(Some(Hand { id: 0, pts, right: hd[0], score, roi }))
    }
}
