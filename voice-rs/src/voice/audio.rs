//! Playback, push-to-talk capture and lip levels (voice/chibi_voice/player.py, stt.Recorder, lipsync.py).
//! One output stream at the device's own mix format stays open while she talks, playing silence between
//! sentences, and closes after IDLE_CLOSE_S with nothing played (an open stream's audio thread costs CPU
//! while she is silent). Lip values are RMS per 1/60 s of the sentence, normalised to its loudest block
//! (never below FLOOR), sent on a 60 Hz clock shifted by the output latency.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use tokio::sync::oneshot;

use super::log;

pub const FPS: f64 = 60.0;
pub const FLOOR: f64 = 0.02;
pub const IDLE_CLOSE_S: f64 = 30.0;

/// lipsync.levels: one value in [0, 1] per 1/fps s block.
pub fn levels(audio: &[f32], sr: u32) -> Vec<f32> {
    if audio.is_empty() {
        return vec![];
    }
    let n = ((sr as f64 / FPS).round() as usize).max(1);
    let rms: Vec<f64> = audio.chunks(n).map(|b| {
        (b.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / n as f64).sqrt() // the last block is zero-padded
    }).collect();
    let top = rms.iter().cloned().fold(0.0, f64::max).max(FLOOR);
    rms.iter().map(|r| (r / top).clamp(0.0, 1.0) as f32).collect()
}

/// player._resample: linear interpolation (np.interp) to another rate.
pub fn resample_linear(a: &[f32], sr: u32, to: u32) -> Vec<f32> {
    if sr == to || a.len() < 2 {
        return a.to_vec();
    }
    let n = (a.len() as f64 * to as f64 / sr as f64).round() as usize;
    let step = (a.len() - 1) as f64 / (n.max(2) - 1) as f64;
    (0..n).map(|i| {
        let x = i as f64 * step;
        let j = x.floor() as usize;
        let f = (x - j as f64) as f32;
        if j + 1 < a.len() { a[j] * (1.0 - f) + a[j + 1] * f } else { a[a.len() - 1] }
    }).collect()
}

#[derive(Default)]
struct PlayState {
    buf: Option<Vec<f32>>, // mono, at the device rate
    pos: usize,
    drained: Option<oneshot::Sender<()>>,
    latency: f64,
}

struct Out {
    stream: cpal::Stream,
    rate: u32,
}

pub struct Player {
    state: Arc<Mutex<PlayState>>,
    out: Mutex<Option<Out>>,
    last: Mutex<Instant>,
}

impl Default for Player {
    fn default() -> Self {
        Player { state: Arc::new(Mutex::new(PlayState::default())), out: Mutex::new(None), last: Mutex::new(Instant::now()) }
    }
}

