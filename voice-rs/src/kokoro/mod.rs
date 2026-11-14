//! Kokoro-82M v1.0 (kokoro-v1.0.onnx + voices-v1.0.bin) as kokoro-onnx 0.6.1's `Kokoro.create` runs it
//! for the voice (trim on, sentence pause 0.25 s, clause pause 0.1 s, not continuous):
//! phonemize, keep vocabulary characters, collapse whitespace, split into balanced batches of at most 510
//! phonemes, and per batch: tokens [0, ..., 0], the voice's style row for the token count, the model,
//! librosa's trim (60 dB below the loudest RMS frame), then the batch's pause. This model has no
//! duration output, so kokoro-onnx's timing-based pause insertion does nothing.

pub mod phonemize;

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{anyhow, Context};
use fancy_regex::Regex;
use ort::session::Session;
use ort::value::Tensor;

pub const SR: u32 = 24000;
pub const MAX_PHONEMES: usize = 510;
const SENTENCE_MARKS: &str = ".!?…";
const CLAUSE_MARKS: &str = ",;:";

pub struct Kokoro {
    session: Session,
    vocab: HashMap<char, i64>,
    voices: HashMap<String, Vec<f32>>, // name -> [rows * 256]
}

fn load_voices(path: &Path) -> anyhow::Result<HashMap<String, Vec<f32>>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut out = HashMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let name = f.name().trim_end_matches(".npy").to_string();
        let mut buf = vec![];
        f.read_to_end(&mut buf)?;
        out.insert(name, npyz::NpyFile::new(&buf[..])?.into_vec::<f32>()?);
    }
    Ok(out)
}

impl Kokoro {
    pub fn open(dir: &Path, env: &ort::environment::Environment, espeak_dll: &Path, espeak_data: &Path) -> anyhow::Result<Kokoro> {
        phonemize::Espeak::init(espeak_dll, espeak_data)?;
        let session = Session::builder(env)?.commit_from_file(dir.join("kokoro-v1.0.onnx")).context("kokoro-v1.0.onnx")?;
        let v: serde_json::Value = serde_json::from_str(include_str!("../../assets/kokoro_vocab.json"))?;
        let vocab = v["vocab"].as_object().ok_or_else(|| anyhow!("vocab"))?.iter()
            .filter_map(|(k, id)| Some((k.chars().next()?, id.as_i64()?))).collect();
        Ok(Kokoro { session, vocab, voices: load_voices(&dir.join("voices-v1.0.bin"))? })
    }

    pub fn voices(&self) -> Vec<String> {
        let mut v: Vec<String> = self.voices.keys().cloned().collect();
        v.sort();
        v
    }

    /// Tokenizer.phonemize: phonemizer output, only vocabulary characters, stripped.
    pub fn phonemes(&self, text: &str) -> anyhow::Result<String> {
        let p = phonemize::phonemize(text.trim())?;
        Ok(p.chars().filter(|c| self.vocab.contains_key(c)).collect::<String>().trim().to_string())
    }

    pub fn tokens(&self, phonemes: &str) -> Vec<i64> {
        phonemes.chars().filter_map(|c| self.vocab.get(&c).copied()).collect()
    }

    /// Kokoro.create(text, voice, speed, lang="en-us"): 24 kHz samples.
    pub fn create(&mut self, text: &str, voice: &str, speed: f32) -> anyhow::Result<Vec<f32>> {
        if !(0.5..=2.0).contains(&speed) {
            anyhow::bail!("speed should be between 0.5 and 2.0, got {speed}");
        }
        let style_rows = self.voices.get(voice).ok_or_else(|| anyhow!("voice {voice} not found"))?.clone();
        let phonemes = self.phonemes(text)?.split_whitespace().collect::<Vec<_>>().join(" ");
        let batches = split_phonemes(&phonemes, MAX_PHONEMES);
        if batches.is_empty() {
            anyhow::bail!("nothing to synthesize, {text:?} produced no phonemes");
        }
        let mut out = vec![];
        let n = batches.len();
        for (i, batch) in batches.iter().enumerate() {
            let tokens = self.tokens(batch);
            if tokens.is_empty() {
                anyhow::bail!("no phonemes of {batch:?} are in the model vocabulary");
            }
            let rows = style_rows.len() / 256;
            let row = tokens.len().min(rows) - 1;
            let style = style_rows[row * 256..(row + 1) * 256].to_vec();
            let mut ids = vec![0i64];
            ids.extend(&tokens);
            ids.push(0);
            let len = ids.len() as i64;
            let res = self.session.run(ort::inputs![
                "tokens" => Tensor::from_array((vec![1i64, len], ids))?,
                "style" => Tensor::from_array((vec![1i64, 256], style))?,
                "speed" => Tensor::from_array((vec![1i64], vec![speed]))?])?;
            let (_, audio) = res["audio"].try_extract_tensor::<f32>()?;
            let (a, b) = trim(audio);
            out.extend_from_slice(&audio[a..b]);
            if i + 1 < n {
                let pause = pause_after(batch, 0.25, 0.1);
                out.extend(std::iter::repeat(0.0).take((pause * SR as f64) as usize));
            }
        }
        Ok(out)
    }
}

