# Performance report: voice memory, F5, and a Rust experiment (2026-11-08)

**Question:** Discord is rewriting its Electron desktop app in Rust (an early Windows build uses about 290 MB of RAM against up to 4 GB). Would Rust or Go make Raphael faster or lighter?

**Machine:** as in `perf-report-2026-10-27.md` (RTX 4060 Laptop 8 GB, Ryzen 7 7840HS, 16 GB RAM, Windows 11). Branch `perf/f5-rust`, one commit per step.

## Summary
- **Where her memory goes:** model weights and the CUDA runtime, not Python. Discord's Rust saving comes from dropping Chromium; Raphael has no Chromium to drop. Her Python code itself (the agent) uses about 50 MB.
- **The biggest wins came from configuration, not a new language:** the voice process went from about 6.2 GB to about 3.9 GB private, starts 16 s sooner and speaks each sentence about 33 % faster.
- **Rust helps where Python does heavy CPU work in a loop:** the process snapshot in memory relief went from 1.7 s of CPU to 25–35 ms (×50). It doesn't save memory (psutil costs about 5 MB).
- **Speed round (the goal is now speed as well as RAM):** her idle CPU went from about 1,020 to about 360 ms per second (one core → a third of one), measured live in 3D mode.
- **The Rust agent (2026-11-09, now the default):** the same features in a 9 MB exe instead of a 73 MB Python environment. It starts answering in 0.25 s instead of 2.6 s, holds 4 MB of private memory instead of 43 MB, and quits in 6.5 s instead of 14.8 s. Her first spoken sentence came 0.0–0.6 s sooner, but most of that time is the model's ([the comparison below](#python-agent-vs-rust-agent-2026-11-09)).

## Speed round: idle CPU, live (ms of CPU per second, 60 s samples, 3D body)
| Process | Before | After | What did it |
|---|---|---|---|
| Godot renderer | 686 | **256** | 30 fps while she's calm (`Stage.calm`, sent in each frame; 5 fps hidden); coat clearance packed-array GDScript, then its query in Rust |
| Overlay | 296 | **71** | 30 fps while calm; no repaint while its full-monitor window would be blank (3D body, no bubble/panel/FX/wheel), vsync again while she's carried, turned, thrown or falling |
| Voice | 31 | 23 | — (its 28 % early sample was startup clip rendering) |
| Agent | 7 | 3 | — |

- **Profile first** (`py-spy`, `spikes/perf/cpu_sample.ps1`, `spikes/perf/bench_godot_cpu.ps1`): the overlay's time was 90 % inside Qt's own loop (repainting the layered window), not Python, so no Rust port could help it; drawing less did. Godot's CPU follows its frame rate almost linearly (off-screen: 502 ms/s at 60 fps, 253 at 30).
- **Godot frame, per part** (bench, 30 fps): coat clearance 2.6–2.9 ms of GDScript a frame → 1.3–1.6 (packed arrays, no dictionary per query, no debug Area3D moves) → **0.30 ms** in Rust (`overlay3d/native`, godot-rust 0.5 GDExtension `CoatQuery`, identical results by `--coat-parity`). Posing 0.3–0.4 ms, hull 0.5, props 0.2. Spring bones: within the noise at 30 fps.
- **Per turn (agent event loop):** tool-family scoring 2.76 → 0.056 ms (`chibi_native.CosineIndex`); memory writes 6.0 → 1.3 ms each (SQLite WAL, `synchronous=NORMAL`), 2–3 per turn.
- **Measured and left alone:** the Windows notification listing (2.2 s, but 0.14 s of CPU: the rest is Windows' service), the pynput hotkey (no measurable CPU), the voice→overlay lip relay (0.8 ms per second of speech), lip-sync levels (0.45 ms a sentence).
- Saber checked by eye: idle, walking, talking and bubbles fine; carrying her was jittery with timer-paced frames and is vsync-paced again.

## Chat model
| | `qwen3.5:4b` (text + vision) | `qwen3.5-text:4b` (no projector) |
|---|---|---|
| Cold load | 6.6–7.9 s | 5.4–5.5 s |
| VRAM | 3,966 MB | 3,096 MB |
| Runner's reserved RAM | 6.2 GB | 5.2 GB |

- The runner's "private" RAM is mostly Windows' backing for its GPU memory: about 1.1 GB is resident. The 4.4 GB of 64 MB blocks follow the VRAM it holds.
- The vision projector loads on every load (+870 MB VRAM, plus a 1472×1472 dummy-image warm-up), but only screen reading uses it. Everyday turns now use the text-only model; an image switches to the vision model, unloading the text one (`llm.py`).
- The model now loads on push-to-talk down. Live: first word after an unload 11.35 s → **5.86 s**; warm turns 1.8–2.5 s. Tool choice: `test_cases_live.py` passes on the text model.
- `spikes/perf/bench_chat_load.ps1`: cold load, eval and the runner's RAM/VRAM.

## Voice process (F5 + Whisper)
| Change | Effect | Commit |
|---|---|---|
| `OPENBLAS_NUM_THREADS=1` (voice and overlay) | numpy's OpenBLAS committed a 32 MB buffer per logical CPU (16): −1.1 GB voice (scipy's copy too), −0.56 GB overlay | `582bbf9` |
| F5 imported without its training and transcription stacks (`env.import_f5_api`) | F5 load 37.8 → 22.2 s (transformers alone was 15.6 s and 195 MB); −125 MB; renders bit-identical | `b81fda8` |
| F5 without torch's cuDNN (`tts.F5_CUDNN`) | 1.24–1.43 → 0.81–0.96 s per sentence, −125 MB; renders differ slightly (max 0.03) | `639f477` |
| Build F5 on the GPU | dropped: −365 MB right after loading, nothing once she has spoken (later sentences reuse the freed RAM) | — |

