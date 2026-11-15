# Performance report: memory and speed round (2026-11-11)

Branch `perf/memory-speed`, from `main` at `62bd1fe` (the security round). The plan: F5 in its own process, embeddings inside the Rust agent, small memory items, and three measure-first speed experiments. Machine as in `perf-report-2026-11-08.md` (RTX 4060 Laptop 8 GB, Ryzen 7 7840HS, 16 GB RAM).

## Step 0: baseline

### Start-up, deployed and live (from the logs of the 09:08 start, 2026-11-11, 3D body, F5 voice)
| Milestone | Seconds after the agent starts |
|---|---|
| Agent ready | 0.02 |
| Voice connected to the hub | 4.4 |
| Overlay's first log line | 12.6 |
| Overlay connected to the hub | 17.4 |
| 3D renderer started | 20.8 |
| 3D renderer ready (she is visible) | 28.9 |
| Whisper ready (its own load: 6.2 s) | 29.0 |
| F5 ready (its own load: 12.6 s) | 58.1 |

- The 10:28 start gave the same shape: voice 3.8 s, overlay connected 14.6 s, renderer ready 22.4 s, Whisper 21.9 s.
- **The overlay is the slow part of becoming visible:** 12.6 s pass before its first log line, though its imports take 0.7 s alone (below). It starts beside the voice process's imports and the chat model's load. Step 6 profiles it.
- Whisper's load takes 6.2 s but only finishes 24.6 s after the voice connects: it waits behind something in the voice process's start.
- The 3D renderer runs at render scale 2.00 with MSAA 2 (`godot3d.log`): it draws four times the pixels. A candidate for step 6.

### Turns (`spikes/perf/compare_agents.py --idle 60 --turns 5`, fake overlay and voice, throwaway profile)
| | Python agent | Rust agent |
|---|---|---|
| Question: first spoken sentence (median of 5) | 1.24 s | 1.06 s |
| Question: final bubble | 1.45 s | 1.34 s |
| Tool turn: first spoken sentence (median of 3) | 1.39 s | 1.39 s |
| Tool turn: final bubble | 1.97 s | 1.93 s |
| Private memory, idle / after the turns | 43 / 43 MB | 4.9 / 12.9 MB |
| Quit | 13.3 s | 4.6 s |

- The second model call of a tool turn costs about 0.54 s (1.93 − 1.39 s): what step 5 can save on simple tools.
- No `media` turn was timed: the tool is unconfirmed and would pause whatever is playing on this PC.

### One-off checks
| Check | Result | Consequence |
|---|---|---|
| `Tts._fix_duration` per sentence (deployed voice venv, 10 calls a line) | 2.3–3.1 ms beside 733–791 ms of synthesis | Nothing to do: F5 caches the reference. The review's claim was wrong |
| `import live2d` + `live2d.init()` in the overlay (3 runs) | 0.2–0.4 MB private, 9 ms | Dropped from step 3 |
| Overlay imports alone (chibi_overlay, numpy, a QApplication) | 0.6–0.8 s warm, 27 MB private | Its 12.6 s live start is not import time by itself |
| F5 load in a fresh process, nothing else loading | 45.6 s (the live log says 12.6 s for the model; the rest is torch and F5 imports) | The reload after an idle drop (step 1) is nearer 45 s than 22 s unless the worker keeps its imports warm |

### Live, deployed, 3D body, F5 voice (2026-11-11, started 14:38:02; 60 s samples)
| Process | Private | Working set | CPU, start-up sample (14:39) | CPU, in conversation (14:41) |
|---|---|---|---|---|
| Chat runner (`llama-server`, qwen3.5-text:4b) | 5,925 → 6,910 MB | 1,875 → 1,747 MB | — | 79 ms/s |
| Voice | 5,014 MB | 3,003 MB | 2,449 ms/s | 256 ms/s |
| Godot renderer | 653 → 601 MB | 229 MB | 327 ms/s | 385 ms/s |
| Embedding runner (`llama-server`, nomic-embed-text) | 408 MB | 290 MB | 33 ms/s | 28 ms/s |
| Overlay | 276 MB | 271 MB | 426 ms/s | 566 ms/s |
| `ollama serve` | 75 MB | 55 MB | 12 ms/s | 3 ms/s |
| Agent | 13–15 MB | 33–42 MB | 9 ms/s | 9 ms/s |
| **All of her** | **13.3 GB** | **5.6 GB** | | |

System at 14:41: RAM 91.7 % used, commit 27.9 of 30.4 GB, VRAM 6.5 of 8.2 GB. Memory relief logged RAM at 93 % at 14:40.

