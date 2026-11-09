# Architecture

How Raphael is put together: first the whole system, then each core component from the inside. Everything runs locally on Saber's Windows laptop (RTX 4060 Laptop 8 GB, Ryzen 7 7840HS, 16 GB RAM). Numbers are measured on it, dated 2026-11-08 unless noted ([performance report](https://github.com/Platinum-Saber/Chibi-Agent/blob/main/docs/perf-report-2026-11-08.md)). The full message tables and config keys are in `docs/architecture.md`.

**Contents**
- [High level](#high-level): processes, how they talk, a turn end to end, where Rust sits
- Low level: [Agent](#agent) · [Chat models](#chat-models-ollama) · [Overlay](#overlay) · [3D renderer](#3d-renderer-godot) · [Voice](#voice) · [Shared](#shared) · [Native modules](#native-rust-modules)

---

## High level

### Processes
```mermaid
graph LR
  user(["Saber: hotkey, mouse, voice"])
  subgraph app["Raphael"]
    agent["agent: raphael-agent.exe (Rust)<br/>orchestrator, tools, memory,<br/>watchers, WS hub, supervisor"]
    overlay["overlay<br/>PySide6 window per monitor<br/>brain, physics, 2D body, panels"]
    godot["3D renderer<br/>Godot 4.7 + Rust GDExtension"]
    voice["voice<br/>Whisper STT, F5 / Kokoro TTS,<br/>player, lip-sync"]
  end
  ollama["Ollama<br/>qwen3.5-text:4b (everyday)<br/>qwen3.5:4b (images)<br/>nomic-embed-text (CPU)"]
  user --> agent
  user --> overlay
  agent <-- "WebSocket /overlay" --> overlay
  agent <-- "WebSocket /voice" --> voice
  agent -- "HTTP /api/chat, /api/embed" --> ollama
  voice -- "lip RMS 60 Hz (via the hub)" --> overlay
  overlay <-- "TCP: frame per tick / hull back" --> godot
```

| Process | Job | Runtime | Memory (private) | Idle CPU |
|---|---|---|---|---|
| **agent** | The brain: turns, tools and their confirmations, memory, mail and notification watchers, briefings, the WebSocket hub, starting and restarting the others | Rust (`raphael-agent.exe`, tokio) since 2026-11-09; the Python agent (3.12, asyncio) is the fallback | ~8 MB (Python: ~45 MB) | ~0.9 ms/s live (Python: ~1 ms/s) |
| **overlay** | Her body on the desktop: a transparent click-through window per monitor, brain, physics, the 2D body, speech panel, HUD, pose wheel, tray, Customize | Python 3.12, PySide6, live2d-py | ~340–400 MB | ~71 ms/s |
| **3D renderer** | Draws the 3D body in its own window under the overlay's | Godot 4.7.2 (GL Compatibility), GDScript, Rust GDExtension `chibi_godot` | ~370 MB | ~256 ms/s at 30 fps |
| **voice** | Listens while the hotkey is held, speaks her replies, sends lip-sync levels | Python 3.12, faster-whisper (CTranslate2), F5-TTS (torch CUDA) or Kokoro (onnxruntime) | ~3.9 GB with F5 loaded | ~23 ms/s |
| **Ollama** | Hosts the chat and embedding models; unloads them when idle | Ollama 0.40 (llama.cpp runners) | text model: 5.2 GB reserved (≈1.1 GB resident, the rest backs 3.1 GB of VRAM) | ~5 ms/s |

Idle CPU is milliseconds of CPU per second, so 1,000 is one full core. All of Raphael at idle is about 360 ms/s (it was about 1,020 before 2026-11-08). Starting order: `Raphael.exe` (or `chibi.py`) starts the agent (the Rust one by default), and the agent's supervisor starts Ollama (if it's not running), the overlay and the voice, restarting any that exits (1 s backoff doubling to 30 s). The overlay starts the 3D renderer when an outfit needs it.

### How they talk
- **WebSocket hub** (`agent/chibi_agent/server.py`): the agent listens on `127.0.0.1:<random port>` and writes the port and a random token to `%LOCALAPPDATA%\ChibiAgent\run.json`. The overlay and voice connect as `overlay` and `voice` and send the token in their first message (`Hello`); anything else is closed.
- **Messages:** JSON envelopes `{"t": type, "id", "ts", ...}`, one pydantic model per type in `shared/chibi_shared/protocol.py`. Groups:
  - agent → overlay: mood, form, outfit, bubble (her streamed words), HUD, confirm cards, state for the tray;
  - overlay → agent: confirm results, pokes and body events, typed text, file drops, fullscreen changes, tray commands, the voice picked in Customize;
  - agent ↔ voice: push-to-talk, transcripts, sentences to speak, speech state, stop, load/unload;
  - voice → overlay: `lip` levels at 60 Hz, relayed by the hub without fan-out.
- **3D link:** local TCP between the overlay and Godot, one JSON line per tick each way (her frame out, the hit-test hull back).
- **Ollama:** HTTP, streamed `/api/chat` with tools and images; `/api/embed` for memory and tool choice.

### A spoken turn, end to end
```mermaid
sequenceDiagram
  participant S as Saber
  participant A as agent
  participant V as voice
  participant L as Ollama
  participant O as overlay
  S->>A: holds the hotkey (Alt+1)
  A->>V: ptt down (start recording)
  A->>L: warm the chat model (loads while Saber speaks)
  A->>O: mood listening
  S->>A: releases the hotkey
  A->>V: ptt up
  V->>A: transcript (~0.3 s)
  A->>O: mood thinking
  A->>L: embed the text once (tool choice + memory recall)
  A->>L: /api/chat stream: persona + recalled memory + history + chosen tools
  L-->>A: tokens / tool calls
  alt tool call
    A->>O: serious form, HUD step
    opt it changes something
      A->>O: confirm card
      O->>A: yes / no
    end
    A->>A: run the tool, add its result
    A->>L: continue (a screenshot switches to the vision model)
  end
  A->>O: bubble (streamed text)
  A->>V: speak sentence 1 as soon as it ends
  V->>O: lip levels while it plays
  A->>V: sentences 2..n (rendered while the previous one plays)
  V->>A: speech ended
  A->>O: mood idle
```

Measured from releasing the hotkey to her first sound: 1.8–2.5 s with the chat model loaded, 5.86 s when it has to load first (it was 11.35 s before it loaded during the speech).

### Where Rust sits
- **The agent is a Rust program** (`raphael-agent.exe`), with the Python agent kept as a fallback. Its own memory went from about 43 MB to 4 MB and its startup from 2.6 s to 0.25 s ([Python agent vs Rust agent](#python-agent-vs-rust-agent)).
- **Elsewhere Rust replaces specific hot loops,** each with the original code kept as a fallback: without the Rust module, Raphael behaves the same, only slower.
- **The big memory is untouched:** model weights and the CUDA runtime (the voice, Ollama) are the same size whatever language drives them ([Native modules](#native-rust-modules)).

---

## Agent
Since 2026-11-09 the agent is a Rust program, `raphael-agent.exe` (`agent-rs/`, one tokio runtime). The Python agent (`agent/chibi_agent/`, asyncio) does the same work and stays as the fallback: `[processes] agent = "python"` in config.toml runs it, and so does an install without the exe. The two share the protocol, `memory.db`, config.toml and the Google sign-ins, so you can switch back and forth. Anything slow runs off the main loop (tokio's blocking pool in Rust, threads in Python), because a blocked loop delays every message and every turn.

```mermaid
graph TB
  hub["hub.rs<br/>WebSocket hub"]
  orch["orch.rs<br/>one turn at a time"]
  picker["tools/select.rs<br/>tool families by similarity"]
  mem["memory.rs, mining.rs<br/>SQLite + sqlite-vec"]
  gate["tools/ registry<br/>+ confirmation gate"]
  llm["llm.rs<br/>Ollama client"]
  watch["mailwatch.rs, notify.rs,<br/>briefing.rs, reminders"]
  relief["memrelief.rs<br/>memory relief"]
  vram["vram.rs<br/>gaming mode"]
  sup["supervisor.rs"]
  hub --> orch
  orch --> picker
  orch --> mem
  orch --> gate
  orch --> llm
  watch --> orch
  relief --> llm
  vram --> llm
  sup -.starts.-> hub
```

| Rust module (`agent-rs/src/`) | Python counterpart (`agent/chibi_agent/`) | Job |
|---|---|---|
| `main.rs` | `main.py` | Wires everything up: config, the single-instance lock, hub, supervisor, Ollama client, memory, watchers; warms the chat model at start; checks Ollama can see her models; at quit mines the last conversation and unloads the models; the tray's restart |
| `hub.rs` | `server.py` | The WebSocket hub: token handshake, one connection per role, routes messages; relays `lip` straight to the overlay |
| `supervisor.rs` | `supervisor.py` | Starts and restarts Ollama, the overlay and the voice (a job object, so they never outlive her) |
| `orch.rs` | `orchestrator.py`, `persona.py`, `control.py` | The turn loop: inputs (transcript, typed text, scheduler events) → prompt → stream → sentences to the voice, text to the bubble; up to 5 tool steps; barge-in; the status report composed in code; guards against claimed actions, made-up lookups and screen descriptions without a screenshot; offers dropped; every tray command and the State the tray shows |
| `llm.rs` | `llm.py` | Ollama client: streaming chat with tools and images, JSON answers for background jobs, the text/vision model switch, warm and unload |
| `tools/` | `tools/` | All 41 tools (system, apps, files, recycle bin, network, memory, shell, media, clipboard, web and lookups, screen, calendar, Gmail) with the same names, schemas and summaries (a test checks them against the Python registry). Every tool that changes something goes through the **gate** (a card or a spoken yes/no; a timeout counts as no), and every call goes to `audit.jsonl` |
| `tools/select.rs` | `tools/select.py` | Sends only the most relevant tool *families* (plus a core set and recently used ones); the turn's text is embedded once and also feeds memory recall |
| `memory.rs`, `mining.rs` | `memory/` | `memory.db` (SQLite + sqlite-vec): facts, conversation summaries, messages, reminders, mail and notification labels. Recall puts the top 5 facts and 2 summaries into the prompt; a quiet conversation is mined for new facts every minute |
| `mailwatch.rs`, `notify.rs`, `briefing.rs`, `mail_labels.rs` | `mailwatch.py`, `notifywatch.py`, `briefing.py`, `mail_labels.py` | Poll Gmail (5 min) and Windows notifications (60 s), label each item (rules, then the model), announce urgent mail, compose the status report and the morning briefing ("Notice. … End of report.") |
| `google.rs` | `google_auth.py`, `tools/_google.py` | Google sign-in in the browser; refresh tokens in Credential Manager in keyring's format, so both agents share them |
| `vram.rs` | `vram.py` | Gaming mode: a fullscreen app (or the tray) unloads the chat models and the voice; push-to-talk reloads what a turn needs if NVML shows room |
| `memrelief.rs`, `procs.rs` | `memrelief.py` | Memory relief: when RAM stays ≥ 90 %, frees her own idle models first, then trims idle apps, then offers to close the largest idle app (through the gate, never a kill) |
| `hotkey.rs` | `hotkey.py` | The global hold-to-talk hook (a low-level keyboard hook, Alt+1) |
| `reactions.rs` | `reactions.py` | Short cached voice lines for pokes, lifts, drops and idle moments |

**Speed notes**
- The Rust agent answers on the hub 0.25 s after it starts (the Python agent: 2.6 s), holds 4 MB of private memory (43 MB) and quits in 6.5 s (14.8 s); see [Python agent vs Rust agent](#python-agent-vs-rust-agent).
- `memory.db` is in WAL mode with `synchronous=NORMAL`: a write takes ~1.3 ms instead of 6.0 ms, and a turn makes 2–3.
- In the Python agent, tool-family scoring and memory relief's process listing run in the Rust module `chibi_native` (0.056 ms instead of 2.76 ms a turn; ~30 ms instead of psutil's ~1.7 s).

## Chat models (Ollama)

```mermaid
graph LR
  turn["a turn"] --> pick{"an image in<br/>the messages?"}
  pick -- no --> text["qwen3.5-text:4b<br/>3.1 GB VRAM, 5.4 s cold load"]
  pick -- "yes (screen reading)" --> vision["qwen3.5:4b<br/>4.0 GB VRAM, ~7 s cold load"]
  vision -- "stays for its keep-alive,<br/>then back to text" --> text
  ptt["push-to-talk down"] -. warm .-> text
  relief["memory relief / gaming mode"] -. unload both .-> text
```

- **Two models, one set of weights:** `qwen3.5:4b` (Q4_K_M, 8k context) carries a vision projector that costs ~870 MB of VRAM and part of every load, but only screen reading uses it. Setup builds `qwen3.5-text:4b` from the same weights file with the same chat template and tool parser, minus the projector.
- **Routing (`llm.py`):** a request whose messages carry an image goes to the vision model. The text model is unloaded first, so the two never share the 8 GB of VRAM. The vision model then answers every turn until its keep-alive (120 s) runs out, so a screen question and its follow-ups load once. If the text model is missing, the vision model answers everything (the old setup).
- **Loading:** at startup, on push-to-talk down (so the 5.4 s load overlaps Saber's speech) and in gaming mode through the VRAM manager. Unloaded after 120 s idle (keep-alive), or after 60 s idle by memory relief when RAM is high.
- **Memory:** the runner's "private" RAM is mostly Windows backing its GPU memory; ~1.1 GB is actually resident.
- **Embeddings:** `nomic-embed-text` on the CPU (~35 ms a query), kept alive 30 min, so it never competes with the voice for VRAM.

## Overlay
`overlay/chibi_overlay/`, a Qt application. Everything runs on the UI thread, once per frame, in the primary window.

```mermaid
graph TB
  link["link.py<br/>WebSocket to the agent"]
  stage["stage.py: Stage.tick<br/>brain, physics, form, transform,<br/>lip, gaze, panels state"]
  win["window.py: MonitorWindow<br/>one per monitor, frame pacing,<br/>click-through, hit tests"]
  pup["puppet.py: Puppet"]
  sprites["sprites.py<br/>2D sprite pack"]
  l2d["live2d-py<br/>Live2D rigs"]
  g3d["godot3d.py: GodotModel<br/>3D renderer link"]
  hud["hud.py, core_fx.py, wheel.py<br/>speech panel, HUD, core, pose wheel"]
  tray["tray.py, customize.py"]
  link <--> stage
  win --> stage
  win --> pup
  pup --> sprites
  pup --> l2d
  pup --> g3d
  win --> hud
  tray --> stage
```

| Module | Job |
|---|---|
| `main.py` | Starts Qt, the windows (one per monitor), the tray, the link; switches to 30 fps on battery |
| `stage.py` | The state of her: `Stage.tick` runs the brain, physics, walking home, cursor reactions, form and outfit transforms, lip-sync smoothing and the thinking core; `Stage.calm` says when nothing on screen moves |
| `body/brain.py`, `physics.py`, `motion.py`, `music.py` | Moods and idle moments; gravity, bounces and floors (taskbar top, title bars); mood → clip; the dance style for what's playing |
| `window.py` | `MonitorWindow`: a frameless, transparent, always-on-top, never-focused GL window per monitor. Frame pacing, click-through toggling, hit tests, drawing the puppet and panels |
| `puppet.py` | One API (the live2d-py calls) over every rig kind: Live2D models, the sprite pack, the code-drawn rig and the Godot body |
| `sprites.py` | Saber's casual-coat art as a sprite pack: poses, expressions, the 8-frame walk built on a thread, gaze drawings |
| `godot3d.py` | Starts the renderer, owns its window, streams one frame per tick and reads back the hull |
| `hud.py`, `core_fx.py`, `wheel.py` | The liquid-glass speech panel and task HUD, the geodesic core above her head, the right-click pose wheel |
| `tray.py`, `customize.py`, `character.py` | The tray menu and the Customize window (look, behaviour, sequences, voice), saved to `character.toml` |
| `env.py`, `audio_sessions.py`, `win32.py` | Floors, fullscreen and media watching (GSMTC, or a player's sound), power state, Win32 helpers |

**Frame pacing** (2026-11-08; idle overlay CPU 296 → 71 ms/s):
- **Calm → 30 fps.** `Stage.calm` is true when she's idle, asleep or in an idle moment, and nothing moves: not walking, falling, carried, transforming, talking or thinking, no pose wheel or particles. The windows then draw at 30 fps; anything else is back to every vsync on the next frame.
- **Blank frames don't repaint.** With the 3D body (Godot draws her) and no bubble, panel, core, wheel or transform, the overlay's full-monitor window is cleared. Repainting it was most of the overlay's CPU, inside Qt, so those frames only tick (stage, Godot frame, hit test) on a precise timer, and painting resumes the moment something shows.
- **Fast moves stay on vsync.** While she's carried, turned, thrown or falling, frames follow the screen's refresh; a 16 ms timer beat against the 16.7 ms refresh made carrying her jitter.
- **Click-through:** a 16 ms timer checks whether the cursor is on her (the 3D hull, or the alpha of her pixels for 2D) or on a panel, and flips `WS_EX_TRANSPARENT` only when that changes.

Details of the bodies and what she does: [2D avatar](2d-avatar.md), [3D avatar](3d-avatar.md), [Forms, bodies and outfits](forms-and-bodies.md), [Interactions](interactions.md).

## 3D renderer (Godot)
`overlay3d/`, a Godot 4.7.2 project the overlay starts with `--renderer=PORT --token=T`.

```mermaid
graph LR
  frame["frame from the overlay<br/>feet, height, velocity, clip,<br/>expression, params, gaze, yaw, fps"]
  main["main.gd<br/>link, placement, frame rate, hull"]
  body["raphael.gd<br/>clip crossfade + layers"]
  mix["mixamo.gd<br/>baked Mixamo takes"]
  coat["coat_clearance.gd<br/>hands out of the coat"]
  rust["CoatQuery<br/>(Rust GDExtension)"]
  springs["VRM spring bones<br/>hair, scarf"]
  hull["hull back to the overlay"]
  frame --> main --> body
  mix --> body
  body --> coat
  coat -. "query" .-> rust
  coat --> springs
  main --> hull
```

| Part | Job |
|---|---|
| `main.gd` | The TCP link (token first), placing her from each frame (carried on at the frame's velocity between frames), the frame rate, the hit-test hull, measuring switches for benchmarks |
| `raphael.gd` | Plays clip slots: Mixamo takes (or keyed clips from `clips.gd`) crossfaded over 0.25 s, with breath, gaze, the overlay's params and an expression mixer on top |
| `mixamo.gd` | Retargets the Mixamo FBX takes onto her skeleton at start (~1 s for all) |
| `coat_clearance.gd` | Fits three convex coat volumes once, then each frame checks ~25 probes per arm and bends the arm out of the coat with two-bone IK |
| `props.gd` | Her props, shown only while used: the headset (spoken conversation, music), the beanbag she sits on, the futon she sleeps under |
| `overlay3d/native` | The Rust extension (`chibi_godot.dll` in `overlay3d/bin/`, built by deploy) |

**Frame rate:** each frame from the overlay carries `fps`: 30 while she's calm, 60 otherwise, and a hidden renderer gets 5. Godot's CPU follows its frame rate almost exactly (off-screen: ~500 ms/s at 60 fps, ~250 at 30); live idle went 686 → 256 ms/s.

**Per-frame cost at 30 fps** (off-screen bench): coat clearance 2.6–2.9 ms in the original GDScript → 1.3–1.6 ms after packing its data → **0.30 ms** with the query in Rust (identical results); posing 0.3–0.4 ms; hull 0.5 ms; props 0.2 ms. Spring bones are within the noise at 30 fps. More: [3D avatar](3d-avatar.md).

## Voice
`voice/chibi_voice/`, an asyncio process with worker threads for STT and TTS.

```mermaid
graph LR
  ptt["ptt down / up"] --> rec["stt.py: Recorder<br/>16 kHz while held"]
  rec --> whisper["faster-whisper small.en<br/>CUDA int8_float16, ~0.3 s"]
  whisper --> tr["transcript → agent"]
  speak["speak (one sentence)"] --> q["speech.py<br/>sentence queue"]
  q --> tts["tts.py<br/>F5 (her voice) or Kokoro"]
  clips["clips.py<br/>cached fixed lines"] --> q
  tts --> player["player.py<br/>sounddevice output"]
  player --> lip["lipsync.py<br/>RMS per 1/60 s → overlay"]
```

| Module | Job |
|---|---|
| `__init__.py`, `env.py` | Set up before the libraries load: OpenBLAS to one thread, Hugging Face offline once models are cached, Whisper's CUDA DLLs without torch, F5 imported without its unused training and transcription code |
| `stt.py` | Push-to-talk capture and faster-whisper transcription (with a silence filter) |
| `tts.py` | F5-TTS (her cloned voice, NFE 8, speed 0.90, personal use only) or Kokoro (54 preset voices on the CPU); number clean-up so "3.5" isn't read as a full stop |
| `speech.py` | The sentence queue: the next sentence renders while the current one plays; barge-in clears it |
| `clips.py` | Fixed lines ("Answer.", "Notice.") rendered once per voice and cached as WAVs |
| `player.py`, `lipsync.py` | Playback and the mouth levels sent to the overlay at 60 Hz |

**Memory and speed notes:**
- **Memory:** about 6.2 GB private before 2026-11-08 and about 3.9 GB after four replies now. OpenBLAS had committed a 32 MB buffer per CPU thread (×16) in numpy and again in scipy. What's left is torch + CUDA (~1.4 GB), F5 (~1.4 GB) and the CUDA kernels its first sentence loads.
- **F5 load:** 37.8 s → 22.2 s once it stopped importing transformers (15.6 s, 195 MB) and its training stack. The voice is ready 32 s after connecting, down from 48 s.
- **F5 speed:** 33 % faster per sentence (0.81–0.96 s instead of 1.24–1.43 s) with torch's cuDNN off. Whisper keeps its own cuDNN.
- **Memory relief:** can drop F5 when RAM is ≥ 95 %. It reloads by itself for the next sentence, and Kokoro covers in the meantime.

## Shared
`shared/chibi_shared/`, imported by the agent, overlay and voice.

| Module | Job |
|---|---|
| `protocol.py` | Every message as a pydantic model with a `t` discriminator; `encode` / `decode`; the protocol version checked at the handshake |
| `wsclient.py` | The overlay's and voice's WebSocket client: connect with the token, reconnect, dispatch |
| `config.py` | Loads `config.toml` (the shipped defaults) merged with `%APPDATA%\ChibiAgent\config.toml` (Saber's machine), expanding `%VARS%`, `~` and app-relative paths |
| `paths.py` | Where data, logs, clips and caches live |
| `reactions.py` | The voice reaction lines shared by the agent and the voice's clip cache |

## Native (Rust) modules
Two Rust libraries, both optional at runtime.

```mermaid
graph LR
  subgraph py["Python processes"]
    agentpy["agent"]
  end
  subgraph gd["Godot"]
    coatgd["coat_clearance.gd"]
  end
  cn["chibi_native<br/>PyO3 wheel (native/)"]
  cg["chibi_godot<br/>GDExtension (overlay3d/native/)"]
  agentpy -- "snapshot(), CosineIndex" --> cn
  coatgd -- "CoatQuery.request()" --> cg
```

| Function | Replaces | Before → after | Fallback | Check |
|---|---|---|---|---|
| `chibi_native.snapshot()` | psutil's process listing in memory relief | 1.7–1.9 s CPU → 25–35 ms | psutil | `agent/tests/test_native_snapshot.py`: same results for Saber's processes |
| `chibi_native.CosineIndex` | Python cosine over 14 tool families × 768 dims | 2.76 → 0.056 ms a turn | unit vectors in Python | `agent/tests/test_native_cosine.py` |
| `chibi_native.levels()` | numpy lip-sync levels | 0.61 → 0.16 ms per 4 s of audio | numpy (used: the saving isn't worth a native dependency in the voice) | identical results |
| `CoatQuery` (chibi_godot) | coat clearance's GDScript query | 1.3–1.6 → 0.30 ms per frame | GDScript | `main.gd --coat-parity`: max difference 0.000000 m |

- **Build:** `packaging\deploy.ps1` builds both with cargo (`~/.cargo/bin`): the wheel goes into the agent's venv after setup (setup's `uv sync` would remove it), the DLL and its `.gdextension` into `overlay3d/bin/` before Godot's import registers it. Without cargo, deploy skips them and the fallbacks run.
- **Not ported, and why:**
  - **The notification listing:** 2.2 s, but only 0.14 s of it is CPU; the rest is waiting on Windows.
  - **The hotkey hook:** no measurable CPU.
  - **The lip relay:** 0.8 ms per second of speech.
  - **The overlay's frame loop:** its cost was inside Qt, so drawing less often was the fix.

### The Rust agent (`agent-rs/`)
A third Rust piece is a whole process: `raphael-agent.exe` replaces the Python agent ([Agent](#agent)). It speaks the same protocol to the same overlay and voice, uses the same `memory.db`, and shares the Google sign-ins. Since 2026-11-09 it does everything the Python agent does and is the default; `[processes] agent = "python"` in your config.toml brings back the Python agent.

#### Python agent vs Rust agent
Measured side by side on 2026-11-09 by `spikes/perf/compare_agents.py`:
- **Setup:** the same machine, model and settings, a throwaway profile each, a fake overlay and voice on the hub, and memory relief off.
- **What's counted:** each agent's whole process tree, not Ollama.
- **Runs:** two. The first run's figure is in brackets where it differed.

| | Python agent | Rust agent | Change |
|---|---|---|---|
| Start → the hub answers | 2.60 s (3.67) | 0.25 s (0.67) | ~10× sooner |
| Private memory, idle | 43.0 MB | 4.1 MB | −91 % |
| Working set, idle | 72.1 MB | 16.1 MB | −78 % |
| Private memory after 9 turns | 44.7 MB | 13.0 MB | −71 % |
| Processes / threads / handles | 3 / 10 / 454 | 1 / 19 / 198 | |
| Idle CPU (no overlay or voice) | 0.09 ms/s | 0.09 ms/s | both negligible |
| Question: first spoken sentence (median of 5) | 1.68 s (1.16) | 1.06 s (1.10) | 0.06–0.62 s sooner |
| Tool turn: first spoken sentence (median of 3) | 1.92 s (1.33) | 1.31 s (1.33) | 0–0.61 s sooner |
| Quit (mines the conversation, unloads the models) | 14.8 s (13.2) | 6.5 s (5.8) | ~2× sooner |
| On disk | 73 MB venv, 4,384 files | one 9.0 MB exe | |

- **Clear wins:** memory, startup and quitting. That's the agent's own work.
- **Turn times:** in both runs the Rust agent was as fast or faster, but most of a turn is the model's (the same Ollama for both), so turn times swing from run to run.
- **Live, deployed, with the overlay, voice, Google and both watchers:** the Rust agent idles at 0.91 ms/s, 7.7 MB private and 31 MB working set.
- **Self-contained:** sqlite-vec and the C runtime are compiled into the exe, so it needs no DLL from the Python agent's venv (that venv stays for the fallback).