Live (deployed): voice connected → F5 ready 48 s → 32 s; voice process 6,237 MB (before the OpenBLAS fix) → 3,863 MB after four replies.

What's left in the voice process (~3.4 GB in the bench): torch + CUDA ≈ 1.4 GB before F5 loads, F5 ≈ 1.4 GB, CUDA kernels loaded by its first sentence ≈ 1 GB (falling back after). The CUDA runtime is the same from any language.

## Rust experiment (`native/`, PyO3 + maturin, Python package `chibi_native`)
| Hot path | Python | Rust | Results | Wired in |
|---|---|---|---|---|
| Lip-sync levels (`lipsync.levels`), 4 s of audio | 0.61 ms | 0.16 ms | identical | no: 0.45 ms a sentence isn't worth a native dependency in the voice |
| Process snapshot (`memrelief.snapshot`), ~320 processes | 1.7–1.9 s CPU | 25–35 ms | identical for Saber's processes¹ | yes, with psutil as fallback |

¹ Processes of other users and SYSTEM lack exe path/memory (memory relief skips them anyway), and three Claude-app processes lack a command line (memory relief recognises the Claude app by name and exe path).

The snapshot runs on the agent's event loop, up to three times per relief pass, so psutil froze her agent for about 1.9 s each time (relief ran at 16:41 today with RAM at 92 %).

`packaging/deploy.ps1` builds the wheel (needs `~/.cargo/bin`) and installs it into the agent venv after setup; without cargo the agent keeps psutil. The release installer doesn't include it.

## Tools
- `spikes/perf/bench_f5.py <label> <config.toml> <out_dir>` (deployed voice venv): F5 load memory, VRAM peak, real-time factor and seeded renders through `Tts`. `BENCH_CUDNN=1|bench` re-enables cuDNN / its autotuner. Renders go to `ChibiAgent\voice\bench` (never git).
- `agent/tests/test_native_snapshot.py`: the Rust snapshot against psutil on this PC, and the fallback.

## Next, if wanted
- The chat model (`llama-server`, 6.6 GB private) is now the largest user; the 11 s first reply after it unloads is its cold load.
- A larger Rust piece (the agent or the overlay) would save CPU and some tens of MB, not gigabytes: the models stay the same size.

