//! `--serve`: the process the agent supervises. Webcam → tracker → gestures, every frame a `vis`
//! message to the agent (hand states, events, landmarks and crops in 0..1 frame units, timings),
//! and a small JPEG (`vfr`) only while the Studio's Vision tab watches. Frames never touch disk;
//! recorded samples are landmark features only.
//!
//! From the agent: `vision_watch {on}`, `vision_record {kind: sign|motion, label, count}`,
//! `vision_train {kind}`, `vision_quit`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, TryRecvError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::classify::{keypoint_features, Mlp};
use crate::gesture::Gestures;
use crate::link::{self, msg};
use crate::motion::{point_history_features, HISTORY};
use crate::track::Tracker;
use crate::{capture, dataset, train};

struct Recording {
    kind: String,
    class: usize,
    label: String,
    left: usize,
    total: usize,
    tips: std::collections::VecDeque<[f32; 2]>,
}

fn class_of(labels_path: &Path, label: &str) -> anyhow::Result<usize> {
    let mut labels = train::read_labels(labels_path).unwrap_or_default();
    if let Some(i) = labels.iter().position(|l| l == label) {
        return Ok(i);
    }
    labels.push(label.to_string());
    if let Some(d) = labels_path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(labels_path, labels.join("\n") + "\n")?;
    Ok(labels.len() - 1)
}

fn load_models(g: &mut Gestures, data: &Path) {
    g.sign_mlp = Mlp::load(&data.join("sign_mlp.json")).ok();
    g.motion_mlp = Mlp::load(&data.join("motion_mlp.json")).ok();
}