- Both samples are in use, not idle: Saber spoke a turn every 20–30 s. An idle sample (10 quiet minutes) is still missing.
- **The embedding runner holds 408 MB, not the ~1.2 GB the docs carried.** Step 2 (embeddings inside the agent) would save at most that, less what the agent then holds while loaded.
- **The voice process is at 5.0 GB, not 3.9 GB**, after this start (below).
- **Commit is 2.5 GB under its limit** with her running: the chat runner's 6.9 GB and the voice's 5.0 GB are nine tenths of her total.

### Found on the way: gaming mode flapped at this start
A fullscreen Edge window put her in gaming mode 25.8 s after the start, and it toggled on and off four times in 29 s (14:38:27 to 14:38:56, `agent.log`). Each "on" unloads the chat model and the voice, each "off" loads them again:
- F5 was loaded five times and unloaded four (13.5, 12.6, 7.9, 10.9, 6.7 s), Whisper nine times, alternating CPU and GPU (`voice.log`);
- F5 was finally ready 72.6 s after the start, and the voice process ended at 5.0 GB private.

Earlier starts in the log don't show it: their gaming periods are minutes long.

**Cause:** the overlay calls an app fullscreen only while it has the focus. A film was fullscreen in Edge on one monitor while Saber worked on the other, so every click between the two flipped gaming mode. It was not tied to start-up.

**Fix (`agent-rs/src/vram.rs`, `SETTLE`):** a fullscreen report has to stand for 5 s before gaming mode follows it, in both directions; a newer report cancels the pending change. Replayed on this start's timings (on 7.5 s, off 1.5, on 6.5, off 3.5, on 6.5, off 1.5, on 2, off) it gives one round instead of four (`gaming_mode_waits_for_the_focus_to_settle`). The tray's toggle is still immediate, and she still hides at once: only the unloading waits. Not yet seen live.

Browser video (decided 2026-11-11, `f87f800`): a fullscreen film in a browser or video player (`[gaming] keep_models_for`) hides her but keeps her models; only another fullscreen app (a game) unloads them. It needs no VRAM, and coming back would cost a cold chat-model load (5.4 s) and an F5 load. Smoke run on `f87f800` (2026-11-14): all pass, the four Fullscreen checks and the tray gaming check included (its failure on 2026-11-11 did not repeat). Not yet seen live.

## Step 1: F5 in its own worker process (2026-11-14)

`voice/chibi_voice/f5_worker.py`; `spikes/perf/bench_f5.py` with the deployed voice venv and Saber's config, Raphael running beside it. Private MB of the bench process (the voice side) and the worker (launcher and interpreter):

| | Before (F5 in process, `BENCH_INPROC=1`) | After (worker) |
|---|---|---|
| Before load | 20 | 20 |
| F5 loaded | 3,770-3,855 | 20 + 3,404 |
| After 3 lines | 3,348-3,390 | 23 + 3,360 |
| **F5 unloaded** | **2,811** (torch and CUDA stay) | **23** (worker ended in 0.73 s) |
| Load | 23.5-29.0 s | 26.7-32.8 s (new interpreter, torch import) |
| Per sentence (3 lines) | 0.77-0.87 s | 0.77-0.88 s |
| Pipe cost per call | | 0.55-0.97 ms |
| VRAM reserved / peak | 774 MB | 774 / 2,002 MB |

- Torch is not imported in the voice process (`torch_in_parent: false`).
- Not yet measured live: the cost of two copies of cuBLAS/cuDNN while Whisper (voice process, on CUDA) and F5 (worker) are both loaded, estimated +0.3-0.6 GB on 2026-10-27. Before, they shared torch's copy. The saving is when F5 is away: idle after `f5_idle_s`, memory relief, gaming mode.
- Kept: the idle saving is ~2.8 GB against a load that is ~3 s slower, and Kokoro covers the reload.

## Step 2: embeddings inside the Rust agent, measured against Ollama (2026-11-14)

Built in `d923840` (`agent-rs/src/embed.rs`: nomic-embed-text-v1.5 ONNX through `ort` 2.0.0-rc.15 / ONNX Runtime 1.31 on the CPU, `tokenizers` 0.23, mean pooling + L2), measured, and removed in the next commit. Tools kept: `raphael-agent.exe --bench-embed [--wait-unload]` (that commit also has `--parity-embed <memory.db>`). Raphael quit, Ollama 0.40.10 up, CPU embeddings as configured (`embed_on_gpu = false`); two runs each.

**Parity** against Ollama on a copy of Saber's `memory.db` (136 facts and summaries, 146 queries: 10 fixed plus each text as its own query; cosine per vector, top-k overlap at the recall thresholds 0.5/k 8 and 0.6/k 3):

