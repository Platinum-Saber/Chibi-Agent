//! raphael-voice.exe: Raphael's voice in Rust (voice/chibi_voice is the Python one). Step 3 of the plan:
//! F5 through ONNX Runtime, checked and timed against the PyTorch path.
//!   raphael-voice.exe parity <f5-onnx dir> [--ep cpu|cuda] [--ort <onnxruntime.dll>] [--cuda-dirs a;b]
//!   raphael-voice.exe bench-f5 <config.toml> <f5-onnx dir> <out dir> [--ep cpu|cuda|trt|trt16] [--label x] ...

mod f5;
mod kokoro;
mod parity;
mod voice;
mod whisper;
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

/// parity-kokoro <ref dir> | bench-kokoro <out dir>, with [--kokoro-dir d] [--site-packages d]
fn kokoro_cmd(args: &[String], parity: bool) -> anyhow::Result<()> {
    let dir = PathBuf::from(opt(args, "--kokoro-dir").unwrap_or(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\models\kokoro".into()));
    let sp = PathBuf::from(opt(args, "--site-packages").unwrap_or(
        r"D:\Projects\Chibi-Agent-Project\Deployments\Raphael\voice\.venv\Lib\site-packages".into()));
    let (edll, edata) = kokoro::espeak_paths(&sp);
    let (dll, dirs) = ort_paths(args);
    let env = f5::ort_env(&dll, &dirs)?;
    let mut r = json!({"stages": {"start": private_mb()}});
    let t0 = Instant::now();
    let mut k = kokoro::Kokoro::open(&dir, env, &edll, &edata)?;
    r["load_s"] = json!((t0.elapsed().as_secs_f64() * 100.0).round() / 100.0);
    r["stages"]["loaded"] = json!(private_mb());
    let refdir = PathBuf::from(&args[1]);
    let meta: serde_json::Value = if parity { serde_json::from_str(&std::fs::read_to_string(refdir.join("fixtures/meta.json"))?)? }
        else { json!({"voice": "bf_emma", "speed": 1.0, "lines": [
            "Answer. The report is ready.", "Notice. You have three meetings today, and the first one starts at ten thirty.",
            "Understood, Saber. I will remind you before the deadline, so there is no need to worry about it.", "Hello."]}) };
    let (voice, speed) = (meta["voice"].as_str().unwrap_or("bf_emma").to_string(), meta["speed"].as_f64().unwrap_or(1.0) as f32);
    if parity {
        let items: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(refdir.join("fixtures/phonemes.json"))?)?;
        let mut bad = vec![];
        for it in &items {
            let text = it["text"].as_str().unwrap_or_default();
            let ph = k.phonemes(text)?;
            if ph != it["phonemes"].as_str().unwrap_or_default() {
                bad.push(json!({"text": text, "rust": ph, "python": it["phonemes"]}));
            }
        }
        r["phonemes"] = json!({"cases": items.len(), "mismatch": bad.len(), "examples": bad.into_iter().take(6).collect::<Vec<_>>()});
    }
    let mut lines = vec![];
    for (i, line) in meta["lines"].as_array().unwrap().iter().enumerate() {
        let text = f5::text::calm(&f5::text::speakable(line.as_str().unwrap()));
        let t = Instant::now();
        let wav = k.create(&text, &voice, speed)?;
        let s = t.elapsed().as_secs_f64();
        let mut e = json!({"audio_s": wav.len() as f64 / 24000.0, "synth_s": (s * 1000.0).round() / 1000.0});
        if parity {
            let bytes = std::fs::read(refdir.join(format!("fixtures/line{i}.npy")))?;
            let py: Vec<f32> = npyz::NpyFile::new(&bytes[..])?.into_vec()?;
            let n = py.len().min(wav.len());
            let d: Vec<f32> = (0..n).map(|j| (py[j] - wav[j]).abs()).collect();
            e["len"] = json!([wav.len(), py.len()]);
            e["max_diff"] = json!(d.iter().cloned().fold(0f32, f32::max));
            e["mean_diff"] = json!(d.iter().sum::<f32>() / n.max(1) as f32);
        } else {
            std::fs::create_dir_all(&refdir)?;
            write_wav(&refdir.join(format!("kokoro_rust_{i}.wav")), &wav)?;
        }
        lines.push(e);
    }
    r["lines"] = json!(lines);
    r["stages"]["after lines"] = json!(private_mb());
    println!("{}", serde_json::to_string_pretty(&r)?);
    Ok(())
}

/// make-stt-set <out dir>: speech-to-text test clips rendered by Kokoro (16 kHz WAV + set.json).
fn make_stt_set(args: &[String]) -> anyhow::Result<()> {
    const SENTENCES: [&str; 20] = [
        "Raphael, what's on my calendar today?", "Close Spotify.", "Give me a status report.",
        "Remind me to stretch in ten minutes.", "Open Visual Studio Code.", "What's the weather like tomorrow?",
        "Raphael, pause the music.", "Turn the volume down a little.", "Read my latest email from the university.",
        "Saber has a meeting at three thirty.", "Take a screenshot and tell me what you see.", "List my Downloads folder by size.",
        "How much battery do I have left?", "Remember that my favourite colour is teal.", "What did I ask you to remember yesterday?",
        "Set a reminder for the deadline on Friday.", "Raphael, switch to gaming mode.", "Copy this text to the clipboard.",
        "Play something calm while I work.", "Thank you, Raphael. That's all for now."];
    const VOICES: [&str; 2] = ["am_adam", "bf_emma"];
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out)?;
    let sp = PathBuf::from(opt(args, "--site-packages").unwrap_or(
        r"D:\Projects\Chibi-Agent-Project\Deployments\Raphael\voice\.venv\Lib\site-packages".into()));
    let (edll, edata) = kokoro::espeak_paths(&sp);
    let (dll, dirs) = ort_paths(args);
    let env = f5::ort_env(&dll, &dirs)?;
    let mut k = kokoro::Kokoro::open(Path::new(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\models\kokoro"), env, &edll, &edata)?;
    let mut set = vec![];
    for v in VOICES {
        for (i, s) in SENTENCES.iter().enumerate() {
            let wav24 = k.create(s, v, 1.0)?;
            let mut wav = vec![0f32; 8000];
            wav.extend(f5::audio::resample(&wav24, 24000, 16000));
            wav.extend(std::iter::repeat(0.0).take(8000));
            let name = format!("{v}_{i:02}.wav");
            let spec = hound::WavSpec { channels: 1, sample_rate: 16000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut w = hound::WavWriter::create(out.join(&name), spec)?;
            for x in &wav {
                w.write_sample((x.clamp(-1.0, 1.0) * 32767.0) as i16)?;
            }
            w.finalize()?;
            set.push(json!({"file": name, "text": s, "voice": v, "seconds": wav.len() as f64 / 16000.0}));
        }
    }
    std::fs::write(out.join("set.json"), serde_json::to_string_pretty(&set)?)?;
    println!("{} clips in {}", set.len(), out.display());
    Ok(())
}

/// stt-onnx <set dir> <out.json> [--ep cuda|trt16|cpu] [--whisper-dir d]: the test set through Whisper on ONNX Runtime.
fn stt_onnx(args: &[String]) -> anyhow::Result<()> {
    let (set, out) = (PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let ep: f5::Ep = opt(args, "--ep").unwrap_or("cuda".into()).parse()?;
    let dir = PathBuf::from(opt(args, "--whisper-dir").unwrap_or(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\models\whisper-small.en-onnx".into()));
    let (dll, dirs) = ort_paths(args);
    let before = private_mb();
    let t0 = Instant::now();
    let lean = args.iter().any(|a| a == "--lean");
    let mut w = whisper::WhisperOnnx::open(&dir, ep, &dll, &dirs, lean)?;
    let (_, _) = w.transcribe(&vec![0f32; 16000], whisper::HOTWORDS)?; // first run builds the kernels: part of the load
    let load_s = t0.elapsed().as_secs_f64();
    let items: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(set.join("set.json"))?)?;
    let mut clips = vec![];
    for it in &items {
        let f = it["file"].as_str().unwrap();
        let mut r = hound::WavReader::open(set.join(f))?;
        let audio: Vec<f32> = r.samples::<i16>().map(|s| s.map(|v| v as f32 / 32768.0)).collect::<Result<_, _>>()?;
        let t = Instant::now();
        let (text, tm) = w.transcribe(&audio, whisper::HOTWORDS)?;
        clips.push(json!({"file": f, "text": text, "ms": (t.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
                          "features_ms": tm.features_ms.round(), "encoder_ms": tm.encoder_ms.round(), "decoder_ms": tm.decoder_ms.round(), "tokens": tm.tokens}));
    }
    let r = json!({"engine": format!("whisper onnx ({ep:?}{})", if lean { ", lean" } else { "" }), "load_s": (load_s * 100.0).round() / 100.0,
                   "private_mb": {"before": before, "loaded_and_used": private_mb()}, "clips": clips});
    std::fs::write(&out, serde_json::to_string_pretty(&r)?)?;
    println!("wrote {}", out.display());
    Ok(())
}

/// stt-ct2 <set dir> <out.json> [--cpu] [--model-dir d]: the test set through CTranslate2 (ct2rs), as faster-whisper runs it.
#[cfg(feature = "ct2")]
fn stt_ct2(args: &[String]) -> anyhow::Result<()> {
    let (set, out) = (PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let cuda = !args.iter().any(|a| a == "--cpu");
    let dir = PathBuf::from(opt(args, "--model-dir").unwrap_or(
        r"D:\Projects\Chibi-Agent-Project\ChibiAgent\hf\hub\models--Systran--faster-whisper-small.en\snapshots\d1d751a5f8271d482d14ca55d9e2deeebbae577f".into()));
    let before = private_mb();
    let t0 = Instant::now();
    let mut w = whisper::ct2::WhisperCt2::open(&dir, cuda)?;
    if !args.iter().any(|a| a == "--no-vad") {
        let (dll, dirs) = ort_paths(args);
        let env = f5::ort_env(&dll, &dirs)?;
        // faster-whisper's own copy of the model, in the voice venv (MIT, silero-vad)
        let model = PathBuf::from(opt(args, "--vad-model").unwrap_or(
            r"D:\Projects\Chibi-Agent-Project\Deployments\Raphael\voice\.venv\Lib\site-packages\faster_whisper\assets\silero_vad_v6.onnx".into()));
        w.vad = Some(whisper::vad::Vad::open(&model, env)?);
    }
    let _ = w.transcribe(&vec![0f32; 16000], whisper::HOTWORDS)?;
    let load_s = t0.elapsed().as_secs_f64();
    let items: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(set.join("set.json"))?)?;
    let mut clips = vec![];
    for it in &items {
        let f = it["file"].as_str().unwrap();
        let mut r = hound::WavReader::open(set.join(f))?;
        let audio: Vec<f32> = r.samples::<i16>().map(|s| s.map(|v| v as f32 / 32768.0)).collect::<Result<_, _>>()?;
        let t = Instant::now();
        let (text, tm) = w.transcribe(&audio, whisper::HOTWORDS)?;
        clips.push(json!({"file": f, "text": text, "ms": (t.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
                          "features_ms": tm.features_ms.round(), "decoder_ms": tm.decoder_ms.round(), "tokens": tm.tokens}));
    }
    let r = json!({"engine": format!("whisper ct2rs ({}{})", if cuda { "cuda int8_float16" } else { "cpu int8" }, if w.vad.is_some() { ", vad" } else { "" }),
                   "load_s": (load_s * 100.0).round() / 100.0, "private_mb": {"before": before, "loaded_and_used": private_mb()}, "clips": clips});
    std::fs::write(&out, serde_json::to_string_pretty(&r)?)?;
    println!("wrote {}", out.display());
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
        Some("parity-kokoro") if args.len() >= 2 => kokoro_cmd(&args, true),
        Some("make-stt-set") if args.len() >= 2 => make_stt_set(&args),
        Some("stt-onnx") if args.len() >= 3 => stt_onnx(&args),
        #[cfg(feature = "ct2")]
        Some("stt-ct2") if args.len() >= 3 => stt_ct2(&args),
        Some("bench-kokoro") if args.len() >= 2 => kokoro_cmd(&args, false),
        Some("bench-f5") if args.len() >= 4 => bench(&args[1..]),
        Some("parity") if args.len() >= 2 => {
            let (dll, dirs) = ort_paths(&args);
            let ep: f5::Ep = opt(&args, "--ep").unwrap_or("cpu".into()).parse()?;
            let wav_out = opt(&args, "--wav-out").map(|d| (PathBuf::from(d), opt(&args, "--label").unwrap_or(format!("{ep:?}").to_lowercase())));
            let rep = parity::run(Path::new(&args[1]), ep, &dll, &dirs, wav_out)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
            Ok(())
        }
        None | Some("--root") => {
            // the voice process (started by the agent's supervisor)
            let root = opt(&args, "--root").map(PathBuf::from).unwrap_or_else(|| {
                let exe = std::env::current_exe().unwrap_or_default();
                exe.parent().and_then(|p| p.parent()).map(PathBuf::from).unwrap_or_default()
            });
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(voice::run(root))?;
            std::process::exit(0)
        }
        _ => {
            eprintln!("usage: raphael-voice.exe parity <f5-onnx dir> | bench-f5 <config.toml> <f5-onnx dir> <out dir> [--ep cpu|cuda|trt|trt16]");
            std::process::exit(2)
        }
    }
}