## Rust everywhere: phase A (branch `rust/everything`)
Saber asked to move as much Python as possible to Rust and measure it, even for small gains. Rule: a port stays only if it's faster; each has a Python fallback and a parity test (`agent/tests/test_native_*.py`, `overlay/tests/test_native_sprites.py`, `voice/tests/test_native_lipsync.py`). Per-call numbers: `spikes/perf/bench_rust_modules.py`.

| Port | Python | Rust | Kept? |
|---|---|---|---|
| `schedulers.parse_when` (dateparser) | 1.9–2.4 ms a phrase; `import dateparser` 679 ms at startup | 4 µs; dateparser imported only for phrases Rust doesn't know | **yes**: agent import 1.43 → 1.03 s. Also fixes dateparser's year-end bug (a time said on 31 Dec that rolls to tomorrow became 1 Dec of next year) |
| `memrelief.ws_mb` (psutil) | 10.5 ms | 1.9 µs | **yes** |
| `memrelief.ram_percent` | 56 µs | 3 µs | **yes** |
| `memrelief.window_pids` | 330 µs | 118 µs | **yes** |
| `mail_labels.rules_*` | 2.7 µs | 1.2 µs | **yes** |
| Notification listing (pywinrt → `windows` crate) | 3.30 s wall, 0.219 s CPU (23 toasts) | 2.58 s / 0.031 s (seen toasts' text not re-read), GIL released | **yes** |
| Sprite pose load (Qt decode + numpy bounds) | 75.9 ms a pose, in the frame | 40.1 ms, decode outside the GIL; all poses preloaded on a thread (1.4 s) | **yes**, bit-identical |
| Walk-frame build | 1.20 s | 0.70 s (blend + source decode in Rust) | **yes**, byte-identical |
| Lip-sync levels | 568 µs per 4 s | 157 µs | **yes** |
| `briefing.compose` | 107 µs | 338 µs | no: datetime conversion across the boundary costs more than the work |
| `SentenceSplitter` | 70–77 µs a reply | 193–277 µs | no: one call per token; Python's `re` is C |
| Orchestrator patterns (fancy-regex) | 20 µs | 60 µs | no |
| `own_stack` / `protected` | 300 / 458 µs | 318 / 457 µs | no: converting 320 process rows costs what the logic does |
| `lip` message fast path | 19 µs a frame | 46 µs | no: pydantic-core is already Rust |
| Overlay `Stage.tick`, brain, physics | 21 µs a frame (0.6 ms of CPU a second) | not ported | the whole tick is under 1 % of the overlay's CPU; per-frame boundary calls would cost more |
| Voice `speakable` / `calm` / `trim_tail` | 15 / 20 / 91 µs a sentence | not ported | regexes (slower through Rust, above) and vectorised numpy |

**Found on the way:** `sprites._alpha` returned a numpy view into a temporary QImage's freed buffer: an access violation in `_make` for a PNG Qt didn't load as ARGB32. Fixed with a copy.

**What decides it:** Rust wins where Python does real work per call: parsing, scanning images, Windows APIs through psutil or pywinrt, loops over pixels. It loses where the Python already calls C (`re`, pydantic-core, numpy) and the call is small, because crossing into Rust and converting the data costs more than the work. Every fallback passes the full suites with `chibi_native` hidden (agent 229, overlay 237, voice 39).

**Live, deployed (2026-11-08 21:41, 60 s idle sample after startup settled):**
- Agent: 1.6 ms of CPU a second (was 2.9: the notification poll every 60 s is the visible part), 43 MB private (was 47–51: dateparser no longer loaded). Its process takes 0.8 s from start to its first log line.
- Overlay 62, Godot 229, voice 27 ms/s: within the run-to-run noise of the earlier 71 / 256 / 23. Phase A didn't touch their idle paths.
- No errors in the agent, overlay or voice logs; the Rust module loads in all three venvs.

The gains are per event, not at idle: a reminder phrase, startup (−0.4 s of agent import), each notification poll, the first use of a pose (now preloaded) and the walk build. None of them shows in an idle CPU sample.

## Rust everywhere: phase B, a Rust agent process (`agent-rs/`)
`raphael-agent.exe` replaces `python -m chibi_agent` and speaks the same protocol, so the Python overlay and voice run against it unchanged. It has:
- the hub (`run.json`, token handshake, lip relay) and the supervisor (kill-on-close job, backoff);
- the `WH_KEYBOARD_LL` hold-to-talk hook;
- the turn loop: markers, the URGENT warning, the claim nudge, barge-in, history;
- Ollama text/vision routing, with the model warmed on push-to-talk;
- memory recall, remember and logging over the same `memory.db` through sqlite-vec;
- the confirmation gate and seven core tools (`get_time`, `open_app`, `remember`, `recall_memory`, `set_reminder`, `look_at_screen`, `run_shell`);
- reminders, using `native/src/when.rs`;
- the tray's quit, restart and mute.

It doesn't have Google, the mail and notification watchers, briefings, memory relief, gaming mode, memory mining or the tool picker. `agent-rs/tests/smoke.py` passes end to end, and every message decodes with the pydantic protocol.

Live, deployed, the same four spoken tests on each (a question, remember, a reminder, look at the screen), then a 60 s idle sample:

| | Python agent | Rust agent |
|---|---|---|
| Process start → voice connected | 3.1 s | 1.7 s |
| Process start → ready | ~0.8 s to its first log line | 0.02 s |
| Private memory / working set | 46 MB / 77 MB | **6 MB / 19 MB** |
| Idle CPU | 1.0 ms/s | ~0 ms/s |
| Release → first audio, warm turns | 1.6–2.5 s (one 3.95 s) | 1.45–1.82 s |
| The four tests | all work | all work |

The first-audio times aren't a controlled comparison: they're different turns, and the chat model and the voice set most of that time. What the Rust agent clearly saves is the agent's own memory (−40 MB), startup, and its idle CPU. The rest of Raphael (overlay, Godot, voice, Ollama) is the same in both runs, and it's where nearly all her CPU and memory go.

**Completion step 1, the local tools (2026-11-09):** the Rust agent now has all 32 of the Python registry's local tools (everything except calendar, gmail and the web tools), checked against a dump of the Python registry (`agent-rs/tests/registry.json`). Measured:

| | before (fbf21b8) | after (c3cb788) |
|---|---|---|
| `raphael-agent.exe` | 6.9 MB | 7.3 MB |
| Private memory at the end of `smoke.py` | 8 MB | 8 MB (with 3 more tool turns) |
| `search_files "resume"` over the profile | Python, Search index: 0.63 s | 0.19 s (a walk; no index) |
| Recycle Bin listing, network connections/traffic/ping/Wi-Fi | Python | the same text on this PC |

**Completion steps 3–9 (2026-11-09): the Rust agent has everything the Python agent has.** The web tools, the status report and morning briefing, mail labels, the mail and notification watchers, Google (sign-in shared with Python through Credential Manager), memory mining, gaming mode (NVML through `nvml.dll`), memory relief (the process snapshot from `native/`), and the rest of the tray. Measured on the same machine, a throwaway profile, no overlay or voice, 60 s to settle, then 180 s:

| | Rust agent, 7 tools (phase B) | Rust agent, everything (485bf6d) | Python agent |
|---|---|---|---|
| `raphael-agent.exe` | 6.9 MB | 8.9 MB | — |
| Idle CPU | ~0 ms/s | 0.26 ms/s (two notification polls and the mail and memory-relief timers inside the window) | ~1 ms/s |
| Private memory, idle | 6 MB | 4.1–4.8 MB | 46 MB |
| Threads / handles | — | 19 / 195 | — |

The Rust agent holds the notification listing and the mail poll on tokio's blocking pool, so the turn loop never waits on them, as Python's `asyncio.to_thread` did.

## Python agent vs Rust agent (2026-11-09)
Both agents with every feature (the Rust one complete since completion step 9), measured side by side by `spikes/perf/compare_agents.py`:
- **Setup:** the same machine, model and settings, a throwaway profile each, and a fake overlay and voice on the hub instead of the real ones. Memory relief was off, and Raphael was quit (both agents take the same single-instance mutex).
- **What's measured:** each agent's whole process tree, not Ollama. uv's venv `python.exe` is a launcher that starts the real interpreter, so the Python agent is more than one process, and all of them are counted.
- **Phases:** 30 s to settle, 180 s idle, a warm-up turn, then 5 questions and 3 tool turns ("What's my battery level?", "What time is it?", "Which apps are open?"). Turns are timed from the transcript to her first `Speak`, and to the final bubble.
- **Runs:** two. The table shows the second; the first run's figure is in brackets where it differed.

| | Python agent | Rust agent | Change |
|---|---|---|---|
| Start → `run.json` | 1.16 s (1.78) | 0.16 s (0.58) | ~7× sooner |
| Start → the hub answers (State on connect) | 2.60 s (3.67) | 0.25 s (0.67) | ~10× sooner |
| Private memory, idle | 43.0 MB | 4.1 MB | −39 MB (−91 %) |
| Working set, idle | 72.1 MB | 16.1 MB | −56 MB (−78 %) |
| Private memory after the turns | 44.7 MB | 13.0 MB | −32 MB (−71 %) |
| Processes / threads / handles | 3 / 10 / 454 | 1 / 19 / 198 | |
| Idle CPU (no overlay or voice) | 0.09 ms/s | 0.09 ms/s (0.00) | both negligible |
| Question: first spoken sentence (median of 5) | 1.68 s (1.16) | 1.06 s (1.10) | 0.06–0.62 s sooner |
| Question: final bubble | 2.03 s (1.43) | 1.25 s (1.34) | |
| Tool turn: first spoken sentence (median of 3) | 1.92 s (1.33) | 1.31 s (1.33) | 0–0.61 s sooner |
| Tool turn: final bubble | 2.65 s (1.78) | 1.92 s (1.91) | |
| Quit (mines the conversation, unloads the models) | 14.8 s (13.2) | 6.5 s (5.8) | ~2× sooner |
| On disk | 73 MB venv, 4,384 files | one 9.0 MB exe | |

What this shows:
- **Memory, startup and quitting are clear wins.** They're the agent's own work.
- **Turn times are mostly the model's.** The chat model and the embedding run in Ollama, identical for both, so turn times swing from run to run (the Python agent's first sentence was 1.16 s in one run and 1.68 s in the other). In both runs the Rust agent was as fast or faster. Its share of a turn is the hub, the prompt, the tool picker, the JSON and the sentence splitting, which take a few milliseconds instead of Python's tens.
- **Idle CPU is near zero for both without an overlay and voice.** With the real overlay, voice, Google and both watchers, live and deployed:
  - the Rust agent idled at 0.91 ms/s, 7.7 MB private and 31 MB working set (2 minutes, 2026-11-09 18:30);
  - the Python agent measured 1.0 ms/s and 46 MB in phase B (2026-11-08).
