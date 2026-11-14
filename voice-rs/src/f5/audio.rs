//! F5's signal work outside the networks, ported from the Python it ran through:
//! - the reference clip prep of f5_tts.infer.utils_infer.preprocess_ref_audio_text (pydub's
//!   split_on_silence / detect_leading_silence on 16-bit samples, integer RMS, millisecond slices);
//! - torchaudio.functional.resample (sinc_interp_hann, width 6, rolloff 0.99);
//! - torchaudio MelSpectrogram as F5's vocos mel (n_fft 1024, hop 256, 100 HTK mels, power 1, centred);
//! - torch.istft(center=True) for Vocos' spectrum.

use std::f64::consts::PI;
use std::path::Path;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

pub const SR: u32 = 24000;
pub const N_FFT: usize = 1024;
pub const HOP: usize = 256;
pub const N_MELS: usize = 100;

/// 16-bit mono samples at their rate, as pydub holds them.
#[derive(Clone)]
pub struct Pcm {
    pub s: Vec<i16>,
    pub rate: u32,
}

impl Pcm {
    pub fn read_wav(path: &Path) -> anyhow::Result<Pcm> {
        let mut r = hound::WavReader::open(path)?;
        let spec = r.spec();
        let ch = spec.channels as usize;
        let raw: Vec<i32> = match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Int, 16) => r.samples::<i16>().map(|x| x.map(|v| v as i32)).collect::<Result<_, _>>()?,
            (hound::SampleFormat::Int, b) => r.samples::<i32>().map(|x| x.map(|v| v >> (b - 16))).collect::<Result<_, _>>()?,
            (hound::SampleFormat::Float, _) => r.samples::<f32>().map(|x| x.map(|v| (v * 32767.0) as i32)).collect::<Result<_, _>>()?,
        };
        // pydub keeps the channels; F5 mixes to mono after loading: average here (her clips are mono)
        let s = raw.chunks(ch).map(|f| (f.iter().sum::<i32>() / ch as i32) as i16).collect();
        Ok(Pcm { s, rate: spec.sample_rate })
    }

    /// len(AudioSegment): milliseconds, rounded.
    pub fn len_ms(&self) -> i64 {
        (1000.0 * self.s.len() as f64 / self.rate as f64).round() as i64
    }

    fn frame(&self, ms: i64) -> usize {
        (ms as f64 * (self.rate as f64 / 1000.0)) as usize
    }

    /// AudioSegment[a:b] (milliseconds, clamped to the length, padded with silence if short).
    pub fn slice(&self, a: i64, b: i64) -> Pcm {
        let len = self.len_ms();
        let (a, b) = (a.clamp(0, len), b.clamp(0, len));
        let (fa, fb) = (self.frame(a), self.frame(b));
        let mut s = self.s[fa.min(self.s.len())..fb.min(self.s.len())].to_vec();
        s.resize(fb.saturating_sub(fa), 0);
        Pcm { s, rate: self.rate }
    }

    /// audioop.rms: integer (truncated) root mean square.
    pub fn rms(&self) -> i64 {
        if self.s.is_empty() {
            return 0;
        }
        let sum: f64 = self.s.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (sum / self.s.len() as f64).sqrt() as i64
    }

    pub fn dbfs(&self) -> f64 {
        let r = self.rms();
        if r == 0 { f64::NEG_INFINITY } else { 20.0 * (r as f64 / 32768.0).log10() }
    }

    pub fn to_f32(&self) -> Vec<f32> {
        self.s.iter().map(|&v| v as f32 / 32768.0).collect()
    }
}

fn detect_silence(a: &Pcm, min_len: i64, thresh_db: f64, step: i64) -> Vec<(i64, i64)> {
    let seg = a.len_ms();
    if seg < min_len {
        return vec![];
    }
    let thresh = 10f64.powf(thresh_db / 20.0) * 32768.0;
    let last = seg - min_len;
    let mut starts: Vec<i64> = (0..=last).step_by(step as usize).collect();
    if last % step != 0 {
        starts.push(last);
    }
    let silent: Vec<i64> = starts.into_iter().filter(|&i| (a.slice(i, i + min_len).rms() as f64) <= thresh).collect();
    if silent.is_empty() {
        return vec![];
    }
    let mut ranges = vec![];
    let (mut prev, mut cur) = (silent[0], silent[0]);
    for &s in &silent[1..] {
        let continuous = s == prev + step;
        let gap = s > prev + min_len;
        if !continuous && gap {
            ranges.push((cur, prev + min_len));
            cur = s;
        }
        prev = s;
    }
    ranges.push((cur, prev + min_len));
    ranges
}

fn detect_nonsilent(a: &Pcm, min_len: i64, thresh_db: f64, step: i64) -> Vec<(i64, i64)> {
    let silent = detect_silence(a, min_len, thresh_db, step);
    let len = a.len_ms();
    if silent.is_empty() {
        return vec![(0, len)];
    }
    if silent[0] == (0, len) {
        return vec![];
    }
    let mut out = vec![];
    let mut prev_end = 0;
    let mut end = 0;
    for &(s, e) in &silent {
        out.push((prev_end, s));
        prev_end = e;
        end = e;
    }
    if end != len {
        out.push((prev_end, len));
    }
    if out.first() == Some(&(0, 0)) {
        out.remove(0);
    }
    out
}