pub fn serve(mut t: Tracker, data: PathBuf, camera: u32, mirror: bool, fps: u32) -> anyhow::Result<()> {
    let link = link::open()?;
    let say = |m: String| {
        let _ = link.out.send(m);
    };
    // capture on its own thread; the pipeline always takes the newest frame
    let (ftx, frx) = sync_channel::<anyhow::Result<crate::geom::Rgb>>(1);
    let (cam_info_tx, cam_info_rx) = sync_channel::<anyhow::Result<(String, usize, usize)>>(1);
    std::thread::spawn(move || {
        let mut cam = match capture::Cam::open(camera, 640, 480, fps) {
            Ok(c) => {
                let _ = cam_info_tx.send(Ok((c.describe(), c.w, c.h)));
                c
            }
            Err(e) => {
                let _ = cam_info_tx.send(Err(e));
                return;
            }
        };
        loop {
            let f = cam.frame().map(|mut f| {
                if mirror {
                    f.mirror();
                }
                f
            });
            let failed = f.is_err();
            match ftx.try_send(f) {
                Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => {}
                Err(_) => return, // pipeline gone
            }
            if failed {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    });
    let (desc, w, h) = match cam_info_rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(i)) => i,
        Ok(Err(e)) => {
            say(msg("vision_status", json!({"error": format!("{e:#}")})));
            std::thread::sleep(Duration::from_millis(300));
            return Err(e);
        }
        Err(_) => anyhow::bail!("the webcam didn't open in 15 s"),
    };
    say(msg("vision_ready", json!({"camera": desc, "w": w, "h": h, "mirror": mirror})));
    let mut g = Gestures::default();
    load_models(&mut g, &data);
    let (mut watch, mut last_jpeg) = (false, Instant::now());
    let mut rec: Option<Recording> = None;
    let start = Instant::now();
    let mut last = Instant::now();
    let mut fps_est = 0.0f32;
    let mut jpeg_buf = Vec::new();
    // a stats line in vision.log every minute: what the camera and tracker really do
    let mut st = Stats::new(&t);
    loop {
        // agent messages
        loop {
            match link.inbox.try_recv() {
                Ok(v) => match v["t"].as_str().unwrap_or("") {
                    "vision_watch" => watch = v["on"].as_bool().unwrap_or(false),
                    "vision_quit" => return Ok(()),
                    "vision_record" => {
                        let kind = v["kind"].as_str().unwrap_or("sign").to_string();
                        let label = v["label"].as_str().unwrap_or("").trim().to_lowercase().replace(' ', "_");
                        let count = v["count"].as_u64().unwrap_or(200).min(2000) as usize;
                        match dataset(&data, &kind).and_then(|(_, labels, ..)| class_of(&labels, &label)) {
                            Ok(class) if !label.is_empty() => {
                                rec = Some(Recording { kind, class, label, left: count, total: count, tips: Default::default() })
                            }
                            Ok(_) => say(msg("vision_status", json!({"error": "a sample needs a label"}))),
                            Err(e) => say(msg("vision_status", json!({"error": format!("{e:#}")}))),
                        }
                    }
                    "vision_train" => {
                        let kind = v["kind"].as_str().unwrap_or("sign").to_string();
                        let res = dataset(&data, &kind).and_then(|(csv, labels, out, width, spec)| {
                            let d = train::read_csv(&csv, &labels, width)?;
                            let (m, r) = train::train(&d, &spec)?;
                            m.save(&out)?;
                            Ok(json!({"kind": kind, "labels": d.labels, "val_acc": r.val_acc, "epochs": r.epochs, "samples": d.x.len()}))
                        });
                        match res {
                            Ok(r) => {
                                load_models(&mut g, &data);
                                say(msg("vision_status", json!({"trained": r})));
                            }
                            Err(e) => say(msg("vision_status", json!({"error": format!("training: {e:#}")}))),
                        }
                    }
                    _ => {}
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()), // agent gone
            }
        }
        let frame = match frx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => {
                say(msg("vision_status", json!({"error": format!("webcam: {e:#}")})));
                continue;
            }
            Err(_) => {
                say(msg("vision_status", json!({"error": "no frames from the webcam for 5 s"})));
                continue;
            }
        };
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        fps_est = if fps_est == 0.0 { 1.0 / dt.max(1e-3) } else { 0.9 * fps_est + 0.1 / dt.max(1e-3) };
        let (hands, tm) = t.step(&frame, dt)?;
        st.frame(&t, hands.len(), &tm);
        let (fw, fh) = (frame.w as f32, frame.h as f32);
        let (states, events) = g.step(start.elapsed().as_secs_f32(), &hands, fw, fh);
        // recording samples from the first hand
        if let (Some(r), Some(hand)) = (rec.as_mut(), hands.first()) {
            let feat = if r.kind == "sign" {
                Some(keypoint_features(hand))
            } else {
                r.tips.push_back([hand.pts[8][0], hand.pts[8][1]]);
                if r.tips.len() > HISTORY {
                    r.tips.pop_front();
                }
                point_history_features(&r.tips, fw, fh)
            };
            if let Some(f) = feat {
                if let Ok((csv, ..)) = dataset(&data, &r.kind) {
                    let _ = train::append_sample(&csv, r.class, &f);
                    r.left -= 1;
                }
            }
            say(msg("vision_status", json!({"recording": {"kind": r.kind, "label": r.label, "done": r.total - r.left, "total": r.total}})));
            if r.left == 0 {
                rec = None;
            }
        }
        let norm = |p: [f32; 2]| [p[0] / fw, p[1] / fh];
        let draw: Vec<Value> = hands
            .iter()
            .map(|h| {
                json!({
                    "id": h.id,
                    "pts": h.pts.iter().map(|p| norm([p[0], p[1]])).collect::<Vec<_>>(),
                    "roi": h.roi.corners().map(norm),
                    "score": h.score,
                })
            })
            .collect();
        let palms: Vec<Value> = t.palms.iter().map(|p| json!([p.bbox[0] / fw, p.bbox[1] / fh, p.bbox[2] / fw, p.bbox[3] / fh])).collect();
        say(msg(
            "vis",
            json!({
                "hands": states, "events": events, "draw": draw, "palms": if tm.detected { palms } else { vec![] },
                "ms": tm, "fps": fps_est,
                "sign_probs": g.sign_probs, "motion_probs": g.motion_probs,
            }),
        ));
        // the picture, only for the Studio, at most 15 fps, 320 px wide
        if watch && last_jpeg.elapsed() >= Duration::from_millis(66) {
            last_jpeg = Instant::now();
            let small = frame.shrink(2);
            jpeg_buf.clear();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 70);
            if enc.encode(&small.data, small.w as u32, small.h as u32, image::ExtendedColorType::Rgb8).is_ok() {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_buf);
                say(msg("vfr", json!({"jpeg": b64, "w": small.w, "h": small.h})));
            }
        }
    }
}

struct Stats {
    since: Instant,
    frames: u32,
    with_hand: u32,
    detects: u32,
    ms: f32,
    ms_max: f32,
    losses: u64,
    regained: u64,
}

impl Stats {
    fn new(t: &Tracker) -> Stats {
        Stats { since: Instant::now(), frames: 0, with_hand: 0, detects: 0, ms: 0.0, ms_max: 0.0, losses: t.losses, regained: t.regained }
    }

    fn frame(&mut self, t: &Tracker, hands: usize, tm: &crate::track::Timings) {
        self.frames += 1;
        self.with_hand += (hands > 0) as u32;
        self.detects += tm.detected as u32;
        self.ms += tm.total;
        self.ms_max = self.ms_max.max(tm.total);
        let secs = self.since.elapsed().as_secs_f32();
        if secs < 60.0 {
            return;
        }
        let n = self.frames.max(1) as f32;
        eprintln!(
            "stats: {:.1} fps, hand in {:.0}% of frames, palm detector on {:.0}%, {:.1} ms/frame (max {:.0}), tracks lost {} (regained {})",
            self.frames as f32 / secs,
            100.0 * self.with_hand as f32 / n,
            100.0 * self.detects as f32 / n,
            self.ms / n,
            self.ms_max,
            t.losses - self.losses,
            t.regained - self.regained,
        );
        *self = Stats::new(t);
    }
}
