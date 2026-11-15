//! Speech to text for the voice process (voice/chibi_voice/stt.py Stt): Whisper small.en on CTranslate2
//! (ct2rs, chosen 2026-11-14), int8_float16 on CUDA while loaded and int8 on the CPU when the VRAM manager
//! unloads it (gaming mode), with faster-whisper's VAD and hotwords. The CPU copy (~395 MB private, ~2 s to
//! load) is only loaded when Saber talks: push-to-talk starts it, and a transcript waits for it.

use std::path::PathBuf;
use std::time::Instant;

use super::log;
use crate::whisper::{self, vad::Vad};

pub const SR: usize = 16000;

pub struct Stt {
    pub dir: PathBuf,
    pub vad_model: PathBuf,
    pub device: Option<&'static str>,
    /// unloaded by the VRAM manager: the next push-to-talk loads the CPU copy
    pub lazy_cpu: bool,
    env: &'static ort::environment::Environment,
    #[cfg(feature = "ct2")]
    model: Option<whisper::ct2::WhisperCt2>,
}

impl Stt {
    pub fn new(dir: PathBuf, vad_model: PathBuf, env: &'static ort::environment::Environment) -> Stt {
        Stt { dir, vad_model, device: None, lazy_cpu: false, env, #[cfg(feature = "ct2")] model: None }
    }

    #[cfg(feature = "ct2")]
    pub fn load(&mut self, device: &'static str) -> anyhow::Result<()> {
        if self.model.is_some() && self.device == Some(device) {
            return Ok(());
        }
        let t = Instant::now();
        self.model = None;
        let opened = whisper::ct2::WhisperCt2::open(&self.dir, device == "cuda");
        let (mut m, device) = match opened {
            Ok(m) => (m, device),
            Err(e) if device == "cuda" => {
                log("stt", &format!("CUDA load failed ({e:#}); Whisper runs on the CPU"));
                (whisper::ct2::WhisperCt2::open(&self.dir, false)?, "cpu")
            }
            Err(e) => return Err(e),
        };
        // warm up without the VAD (it would drop the silence before the model ran), then with it
        let silence = vec![0f32; SR];
        m.transcribe(&silence, whisper::HOTWORDS)?;
        m.vad = Some(Vad::open(&self.vad_model, self.env)?);
        m.transcribe(&silence, whisper::HOTWORDS)?;
        self.model = Some(m);
        self.device = Some(device);
        self.lazy_cpu = false;
        log("stt", &format!("stt small.en on {device} in {:.1}s", t.elapsed().as_secs_f64()));
        Ok(())
    }

    #[cfg(not(feature = "ct2"))]
    pub fn load(&mut self, _device: &'static str) -> anyhow::Result<()> {
        anyhow::bail!("raphael-voice.exe was built without the ct2 feature: no speech to text")
    }

    /// Free the GPU copy; the CPU copy loads on the next push-to-talk (`ensure`), not now.
    pub fn unload(&mut self) -> anyhow::Result<()> {
        #[cfg(feature = "ct2")]
        {
            self.model = None;
        }
        self.device = None;
        self.lazy_cpu = true;
        log("stt", "stt unloaded; the CPU copy loads when Saber talks");
        Ok(())
    }

    /// After an unload: load the CPU copy (push-to-talk, or a transcript that arrives first).
    pub fn ensure(&mut self) -> anyhow::Result<()> {
        if self.lazy_cpu && self.device.is_none() { self.load("cpu") } else { Ok(()) }
    }

    pub fn transcribe(&mut self, audio: &[f32]) -> anyhow::Result<String> {
        self.ensure()?;
        #[cfg(feature = "ct2")]
        {
            let m = self.model.as_mut().ok_or_else(|| anyhow::anyhow!("stt not loaded"))?;
            if audio.len() < SR / 10 {
                return Ok(String::new());
            }
            return Ok(m.transcribe(audio, whisper::HOTWORDS)?.0);
        }
        #[cfg(not(feature = "ct2"))]
        {
            let _ = audio;
            anyhow::bail!("stt not available")
        }
    }
}
