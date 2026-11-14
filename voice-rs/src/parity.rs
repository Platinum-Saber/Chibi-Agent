//! Rust F5 against the PyTorch fixtures from tools/export_f5_onnx.py, stage by stage, so a difference
//! shows where it starts. Prints numbers and her stock lines only.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::f5::{self, audio, text, Ep, Timing};

fn npy_f32(p: &Path) -> anyhow::Result<(Vec<u64>, Vec<f32>)> {
    let bytes = std::fs::read(p)?;
    let f = npyz::NpyFile::new(&bytes[..])?;
    let shape = f.shape().to_vec();
    Ok((shape, f.into_vec::<f32>()?))
}

fn npy_i64(p: &Path) -> anyhow::Result<Vec<i64>> {
    let bytes = std::fs::read(p)?;
    Ok(npyz::NpyFile::new(&bytes[..])?.into_vec::<i64>()?)
}

fn diff(a: &[f32], b: &[f32]) -> Value {
    let n = a.len().min(b.len());
    let d: Vec<f32> = a[..n].iter().zip(&b[..n]).map(|(x, y)| (x - y).abs()).collect();
    let peak = b.iter().fold(0f32, |m, v| m.max(v.abs()));
    json!({"len": [a.len(), b.len()], "max": d.iter().fold(0f32, |m, v| m.max(*v)),
           "mean": d.iter().sum::<f32>() / n.max(1) as f32, "ref_peak": peak})
}

fn flat(rows: &[[f32; audio::N_MELS]]) -> Vec<f32> {
    rows.iter().flat_map(|r| r.iter().copied()).collect()
}

