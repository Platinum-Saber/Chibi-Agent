//! raphael-voice.exe: Raphael's voice in Rust (voice/chibi_voice is the Python one). Step 3 of the plan:
//! F5 through ONNX Runtime, checked and timed against the PyTorch path.
//!   raphael-voice.exe parity <f5-onnx dir> [--ep cpu|cuda] [--ort <onnxruntime.dll>] [--cuda-dirs a;b]
//!   raphael-voice.exe bench-f5 <config.toml> <f5-onnx dir> <out dir> [--ep cpu|cuda|trt|trt16] [--label x] ...

mod f5;
mod parity;
mod worker;

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;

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

/// GPU memory in use on the whole card (nvidia-smi), MB.
pub fn gpu_used_mb() -> Option<f64> {
    let o = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"]).output().ok()?;
    String::from_utf8_lossy(&o.stdout).trim().lines().next()?.trim().parse().ok()
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn ort_paths(args: &[String]) -> (PathBuf, Vec<PathBuf>) {
    let dll = opt(args, "--ort").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(
        r"D:\Projects\Chibi-Agent-Project\ChibiAgent\ort\1.31.0-gpu\onnxruntime-win-x64-gpu_cuda12-1.31.0\lib\onnxruntime.dll"));
    let dirs = opt(args, "--cuda-dirs").map(|s| s.split(';').map(PathBuf::from).collect()).unwrap_or_else(|| vec![PathBuf::from(
        r"D:\Projects\Chibi-Agent-Project\Deployments\Raphael\voice\.venv\Lib\site-packages\torch\lib")]);
    (dll, dirs)
}

pub fn write_wav(path: &Path, wav: &[f32]) -> anyhow::Result<()> {
    let spec = hound::WavSpec { channels: 1, sample_rate: f5::audio::SR, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec)?;
    for s in wav {
        w.write_sample(*s)?;
    }
    w.finalize()?;
    Ok(())
}

const LINES: [&str; 3] = ["Answer. The report is ready.",
    "Notice. You have three meetings today, and the first one starts at ten thirty.",
    "Understood, Saber. I will remind you before the deadline, so there is no need to worry about it."];

fn bench(args: &[String]) -> anyhow::Result<()> {
    let (cfg_path, dir, out) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let ep: f5::Ep = opt(args, "--ep").unwrap_or("cuda".into()).parse()?;
    let label = opt(args, "--label").unwrap_or_else(|| format!("rust_{ep:?}").to_lowercase().replace(['{', '}', ' ', ':'], ""));
    std::fs::create_dir_all(&out)?;
    let cfg: toml::Value = toml::from_str(&std::fs::read_to_string(&cfg_path)?)?;
    let v = &cfg["voice"];
    let reference = PathBuf::from(v["reference"].as_str().unwrap_or_default());
    let transcript = std::fs::read_to_string(v["reference_text"].as_str().unwrap_or_default())?;
    let (dll, dirs) = ort_paths(args);
    let mut r = json!({"label": label, "ep": format!("{ep:?}"), "stages": {}});
    let stage = |r: &mut serde_json::Value, name: &str| {
        r["stages"][name] = json!({"private_mb": private_mb(), "gpu_used_mb": gpu_used_mb()});
        println!("{name:28} {}", r["stages"][name]);
    };
    stage(&mut r, "start");
    let t0 = Instant::now();
    let mut f = f5::F5::open(&dir, ep, &dll, &dirs)?;
    f.speed = v.get("speed").and_then(|x| x.as_float()).unwrap_or(0.9) as f32;
    f.nfe = v.get("nfe").and_then(|x| x.as_integer()).unwrap_or(8) as usize;
    let rf = f.reference(&reference, &transcript)?;
    // the first sentence also builds CUDA kernels / TensorRT engines: count it as part of the load
    let (_, warm) = f.synth(&rf, "Warming up.", Some(1))?;
    r["load_s"] = json!((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0);
    r["warmup_frames"] = json!(warm.frames);
    stage(&mut r, "F5 loaded");
    let mut lines = vec![];
    for (i, line) in LINES.iter().enumerate() {
        let t = Instant::now();
        let (wav, tm) = f.synth(&rf, line, Some(1234 + i as u64))?;
        let s = t.elapsed().as_secs_f64();
        let dur = wav.len() as f64 / f5::audio::SR as f64;
        write_wav(&out.join(format!("{label}_{i}.wav")), &wav)?;
        lines.push(json!({"audio_s": (dur * 100.0).round() / 100.0, "synth_s": (s * 1000.0).round() / 1000.0,
                          "rtf": (s / dur * 1000.0).round() / 1000.0, "frames": tm.frames,
                          "text_ms": tm.text_ms.round(), "steps_ms": tm.steps_ms.round(), "vocos_ms": tm.vocos_ms.round()}));
    }
    r["lines"] = json!(lines);
    stage(&mut r, "after 3 lines");
    let t = Instant::now();
    drop(f);
    r["unload_s"] = json!((t.elapsed().as_secs_f64() * 100.0).round() / 100.0);
    stage(&mut r, "F5 dropped (sessions freed)");
    std::fs::write(out.join(format!("{label}.json")), serde_json::to_string_pretty(&r)?)?;
    println!("{}", serde_json::to_string_pretty(&r)?);
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("--f5-worker") => {
            let (dll, dirs) = ort_paths(&args);
            let ep: f5::Ep = opt(&args, "--ep").unwrap_or("trt16ln".into()).parse()?;
            let dir = PathBuf::from(opt(&args, "--dir").ok_or_else(|| anyhow::anyhow!("--dir <f5-onnx graphs>"))?);
            worker::serve(dir, ep, dll, dirs)
        }
        Some("bench-f5") if args.len() >= 4 => bench(&args[1..]),
        Some("parity") if args.len() >= 2 => {
            let (dll, dirs) = ort_paths(&args);
            let ep: f5::Ep = opt(&args, "--ep").unwrap_or("cpu".into()).parse()?;
            let wav_out = opt(&args, "--wav-out").map(|d| (PathBuf::from(d), opt(&args, "--label").unwrap_or(format!("{ep:?}").to_lowercase())));
            let rep = parity::run(Path::new(&args[1]), ep, &dll, &dirs, wav_out)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            Ok(())
        }
        _ => {
            eprintln!("usage: raphael-voice.exe parity <f5-onnx dir> | bench-f5 <config.toml> <f5-onnx dir> <out dir> [--ep cpu|cuda|trt|trt16]");
            std::process::exit(2)
        }
    }
}