- **Disk:** sqlite-vec is compiled into the exe since 2026-11-09 (it used to load `vec0.dll` from the Python venv), so the 9.2 MB exe stands alone. It reads the vector tables the Python agent's sqlite-vec 0.1.9 wrote: a copy of the real `memory.db`, with 64 fact and 60 summary vectors, searched correctly. The venv stays for the Python fallback.

## What's left after the Rust agent (2026-11-09)
Live, deployed, 3D mode, 60 s per process:

| Process | Idle CPU | Private | Could Rust help? | What was done |
|---|---|---|---|---|
| 3D renderer (Godot) | 186 ms/s | 798 MB | Little. At 30 fps it's ~5 ms a frame. About 3.5 ms is Godot's own engine code and the GL driver. Our GDScript was 1.2 ms (pose 0.47, of it coat clearance 0.25 already in Rust; hull 0.42; props 0.19; face 0.07), and the spring bones (hair, scarf; a vendored GDScript addon) ~0.5 ms (`--no-springs`: 163 → 147 ms/s) | The hull now pads only its corners: 0.45 → 0.20 ms a frame, the same outline. The spring bones would go furthest moved to Godot 4.7's native C++ `SpringBoneSimulator3D`, not to Rust; that changes how her hair moves, so it waits for Saber's look |
| Overlay | 49 ms/s | 318 MB | No: earlier profiling put ~90 % of it inside Qt | — |
| Voice | 34 ms/s | 3.9 GB | No. py-spy: 3 of 80 busy samples were Python. Per-thread CPU: PortAudio's two audio threads took 10.4 + 8.3 ms/s, the output stream filling silence 60 times a second | The output stream closes after 30 s of silence and reopens on push-to-talk. Live, deployed: **33.6 → 1.8–2.6 ms/s** while she's silent (two 60 s samples, after F5 had loaded) |
| Agent (Rust) | 1.0 ms/s | 10 MB | Done | — |
| Ollama runner | 9 ms/s | 5.3 GB | No: C++, and the memory is the model | — |

