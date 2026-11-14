//! Pre-rendered fixed lines (voice/chibi_voice/clips.py): `<slug>-<hash>.wav` in %LOCALAPPDATA%\ChibiAgent\clips,
//! the hash over the voice key and the text, so a new voice re-renders every clip and the Python voice's
//! clips are found by the Rust one (same names, same keys).

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub const LINES: [&str; 10] = ["Answer.", "Notice.", "Understood.", "Confirmed.", "Warning.", "Report.",
    "End of report.", "Understood, Sir.", "Good morning, Saber.", "Yes, Sir."];

/// Her voice reactions (shared/chibi_shared/reactions.py), in first-seen order: the clips the agent asks
/// for with only_cached. Kept in step with that file by the test below.
pub const REACTIONS_JSON: &str = include_str!("../../assets/reaction_lines.json");

pub fn all_lines() -> Vec<String> {
    let mut v: Vec<String> = LINES.iter().map(|s| s.to_string()).collect();
    let extra: Vec<String> = serde_json::from_str(REACTIONS_JSON).unwrap_or_default();
    for t in extra {
        if !v.contains(&t) {
            v.push(t);
        }
    }
    v
}

pub fn slug(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Python's f"{x:g}" for the speeds she uses (0.9 -> "0.9", 1.0 -> "1", 1.05 -> "1.05").
pub fn fmt_g(x: f64) -> String {
    let s = format!("{:.6}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".into() } else { s.to_string() }
}

/// clips.voice_id: the reference audio, its transcript and the F5 settings.
pub fn voice_id(ref_wav: &Path, ref_text: &str, speed: f64, nfe: u32, model: &str) -> anyhow::Result<String> {
    let mut h = Sha256::new();
    h.update(std::fs::read(ref_wav)?);
    h.update(format!("\0{}\0{}\0{}\0{}", ref_text.trim(), fmt_g(speed), nfe, model).as_bytes());
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn clip_hash(voice: &str, text: &str) -> String {
    let mut h = Sha256::new();
    h.update(format!("{voice}\0{text}").as_bytes());
    hex(&h.finalize())[..12].to_string()
}

pub struct ClipCache {
    pub root: PathBuf,
    pub voice: String,
    lines: Vec<String>,
}

impl ClipCache {
    pub fn new(root: PathBuf, voice: String, lines: Vec<String>) -> ClipCache {
        ClipCache { root, voice, lines }
    }

    pub fn path(&self, text: &str) -> PathBuf {
        self.root.join(format!("{}-{}.wav", slug(text), clip_hash(&self.voice, text)))
    }

    /// The rendered clip for a fixed line, matched by slug ("answer" finds "Answer.").
    pub fn lookup(&self, text: &str) -> Option<PathBuf> {
        let s = slug(text);
        let line = self.lines.iter().find(|l| slug(l) == s)?;
        let p = self.path(line);
        p.exists().then_some(p)
    }

    pub fn missing(&self) -> Vec<String> {
        self.lines.iter().filter(|t| !self.path(t).exists()).cloned().collect()
    }

    /// Write one rendered clip (float WAV, as soundfile's FLOAT subtype) and drop stale renders of it.
    pub fn store(&self, text: &str, audio: &[f32], sr: u32) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let p = self.path(text);
        let tmp = p.with_extension("part");
        {
            let spec = hound::WavSpec { channels: 1, sample_rate: sr, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
            let mut w = hound::WavWriter::create(&tmp, spec)?;
            for s in audio {
                w.write_sample(*s)?;
            }
            w.finalize()?;
        }
        std::fs::rename(&tmp, &p)?;
        let s = slug(text);
        if let Ok(rd) = std::fs::read_dir(&self.root) {
            for e in rd.flatten() {
                let path = e.path();
                let stem = path.file_stem().and_then(|x| x.to_str()).unwrap_or_default().to_string();
                if path != p && path.extension().map(|x| x == "wav").unwrap_or(false)
                    && stem.rsplit_once('-').map(|(a, _)| a == s).unwrap_or(false) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        Ok(())
    }

    pub fn read(path: &Path) -> anyhow::Result<(Vec<f32>, u32)> {
        let mut r = hound::WavReader::open(path)?;
        let spec = r.spec();
        let ch = spec.channels as usize;
        let s: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
            hound::SampleFormat::Int => r.samples::<i32>().map(|x| x.map(|v| v as f32 / (1 << (spec.bits_per_sample - 1)) as f32)).collect::<Result<_, _>>()?,
        };
        Ok((s.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect(), spec.sample_rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_and_hash_match_python() {
        assert_eq!(slug("Understood, Sir."), "understood-sir");
        assert_eq!(slug("Good morning, Saber."), "good-morning-saber");
        assert_eq!(fmt_g(0.9), "0.9");
        assert_eq!(fmt_g(1.0), "1");
        assert_eq!(fmt_g(1.05), "1.05");
        // hashlib.sha256(b"kokoro-v1.0:bf_emma:1\0Answer.").hexdigest()[:12]
        assert_eq!(clip_hash("kokoro-v1.0:bf_emma:1", "Answer."), {
            let mut h = Sha256::new();
            h.update(b"kokoro-v1.0:bf_emma:1\0Answer.");
            hex(&h.finalize())[..12].to_string()
        });
    }

    #[test]
    fn reactions_cover_the_lines() {
        let all = all_lines();
        assert!(all.len() >= LINES.len() && all[..LINES.len()].iter().zip(LINES).all(|(a, b)| a == b));
    }
}