| ONNX file | Cosine to Ollama (min) | Retrievals identical, stored Ollama vectors |
|---|---|---|
| fp32 `model.onnx` (547 MB) | 0.999998 | 289 / 292 (the rest near-ties) |
| fp16 `model_fp16.onnx` (274 MB) | 0.999998 | 288 / 292 |
| int8 `model_int8.onnx` (137 MB) | 0.940 | 160 / 292: **fails the gate** (cos ≥ 0.99) |

The model card's layer norm before normalising changed nothing measurable (cos 0.99997 to the plain result).

**Speed and memory:**

| | Memory while loaded | Cold query (incl. load) | Warm query | 14 tool families |
|---|---|---|---|---|
| Ollama, 30 min keep-alive (before) | runner 408 MB private / 292 MB WS, for 30 min | 574-654 ms | 30-32 ms | 647-672 ms |
| **Ollama, 120 s keep-alive (kept)** | **runner 408 MB, gone 121 s after the last call** | **569-584 ms** | 30-32 ms | 652-672 ms |
| fp32 in process | agent +819 MB (+555 MB with arena and memory pattern off) | 1,477-1,575 ms | 29-31 ms | 959-1,011 ms |
| fp16 in process (arena off) | agent +518 MB (ORT's CPU path widens it to fp32) | 1,942-2,024 ms: over the 2 s recall budget | 31-33 ms | 982-988 ms |
| int8 in process | agent +428 MB | 894-924 ms | 15 ms | 380-385 ms |

**Decision:** Ollama keeps the embeddings. The embedding keep-alive follows `[ollama] keep_alive` (120 s) instead of a fixed 30 min (`[ollama] embed_keep_alive` to change it). Each in-process variant that matches the stored vectors holds more memory than Ollama's runner and takes 2.5-3.5x longer cold. The one that is smaller and faster (int8) returns different memories. The downloaded ONNX files (~960 MB in `ChibiAgent\models\nomic-embed-text-v1.5`) aren't used and can be deleted.

## Step 3: F5 through ONNX Runtime from Rust (2026-11-14, in progress)

`tools/export_f5_onnx.py` (run once with the voice venv; `onnx` 1.23.2 from a separate folder on PYTHONPATH) writes `f5_text.onnx` (text encoder, per sentence), `f5_step.onnx` (one CFG velocity evaluation) and `vocos.onnx` (mel to spectrum); `voice-rs/` (`raphael-voice.exe`) does the rest in Rust: pydub's reference clipping, torchaudio's resampler and mel, the text front end, F5's duration rules, the Euler loop over the sway schedule, the inverse STFT, `trim_tail`. ONNX Runtime 1.31 (GPU build, CUDA 12), CUDA DLLs from the voice venv's torch wheel.

**Correctness.**
- The exporter's replica of `CFM.sample` equals it exactly in fp32 (max diff 0 on four lines).
- The fp32 graphs in onnxruntime match PyTorch at four lengths that differ from the export example (mel mean 2e-7 to 3e-6).
- Rust, CPU EP, fp32, against the PyTorch fixtures:
  - text front end: 50/50 identical (`speakable`, `calm`, characters, ids);
  - prepared reference clip: bit-identical;
  - resampler: max 1.2e-7;
  - durations and ids: identical;
  - waveform: mean diff 3e-8 to 2e-6 on peaks of 0.07-0.13.
- Rust, CUDA EP, fp16, against PyTorch fp16 fixtures: waveform mean diff 2e-4 to 2e-3 (about -40 dB), max 0.14. That is fp16 noise: PyTorch's own fp16 loop differs from the fp32-accumulating replica by 0.09-0.46 in the mel.
- Parity found four bugs, all fixed: CRLF in `vocab.txt`, rjieba keeping `4.99` / `21-29` whole, `audioop.ratecv`'s frame count for pydub's 50 ms silence, an f32 RMS sum.

**Speed and memory.** `raphael-voice.exe bench-f5`, same three lines as `bench_f5.py`, Raphael quit; load includes a first sentence (CUDA kernels):

| | Load | Per sentence (3 lines) | Private loaded | GPU in use | After F5 is dropped |
|---|---|---|---|---|---|
| PyTorch worker, fp16 (step 1) | 26.7-32.8 s | 0.77 / 0.79 / 0.88 s | 3.4 GB | 774 MB reserved, 2.0 GB peak | 0 (process ends) |
| ONNX CUDA fp32 | 12.4 s | 1.35 / 1.92 / 2.09 s | 3.4 GB | +2.3 GB | 1.29 GB stays in the process |
| ONNX CUDA fp16 (2 runs) | 9.8-10.0 s | 0.80 / 1.02 / 1.13 s | 2.6 GB | +1.3 GB | 1.61 GB stays in the process |

Almost all of a sentence is the 8 transformer steps (fp16: 96-137 ms each, against PyTorch's ~90-110 ms with its fused SDPA attention); text encoder 11-21 ms, Vocos + ISTFT 5-24 ms. CPU EP fp32: 36-64 s a sentence (correctness only).

**Not yet measured:**
- TensorRT EP (needs TensorRT 10 libraries);
- I/O binding;
- ORT's attention fusion.

**So far:** ONNX loads 3x faster and uses 0.8 GB less while loaded, but its sentences are 4-29% slower than PyTorch's. Dropping the sessions leaves 1.3-1.6 GB in the process (the CUDA runtime), so the idle drop still needs a worker process, as planned for step 4e. Listening set: `ChibiAgent\voice\bench\onnx_cuda16_1_{0,1,2}.wav` against `worker2_{0,1,2}.wav` (PyTorch), same lines, different noise.

### TensorRT EP (TensorRT 10.16.1 for CUDA 12, from NVIDIA's wheel index; 2026-11-14)

One engine per graph for every length (profiles: frames 64 / 1200 / 4096). The engine is built once and cached in `trt-cache` (1st run: 185 s and 6.4 GB private while building).

| | Load (cached engines) | Per sentence (3 lines) | Private loaded | GPU in use | After drop |
|---|---|---|---|---|---|
| PyTorch worker, fp16 | 26.7-32.8 s | 0.77 / 0.79 / 0.88 s | 3.4 GB | 0.8 GB reserved, 2.0 GB peak | 0 (process ends) |
| ONNX CUDA fp16 | 9.8-10.0 s | 0.80 / 1.02 / 1.13 s | 2.6 GB | +1.3 GB | 1.6 GB |
| **TensorRT fp16, from the fp16 graph** | **11.3 s** | **0.28 / 0.37 / 0.40 s** | **3.43 GB** | +1.2 GB | 1.8 GB |
| TensorRT fp16, from the fp32 graph (2 runs) | 14.6-15.7 s | 0.28 / 0.37 / 0.39-0.40 s | 4.05 GB (keeps the 1.3 GB fp32 weights) | +1.2 GB | 1.8 GB |

**Accuracy** (Rust from the fixtures' noise, against PyTorch):

| | Against | Mel mean | Mel max | Wave mean |
|---|---|---|---|---|
| ONNX CUDA fp16 | PyTorch fp16 | 1e-3 to 8e-3 | 0.68 | 2e-4 to 2e-3 |
| TensorRT fp16, fp16 graph | PyTorch fp16 | 3e-3 to 2.5e-2 | 2.06 | 8e-4 to 3e-3 |
| TensorRT fp16 + fp32 layer norm, fp16 graph | PyTorch fp16 | 3e-3 to 1.6e-2 | 1.26 | 1e-3 to 2e-3 |
| TensorRT fp16, fp32 graph (with or without fp32 layer norm) | PyTorch fp32 | 4e-3 to 8e-2 | 7.9-8.0 | 8e-4 to 1.1e-2 |

**Result so far:**
- TensorRT is the only variant faster than PyTorch: 2.2-2.8x per sentence, with a 2.4-2.9x faster load.
- Built from the fp16 graph, its memory matches PyTorch's.
- It differs more from PyTorch than plain CUDA does, so it stays off until Saber has listened.
- Listening set, same noise as PyTorch: `ChibiAgent\voice\bench\listen\same_noise_{0..3}_{pytorch_fp16,onnx_cuda_fp16,tensorrt_fp16,tensorrt_fp16_ln32}.wav`.

### Chosen: TensorRT fp16 with fp32 layer norms, and the live path (2026-11-14)

Saber listened to the same-noise set and approved TensorRT. Between the two TensorRT variants (both from the fp16 graph), fp32 layer norms is as good or better on every count:

| | Load | Per sentence | Private loaded | Mel max vs PyTorch fp16 |
|---|---|---|---|---|
| TensorRT fp16 | 11.3 s | 0.28 / 0.37 / 0.40 s | 3.43 GB | 2.06 |
| **TensorRT fp16 + fp32 layer norm (2 runs)** | **9.8-10.1 s** | **0.27 / 0.36 / 0.38 s** | **3.41 GB** | **1.26** |

`raphael-voice.exe --f5-worker` serves the voice process's worker protocol, which changed from pickle to JSON + raw bytes; `[voice] f5_engine = "onnx"` selects it.

`bench_f5.py` through the Python voice's own `Tts` and worker handle, two runs:

| | PyTorch worker | Rust TensorRT worker |
|---|---|---|
| Load | 26.7-32.8 s | 12.9-13.7 s |
| Per sentence | 0.77-0.88 s | 0.29-0.41 s (one first sentence 0.53 s) |
| Worker private | 3.4 GB | 3.4 GB |
| After the worker ends | voice process 23 MB | voice process 22 MB |
| Pipe cost a call | 0.55-0.97 ms | 0.43 ms |

Deployed 2026-11-14 (`bin
aphael-voice.exe`; Saber's config `f5_engine = 'onnx'`, backup `config.toml.bak-20261114`). The deployed voice package with that config: worker loaded in 14.6 s, a 3.25 s line in 0.34 s. Not yet seen in a live session.

## Step 4c: Kokoro in Rust (2026-11-14)

`voice-rs/src/kokoro/`: kokoro-onnx 0.6.1's `Kokoro.create` path ported to Rust. espeak-ng is called through its C API (the same `espeak-ng.dll` and data kokoro-onnx loads, from `espeakng_loader`). phonemizer 3.4's punctuation preserve/restore and line post-processing, kokoro-onnx's batching (`split_phonemes`, `pause_after`), its librosa trim, style rows and the ONNX model (CPU EP, ONNX Runtime 1.31) are in Rust. Reference and fixtures: `spikes/perf/kokoro_fixtures.py` (Kokoro is deterministic: two Python runs are identical). Voice bf_emma, speed 1.0, the same four lines, Raphael quit.

**Parity:** phonemes 47/47 identical (her stock lines plus punctuation, numbers, quotes, accents); audio bit-identical on all four lines (max diff 0).

| | Load | Per line (1.8 / 4.0 / 5.1 / 0.96 s of audio) | Private loaded / after 4 lines |
|---|---|---|---|
| Python (kokoro-onnx, 2 runs) | 3.23-3.32 s | 1.46-1.48 / 2.18 / 2.66 / 0.51 s | 394 / 632 MB |
| Rust (2 runs) | 2.42-2.50 s | 1.06-1.07 / 2.05-2.08 / 2.49-2.76 / 0.48-0.51 s | 395 / 629 MB |

**Result:** the same audio and memory; the model's inference dominates and runs in the same ONNX Runtime. The load is 0.8 s shorter and the first line 0.4 s shorter (Python's phonemizer and onnxruntime start-up). The later lines are within noise.

## Step 4d: speech to text in Rust, two engines against faster-whisper (2026-11-14)

**Test set:** `raphael-voice.exe make-stt-set` renders 20 typical commands (with "Raphael", "Saber", "status report") in two Kokoro voices (am_adam, bf_emma), with 0.5 s of silence either side, at 16 kHz: 40 clips, 244 words. **Scoring:** `spikes/perf/stt_compare.py score` (word error rate; case, punctuation, digits and US/UK spelling are not errors). Raphael quit; two runs each.

**Engines:**
- **faster-whisper**, as `voice/chibi_voice/stt.py` runs it: small.en int8_float16 on CUDA, beam 1, VAD, hotwords.
- **ONNX:** onnx-community/whisper-small.en fp16 (encoder, decoder, decoder-with-past; the merged decoder fails to load in ONNX Runtime 1.31) on ONNX Runtime 1.31 CUDA. Greedy decoding, no timestamps, the key/value cache kept on the GPU with I/O binding. "Lean": CUDA arena by request, no memory pattern, no CPU arena.
- **ct2rs:** CTranslate2 (`ct2rs` 0.11.1, built from source with CUDA 12.8 + cuDNN 9 by `voice-rs/build-ct2.cmd`, MSVC 14.44), with the same model files, int8_float16, prompt with hotwords, timestamps and suppression as faster-whisper's generate call. Features from a Rust port of faster-whisper's FeatureExtractor.
- Neither Rust path has the Silero VAD yet: the clips are clean, and VAD only trims their silence.

| | WER | Median / max per clip | Load (incl. first run) | Private memory |
|---|---|---|---|---|
| faster-whisper (Python) | 1.2% (3/244) | 190-201 / 232-238 ms | 4.2-5.5 s | 1.38-1.57 GB |
| ONNX Runtime, cache copied each step | 1.2% | 645-728 / 887-1016 ms | 5.8-6.3 s | 4.1-4.2 GB |
| ONNX Runtime, I/O binding | 1.2% | 168 / 240 ms | 5.1-5.4 s | 3.44-3.50 GB |
| ONNX Runtime, I/O binding, lean | 1.2% | 172 / 240-260 ms | 5.5 s | 2.98-2.99 GB |
| **ct2rs (CTranslate2), CUDA int8_float16** | **1.2%** | **181-186 / 233-261 ms** | **2.8-5.3 s** | **1.56 GB** |

All engines make the same three errors ("Raphael, pause" heard as "Raphael paused", "switch" as "switched" twice). Their transcripts differ from faster-whisper's only in punctuation and case: 32-33 of 40 are identical character for character.

**Chosen: ct2rs.** It matches faster-whisper's accuracy and memory, is 3-10% faster, and runs without Python. The ONNX path is 5-10% faster again but holds 1.4-1.9 GB more (the CUDA libraries and three sessions), and memory is half the goal.

**Build cost:**
- NVIDIA's CUDA 12.8 component zips (nvcc, cudart, CCCL, cuBLAS, cuRAND, nvtx, cuDNN 9.10; about 1.4 GB in `ChibiAgent\cuda-12.8`, nothing installed);
- MSVC v143 14.44 in Build Tools (nvcc 12.8's front end crashes on MSVC 14.51 / VS 2026 headers);
- VS's own CMake 4.2 and Ninja.

**Runtime:** `cublas64_12.dll`, `cublasLt64_12.dll` and `cudnn64_9.dll` (the voice venv's NVIDIA wheels have them).

## Step 4: the whole voice process in Rust against the Python one (2026-11-14)

`voice-rs/src/voice/`: `raphael-voice.exe` with no command is the voice process, started by the agent with `[processes] voice = "rust"`. It contains:
- link, player (cpal, the device's mix format), recorder, lip levels;
- the sentence queue with barge-in, the clip cache (same names and keys as the Python voice's);
- Kokoro in process, F5 in the TensorRT worker child (ended when idle, in gaming mode, for memory relief);
- Whisper on CTranslate2 with the Silero VAD (38/40 transcripts identical to faster-whisper's).

`voice-rs/tests/voice_smoke.py` drives either voice with a fake agent, throwaway AppData and Saber's [voice] settings (both on the same TensorRT F5 worker). Every message is checked against the Python protocol. The steps: speak, clip, cached reaction, stop, push-to-talk, voice switch, unload/load, quit. The Rust voice passes all of them. Two runs each, with the 38 clips rendered before the timed sentences:

| | Rust voice | Python voice |
|---|---|---|
| Connected to the agent | 0.24-0.25 s | 2.25-2.29 s |
| Live sentence: request to start of playback (3 sentences x 2 runs) | 514-662 ms (median ~560) | 495-614 ms (median ~536) |
| Voice process private memory, F5 and Whisper loaded | 1,307-1,308 MB | 1,287-1,318 MB |
| ... at the end (Kokoro loaded too) | 1,871-1,873 MB | 1,813-1,817 MB |
| F5 worker (same exe in both) | 3,407-3,420 MB | 3,405-3,477 MB |
| A sentence while F5 is still starting | spoken by Kokoro | dropped |

An earlier run timed its sentence while both voices were still rendering the 28 reaction clips (603-686 ms against 338-543 ms). That gap came from the timing, not the voices.

**Result:**
- Start-up is 2 s faster and no Python runs.
- Speech latency is equal within noise; the models do the work in both.
- Memory is equal after load and 55-60 MB (3%) higher at the end.
- The F5 worker and Whisper engine are the same.

**Found on the way:** commit 5800068 left two stray lines in `config.toml`. They were deployed: the Python voice could not start, and the Rust agent read the file as empty. Fixed in 1a254f8; a test now parses `config.toml`, and both Rust loaders log a parse error.

### Live, deployed, Rust voice (2026-11-15, 00:30 start, one session of 8 turns)

From Saber's `voice.log` and `agent.log`:
- **Start-up:** the voice was connected 0.8 s after the agent; Whisper loaded on CUDA in 4.5 s, F5's TensorRT worker in 15.2 s; all 38 clips rendered; no errors.

| | Python voice (earlier sessions) | Rust voice |
|---|---|---|
| Release to first audio, median | 2.08 s (last 30 turns), 2.01 s (452 turns) | 2.10 s (8 turns; 2.01 s without the first screenshot, a cold vision-model load at 10.7 s) |
| Transcript time, median | 310 ms (last 30), 360 ms (all) | 398 ms (217-483) |
| Whisper load | 5.3-6.5 s | 4.5 s |
| F5 load | 11.7-13.4 s (PyTorch in process) | 15.2 s (TensorRT worker; 9.8-10.1 s in the bench) |

- **Memory relief, during the session:** RAM 91-93%. Private memory: chat runner 8.1 GB, F5 worker 3.5 GB, Rust voice 1.3 GB, Godot 0.8 GB.
- **Turn speed** is unchanged; the models set it.
- **Transcript time** is higher in this small sample than the test set showed (ct2rs 181-186 ms against faster-whisper's 190-201 ms there). Worth watching over more sessions.

## Plan step 4 spike: llama-server's prompt cache against Ollama (2026-11-15)
- **Setup:** `raphael-agent.exe --bench-llm`, three tool turns ("Pause the music.", "What's the weather like today?", "Open Spotify.") built as the orchestrator builds them: system prompt for the picked tools, six history messages, the context line, the words, the schemas. A warm-up run, then 3 reported runs; both calls of each turn timed.
- **Servers:** Ollama 0.40.10 `/api/chat` as `llm.rs` sends it, and Ollama's own `llama-server.exe` on the same GGUF blob (CUDA backend, `-c 8192 -ngl 99 --jinja -np 1`, `cache_prompt`, same sampling). Qwen's template refuses a second system message, so the bench folds the context line into the user message for llama-server.
- **Correction to an old note:** Ollama does reuse the prompt prefix now. Call 2 evaluates ~1,690 tokens in ~107 ms, and call 1 is cached (~75 ms) when the previous turn's prompt shares its start.

| median, 9 calls | Ollama | llama-server |
|---|---|---|
| call 1 (picks the tool), total | 864 ms | 694 ms |
| call 1, prompt time | 385 ms | 123 ms (~1,600 tokens from cache) |
| call 2 (phrases the result), first token | 141 ms | 119 ms |
| call 2, total | 293 ms | 259 ms |
| whole tool turn (both calls) | 1,236 ms | 1,033 ms |

- **Tool choice:** identical on both (media, weather, open_app every run); replies read the same.
- **Where the difference comes from:** when the picked tool set changes between turns, Ollama re-evaluates the whole prompt (~390 ms) while llama-server keeps the ~1,600 shared tokens. Call 2 is already cached on both.
- **Verdict: no-go.** The bar was the second call ≥0.3 s faster; it is 20-35 ms faster. The whole turn gains ~0.2 s, which is below the bar and would cost a second server to supervise. The call-1 miss on Ollama is the part worth chasing inside Ollama (a prompt whose start doesn't change with the picked tools).

### Follow-up: does a stable prompt start make Ollama reuse call 1? (2026-11-15)
- **What the prompt looks like:** Qwen 3.5's template puts the tool schemas first, then the system prompt, so a change in the picked tools changes the prompt from its first tokens.
- **Test:** `BENCH_ALL_TOOLS=1` sends every tool on every turn, so ~4,200 tokens are byte-identical across turns and only the last user message differs.
- **Result:** Ollama still evaluates the whole prompt on every call 1 (392-425 ms, 9 of 9 calls); call 2 stays cached (~110 ms). For this hybrid model (linear-attention layers carry a running state), Ollama only resumes when the new prompt extends the previous one completely. llama-server keeps state checkpoints and resumed ~1,600 tokens in.
- **Verdict:** reordering the prompt gains nothing on Ollama. Getting call 1 cached there would need an append-only conversation (fixed tools, context lines and tool messages kept in history, replies stored exactly as generated), which conflicts with tool picking, offer stripping and history trimming. Not pursued; the ~0.2-0.3 s stays the price of Ollama.

## Plan step 5: quick replies for simple tools (2026-11-15)
- **Change:** when a step's only call is `media`, `set_volume`, `open_app`, `focus_window`, `arrange_window` or `close_window`, it really ran (not declined) and its result is a plain success, and the model wrote nothing before the call, the agent says "Confirmed." plus a line made from the tool's result and ends the turn. Anything else (a failure, "no window matches", a declined card, several calls, an urgent turn) keeps the second model call. `[tools] quick_replies`.
- **Bench:** `spikes/perf/bench_quick_reply.py`, "Open Calculator" through the release agent with a fake overlay and voice; the card is accepted at once and times count from the click. Warm-up plus 5 runs each.

| median after the click | second model call (`quick_replies = false`) | quick reply |
|---|---|---|
| her first line after the tool | 221 ms | 11 ms |
| final bubble | 290 ms | 10 ms |

- **Wording:** before, "Answer. Calculator is open." (the model used the wrong marker); now "Confirmed. Opened Calculator.", and "Confirmed." plays from its cached clip. Her first line ("Understood.", ~0.9 s) is unchanged: call 1 is the same.
- **Checks:** `cargo test --release` 92 passed (new `quick_lines_only_for_plain_successes`), `smoke.py` ALL PASS. `cases_live.py` not re-run: tool choice (call 1) is untouched.
- **Kept.**

## Plan step 3 item: Whisper's CPU copy only when Saber talks (2026-11-15)
- **Before:** an unload of Whisper (gaming mode, `unload{stt|all}`) freed the CUDA copy and loaded the CPU copy (int8) at once, held until the next load.
- **Change:** the unload frees the model; push-to-talk starts loading the CPU copy while Saber speaks, and a transcript waits for it (`Stt::ensure`).
- **CPU copy alone** (`raphael-voice.exe stt-ct2 --cpu`, test set, 2 runs): 397-398 MB private, loads in 2.0-2.3 s, ~3.0-3.3 s per test clip.
- **Voice smoke, same steps** (`voice-rs/tests/voice_smoke.py`, step 6b: unload stt, 1 s push-to-talk):

| | deployed voice (CPU copy at the unload) | new voice (CPU copy on push-to-talk) |
|---|---|---|
| voice process private after the unload | 1,889 MB | 1,430 MB |
| after the first push-to-talk | 1,889 MB | 1,808 MB |
| first transcript after the unload, from release | 37 ms | 5,200 ms (the CPU load took 5.5 s next to F5) |

- **Trade:** −459 MB while she's unloaded and Saber doesn't talk; the first push-to-talk after an unload waits for the load (~2-5 s more). Later ones don't. Saber decides.
- **Verdict: reverted** (Saber, 2026-11-15): the slower first transcript isn't worth the memory. The CPU copy loads at the unload again; smoke step 6b stays as a check that push-to-talk works after an unload.

## Plan step 6: the 3D renderer draws only a box around her (2026-11-15)
- **Found:** live, the Godot renderer held 804 MB private and 262 ms/s idle. Its window covers her whole monitor (2560×1438, by design: it sits under the overlay window), and the whole window was rendered at `render_scale = 2.0` with MSAA 2×, nearly all of it transparent.
- **Offscreen checks** (`--offscreen --max-fps=30`, Idle):

| window, quality | private |
|---|---|
| 520×1000, scale 1, no MSAA | 325 MB |
| 520×1000, scale 2, MSAA 2 | 390 MB |
| 2560×1437, scale 1, no MSAA | 384 MB |
| 2560×1437, scale 2, MSAA 2 (live settings) | 742 MB |

- **Change** (`overlay3d/main.gd`): the 3D scene renders into a SubViewport at render_scale/MSAA that covers only her bones' extent (every bone, spring tips too) plus the beanbag/futon meshes, padded by 0.3 of her height, in 64 px steps (grows at once, shrinks two steps late). The window's own viewport draws only that box (`disable_3d`), blended premultiplied. The full-window camera stays for the hull and gaze maths.
- **Result, same settings (2560×1437, scale 2, MSAA 2):**

| clip | before | after |
|---|---|---|
| Idle | 742 MB | 442-455 MB |
| Sit (beanbag) | 738 MB | 498 MB |
| Sleep (futon) | 743 MB | 532 MB |

- CPU unchanged within noise (190-225 ms/s at 30 fps; process 8.1-10.9 ms a frame against 8.6-9.9); the CPU is in the frame's scripts and springs, not the fill.
- **Look:** screenshots with alpha match. Her extents and pixel counts are identical for the three Sleep takes (forced with `--take`), and Sit; soft edges match (edge RGB 44.6/48.8/58.5 against 43.8/48.5/58.9) once the box blends premultiplied (mixed again they went dark: 27/30/36).
- **Live, deployed (2026-11-15):** Godot 550 MB private (804 MB before); Saber checked every pose: nothing clipped. Kept.

### Step 6, the rest: start-up and the overlay's memory (2026-11-15)
- **Start, live (11:41 start, logs):** agent ready 0.01 s → overlay connected 2.1 s after it was started → 3D renderer ready 4.0 s later (6.1 s in all; the 12.6 s of 2026-11-11 was the Python agent's start). Voice connected 1.2 s after the agent.
- **Godot's 4 s** (offscreen, `--seconds=0.5`, wall time, 2 runs each): 4.3-4.7 s with the Mixamo takes, 3.2-3.3 s with `--source=keyed`. The bake of every take at load is 1.0-1.4 s; the rest is the engine and the model.
- **Overlay memory (live 357 MB, 3D body):** no sprite pack is loaded in 3D mode (her puppet is the Godot model). A bare PySide6 app with one transparent QOpenGLWidget (deployed overlay venv, one OpenBLAS thread): imports 26 MB, the window shown 224 MB at 2560×1439 against 116 MB at 520×1000. So ~200 MB is the GL driver's for a full-monitor transparent window, and ~130 MB is the overlay's own.
- **Candidates:** a disk cache of the baked takes (−1.0-1.4 s at each start, invalidated by the take files and her skeleton); a smaller overlay window (~−100 MB, but its panels, bubbles and walking span the monitor: a redesign). Neither done yet.

### Step 6: the baked takes cached between starts (2026-11-15)
- **Change** (`overlay3d/raphael.gd`): after a bake, the takes go to `user://baked-takes-<md5>.bin` (`store_var`, 5.4 MB); the md5 covers `clip_sources.cfg`, each take file's size and time (and its `.import`), `mixamo.gd` itself and her skeleton (names, parents, rests), so any change bakes again; an older cache file is removed.
- **Offscreen, Sleep / "Sleeping Idle", `--seconds=0.5`, wall time:** first start bakes (1,159 ms, 4.85 s in all); the next three load the cache in 26-30 ms (3.32-3.39 s). Live, the bake was 1,137 ms.
- **Same pose:** baked against cached screenshots differ by 0.41-0.66 mean abs per channel, inside cached-to-cached run noise (0.64-0.83: springs and frame timing).