**The launcher:** `Raphael.exe` was a one-file PyInstaller program (8.4 MB) that unpacked itself into a temp folder at every start. It's a Rust program now (`launcher/`, 596 KB, with the icon and version block built in). Measured from start to exit on a throwaway app folder with a stand-in agent, median of 5: 855 ms → 70 ms.

**The overlay crash seen at the first Rust start isn't the Rust agent's:** the same native crash (0xC0000005) hit under the Python agent at 22:53. With faulthandler now on, the stack shows the overlay's main thread inside Qt's event loop (`main.py` `app.exec()`) and every other thread idle. It's a crash inside Qt itself (Qt6Gui/Qt6Core per Windows' error reports), going back to 2026-10-31. Finding it needs a native crash dump.

## Raphael Studio's 3D preview (plan B step 6, 2026-11-15)
Candidate (a): a second Godot instance (`overlay3d --studio-preview`, render scale 1, MSAA off), embedded in
the studio's Character viewport (1070x641 px), raphael.vrm, measured beside Saber's running Raphael (3D body).
Script: scratchpad `studio-3d-test.ps1` (throwaway agent, fake overlay).

| | value |
|---|---|
| Ready (spawn to hello: model load + Mixamo bake 2.2 s) | 4.0 s warm, 6.1 s the first time |
| Godot private memory | 370–390 MB (working set 230–270 MB) |
| Godot GPU memory | 182–186 MB dedicated + 22–24 MB shared |
| Godot CPU, studio focused (30 fps) | 21–25 % of one core |
| Godot CPU, studio unfocused (5 fps) | 4–6 % of one core |
| The studio itself | ~110 MB private |

