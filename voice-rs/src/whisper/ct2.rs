//! Whisper on CTranslate2 through ct2rs (feature `ct2`): the same engine, model files (faster-whisper-small.en,
//! pinned in voice/chibi_voice/env.py STT_REVISIONS) and generate call as faster-whisper's transcribe with
//! beam_size=1, temperature 0, hotwords and timestamps: features from `Features` (faster-whisper's own),
//! prompt [<|startofprev|>, " " + hotwords, <|startoftranscript|>], suppress_tokens [-1], suppress_blank,
//! max_initial_timestamp_index 50. Timestamp tokens are dropped from the text, as faster-whisper does.

use std::path::Path;
use std::time::Instant;

use anyhow::anyhow;
use ct2rs_sys::{ComputeType, Config, Device, StorageView, Whisper, WhisperOptions};

use super::{Features, Timing, FRAMES};

pub struct WhisperCt2 {
    model: Whisper,
    tok: tokenizers::Tokenizer,
    feats: Features,
    eot: u32,
    /// faster-whisper's vad_filter=True: only the speech goes to the model
    pub vad: Option<super::vad::Vad>,
}

impl WhisperCt2 {
    pub fn open(dir: &Path, cuda: bool) -> anyhow::Result<WhisperCt2> {
        let cfg = Config {
            device: if cuda { Device::CUDA } else { Device::CPU },
            compute_type: if cuda { ComputeType::INT8_FLOAT16 } else { ComputeType::INT8 },
            num_threads_per_replica: if cuda { 0 } else { 8 }, // stt.py: cpu_threads=8
            ..Default::default()
        };
        let tok = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| anyhow!("tokenizer.json: {e}"))?;
        let eot = tok.token_to_id("<|endoftext|>").ok_or_else(|| anyhow!("no <|endoftext|>"))?;
        Ok(WhisperCt2 { model: Whisper::new(dir, cfg)?, tok, feats: Features::default(), eot, vad: None })
    }

    pub fn transcribe(&mut self, audio: &[f32], hotwords: &str) -> anyhow::Result<(String, Timing)> {
        let mut tm = Timing { features_ms: 0.0, encoder_ms: 0.0, decoder_ms: 0.0, tokens: 0 };
        let t = Instant::now();
        let speech;
        let audio = match self.vad.as_mut() {
            Some(v) => { speech = v.collect(audio)?; &speech[..] }
            None => audio,
        };
        if audio.is_empty() {
            return Ok((String::new(), tm)); // no speech: faster-whisper transcribes nothing
        }
        let mut feats = self.feats.compute(audio);
        tm.features_ms = t.elapsed().as_secs_f64() * 1e3;
        let tok = |s: &str| self.tok.id_to_token(self.tok.token_to_id(s).unwrap_or(0)).unwrap_or_default();
        let hot = self.tok.encode(format!(" {}", hotwords.trim()), false).map_err(|e| anyhow!("{e}"))?;
        let mut prompt = vec![tok("<|startofprev|>")];
        prompt.extend(hot.get_tokens().iter().cloned());
        prompt.push(tok("<|startoftranscript|>"));
        let opts = WhisperOptions { beam_size: 1, patience: 1.0, length_penalty: 1.0, max_length: 448,
                                    suppress_blank: true, suppress_tokens: vec![-1], max_initial_timestamp_index: 50,
                                    ..Default::default() };
        let t = Instant::now();
        let view = StorageView::new(&[1, 80, FRAMES], &mut feats, Default::default())?;
        let res = self.model.generate(&view, &[prompt], &opts)?;
        tm.decoder_ms = t.elapsed().as_secs_f64() * 1e3; // encoder + decoder in one call
        let ids: Vec<u32> = res.first().and_then(|r| r.sequences_ids.first()).cloned().unwrap_or_default()
            .into_iter().map(|i| i as u32).filter(|&i| i < self.eot).collect(); // no timestamps or specials
        tm.tokens = ids.len();
        let text = self.tok.decode(&ids, true).map_err(|e| anyhow!("{e}"))?;
        Ok((text.trim().to_string(), tm))
    }
}