impl Player {
    /// Open the default output (once; push-to-talk calls this while Saber speaks).
    pub fn open(&self) -> anyhow::Result<u32> {
        *self.last.lock().unwrap() = Instant::now();
        let mut g = self.out.lock().unwrap();
        if let Some(o) = g.as_ref() {
            return Ok(o.rate);
        }
        let dev = cpal::default_host().default_output_device().ok_or_else(|| anyhow::anyhow!("no output device"))?;
        let sup = dev.default_output_config()?;
        let cfg = sup.config();
        let (ch, rate) = (cfg.channels as usize, cfg.sample_rate);
        let st = self.state.clone();
        let stream = dev.build_output_stream::<f32, _, _>(cfg, move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            let mut s = st.lock().unwrap();
            s.latency = ts.playback.duration_since(ts.callback).as_secs_f64();
            let frames = data.len() / ch;
            let mut done = false;
            match s.buf.as_ref() {
                None => data.fill(0.0),
                Some(buf) => {
                    let pos = s.pos;
                    for f in 0..frames {
                        let v = buf.get(pos + f).copied().unwrap_or(0.0);
                        data[f * ch..(f + 1) * ch].fill(v);
                    }
                    done = pos + frames >= buf.len();
                }
            }
            if s.buf.is_some() {
                s.pos += frames;
                if done {
                    s.buf = None;
                    if let Some(tx) = s.drained.take() {
                        let _ = tx.send(());
                    }
                }
            }
        }, |e| log("player", &format!("output error: {e}")), None)?;
        stream.play()?;
        let name = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "?".into());
        log("player", &format!("output stream open: {name}, {rate} Hz, {ch} ch"));
        *g = Some(Out { stream, rate });
        Ok(rate)
    }

    pub fn close(&self) {
        if let Some(o) = self.out.lock().unwrap().take() {
            let _ = o.stream.pause();
        }
    }

    /// Close once nothing has played for IDLE_CLOSE_S; true if it closed.
    pub fn close_if_idle(&self) -> bool {
        let playing = self.state.lock().unwrap().buf.is_some();
        if playing || self.out.lock().unwrap().is_none() || self.last.lock().unwrap().elapsed().as_secs_f64() < IDLE_CLOSE_S {
            return false;
        }
        self.close();
        true
    }

    fn clear(&self) {
        let mut s = self.state.lock().unwrap();
        s.buf = None;
        s.drained = None;
    }

    /// Play one sentence; `on_start` when it starts, `lip(v)` at 60 Hz while it plays. Returns once the
    /// last sample has left the speaker. Cancelling the future stops the sound.
    pub async fn play<S, L>(&self, audio: &[f32], sr: u32, on_start: S, lip: L) -> anyhow::Result<()>
    where S: std::future::Future<Output = ()>, L: Fn(f32) {
        struct Guard<'a>(&'a Player);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.clear();
                *self.0.last.lock().unwrap() = Instant::now();
            }
        }
        let rate = self.open()?;
        let a = resample_linear(audio, sr, rate);
        if a.is_empty() {
            return Ok(());
        }
        let lv = levels(&a, rate);
        let dur = a.len() as f64 / rate as f64;
        let (tx, mut rx) = oneshot::channel();
        let latency = {
            let mut s = self.state.lock().unwrap();
            s.buf = Some(a);
            s.pos = 0;
            s.drained = Some(tx);
            s.latency
        };
        let _guard = Guard(self);
        let t0 = Instant::now() + Duration::from_secs_f64(latency);
        on_start.await;
        let mut tick = tokio::time::interval(Duration::from_secs_f64(1.0 / FPS));
        let mut drained = false;
        loop {
            tick.tick().await;
            drained |= rx.try_recv().is_ok();
            let now = Instant::now();
            let t = now.saturating_duration_since(t0).as_secs_f64();
            if drained && now >= t0 && t >= dur {
                break;
            }
            let i = (t * FPS) as usize;
            lip(if now >= t0 { lv.get(i).copied().unwrap_or(0.0) } else { 0.0 });
            if !drained && t > dur + 2.0 {
                lip(0.0);
                anyhow::bail!("output stream stalled");
            }
        }
        lip(0.0);
        Ok(())
    }
}

/// Push-to-talk capture: the default input at its own format, mixed to mono, 16 kHz on stop.
pub struct Recorder {
    stream: Mutex<Option<(cpal::Stream, u32)>>,
    buf: Arc<Mutex<Vec<f32>>>,
    pub device: Mutex<String>,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder { stream: Mutex::new(None), buf: Arc::new(Mutex::new(vec![])), device: Mutex::new("?".into()) }
    }
}

impl Recorder {
    pub fn recording(&self) -> bool {
        self.stream.lock().unwrap().is_some()
    }

    pub fn start(&self) -> anyhow::Result<()> {
        let mut g = self.stream.lock().unwrap();
        if g.is_some() {
            return Ok(());
        }
        self.buf.lock().unwrap().clear();
        let dev = cpal::default_host().default_input_device().ok_or_else(|| anyhow::anyhow!("no input device"))?;
        let cfg = dev.default_input_config()?.config();
        let (ch, rate) = (cfg.channels as usize, cfg.sample_rate);
        let b = self.buf.clone();
        let stream = dev.build_input_stream::<f32, _, _>(cfg, move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let mut v = b.lock().unwrap();
            v.extend(data.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
        }, |e| log("recorder", &format!("input error: {e}")), None)?;
        stream.play()?;
        *self.device.lock().unwrap() = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "?".into());
        *g = Some((stream, rate));
        Ok(())
    }

    /// Stop and return the take at 16 kHz mono.
    pub fn stop(&self) -> Vec<f32> {
        let Some((stream, rate)) = self.stream.lock().unwrap().take() else { return vec![] };
        let _ = stream.pause();
        drop(stream);
        let raw = std::mem::take(&mut *self.buf.lock().unwrap());
        crate::f5::audio::resample(&raw, rate, 16000)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn levels_match_lipsync() {
        // 2 blocks at 60 Hz of 24 kHz: a loud one and a silent one
        let mut a = vec![0.5f32; 400];
        a.extend(vec![0.0f32; 400]);
        let l = super::levels(&a, 24000);
        assert_eq!(l.len(), 2);
        assert!((l[0] - 1.0).abs() < 1e-6 && l[1] == 0.0);
        // a near-silent buffer stays near zero (FLOOR)
        let q = super::levels(&vec![0.001f32; 400], 24000);
        assert!(q[0] < 0.06);
    }

    #[test]
    fn linear_resample_keeps_ends() {
        let a: Vec<f32> = (0..24).map(|i| i as f32).collect();
        let b = super::resample_linear(&a, 24000, 48000);
        assert_eq!(b.len(), 48);
        assert_eq!(b[0], 0.0);
        assert!((b[47] - 23.0).abs() < 1e-5);
    }
}
