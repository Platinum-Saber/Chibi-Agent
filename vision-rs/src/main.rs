//! raphael-vision: Raphael's webcam hand tracking and gestures (docs/architecture.md → Vision).
//!
//! Modes (step 1, the spike):
//!   --list                      webcam devices
//!   --info                      the models' inputs and outputs
//!   --image IN [--out OUT.png]  palm + landmarks on a still, JSON to stdout, drawing to OUT
//!   --bench [--seconds N]       webcam → tracker: ms per stage, fps, RAM
//! Common: --data DIR (ChibiAgent\vision), --models DIR, --ep cpu|cuda, --threads N, --ort DLL, --cuda-dirs A;B, --camera INDEX|NAME

mod capture;
mod classify;
mod engine;
mod gesture;
mod motion;
mod geom;
mod landmark;
mod link;
mod palm;
mod serve;
mod track;
mod train;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Context;
use serde_json::json;

use engine::Ep;
use geom::Rgb;

pub fn private_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb);
        (c.PrivateUsage as f64 / 1048576.0).round()
    }
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn ort_paths(args: &[String]) -> (PathBuf, Vec<PathBuf>) {
    let dll = opt(args, "--ort").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\ort\1.31.0-gpu\onnxruntime-win-x64-gpu_cuda12-1.31.0\lib\onnxruntime.dll")
    });
    let dirs = opt(args, "--cuda-dirs").map(|s| s.split(';').map(PathBuf::from).collect()).unwrap_or_default();
    (dll, dirs)
}

pub const PALM_ONNX: &str = "palm_detection_mediapipe_2023feb.onnx";
pub const HAND_ONNX: &str = "handpose_estimation_mediapipe_2023feb.onnx";

fn tracker(args: &[String]) -> anyhow::Result<track::Tracker> {
    let models = opt(args, "--models").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\models\vision"));
    let ep: Ep = opt(args, "--ep").unwrap_or_else(|| "cpu".into()).parse()?;
    let threads: usize = opt(args, "--threads").map(|s| s.parse()).transpose()?.unwrap_or(1);
    let (dll, dirs) = ort_paths(args);
    let env = engine::ort_env(&dll, &dirs)?;
    let palm = palm::PalmDet::new(engine::session(env, &models.join(PALM_ONNX), ep, threads)?);
    let lm = landmark::HandLm::new(engine::session(env, &models.join(HAND_ONNX), ep, threads)?);
    Ok(track::Tracker::new(palm, lm))
}

fn load(path: &Path) -> anyhow::Result<Rgb> {
    let img = image::open(path).with_context(|| format!("reading {}", path.display()))?.to_rgb8();
    Ok(Rgb::new(img.width() as usize, img.height() as usize, img.into_raw()))
}

/// Palm boxes (red), crops (yellow), skeletons (green) on a copy of the frame.
fn draw(frame: &Rgb, palms: &[palm::Palm], hands: &[landmark::Hand]) -> image::RgbImage {
    let mut img = image::RgbImage::from_raw(frame.w as u32, frame.h as u32, frame.data.clone()).unwrap();
    let mut line = |a: [f32; 2], b: [f32; 2], c: [u8; 3]| {
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) as usize).max(1);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1)] {
                let (x, y) = (x as i64 + dx, y as i64 + dy);
                if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                    img.put_pixel(x as u32, y as u32, image::Rgb(c));
                }
            }
        }
    };
    for p in palms {
        let b = p.bbox;
        let c = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
        for i in 0..4 {
            line(c[i], c[(i + 1) % 4], [255, 40, 40]);
        }
    }
    for h in hands {
        let c = h.roi.corners();
        for i in 0..4 {
            line(c[i], c[(i + 1) % 4], [255, 220, 0]);
        }
        for (a, b) in landmark::BONES {
            line(h.xy(a), h.xy(b), [40, 255, 80]);
        }
    }
    img
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--list") {
        for c in capture::list() {
            println!("{c}");
        }
        return Ok(());
    }
    if has("--info") {
        let t = tracker(&args)?;
        let _ = t; // the sessions printed their I/O while loading
        return Ok(());
    }
    if let Some(input) = opt(&args, "--image") {
        let mut t = tracker(&args)?;
        let frame = load(Path::new(&input))?;
        let t0 = Instant::now();
        let palms = t.palm.detect(&frame)?;
        let t_palm = t0.elapsed().as_secs_f32() * 1e3;
        let mut hands = Vec::new();
        for p in &palms {
            if let Some(h) = t.lm.infer(&frame, p.roi(), 0.8)? {
                hands.push(h);
            }
        }
        let total = t0.elapsed().as_secs_f32() * 1e3;
        println!("{}", serde_json::to_string_pretty(&json!({"palms": palms, "hands": hands, "ms": {"palm": t_palm, "total": total}}))?);
        if let Some(out) = opt(&args, "--out") {
            draw(&frame, &palms, &hands).save(&out)?;
        }
        return Ok(());
    }
    if let Some(which) = opt(&args, "--train") {
        return train_cmd(&data_dir(&args), &which);
    }
    if has("--serve") {
        let camera = capture::resolve(&opt(&args, "--camera").unwrap_or_else(|| "0".into()))?;
        let fps: u32 = opt(&args, "--fps").map(|s| s.parse()).transpose()?.unwrap_or(30);
        return serve::serve(tracker(&args)?, data_dir(&args), camera, !has("--no-mirror"), fps);
    }
    if has("--bench") {
        return bench(&args);
    }
    eprintln!("raphael-vision: --list | --info | --image IN [--out OUT] | --bench [--seconds N]");
    Ok(())
}