/// `wav_out`: (folder, label) to also write each line as PyTorch made it and as Rust makes it from the same noise.
pub fn run(dir: &Path, ep: Ep, dll: &Path, dirs: &[PathBuf], wav_out: Option<(PathBuf, String)>) -> anyhow::Result<Value> {
    let fix = dir.join("fixtures");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("f5_meta.json"))?)?;
    let mut rep = json!({});

    // text front end
    let texts: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(fix.join("texts.json"))?)?;
    let vocab = text::Vocab::parse(&std::fs::read_to_string(dir.join("vocab.txt"))?);
    let (mut bad_speak, mut bad_calm, mut bad_chars, mut bad_ids, mut shown) = (0, 0, 0, 0, vec![]);
    for t in &texts {
        let raw = t["raw"].as_str().unwrap_or_default();
        let sp = text::speakable(raw);
        let ca = text::calm(&sp);
        let ch = text::chars(raw);
        let want_ch: Vec<String> = t["chars"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
        let want_ids: Vec<i64> = t["ids"].as_array().unwrap().iter().map(|c| c.as_i64().unwrap()).collect();
        let ok = [sp == t["speakable"].as_str().unwrap(), ca == t["calm"].as_str().unwrap(), ch == want_ch, vocab.ids(&ch) == want_ids];
        bad_speak += !ok[0] as usize;
        bad_calm += !ok[1] as usize;
        bad_chars += !ok[2] as usize;
        bad_ids += !ok[3] as usize;
        if ok.iter().any(|o| !o) && shown.len() < 8 {
            shown.push(json!({"raw": raw, "rust_speakable": sp, "py_speakable": t["speakable"], "rust_chars": ch.concat(),
                              "py_chars": want_ch.concat()}));
        }
    }
    rep["text"] = json!({"cases": texts.len(), "speakable_mismatch": bad_speak, "calm_mismatch": bad_calm,
                         "chars_mismatch": bad_chars, "ids_mismatch": bad_ids, "examples": shown, "vocab": vocab.len()});

    // reference: Python's prepared clip -> Rust resample and mel (isolated), and the whole Rust chain
    let (_, py_proc) = npy_f32(&fix.join("ref_processed.npy"))?;
    let (_, py_24k) = npy_f32(&fix.join("ref_24k.npy"))?;
    let (_, py_mel) = npy_f32(&fix.join("ref_mel.npy"))?;
    let rate = meta["ref_rate"].as_u64().unwrap_or(24000) as u32;
    let rms = meta["ref_rms"].as_f64().unwrap_or(1.0) as f32;
    let mut x = py_proc.clone();
    if rms < f5::TARGET_RMS {
        x.iter_mut().for_each(|v| *v *= f5::TARGET_RMS / rms);
    }
    let rs = audio::resample(&x, rate, audio::SR);
    let dsp = audio::Dsp::default();
    rep["resample_from_py_clip"] = diff(&rs, &py_24k);
    rep["mel_from_py_24k"] = diff(&flat(&dsp.log_mel(&py_24k)), &py_mel);

    let mut f = f5::F5::open(dir, ep, dll, dirs)?;
    f.speed = meta["speed"].as_f64().unwrap_or(0.9) as f32;
    f.nfe = meta["nfe"].as_u64().unwrap_or(8) as usize;
    let cfg_ref = rep_reference(&meta)?;
    let r = f.reference(&cfg_ref.0, &cfg_ref.1)?;
    {
        // the prepared clip itself, sample by sample, and where it first differs
        let mine = audio::prepare_reference(&audio::Pcm::read_wav(&cfg_ref.0)?).to_f32();
        let first = mine.iter().zip(&py_proc).position(|(a, b)| a != b);
        let mut d = diff(&mine, &py_proc);
        d["first_diff_at"] = json!(first);
        d["src_len"] = json!(audio::Pcm::read_wav(&cfg_ref.0)?.s.len());
        rep["prepared_clip"] = d;
    }
    rep["reference_chain"] = json!({
        "processed_len": [ (r.processed_s * rate as f64).round(), py_proc.len() ],
        "rms": [r.rms, rms], "ref_len": [r.ref_len, meta["ref_len"]], "cond_frames": [r.mel.len(), meta["cond_frames"]],
        "ref_text_same": r.ref_text == meta["ref_text"].as_str().unwrap_or_default(),
        "mel": diff(&flat(&r.mel), &py_mel)});

    // per line: ids and duration, then the flow from Python's noise, then Vocos
    let mut lines = vec![];
    for (i, lm) in meta["lines"].as_array().unwrap().iter().enumerate() {
        let line = lm["line"].as_str().unwrap();
        let (txt, ids, dur, fixd) = f.plan(&r, line);
        let py_ids = npy_i64(&fix.join(format!("line{i}_ids.npy")))?;
        let (_, y0) = npy_f32(&fix.join(format!("line{i}_y0.npy")))?;
        let (_, py_mel_i) = npy_f32(&fix.join(format!("line{i}_mel.npy")))?;
        let (_, py_wav) = npy_f32(&fix.join(format!("line{i}_wav.npy")))?;
        let mut tm = Timing { text_ms: 0.0, steps_ms: 0.0, vocos_ms: 0.0, frames: 0 };
        let mut entry = json!({"line": i, "text_same": txt == lm["text"].as_str().unwrap_or_default(),
            "duration": [dur, lm["duration"]], "fix_duration": [fixd, lm["fix_duration"]], "ids_same": ids == py_ids});
        if py_ids.len() == y0.len() / audio::N_MELS {
            // the flow on Python's ids and noise, so later stages are compared on equal inputs
            let mel = f.sample(&r, &py_ids, y0, &mut tm)?;
            entry["mel"] = diff(&mel, &py_mel_i);
            let wav = f.vocode(&r, &py_mel_i, &mut tm)?;
            entry["wav_from_py_mel"] = diff(&wav, &py_wav);
            let wav2 = f.vocode(&r, &mel, &mut tm)?;
            entry["wav_end_to_end"] = diff(&wav2, &py_wav);
            if let Some((out, label)) = &wav_out {
                std::fs::create_dir_all(out)?;
                let py_name = out.join(format!("same_noise_{i}_pytorch_{}.wav", meta["dtype"].as_str().unwrap_or("")));
                if !py_name.exists() {
                    crate::write_wav(&py_name, &py_wav)?;
                }
                let fixd = lm["fix_duration"].as_f64();
                let w = if fixd.is_some() { f5::trim_tail(&wav2, audio::SR) } else { wav2.clone() };
                let pw = if fixd.is_some() { f5::trim_tail(&py_wav, audio::SR) } else { py_wav.clone() };
                crate::write_wav(&out.join(format!("same_noise_{i}_{label}.wav")), &w)?;
                crate::write_wav(&py_name, &pw)?;
            }
            entry["ms"] = json!({"text": tm.text_ms.round(), "steps": tm.steps_ms.round(), "vocos": tm.vocos_ms.round()});
        }
        lines.push(entry);
    }
    rep["lines"] = json!(lines);
    Ok(rep)
}

/// The reference clip and transcript the fixtures were made from (config-saber.toml [voice]).
fn rep_reference(_meta: &Value) -> anyhow::Result<(PathBuf, String)> {
    let cfg_path = std::env::var("F5_CONFIG").unwrap_or(r"D:\Projects\Chibi-Agent-Project\ChibiAgent\config-saber.toml".into());
    let cfg: toml::Value = toml::from_str(&std::fs::read_to_string(cfg_path)?)?;
    let v = &cfg["voice"];
    Ok((PathBuf::from(v["reference"].as_str().unwrap_or_default()),
        std::fs::read_to_string(v["reference_text"].as_str().unwrap_or_default())?))
}