fn split_on_silence(a: &Pcm, min_len: i64, thresh_db: f64, keep: i64, step: i64) -> Vec<Pcm> {
    let mut r: Vec<[i64; 2]> = detect_nonsilent(a, min_len, thresh_db, step).into_iter().map(|(s, e)| [s - keep, e + keep]).collect();
    for i in 0..r.len().saturating_sub(1) {
        let (last_end, next_start) = (r[i][1], r[i + 1][0]);
        if next_start < last_end {
            r[i][1] = (last_end + next_start).div_euclid(2);
            r[i + 1][0] = r[i][1];
        }
    }
    let len = a.len_ms();
    r.into_iter().map(|[s, e]| a.slice(s.max(0), e.min(len))).collect()
}

fn leading_silence(a: &Pcm, thresh_db: f64, chunk: i64) -> i64 {
    let mut t = 0;
    while a.slice(t, t + chunk).dbfs() < thresh_db && t < a.len_ms() {
        t += chunk;
    }
    t.min(a.len_ms())
}

fn concat(a: &Pcm, b: &Pcm) -> Pcm {
    let mut s = a.s.clone();
    s.extend_from_slice(&b.s);
    Pcm { s, rate: a.rate }
}

/// preprocess_ref_audio_text's audio part: keep about 12 s (cut at a long silence, else a short one,
/// else hard), trim the silent edges (-42 dBFS), add 50 ms of silence.
pub fn prepare_reference(a: &Pcm) -> Pcm {
    let mut wave = Pcm { s: vec![], rate: a.rate };
    for (min_len, thresh) in [(1000, -50.0), (100, -40.0)] {
        wave = Pcm { s: vec![], rate: a.rate };
        for seg in split_on_silence(a, min_len, thresh, 1000, 10) {
            if wave.len_ms() > 6000 && concat(&wave, &seg).len_ms() > 12000 {
                break;
            }
            wave = concat(&wave, &seg);
        }
        if wave.len_ms() <= 12000 {
            break;
        }
    }
    if wave.len_ms() > 12000 {
        wave = wave.slice(0, 12000);
    }
    let start = leading_silence(&wave, -42.0, 10);
    let wave = wave.slice(start, wave.len_ms());
    let rev = Pcm { s: wave.s.iter().rev().copied().collect(), rate: wave.rate };
    let end = leading_silence(&rev, -42.0, 10);
    let mut wave = if end > 0 { wave.slice(0, wave.len_ms() - end) } else { wave };
    // AudioSegment.silent(50) is made at 11025 Hz and converted up by audioop.ratecv
    let silent_11k = (50.0 * 11.025) as usize;
    wave.s.extend(std::iter::repeat(0).take(silent_frames(silent_11k, 11025, wave.rate)));
    wave
}

/// How many frames audioop.ratecv makes from `n` frames (its output-length rule).
pub fn silent_frames(n: usize, from: u32, to: u32) -> usize {
    let g = gcd(from as u64, to as u64);
    let (inrate, outrate) = (from as u64 / g, to as u64 / g);
    // ratecv starts its phase at -out, adds `out` per input frame and emits while it is >= 0
    // (subtracting `in`): floor((n - 1) * out / in) + 1 frames (551 at 11025 Hz -> 2395 at 48 kHz)
    if n == 0 { 0 } else { ((n as u64 - 1) * outrate / inrate + 1) as usize }
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// torchaudio.functional.resample, sinc_interp_hann, lowpass_filter_width 6, rolloff 0.99.
pub fn resample(x: &[f32], orig: u32, new: u32) -> Vec<f32> {
    if orig == new {
        return x.to_vec();
    }
    let g = gcd(orig as u64, new as u64);
    let (o, n) = ((orig as u64 / g) as i64, (new as u64 / g) as i64);
    let (lpw, rolloff) = (6.0f64, 0.99f64);
    let base = (o.min(n) as f64) * rolloff;
    let width = (lpw * o as f64 / base).ceil() as i64;
    let klen = (2 * width + o) as usize;
    // kernels[phase][k], computed in f32 as torchaudio does for float32 input
    let kernels: Vec<Vec<f32>> = (0..n).map(|p| {
        (0..klen).map(|k| {
            let idx = ((k as i64 - width) as f32) / o as f32;
            let mut t = (-(p as f32) / n as f32 + idx) * base as f32;
            t = t.clamp(-lpw as f32, lpw as f32);
            let w = ((t as f64 * PI / lpw / 2.0).cos() as f32).powi(2);
            let tp = t * std::f32::consts::PI;
            let s = if tp == 0.0 { 1.0 } else { tp.sin() / tp };
            s * w * (base as f32 / o as f32)
        }).collect()
    }).collect();
    let mut padded = vec![0f32; width as usize];
    padded.extend_from_slice(x);
    padded.extend(std::iter::repeat(0.0).take((width + o) as usize));
    let frames = (padded.len() - klen) / o as usize + 1;
    let mut out = Vec::with_capacity(frames * n as usize);
    for f in 0..frames {
        let seg = &padded[f * o as usize..f * o as usize + klen];
        for k in &kernels {
            out.push(seg.iter().zip(k).map(|(a, b)| a * b).sum());
        }
    }
    let target = ((n as f64 * x.len() as f64) / o as f64).ceil() as usize;
    out.truncate(target);
    out
}

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()) as f32).collect()
}