fn bench(args: &[String]) -> anyhow::Result<()> {
    let secs: f32 = opt(args, "--seconds").map(|s| s.parse()).transpose()?.unwrap_or(15.0);
    let index = capture::resolve(&opt(args, "--camera").unwrap_or_else(|| "0".into()))?;
    let mb0 = private_mb();
    let mut t = tracker(args)?;
    let mb_models = private_mb();
    let mut cam = capture::Cam::open(index, 640, 480, 30)?;
    eprintln!("camera: {} ({}x{})", cam.describe(), cam.w, cam.h);
    let (mut grab, mut palm, mut lm, mut total) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut frames, mut with_hand, mut detects) = (0u32, 0u32, 0u32);
    let start = Instant::now();
    let mut last = Instant::now();
    while start.elapsed().as_secs_f32() < secs {
        let g0 = Instant::now();
        let mut frame = cam.frame()?;
        frame.mirror();
        grab.push(g0.elapsed().as_secs_f32() * 1e3);
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        let (hands, tm) = t.step(&frame, dt)?;
        frames += 1;
        with_hand += (!hands.is_empty()) as u32;
        if tm.detected {
            detects += 1;
            palm.push(tm.palm);
        }
        lm.push(tm.landmarks);
        total.push(tm.total);
    }
    let el = start.elapsed().as_secs_f32();
    let pct = |v: &mut Vec<f32>, p: f32| -> f32 {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[((v.len() - 1) as f32 * p) as usize]
    };
    let report = json!({
        "frames": frames, "seconds": el, "fps": frames as f32 / el,
        "frames_with_hand": with_hand, "palm_runs": detects,
        "ms_p50": {"grab": pct(&mut grab, 0.5), "palm": pct(&mut palm, 0.5), "landmarks": pct(&mut lm, 0.5), "pipeline": pct(&mut total, 0.5)},
        "ms_p95": {"grab": pct(&mut grab, 0.95), "palm": pct(&mut palm, 0.95), "landmarks": pct(&mut lm, 0.95), "pipeline": pct(&mut total, 0.95)},
        "private_mb": {"start": mb0, "models": mb_models, "end": private_mb()},
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub fn data_dir(args: &[String]) -> PathBuf {
    opt(args, "--data").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\vision"))
}

/// (samples, labels, weights, feature width, spec) for "sign" or "motion".
pub fn dataset(dir: &Path, which: &str) -> anyhow::Result<(PathBuf, PathBuf, PathBuf, usize, train::Spec)> {
    Ok(match which {
        "sign" => (dir.join("keypoint.csv"), dir.join("keypoint_labels.csv"), dir.join("sign_mlp.json"), 42, train::Spec::sign()),
        "motion" => (dir.join("point_history.csv"), dir.join("point_history_labels.csv"), dir.join("motion_mlp.json"), 32, train::Spec::motion()),
        _ => anyhow::bail!("--train sign|motion"),
    })
}

fn train_cmd(dir: &Path, which: &str) -> anyhow::Result<()> {
    let (csv, labels, out, width, spec) = dataset(dir, which)?;
    let d = train::read_csv(&csv, &labels, width)?;
    let t0 = Instant::now();
    let (m, r) = train::train(&d, &spec)?;
    m.save(&out)?;
    let mut counts = vec![0usize; d.labels.len()];
    d.y.iter().for_each(|&c| counts[c] += 1);
    println!("{}", serde_json::to_string_pretty(&json!({
        "model": out, "classes": d.labels.iter().zip(&counts).map(|(l, n)| format!("{l}: {n}")).collect::<Vec<_>>(),
        "train": r.train, "val": r.val, "epochs": r.epochs, "val_loss": r.val_loss, "val_acc": r.val_acc,
        "seconds": t0.elapsed().as_secs_f32(),
    }))?);
    Ok(())
}