With the orbit viewport (the whole view drawn, a floor grid) and 4x MSAA, the default since Saber asked for better quality: 457 MB private, 206 MB dedicated + 28 MB shared GPU, ready in 4.2 s.

It runs only while the Character tab shows a 3D outfit and ends with the tab, the outfit or the studio
(a kill-on-close job; it also quits when its link drops). Step 0's baseline (the overlay with Customize
opened) still needs Saber, so the decision rule isn't applied yet; Saber already OK'd a second Godot.

## Raphael Studio's Animations tab (plan B step 7, 2026-11-15)
- **Rebake after Save** (clips_reload, every take: the bake cache key covers the whole cfg): 1.15-1.24 s
  in the preview's Godot, the same as a cold bake (1.16 s). Per-take cache entries aren't worth it.
- **Importing one new FBX** (`godot --headless --import` on the project): 8.9-9.2 s. A take in a
  subfolder (`anims/mixamo/<group>/`) imports and bakes like the flat ones.

## The overlay's startup crash (fixed 2026-11-08)
Windows' error reports showed the overlay crashing at one address: `Qt6Gui.dll+0x27d9cd` (7 times since 2026-10-31; twice `Qt6Core.dll+0x18c1bd`). Matched against the DLL's exports with `dumpbin`, that address is in QRhi, Qt 6's layer for compositing a `QOpenGLWidget`. Faulthandler (now on) showed the main thread inside Qt's event loop. Every crash came about 1 s after the overlay logged "following her to \.\DISPLAY1": the window was created on the primary monitor (2560×1440) and moved to her home on the second one (1920×1080) right after calibrating, as it faded in. The window now starts on the monitor under her home spot (`MonitorWindow.screen_at_feet`), so there's no screen change at startup. Verified live: 6 starts in a row (5 forced overlay restarts), all on her home monitor, with no crash reports. Before the fix, 3 of 4 starts crashed that evening.