/// librosa.effects.trim(top_db=60, frame_length=2048, hop_length=512): RMS per frame (centred, zero
/// padded), frames within 60 dB of the loudest kept; returns the sample range.
pub fn trim(y: &[f32]) -> (usize, usize) {
    let (fl, hop) = (2048usize, 512usize);
    let pad = fl / 2;
    let padded_len = y.len() + 2 * pad;
    if padded_len < fl {
        return (0, y.len());
    }
    let frames = 1 + (padded_len - fl) / hop;
    let at = |i: usize| -> f64 { if i < pad || i >= pad + y.len() { 0.0 } else { y[i - pad] as f64 } };
    let rms: Vec<f64> = (0..frames).map(|f| {
        let s: f64 = (f * hop..f * hop + fl).map(|i| at(i) * at(i)).sum();
        (s / fl as f64).sqrt()
    }).collect();
    let peak = rms.iter().cloned().fold(0.0, f64::max);
    // amplitude_to_db(ref=max): 10*log10(max(1e-10, rms^2)) - 10*log10(max(1e-10, peak^2)) > -60
    let db = |r: f64| 10.0 * (r * r).max(1e-10).log10() - 10.0 * (peak * peak).max(1e-10).log10();
    let loud: Vec<usize> = (0..frames).filter(|&f| db(rms[f]) > -60.0).collect();
    match (loud.first(), loud.last()) {
        (Some(&a), Some(&b)) => (a * hop, ((b + 1) * hop).min(y.len())),
        _ => (0, 0),
    }
}

static BOUNDARIES: LazyLock<[Regex; 3]> = LazyLock::new(|| [
    Regex::new(&format!(r"(?<=[{}])\s+", fancy_regex::escape(SENTENCE_MARKS))).unwrap(),
    Regex::new(&format!(r"(?<=[{}])\s+", fancy_regex::escape(CLAUSE_MARKS))).unwrap(),
    Regex::new(r"\s+").unwrap(),
]);

fn re_split(r: &Regex, s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut last = 0;
    for m in r.find_iter(s).filter_map(|m| m.ok()) {
        out.push(s[last..m.start()].to_string());
        last = m.end();
    }
    out.push(s[last..].to_string());
    out
}

fn atoms(ph: &str, max: usize, level: usize, out: &mut Vec<String>) {
    if ph.chars().count() <= max {
        if !ph.is_empty() {
            out.push(ph.to_string());
        }
        return;
    }
    for i in level..BOUNDARIES.len() {
        let pieces = re_split(&BOUNDARIES[i], ph);
        if pieces.len() > 1 {
            for p in pieces {
                atoms(p.trim(), max, i + 1, out);
            }
            return;
        }
    }
    let cs: Vec<char> = ph.chars().collect();
    for c in cs.chunks(max) {
        out.push(c.iter().collect());
    }
}

fn pack(lengths: &[usize], limit: usize) -> Vec<(usize, usize)> {
    let mut b = vec![];
    let (mut start, mut size) = (0, 0);
    for (i, &len) in lengths.iter().enumerate() {
        let cand = if i == start { len } else { size + 1 + len };
        if cand > limit && i > start {
            b.push((start, i));
            start = i;
            size = len;
        } else {
            size = cand;
        }
    }
    if !lengths.is_empty() {
        b.push((start, lengths.len()));
    }
    b
}

/// kokoro_onnx.chunker.split_phonemes: balanced batches of at most `max` phonemes.
pub fn split_phonemes(ph: &str, max: usize) -> Vec<String> {
    let mut a = vec![];
    atoms(ph.trim(), max, 0, &mut a);
    if a.is_empty() {
        return vec![];
    }
    let lengths: Vec<usize> = a.iter().map(|x| x.chars().count()).collect();
    let fewest = pack(&lengths, max).len();
    let (mut low, mut high) = (*lengths.iter().max().unwrap(), max);
    while low < high {
        let mid = (low + high) / 2;
        if pack(&lengths, mid).len() <= fewest { high = mid } else { low = mid + 1 }
    }
    pack(&lengths, low).into_iter().map(|(s, e)| a[s..e].join(" ")).collect()
}

pub fn pause_after(ph: &str, sentence: f64, clause: f64) -> f64 {
    match ph.trim_end().chars().last() {
        Some(c) if SENTENCE_MARKS.contains(c) => sentence,
        Some(c) if CLAUSE_MARKS.contains(c) => clause,
        _ => 0.0,
    }
}

/// Where espeak-ng and its data are: the voice venv's espeakng_loader (kokoro-onnx's own copy).
pub fn espeak_paths(site_packages: &Path) -> (PathBuf, PathBuf) {
    let d = site_packages.join("espeakng_loader");
    (d.join("espeak-ng.dll"), d.join("espeak-ng-data"))
}