/// torchaudio melscale_fbanks(513, 0, 12000, 100, 24000, norm None, htk): [n_freqs][n_mels].
fn mel_fbank() -> Vec<[f32; N_MELS]> {
    let n_freqs = N_FFT / 2 + 1;
    let hz_to_mel = |f: f64| 2595.0 * (1.0 + f / 700.0).log10();
    let mel_to_hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let f_max = (SR / 2) as f64;
    let all: Vec<f32> = (0..n_freqs).map(|i| (f_max * i as f64 / (n_freqs - 1) as f64) as f32).collect();
    let (m0, m1) = (hz_to_mel(0.0), hz_to_mel(f_max));
    let f_pts: Vec<f32> = (0..N_MELS + 2).map(|i| mel_to_hz(m0 + (m1 - m0) * i as f64 / (N_MELS + 1) as f64) as f32).collect();
    let f_diff: Vec<f32> = f_pts.windows(2).map(|w| w[1] - w[0]).collect();
    all.iter().map(|&f| {
        let mut row = [0f32; N_MELS];
        for m in 0..N_MELS {
            let down = -(f_pts[m] - f) / f_diff[m];
            let up = (f_pts[m + 2] - f) / f_diff[m + 1];
            row[m] = down.min(up).max(0.0);
        }
        row
    }).collect()
}

pub struct Dsp {
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    fbank: Vec<[f32; N_MELS]>,
}

impl Default for Dsp {
    fn default() -> Self {
        let mut p = RealFftPlanner::<f32>::new();
        Dsp { fwd: p.plan_fft_forward(N_FFT), inv: p.plan_fft_inverse(N_FFT), window: hann(N_FFT), fbank: mel_fbank() }
    }
}

impl Dsp {
    /// F5's vocos mel: log(clamp(|STFT| @ fbank, 1e-5)), [frames][100], frames = len / hop + 1.
    pub fn log_mel(&self, x: &[f32]) -> Vec<[f32; N_MELS]> {
        let pad = N_FFT / 2;
        let n = x.len();
        // reflect padding (torch.stft center=True, pad_mode="reflect")
        let at = |i: isize| -> f32 {
            let mut j = i;
            if j < 0 { j = -j; }
            if j >= n as isize { j = 2 * (n as isize - 1) - j; }
            x[j as usize]
        };
        let frames = 1 + n / HOP;
        let mut buf = self.fwd.make_input_vec();
        let mut spec = self.fwd.make_output_vec();
        let mut out = Vec::with_capacity(frames);
        for f in 0..frames {
            for k in 0..N_FFT {
                buf[k] = at((f * HOP + k) as isize - pad as isize) * self.window[k];
            }
            self.fwd.process(&mut buf, &mut spec).expect("fft");
            let mut mel = [0f32; N_MELS];
            for (b, c) in spec.iter().enumerate() {
                let mag = c.norm();
                for m in 0..N_MELS {
                    mel[m] += mag * self.fbank[b][m];
                }
            }
            mel.iter_mut().for_each(|v| *v = v.max(1e-5).ln());
            out.push(mel);
        }
        out
    }

    /// torch.istft(center=True, hann window): `re`, `im` are [513][T] (Vocos' layout, row-major).
    pub fn istft(&self, re: &[f32], im: &[f32], t: usize) -> Vec<f32> {
        let bins = N_FFT / 2 + 1;
        let total = N_FFT + HOP * (t - 1);
        let mut y = vec![0f32; total];
        let mut env = vec![0f32; total];
        let mut spec = self.inv.make_input_vec();
        let mut frame = self.inv.make_output_vec();
        for f in 0..t {
            for b in 0..bins {
                spec[b] = Complex::new(re[b * t + f], if b == 0 || b == bins - 1 { 0.0 } else { im[b * t + f] });
            }
            self.inv.process(&mut spec, &mut frame).expect("ifft");
            for k in 0..N_FFT {
                let w = self.window[k];
                y[f * HOP + k] += frame[k] / N_FFT as f32 * w;
                env[f * HOP + k] += w * w;
            }
        }
        let (start, end) = (N_FFT / 2, total - N_FFT / 2);
        (start..end).map(|i| if env[i] > 1e-11 { y[i] / env[i] } else { 0.0 }).collect()
    }
}
