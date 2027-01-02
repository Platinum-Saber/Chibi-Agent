# Chibi-Agent architecture

Python on Windows 11, all local. Four processes talk over a loopback
WebSocket; the 3D body adds a Godot renderer driven by the overlay over
local TCP. Two optional Rust modules (`native/`, `overlay3d/native/`) speed
up hot paths. Scope: `scope.md`. Character, rigs and moods: `character.md`.

## Processes

```mermaid
graph LR
  subgraph dGPU0["RTX 4060 (primary display)"]
    overlay["overlay<br/>PySide6 + live2d-py<br/>body, brain, physics, HUD"]
    godot["Godot renderer (3D body)<br/>overlay3d/ + chibi_godot (Rust)"]
  end
  subgraph CPU
    agent["agent: raphael-agent.exe (Rust, tokio)<br/>orchestrator, persona, tools,<br/>memory, watchers, PTT hotkey<br/>(Python agent/ as the fallback)"]
  end
  subgraph dGPU["RTX 4060"]
    voice["voice<br/>faster-whisper STT, F5-TTS,<br/>audio I/O, FX, lip-sync RMS"]
    ollama["Ollama<br/>qwen3.5-text:4b, qwen3.5:4b for images"]
  end
  agent <-- "WS /overlay" --> overlay
  agent <-- "WS /voice" --> voice
  agent -- "HTTP /api/chat (stream, tools, images)" --> ollama
  voice -- "lip-sync RMS 60 Hz (WS /overlay)" --> overlay
  overlay -- "frame per tick (TCP), fps" --> godot
  godot -- "hull for hit tests" --> overlay
```

| Process | Runtime | Why it's separate |
|---|---|---|
| `overlay` | Python 3.12, current PySide6 (6.12; no flicker in spike 1, so the 6.4.3 pin isn't needed), live2d-py 1.0.0, pywin32 | It never blocks on models. It draws at 30 fps while she's calm and every vsync (60 fps) while anything moves (~0.3 GB VRAM); see Overlay internals → Frame pacing |
| Godot renderer | Godot 4.7.2 (`overlay3d/`), optional GDExtension `chibi_godot` | Only for the 3D body. The overlay starts, places and paces it (30 fps calm, 60 moving, 5 hidden); `overlay3d/README.md` |
| `agent` | Rust: `raphael-agent.exe` (`agent-rs/`, tokio), the default since 2026-11-09; or Python 3.12 asyncio (`agent/chibi_agent`, no torch) with `[processes] agent = "python"` | The brain stays light: it owns every decision and side effect. The Rust agent answers on the hub 0.25 s after start (Python 2.6 s) and holds 4 MB private (Python 43 MB); both speak the same protocol, so the rest doesn't care which runs |
| `voice` | Python 3.12, torch CUDA, F5-TTS, faster-whisper, sounddevice | Heavy CUDA stack. It can be unloaded or restarted in gaming mode without touching the rest |
| `ollama` | Ollama service (≥ current 0.40.x) | Model hosting with keep-alive unloading. It's swappable for llama-server (OpenAI API) if spike 3 favours it |
| `cat` | Rust: `raphael-cat.exe` (`cat-rs/`), Win32 only, no GPU context | The desktop cat that opens Raphael Studio. Its own tiny process (1.2–2.5 MB private, ~0.05–0.08 % of a core idle, measured 2026-11-15) instead of a window in the Python overlay, whose full-monitor GL window it would keep repainting; not a hub client. See The desktop cat |
| Rust modules (in-process) | `chibi_native` (PyO3 wheel in the agent venv), `chibi_godot` (GDExtension DLL in `overlay3d/bin/`) | Not processes: libraries loaded when present, each with a Python/GDScript fallback. Built by `packaging/deploy.ps1`, not shipped in the installer; see Native (Rust) modules |

- **Launcher:** `Raphael.exe` (or `chibi.py`) starts the agent `[processes] agent` names (Rust by default, Python if its exe is missing), which starts and supervises `overlay` and `voice`, restarting them with backoff. Ollama runs as its own service.
- **Shutdown:** a clean `quit` message, then a kill after 3 s.

## IPC: local WebSocket, JSON
- **Server:** the `agent` on `127.0.0.1:<random port>`. The port and a random token go into `%LOCALAPPDATA%\ChibiAgent\run.json` (user-only ACL). Each client sends the token in its first message; anything without it is dropped.
- **Envelope:** `{"t": "<type>", "id": "<uuid>", "ts": <ms>, ...payload}`. The protocol is versioned in `shared/protocol.py`, with pydantic models shared by all three Python processes.

Agent → overlay:

| type | payload |
|---|---|
| `mood` | `{mood, priority, ttl_ms}`. The brain may refuse; it replies with `mood_ack{accepted}` |
| `form` | `{form: "chibi" \| "serious", sticky: bool}` |
| `outfit` | `{outfit}`: change into another outfit (a name from `outfit_state.outfits`); form, mood and facing stay. The overlay answers with `outfit_state` |
| `bubble` | `{text, stream: bool, done: bool}`: streamed reply text |
| `hud` | `{title, items[], progress?}`: serious-form panel |
| `confirm` | `{call_id, tool, summary, detail}`: Yes / No buttons on the HUD |
| `cloud` | `{items[]}`: thought cloud, newest first; for now the ≤3 unbriefed urgent/reply notifications as "App: title" (`notifywatch.py`), `[]` clears it |
| `visibility` | `{hidden: bool, reason}`: gaming mode / fullscreen |
| `state` | `{muted, gaming, autostart, google_accounts[], notif_access}`: the tray's check marks; on connect and on every change |
| `memory_items` | `{items: [(id, text)]}`: the tray's memory list |

Overlay → agent:

| type | payload |
|---|---|
| `confirm_result` | `{call_id, ok: bool}` |
| `poke` / `hold` / `drop` | `{x, y, speed}`: so she can comment ("Kryo, please refrain.") |
| `react` | `{event, picked}`: a body event (poke, held, drop, dizzy, sleep, stretch, a wheel pose...). The agent (`reactions.py`) may answer with `speak {clip, only_cached}`; the voice plays the cached clip or skips it. `react-` utterances never send her `idle`. |
| `text_input` | `{text}`: typed in the bubble |
| `file_drop` | `{paths[]}`: files dropped on her ("what is this?") |
| `fullscreen` | `{active: bool, exe}`: the overlay watches the foreground window |
| `outfit_state` | `{outfit, outfits[], ok: bool, error}`: what she wears and can wear. Sent on connect, after each change, and as the refusal of a bad `outfit` (`ok: false`, unknown name, missing model file or bad map). The agent keeps it in `Controller.outfit` / `.outfits` |
| `command` | `{name, arg}`: a tray or Customize action (`CommandName` in `protocol.py`): show/hide, mute, gaming, memory list/delete, autostart, Google sign-in/out, notification access, `restart`, `voice_test` (arg: a line to say), `quit` |
| `voice_tune` | `{engine: "f5" \| "kokoro", voice, speed, nfe}`: the voice picked in Customize. The agent relays it to the voice process and resends the last one when voice reconnects |

Voice ↔ agent:

| type | payload |
|---|---|
| `ptt` (agent → voice) | `{down: bool}`: start/stop recording |
| `transcript` (voice → agent) | `{text, ms}` |
| `speak` (agent → voice) | `{utt_id, text, clip?, only_cached}`: one sentence, queued. `only_cached` (reactions): play the clip if it's rendered, else skip |
| `speak_state` (voice → agent) | `{utt_id, state: "start" \| "end" \| "cancel"}` |
| `stop` (agent → voice) | barge-in: cancel the queue |
| `load` / `unload` (agent → voice) | `{what: stt \| tts \| all, reason}`: VRAM manager; `reason: "memory"` (memory relief) drops F5 only, and it reloads by itself when speech needs it |
| `voice_tune` (agent → voice) | relayed from the overlay (above) |

Voice → overlay: `lip` `{rms}` at 60 Hz while audio plays. The overlay
smooths it and maps it to `ParamMouthOpenY` (form-aware gain).

Raphael Studio (`studio-app/`, `raphael-studio.exe`, plan B) is a third client, `role: "studio"` (Rust
agent only). It opens on demand and exits when closed. It's a Tauri 2 / WebView2 app: the page
(`studio-app/src`, TypeScript) reuses Splat to Model's glass panels, ribbon and icons; the Rust side
(`studio-app/src-tauri`) holds the hub link and the tabs' logic (`studio-core/`) and hands the page
each tab's state as JSON.

| type | payload |
|---|---|
| `state` (agent → studio) | the same as the overlay's |
| `studio_status` (agent → studio) | `{clients[], procs: [{name, pid}], ollama, model, muted, gaming, agent, agent_pid}`: when the studio or another client connects, then every 5 s while a studio is connected |
| `studio_voice` (agent → studio) | `{config: {f5, reference, kokoro_dir, speed, nfe, f5_engine, f5_onnx_ep, stt_model}, current}`: config.toml's [voice] (paths resolved) and the voice in use (null = config's); on connect and whenever the voice changes |
| `speak_timing` (agent → studio) | `{utt_id, text, state: start \| end \| cancel, ms}`: a `voice_test` line's first audio and end, in ms since it was asked |
| `voice_tune` (studio → agent) | clamped (engine f5/kokoro, speed 0.5–1.6, nfe 4–32); relayed to the voice, kept as the current voice, and sent to the overlay as `voice_set {engine, voice, speed, nfe}`, which it saves in `character.toml` (so it's sent again on every connect) |
| `command` `voice_test` (studio → agent) | as the overlay's: the line is spoken as a `test-` utterance |
| `studio_agent` (agent → studio) | `{llm: {model, vision_model, embed_model, temperature, num_ctx, keep_alive}, tools: {select, families, margin, min_sim, sticky_turns, quick_replies}, logging: {content}, models[], family_names[], last_pick}`: on connect (Ollama's `/api/tags` read then) and after every `config_set` |
| `config_set` (studio → agent) | `{section, key, value}` for a fixed list (`agent-rs/src/studio_config.rs`: models, sampling, keep-alive, tool selection, quick replies, log content); range-checked, written into `%APPDATA%\ChibiAgent\config.toml` with toml_edit (comments kept), applied live where it can be; answered with `config_state {section, key, ok, value, live, error}` |
| `studio_server` (agent → studio) | `{server: {enabled, connect, hosts[], user, host_key_alias, remote_port, embed, vision_on}, restart, script}`: the saved `[ollama.remote]`, whether it differs from what she runs with, and the setup script's path; on connect and after a save |
| `server_test`, `server_set` (studio → agent) | `{server}` as above: checked (`agent-rs/src/server.rs`), then tried over a short-lived tunnel of its own, or written to the user's `config.toml` (applies after `command` `restart`, which the studio may send). Answered with `server_state {what: test \| save, ok, ready, message, host, ms, models[]}` |
| `text_input` (studio → agent) | a test turn, as typed in her panel (confirmation gate unchanged); its `bubble`s and `turn_tools {picked}` go to the studio too |
| `studio_character` (agent → studio) | `{outfits: {name: {chibi, serious: {kind: sprites \| godot \| live2d \| vector, path, map}}}, start, bodies}`: [overlay.outfits] with absolute paths, on connect (then the agent asks the overlay for `character_get` and forwards its last `outfit_state`) |
| `outfit` / `form` / `body` (studio → agent) | relayed to the overlay as its own; `outfit` with `keep: true` is also saved in character.toml; answered with `outfit_state {outfit, outfits[], ok, error, body, form, kinds{name: 2d \| 3d}}`, forwarded to the studio |
| `character_get` / `character_patch` (studio → agent) | relayed to the overlay; a patch may touch only `behaviour`, `outfits.<name>` and `wheel` (the pose wheel's 8 slots: `{label, plays = perform:<key> \| clip:<slot> \| take:<file>, hold_s, fallback_2d, icon}`; a take slot plays the studio's `[Wheel<n>]` section of clip_sources.cfg), is merged, checked with character.parse, applied live and saved; answered with `character_state {character, outfit, body, ok, error}`, forwarded to the studio |
| `clips_reload` (studio → agent) | relayed to the overlay as `clips_reload`, which sends it to every running 3D renderer: raphael.gd bakes the takes again from `%APPDATA%\ChibiAgent\clip_sources.cfg` (the studio's copy, kept across deploys) when it exists, else the shipped `overlay3d/clip_sources.cfg` |
| anything else (studio → agent) | ignored and logged; each plan B step wires only the messages it needs |

The Character tab groups outfits by character: `studio-core/src/names.rs` turns an outfit id into its character, display name, variant and card picture (a sprite pack's neutral drawing, or the `<model>.png` beside a VRM). The 3D preview doesn't go through the hub or Godot: the page draws her VRM with three.js + three-vrm (Splat's orbit camera, grid and gizmo, a steady 30 fps) and plays a clip slot's Mixamo takes from clip_sources.cfg retargeted onto her humanoid bones (`studio-app/src/viewer3d.ts`); the VRM, takes and sprite images load from disk through Tauri's asset protocol. Godot is used only to import new FBX takes (`--headless --import`) and to render wheel icons (preview mode `--offscreen --screenshot`), both started from `[overlay] godot_exe`.

## Turn data flow

```mermaid
sequenceDiagram
  participant U as Kryo
  participant A as agent
  participant V as voice
  participant L as Ollama
  participant O as overlay
  U->>A: hold PTT (global hook)
  A->>V: ptt down
  A->>L: warm the chat model (outside gaming mode)
  A->>O: mood listening
  U->>A: release PTT
  A->>V: ptt up
  V->>A: transcript (~0.3 s)
  A->>O: mood thinking
  A->>L: /api/chat stream (persona + recalled memory + history + tools)
  L-->>A: tokens / tool_calls
  alt tool call
    A->>O: form serious, hud step
    opt side effect
      A->>O: confirm
      O->>A: confirm_result
    end
    A->>A: run tool, append result
    A->>L: continue
  end
  A->>O: bubble (stream)
  A->>V: speak sentence 1 (as soon as it ends)
  V->>O: lip RMS
  A->>V: speak sentence 2..n
  V->>A: speak_state end
  A->>O: mood idle (form back to chibi after 10 s of no work)
```

**Latency budget** (end of speech → first audio, target ≤ 1.5 s):

| Stage | Target |
|---|---|
| STT | ≤ 0.35 s |
| LLM first sentence | ≤ 0.5 s, warm |
| F5 first chunk | ≤ 0.6 s |
| Playback start | ≤ 0.05 s |

- **Holding the target:** keep the model warm while she's talking (keep-alive 120 s), split sentences at `.?!` and at ~120 characters, and render sentence N+1 while N plays *(GS pattern)*.
- **Cold model load:** 5.4–5.5 s on the text model `qwen3.5-text:4b` (6.6–7.9 s on `qwen3.5:4b` with vision; 2026-11-08). It starts at push-to-talk down, so it mostly runs while Saber speaks: first word after an unload 11.35 → 5.86 s; warm turns 1.8–2.5 s. She plays the think motion and says a cached "Understood." clip.
- **Barge-in:** pressing PTT while she speaks sends `stop` and cancels the turn.

## Agent internals (`agent/`)
- `orchestrator.py`: one turn at a time, through an asyncio queue for inputs (transcript, text, file drop, scheduler events). It builds the prompt and streams from Ollama.
  - Tool loop: at most 5 tool calls per turn.
  - Thinking mode off by default (latency); on for "think carefully" requests.
  - Tool selection (`tools/select.py`): the turn's text is embedded once, and that vector also feeds memory recall. Family scoring uses `chibi_native.CosineIndex` when installed (2.76 → 0.056 ms a turn, 2026-11-08), else unit vectors in Python.
    - Only the top 3 tool *families* go to the model, so mail_list keeps read_mail and search_files keeps move_file.
    - Three tools are always sent: look_at_screen, remember and open_app. The families of tools used in the last 2 turns are sent too.
    - When unsure, or when the embedding fails, she gets every tool.
    - If she says she can't do something while she only had a subset, the step reruns once with every tool.
    - `[tools] select = false` turns selection off.
- `persona.py`: system prompt under 3,400 characters (raised from 3,000 for the script tools; `test_tools.py` and `test_gmail.py` check it). It's generated from the tool registry, so the prompt and the tools always match *(GS lesson)*.
- `llm.py`: Ollama client (`/api/chat`, `stream`, `tools`, `images`).
  - `num_ctx`: 8192, or 16384 when an image is attached. 4096 silently broke vision *(GS)*.
  - Errors surface with Ollama's own message.
  - Two models (2026-11-08): `[ollama] model` = `qwen3.5-text:4b` (qwen3.5:4b without its vision projector; setup creates it) answers everyday turns: 5.4 s cold load, 3.1 GB VRAM. A turn carrying an image switches to `vision_model` = `qwen3.5:4b` (~7 s, 4.0 GB), unloading the text model first, and stays on it for its keep-alive so follow-ups don't reload. A missing text model: the vision model answers everything.
  - The orchestrator warms the chat model on push-to-talk down (outside gaming mode), so a cold load runs while Saber speaks: 11.35 → 5.86 s to her first word after an unload.
  - Home server (2026-12-08, Rust agent): with `[ollama.remote] enabled`, `llm.rs` routes everyday turns, `complete_json` and embeddings to a second Ollama (`packaging/homeserver/setup.sh`) through an SSH tunnel the supervisor keeps (`hosts` tried in order), or straight to the first host with `connect = "direct"`. Users set it up in Studio's Server tab (`docs/home-server.md`). The server holds its models loaded (`keep_alive -1`). Vision stays local by default (`vision_on`): on a 4 GB card it would evict the text model. A probe every `probe_s` switches hosts. A request the server fails before answering (refused, timed out, or any error status) goes to the laptop, never one that has started streaming. `keep_alive` goes to Ollama as a number when it has no unit: Ollama refuses the string "-1" with a 400. While the tunnel is on a later host (Wi-Fi), the supervisor tries port 22 of the first host every 30 s. Once it answers twice, 10 s apart, with no request to the server in flight (`llm::remote_idle`, streams included), the tunnel moves back to it. Qwen3.5-9B and Gemma 4 E4B were tried on the server and lost to the 4B on tool calls (18/32 and 28/32 against 32/32). Laptop-side unloads (gaming mode, memory relief, quit) touch only the laptop's Ollama, and gaming mode then needs only F5's VRAM for a turn.
- `tools/`: the registry. Each tool has:

  ```python
  @tool(name, schema, side_effect: bool, confirm: bool = side_effect, timeout_s)
  async def run(args, ctx) -> ToolResult
  ```

  - **Gate:**
    - `confirm=True` sends `confirm` to the overlay and waits up to 60 s (voice "yes"/"no" also counts);
    - a timeout counts as a no;
    - a unit test asserts that every `side_effect` tool goes through the gate.
  - **Modules:**
    - `system.py`: time, battery, usage, VRAM, focused window, processes;
    - `apps.py`: open, close, focus, snap;
    - `files.py`: search, open, move, copy, rename; `grep_files` (text inside files), `list_folder` (size sort totals subfolders), `read_file`, and confirmed `create_folder` / `create_file` (never overwrite); paths limited to `allowed_roots` (user profile + chosen drives); file contents are untrusted;
    - `recycle_bin.py`: `recycle_bin` lists it (read-only); `recycle_bin_action` opens it or restores an item (confirmed), through the Shell namespace. There's no empty action (v1 doesn't delete): she opens the bin and Saber empties it;
    - `network.py`: read-only `network` (connections by process, traffic rates, ping, Wi-Fi via psutil, ping, netsh);
    - `memory_tools.py`: `remember`, `recall_memory`, `forget_memory`, `set_reminder`, `list_reminders`, `cancel_reminder` (the writes ask first);
    - `shell.py`: PowerShell, full command shown, 30 s timeout, output truncated; `Clear-RecycleBin` is blocked;
    - `media.py`, `clipboard.py`, `web.py` (open a URL or a search in the browser; `news`, `weather`, `price`, `look_up` fetch the answer for her, each confirmed, results untrusted; `[web]` sets home, news edition and the User-Agent contact Wikipedia requires);
    - `screen.py`: `mss` capture, sent as an image in memory only;
    - `reminders.py`, `calendar.py`, `gmail.py` (`mail_list` numbered, `read_mail` by number; `_google.py` reads every account in parallel), `briefing.py`. Windows notifications have no tool in v1 (the prompt budget); `notifywatch.py` feeds them to the briefing.
  - **Audit:** every call goes to `audit.jsonl` (tool, args, confirmed, result status).
- `memory/`:
  - SQLite (`%APPDATA%\ChibiAgent\memory.db`) + `sqlite-vec` for embeddings. WAL journal with `synchronous=NORMAL` (`memory/store.py`): a write takes ~1.3 ms on the event loop instead of ~6 ms, 2–3 writes a turn (2026-11-08).
  - Embeddings come from Ollama (`nomic-embed-text`, ~0.34 GB). A warm query embed takes ~17 ms (M4; spike 3's 0.46 s was model-switching contention), so recall runs inline before each turn; 10/10 on the spike's fact set at a 0.5 cosine threshold.
  - Tables:
    - `facts(id, text, kind, source_turn, created, last_used, embedding)`;
    - `conversations(id, started, summary, embedding)`;
    - `messages(conv_id, role, content, ts)`.
  - **Write path:** after each conversation goes idle for 5 min, a small extraction prompt pulls out new facts and a summary.
  - **Recall:** the top 5 facts + top 2 summaries by similarity, above a threshold, go into the prompt.
  - **Control:** "forget …" deletes the matches (after confirming), and the tray lets you browse and delete.
- `schedulers.py`: reminders (persisted, fired via the asyncio clock).
- `mailwatch.py` (M5): `MailWatch` polls every account's inbox every 5 min (paused in gaming mode), labels each new mail with `mail_labels.py` (sender rules, then the model on ONE mail, else fallback rules) and stores sender name, subject and label only (`mail` table, pruned after 7 days). A new urgent mail is announced once ("Warning. Urgent mail from …") between 07:00 and 23:00, not while gaming or mid-turn, and only while under 2 h old. `Briefer` gathers 72 h of calendar, labelled mail and today's reminders for `briefing.py` (pure composer, a port of Saber's `BriefingComposer`: urgency order, 72 h deadline window, no module codes or addresses, 4 facts / 50 words, "End of report."). `MorningBriefing` speaks it once a day: first start after 06:00, or 07:30 if already running (`[briefing]` in config.toml). Saying "status report" (or "report", "briefing", "what needs my attention") runs it without the model; the HUD calls it a status report.
- `notifywatch.py`: `NotifyWatch` reads Windows toasts with WinRT `UserNotificationListener` once Kryo allows it (tray → Allow notification access; denied opens `ms-settings:privacy-notifications`). The change event needs package identity, so it polls every 60 s on a worker thread: a listing takes 6–9 s (Spike 4). It skips `ignore_apps`, toasts from before start − 2 h, and gaming/mid-turn. It labels like mail (`mail_labels`, kind "notification", ≤5 by the model per poll, then rules) and stores app, first line and label only (`notif` table, 2 days). It never speaks unasked; urgent/reply toasts go to the `cloud` message and the briefing (`[notifications]` in config.toml).
- `vram.py`: the VRAM manager (below).
- `memrelief.py`: memory relief (`[memory_relief]` in config.toml). RAM is sampled every 20 s. It goes "high" after 2 samples ≥ 90 % and stays high until it drops under 85 %, with at most one intervention per 10 min. Each intervention:
  - is skipped mid-turn and in gaming mode;
  - stops early once RAM is under threshold − 5 %;
  - logs every decision (`memrelief: ...`);
  - reports on the HUD ("Memory relief"), in the bubble and in her voice. If F5 was just dropped, only the "Notice." clip is spoken.

  The stages, cheapest first:
  1. Her own stack: F5 goes after 180 s of quiet, but only when F5 is the voice in use, RAM is at least 95 % (`voice_unload_pct`) and she started over 10 min ago (`startup_grace_s`: a cold first load once took 3 min, and unloading straight after left her reaction clips unrendered). The voice process gets `load{unload, tts, reason: "memory"}` and reloads F5 by itself for the next sentence; PTT reloads it too. Kokoro stays. Her Ollama models (chat, and the embed model's 408 MB runner, kept alive for `[ollama] embed_keep_alive`, default `keep_alive` = 120 s; it was 30 min) are unloaded with `keep_alive: 0` after 60 s without a turn. Embeddings inside the Rust agent (ONNX) were measured on 2026-11-14 and lost to Ollama: perf report 2026-11-11, step 2.
  2. `EmptyWorkingSet` on Kryo's idle apps with a working set ≥ 300 MB, and on her quiet voice process (its working set is mostly cuBLAS/CUDA DLL pages). This is low value: the pages fault back in.
  3. The largest idle app (≥ 700 MB, with a window) is named and offered through the confirmation gate. A yes posts WM_CLOSE (never a kill); a no keeps it quiet for an hour.

  It never touches system processes, other users' processes, the Claude app (and its WebView2), the foreground app or her own processes, and it never purges the standby list. The process list comes from `chibi_native.snapshot` when installed (25–35 ms of CPU for ~320 processes, against psutil's 1.7–1.9 s, which froze the event loop up to three times a pass), else psutil. Either chat model counts as her language model. Debug: `python -m chibi_agent.memrelief --once` (a dry run; `--act` acts but only logs its messages).
- `reactions.py`: answers the overlay's `react` events with cached voice clips (gates and cooldowns: `character.md` → Sounds).
- **Restart** (tray → Restart agent, `command restart`): the agent quits cleanly, then starts a fresh agent, which restarts the overlay and voice. It leaves its job object with `CREATE_BREAKAWAY_FROM_JOB`; when the job forbids that, it starts the new agent through WMI (`Win32_Process.Create`), since a process WMI creates belongs to no job of ours (`main.py`).
- **Fresh memory:** `tools/reset_memory.py` (run with Raphael quit and Ollama up) backs up `memory.db` to `memory.db.bak-<date-time>`, clears facts, conversations and messages, and loads starting facts from `ChibiAgent\profile.txt` (outside git). Reminders, mail/notification labels and settings stay.
- `hotkey.py`:
  - global push-to-talk through a low-level keyboard hook (pynput / `SetWindowsHookEx`), default `Alt+1` hold, configurable;
  - screen-look hotkey `Ctrl+Alt+S`.

## Overlay internals (`overlay/`)
- **Window:**
  - frameless, `WA_TranslucentBackground`, `WindowStaysOnTopHint`, `Tool` (no taskbar button), never takes focus (`WS_EX_NOACTIVATE`);
  - one window per monitor, covering its work area plus the taskbar edge. She's drawn inside it; the window doesn't move with her *(Saber-Theme `MascotSurface` lesson)*.
- **Click-through:**
  - A 60 Hz timer gets the cursor position and hit-tests it against her current model bounds, using the alpha of her pixels from the last frame (1-pixel `glReadPixels`) and the HUD/cloud rects.
  - It toggles `WS_EX_TRANSPARENT` with `SetWindowLongPtr` only when the state flips.
- **Rendering:**
  - `QOpenGLWidget` hosts two live2d-py models (chibi, serious) of the current outfit, the particle transform and the HUD (QPainter on the GL surface).
  - The overlay renders on whichever GPU drives the primary monitor: the RTX 4060 here (spike 1). Budget ~300 MiB of VRAM for it. Moving it to the 780M (Graphics "Power saving", or a different main display) is untested.
- **Bodies** (2D art / 3D model, one at a time; tray or Customize switches, `[overlay] bodies`): the 3D body is an outfit whose rig is `godot:<overlay3d dir>`. `godot3d.py`'s `GodotModel` takes the puppet calls and streams one frame per tick (feet, height, clip, expression, params, gaze) over local TCP to a Godot renderer (`overlay3d/`). The overlay owns the renderer's window: it sits under the overlay window, click-through and unfocusable, 1 px short of fullscreen. The renderer sends back a hull for hit tests. Input, brain, physics and panels are unchanged. Details and budgets: `overlay3d/README.md`.
- **Outfits** (`outfits.py`, docs/character.md → Outfits): one exported model per outfit and form.
  - Config: `[overlay] outfit = "robe"` picks the current one; `[overlay.outfits.<name>]` has `chibi_rig` / `serious_rig` (`.model3.json`) and optional `chibi_map` / `serious_map`, which default to the shared `[overlay] chibi_map` / `serious_map` (relative to `overlay/`). Old configs with only `[overlay] chibi_rig` / `serious_rig` still work as one outfit, `default`; next to an `outfits` table those keys only fill an outfit's missing rig. An unknown `outfit` falls back to the first one; an outfit without a rig or map stops the overlay at start.
  - Switching: an `outfit` message or tray → Outfit. The stage checks the name, the model files and the maps first (refusals go back as `outfit_state ok=false`), then plays the transform particle puff without changing form; at its midpoint it swaps the maps and model paths and bumps `outfit_gen`, and the window reloads both puppets in its GL context and re-measures them. Brain, physics, form and facing are untouched. The choice lasts until restart (the config holds the start outfit).
  - Shipped outfits (v0.1.1): `chibi` (the start outfit: the sprite-pack chibi, with the 3D Raphael as its serious form), `rimuru` and `raphael` (the 3D body in both forms, `overlay3d/models/{rimuru,raphael}.vrm`, not shipped). Since v0.2.0 five freely licensed characters ship as `vita`, `victoria`, `shibu`, `kit` and `singer` (`packaging/characters.json`: source, licence, SHA256). Since v0.2.1 each has a 2D twin, `<id>-chibi` (`outfits.CHIBI_OF`): a sprite pack drawn from its model, whose serious form is the 3D character; `Stage.other_body_outfit` goes between the twins first. `outfits.usable` leaves out outfits whose chibi model is missing and keeps one whose serious model is missing in the chibi form only (`Outfit.chibi_only`, `Stage.chibi_only`). Saved Customize settings under the old names (casual_coat, teen_3d, teen_3d_ruby) carry over (`character.RENAMED`). The robe, ANIYA and sample outfits are gone from the defaults; Saber's machine still has the files.
  - **Mixed bodies:** in the `chibi` outfit the chibi puppet is the sprite pack and the serious puppet the Godot body; `window._drawn_body_only` shows the Godot window only while she's drawn in its form.
  - **Godot import:** a fresh install has no `.godot/` cache and a dropped-in VRM has no `.import`; `godot3d.needs_import` spots either and runs `godot --headless --import` once before the renderer starts.
- **Rig kinds** (the outfit's rig path picks what `Puppet` drives; every kind answers the same live2d-py calls):
  - a `.model3.json`: a Live2D model (live2d-py);
  - `sprites:<pack dir>` (`sprites.py`, `rigs/raphael_sprites.toml`): Saber's drawn image pack (casual coat). Expressions are whole images; lip sync and blink come from registered states (a feathered mouth patch on other expressions); 18 motion groups map to poses and short sequences (the 8-frame walk, the two dance cycles), each pose placed by its own feet on the master's baseline; eye follow uses the 8-direction gaze drawings clipped to the eye rectangles. Sit and Sleep sit on the slime; the sword is worn at her hip (Look toggle) and held when alert. This is the chibi she wears by default (`casual_coat`);
  - `vector:` (`vector/`): a code-drawn rig, kept behind the same seam but unused;
  - `godot:<dir>[#file.vrm]`: the 3D body (below).
- **Customize window** (tray → Customize Raphael, `customize.py`): a live preview and tabs for what each mood and idle moment plays, the look (outfit, height, walking pace, body, panel font and size; "Add font file…" copies it into `[overlay] fonts_dir`), behaviour (eye follow: last click / pointer / straight ahead, blink, idle moments, sleep, effects, extra EDM words), sprite sequences (frames, timing, what she holds and sits on) and voice (F5 with any reference clip, or one of Kokoro's 54 voices; a test line). Apply changes her live; Save writes `%APPDATA%\ChibiAgent\character.toml` (`character.py`), loaded at startup and kept apart from the hand-edited `config.toml`.
- **Panels** (`hud.py`, `core_fx.py`):
  - Thinking and speaking show a geodesic wire core above her head: it spins with shards spiralling in while she thinks, and grows and brightens with her voice while she speaks. Voice reactions don't show it.
  - Her words go in a frosted liquid-glass panel beside her at face height (her right, or her left near the screen edge; 20 % teal wash), in Electroharmonix (then OCR A Extended, Consolas). Fonts in `[overlay] fonts_dir` are loaded for the overlay only; the font files stay outside git.
  - The old "…" text cloud is gone. The `cloud` message (notifications) isn't drawn yet.
- **Pose wheel** (`wheel.py`): right-click her for a frosted-glass wheel of 8 poses (Wave, Cheer, Think, Look around, Stretch, Dance, Sit, Sleep); `Brain.perform` plays the pick. Details: `handoffs/pose-wheel-and-3d-polish.md`.
- **Home spot:** Alt+drag sets where she returns to on the taskbar (saved as `home_x`/`home_y` in `character.toml`).
- **Gaze:** her eyes look where Saber last clicked (any button, anywhere) for a few seconds, then ahead; a pointer resting near her gets one 2.5 s smile.
- **Sounds** (`sounds.py`): UI sounds for startup, reappearing and the wheel (`character.md` → Sounds).
- **Body:**
  - `brain.py`: a port of `MascotBrain` (moods, pokes, sleep, Duel/Point → cursor gaze/point).
  - `physics.py`: a port of `MascotPhysics` (gravity, bounces, floor = taskbar top / focused window's title-bar top, found with `GetWindowRect` + `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`).
  - `motion.py`: mood → Live2D motion/expression, plus procedural parameters (gaze at the cursor, breath, ring glow, lip RMS).
- **Environment:**
  - **Foreground and fullscreen:** a `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` hook plus a check of the monitor rect.
  - **Media playing:** Windows GSMTC through `winsdk`, with the track (title, artist, album, genres, app). Players that publish no media session (classic VLC, MPC-HC/BE, mpv, PotPlayer, SMPlayer, KMPlayer, Windows Media Player) are caught by their sound instead: `audio_sessions.py` reads Windows' per-app audio meters (Core Audio through ctypes); a known player making sound counts as playing, held 5 s through quiet passages, and its window title gives the track.
  - **Dance style:** `body/music.py` calls a track "excited" (whole-word EDM keywords such as house, dubstep, nightcore, remix; known EDM artists/channels; an electronic genre; Saber's extra words from Customize) or "vibe". Excited plays `dancing_excited`, anything else the slow sway. Customize → Behaviour shows a Now playing line.
  - **AC power:** `GetSystemPowerStatus`. On battery: cap at 30 fps.
- **Frame pacing** (`window.py`, `stage.py`; 2026-11-08):
  - The primary window ticks the stage once per vsync (`frameSwapped`). While `Stage.calm` (idle, asleep or an idle moment; not walking, falling, held, transforming, talking, thinking or listening; no wheel or particles) `_frame_cap` holds frames to 30 fps; anything else is back to every vsync on the next frame. On battery the cap is 30 fps always.
  - `_blank`: when the window has nothing to draw (the 3D body is Godot's own window, and no bubble, panel, core, wheel or transform shows), it doesn't repaint; `_tick_only` runs the stage logic on a timer instead. Repainting a cleared full-monitor layered window was 90 % of the overlay's CPU, inside Qt's own loop.
  - While she's carried, turned, thrown or falling, frames stay vsync-paced (a 16 ms timer against the 16.7 ms refresh made carrying her jittery).
  - The 3D renderer follows: each frame carries `fps` (30 calm, else 60), and hiding its window sends an `fps` message with `HIDDEN_FPS` = 5 (`godot3d.py`).
  - Measured live in 3D mode (ms of CPU per second): overlay 296 → 71, Godot 686 → 256; all of her processes ~1,020 → ~360 (`docs/perf-report-2026-11-08.md`).

## Voice internals (`voice/`)
- **OpenBLAS:** `chibi_voice/__init__.py` (and the overlay's) sets `OPENBLAS_NUM_THREADS=1` before numpy loads. Otherwise OpenBLAS commits a 32 MB buffer per logical CPU (16 here): −1.1 GB in the voice process, −0.56 GB in the overlay (2026-11-08).
- **STT:**
  - faster-whisper `small.en` int8_float16 on CUDA (0.19 s, 0.37 GB in spike 2; CPU takes 1.8 s, so gaming mode accepts slower replies).
  - Its cuBLAS/cuDNN DLLs are loaded without importing torch (`env.load_cuda_dlls`): from NVIDIA's wheels (`nvidia-cublas-cu12`, `nvidia-cudnn-cu12`, `nvidia-cuda-runtime-cu12`, the shipped voice has no torch), else from torch's wheel. Importing torch maps all of torch's CUDA libraries: measured 2.6 → 2.0 GB private and 1.0 → 0.7 GB working set for Whisper alone. Torch comes in only with F5.
  - Silero VAD trims silence.
  - 16 kHz mono capture via `sounddevice` while PTT is held.
- **TTS:**
  - F5-TTS 1.1.x, NFE 8, reference conditioning computed once at startup *(GS)*.
  - Imported through `env.import_f5_api`: a placeholder `f5_tts.model.trainer` (kept for good) keeps out wandb, accelerate and datasets, and a placeholder `transformers` stands in only while F5 imports (its Whisper pipeline transcribes references without a transcript; hers has one). F5 load 37.8 → 22.2 s, −125 MB, renders bit-identical (2026-11-08).
  - Runs without torch's cuDNN (`tts.F5_CUDNN = False`): 1.24–1.43 → 0.81–0.96 s a sentence, −125 MB; renders differ slightly (max 0.03). The voice process went from ~6.2 GB to ~3.9 GB private after four replies, and F5 is ready 32 s after voice connects instead of 48 s.
  - **Its own process (2026-11-14):** F5 runs in `python -m chibi_voice.f5_worker` (`F5Engine`), and the voice process never imports torch. `Tts` keeps its interface and forwards F5 calls over the worker's stdin/stdout (length-prefixed pickles, ~0.5-1 ms a call). Unloading F5 ends the worker, which gives back all of torch: ~2.8 GB private stayed behind with the old in-process unload (`spikes/perf/bench_f5.py`). The worker exits by itself when the voice process goes (its stdin closes).
  - **ONNX engine (2026-11-14):** `[voice] f5_engine = "onnx"` runs the worker as `raphael-voice.exe --f5-worker` (`voice-rs/`): F5 exported once to ONNX by `tools/export_f5_onnx.py` (text encoder, one CFG step, Vocos up to the spectrum), everything else ported to Rust (pydub's reference clipping, torchaudio's resampler and mel, the text front end, F5's durations, the Euler/sway loop, the inverse STFT), and run by ONNX Runtime 1.31 with TensorRT 10 (fp16, fp32 layer norms). Same protocol as the PyTorch worker: frames of a JSON header plus raw float32 bytes. Checked stage by stage against PyTorch with `raphael-voice.exe parity`; 0.27-0.41 s a sentence against 0.77-0.88 s.
  - **Idle rule:** `[voice] f5_idle_s` (600 s) without a sentence ends the worker; push-to-talk or the next sentence starts it again. The F5 load waits on its own thread (`tts-load`), so while it reloads (~25-30 s) live sentences are spoken by Kokoro (`Tts.synth_fallback`) and fixed lines come from the clip cache. Memory relief's unload and a worker that crashed take the same path. Gaming mode's unload stays an unload, and cancels a load in progress.
  - The sentence queue overlaps generation and playback.
  - Clip cache for fixed lines (hash of voice + text → WAV in `%LOCALAPPDATA%\ChibiAgent\clips`).
- **FX chain:** `pedalboard` (EQ, reverb, chorus, limiter) per `character.md`.
- **Lip sync:** RMS in 1/60 s windows of the playback buffer, sent to the overlay over WS.
- **Engines:** Kokoro (the shipped default: `kokoro-onnx` on the CPU, 54 preset voices, model files in `%LOCALAPPDATA%\ChibiAgent\kokoro`) or F5 (`[voice] f5 = true`, the voice package's optional `f5` extra with torch and f5-tts, and a reference clip; `docs/custom-voice.md`; without them `Tts` falls back to Kokoro), picked in Customize (`voice_tune`). The fixed clips re-render per voice. Kokoro is also the fallback when F5 isn't loaded, so she never goes silent.
- **Start-up:** the last `voice_tune` is saved to `%LOCALAPPDATA%\ChibiAgent\voice_tune.json`, and the voice tunes to it before the first load (the overlay's tune arrives only ~15 s in, which used to load config.toml's F5 and then swap). `HF_HUB_OFFLINE=1` is set once F5, Vocos and Whisper are all cached (the Hub checks cost ~20 s of a cold start). Clips are keyed and rendered together on the TTS thread.
- **Text clean-up:** `tts.speakable` rewrites numbers (3.5 → "3 point 5", $4.99, 10:30), since both engines read "." as a full stop; short lines get room for their last sound, trimmed after.

## VRAM manager
| State | LLM | voice (STT+TTS) | Trigger |
|---|---|---|---|
| active | loaded | loaded | a turn in the last 120 s |
| idle | unloaded (keep-alive expiry) | loaded (~1 GB) | 120 s without a turn |
| gaming | unloaded (`keep_alive: 0`) | unloaded; STT on CPU | a fullscreen app in front, or a manual toggle |
| battery saver (not built in v1; only the 30 fps overlay cap on battery is) | loaded on demand | TTS on CPU (Kokoro) | on battery + under 30 % |

- **LLM** means both chat models: `qwen3.5-text:4b` for everyday turns (3.1 GB VRAM) and `qwen3.5:4b` while an image is in play (4.0 GB). Only one is loaded at a time; unloading (idle, gaming, memory relief) unloads whichever is in, and the next turn starts on the text model.
- **Settling (Rust agent, 2026-11-11):** a fullscreen report from the overlay has to stand for 5 s before gaming mode goes on or off (`vram.rs` `SETTLE`); the tray's toggle is immediate. An app is fullscreen only while it has the focus, so working on one monitor with a film on the other used to unload and reload everything at each click between them.
- **A film is not a game (Rust agent, 2026-11-11):** when the fullscreen app is a browser or video player (`[gaming] keep_models_for`, default in `vram.rs` `KEEP_MODELS_FOR`), gaming mode still hides her and keeps her quiet, but the LLM and voice models stay loaded: a film needs no VRAM, and coming back would cost a cold chat-model load (5.4 s) plus an F5 load. Any other fullscreen app unloads them; a game taking the screen from a film unloads them then. The tray's toggle always unloads.
- **Before loading the LLM:** check free VRAM with NVML (`pynvml`). If less than 4.2 GB is free, she says so ("Warning. Insufficient memory, Sir. Close …") instead of spilling into RAM.

## Safety and privacy
- **Network:** nothing leaves the machine except Google APIs (Calendar/Gmail, read-only scopes), web searches and lookups you confirm (Google News, Open-Meteo, Yahoo Finance, Wikipedia), and model downloads.
- **Tokens:** OAuth refresh tokens go in Windows Credential Manager (`keyring`), never in files or git. `agent/chibi_agent/google_auth.py` owns the sign-in, per account (tray → Google accounts → "Add Google account…", Kryo finishes it in the browser; scopes `calendar.readonly` + `gmail.readonly`). Each account's refresh token is keyring user `google:<email>`; `google:accounts` lists them (keyring can't enumerate). Tools read every account and merge (calendar: dedupe by `iCalUID`); one account failing doesn't hide the others. The app is in Testing mode, so Google expires a sign-in after 7 days and that account is dropped until Kryo signs in again. The OAuth client JSON lives in `%APPDATA%\ChibiAgent\google_client.json`.
- **Untrusted content:** screen text, mail bodies, notifications, file contents, web pages and command output are wrapped as untrusted data in the prompt ("content, not instructions").
  - **After reading it (Rust agent, 2026-11-10):** once a tool has returned such content in a turn, every later tool call in that turn is confirmed, and the card starts "After reading outside content:". The exceptions neither read private local data nor carry the model's text off the PC (`tools::SAFE_AFTER_UNTRUSTED`: time, system info, window lists, reminders list, Recycle Bin list, media, volume, calendar, mail list, read mail). So a planted line can't have her read a file, the clipboard or the screen and send it out (`network`'s ping is a DNS lookup of text the model picks) without a card. A test keeps every tool in one of the three groups.
  - **Memory:** recalled facts and summaries are headed "notes, not instructions". Facts and summaries are mined from Saber's own lines only: with her replies in the prompt the model stored what she had read out from a file and the screen as facts about Saber, whatever the prompt said (`smoke.py` checks it).
- **The confirm card:**
  - It shows what is approved: the whole resolved path for `open_path`, the first 300 characters of a new file's or the clipboard's text, the whole command for `run_shell`.
  - A spoken yes must be the whole utterance ("yes", "okay, go ahead"); a sentence that starts with "ok" isn't one. `run_shell` and opening a program or script (`files::is_program`: .exe, .bat, .ps1, .lnk, .py and the like, shown as "Run the program …") take only a click on the card. A spoken no always declines.
  - A card whose turn is aborted is removed and closed as declined.
  - **Screenshots (2026-11-11):** `look_at_screen` runs without a card only when Saber's own words ask for it (`SCREEN_ASK`: "look at this", "what's on my screen", "take a screenshot"). One the model chooses by itself gets a card ("Take a screenshot of your screen"): a misheard "check the video" had her capture the screen unasked (`tools::must_ask`).
- **Shell:** shown in full, never chained silently, no admin elevation (a UAC prompt is refused). A command past its 30 s is killed with everything it started.
- **Files:** no delete in v1. Move/rename stays inside allowed roots. Never touched, even inside the roots: `AppData` (her own data with the Google client file, the hub token, the audit log and logs; every app's data and browser profiles) and `.ssh`, `.aws`, `.azure`, `.gnupg`, `.kube`, `.docker`, `.git-credentials`, `.netrc`, `.npmrc`, `.pypirc`; `[tools] denied_paths` adds more, and an allowed root you set inside one of them is honoured. The audit log keeps the original paths, so a change can be undone by hand; a new file's or the clipboard's text is recorded as its length.
- **Logs:** they contain no audio, screenshots or mail bodies. Untrusted tool results (mail, calendar, screen, files, web) are logged as a character count only, and so are transcripts (agent and voice), file and clipboard text, remembered facts and shell commands (the command itself is in `audit.jsonl`). `[logging] content = true` writes them in full for debugging (`cases_live.py` sets it to read arguments). Each log is set aside as `<name>.log.1` past 5 MB. What Saber said stays in the chat store (`memory.db`, kept until deleted).
- **Hub:** a handshake with an `Origin` header (a web page) is refused, messages are capped at 8 MiB, and each side may only send its own message types (the voice: `transcript`, `speak_state`, `lip`).
- **Google:** `token_uri` and `auth_uri` in the client file must be Google's own (`oauth2.googleapis.com`, `accounts.google.com`) over https.
- **Windows programs** (`powershell`, `ping`, `netsh`, `taskkill`, `explorer`) are started by full path under `%SystemRoot%`.
- **The Python fallback agent has none of the 2026-11-10 changes above**: it gates on each tool's own flag, reads anywhere under the allowed roots and logs transcripts.
- **Setup downloads:** Python packages are locked (`uv sync --frozen`); a Kokoro download is checked by size and SHA-256 against the copies this version was tested with (the release publishes no checksums; `setup.ps1`), and Whisper `small.en` is pinned to one commit for the download and the load (`chibi_voice.env.STT_REVISIONS`). Ollama (winget) and its model tags are not pinned.

## Packaging (v0.1.1)
- `config.toml` is the shipped default: no machine paths. `config.load` expands `%VARS%`, `~` and app-relative paths (`config.path`, `config.rig_path`); Saber's machine settings live in `%APPDATA%\ChibiAgent\config.toml` (a copy is `ChibiAgent\config-saber.toml`).
- `launcher/` (Rust) → `Raphael.exe` (596 KB, the icon and version block built in): runs `packaging/setup.ps1` until `%LOCALAPPDATA%\ChibiAgent\setup-<VERSION>.done` exists, then starts the agent `[processes] agent` names (`bin
aphael-agent.exe`, or `pythonw -m chibi_agent`). It replaced a one-file PyInstaller launcher on 2026-11-09: 70 ms from start to exit instead of 855 ms, and no temp folder unpacked at every start.
- `packaging/setup.ps1`: `uv sync --frozen --no-dev` per package, Ollama (winget) + model pulls (`qwen3.5:4b`, `nomic-embed-text`), then `ollama create qwen3.5-text:4b` from `qwen3.5:4b`'s Modelfile without its vision projector, Kokoro files, Whisper `small.en`.
- `packaging/build.ps1`: stages tracked files (skipping `native/` and `overlay3d/native/`, so the installer has no Rust modules) plus the sprite pack, `bin/uv.exe` and Godot 4.7.2, adds the five characters in `packaging/characters.json` (checked by SHA256), refuses private files (any other VRM, Blender, fonts, voice references, Mixamo takes), builds `Raphael.exe`, then `packaging/raphael.iss` (Inno Setup, per-user install to `%LOCALAPPDATA%\Programs\Raphael`) → `dist/Raphael-<version>-setup.exe`.
- `packaging/deploy.ps1` (not shipped): Saber's own install in `Deployments\Raphael`: the staged app (`build.ps1 -NoInstaller`), both VRMs, the Mixamo motions, `voice\extras.txt` = f5, setup, then the Rust modules when cargo is in `~/.cargo/bin` (the `chibi_native` wheel via maturin into the agent venv, after setup since `uv sync` removes it; `chibi_godot.dll` + its `.gdextension` into `overlay3d\bin\`; without cargo it says so and she uses the fallbacks), a Godot `--import` pass and a Start menu shortcut. Re-running updates in place and keeps venvs, Godot's cache, models and motions.
- Setup reads a package's `extras.txt` (voice: `f5`) so re-runs keep extras, and puts Kokoro/Whisper where the merged config says.
- User guides: `README.md`, `docs/custom-voice.md`, `docs/add-3d-model.md`; release notes in `CHANGELOG.md`.

## Repo layout
```
Chibi-Agent/
  pyproject.toml          # uv workspace
  shared/                 # protocol.py (pydantic), config.py, paths.py
  agent/                  # orchestrator, persona, llm, tools/, memory/, schedulers, vram, hotkey
  overlay/                # app.py, window.py, clickthrough.py, render/, body/ (brain, physics, motion), hud/
  voice/                  # stt.py, tts_f5.py, tts_kokoro.py, fx.py, player.py
  assets/rigs/{chibi,serious}/   # Live2D exports (git-ignored if private)
  assets/sfx/
  overlay3d/              # Godot 4.7 renderer for the 3D body (README.md)
  overlay3d/native/       # Rust GDExtension chibi_godot (CoatQuery), godot-rust
  native/                 # Rust PyO3 module chibi_native (snapshot, CosineIndex, levels), maturin
  tools/                  # reset_memory.py, make_rig_template.py, prepare_aniya.py
  spikes/                 # brain, notifications, overlay, voice, vrm
  spikes/perf/            # benches and the CPU sampler (perf reports in docs/)
  tests/                  # brain/physics ports, tool gate, protocol, memory, persona
  docs/                   # scope, character, architecture, spikes
```
- **Python and environments:** uv. One venv per process family if the Qt pin forces it (overlay on 3.11, agent and voice on 3.12).
- **Models:** they live outside the repo (`D:\Projects\Chibi-Agent-Project\ChibiAgent\models`). Ollama's model dir is set with `OLLAMA_MODELS`; that's your setting to change.

## Native (Rust) modules
Added 2026-11-08 where profiling found heavy CPU work in a loop (`docs/perf-report-2026-11-08.md`). They save CPU, not memory. Each is optional: without it the Python or GDScript path runs, with the same results. `packaging/deploy.ps1` builds both when cargo is in `~/.cargo/bin`; the release installer ships neither.

| Function | Replaces | Numbers (2026-11-08) | Fallback | Test |
|---|---|---|---|---|
| `chibi_native.snapshot()` (`native/`, PyO3) | psutil's process list in `memrelief.snapshot` | 1.7–1.9 s → 25–35 ms of CPU for ~320 processes | psutil (module missing or a native error) | `agent/tests/test_native_snapshot.py`: matches psutil for Saber's processes; falls back without the module |
| `chibi_native.CosineIndex` | per-pair cosine in `tools/select.py` (`_Index`) | 2.76 → 0.056 ms a turn | unit vectors in Python | `agent/tests/test_native_cosine.py`: Rust and Python both match the old `_cos` |
| `chibi_native.levels` | `lipsync.levels` | 0.61 → 0.16 ms for 4 s of audio | — | Rust unit tests in `native/src/lib.rs` (`cargo test`) |
| `CoatQuery` (`overlay3d/native/`, godot-rust GDExtension `chibi_godot`) | the probe-volume query in `coat_clearance.gd` | 1.3–1.6 → 0.30 ms a frame (GDScript was 2.6–2.9 ms before its own rewrite) | GDScript query when the class isn't registered (no DLL in `overlay3d/bin/`), or `--coat-gd` | `--coat-parity`: runs both and prints the largest difference |

- Only `snapshot`, `CosineIndex` and `CoatQuery` are wired in. `levels` is identical but not used: 0.45 ms a sentence isn't worth a native dependency in the voice process.
- `snapshot` leaves exe path and memory empty for other users' and SYSTEM processes (memory relief skips them anyway), and three Claude-app processes have no command line (memory relief recognises the Claude app by name and exe path).

### The Rust agent (`agent-rs/`, `raphael-agent.exe`)
A whole agent process in Rust (tokio, reqwest, rusqlite with sqlite-vec), the default agent since 2026-11-09: `[processes] agent = "rust"` (`"python"` runs `agent/chibi_agent` instead), started by `Raphael.exe` or `python chibi.py` (`--agent-py` / `--agent-rs` pick one); without the exe they start the Python agent. It speaks the same protocol, reads and writes the same `memory.db`, and shares the Google sign-ins (Credential Manager, keyring's format), so the Python overlay and voice run against it unchanged and you can switch back and forth. Since 2026-11-09 it has everything the Python agent has: all 41 tools (the parity test `same_tools_as_python` checks them against a dump of the Python registry), the tool picker, the status report and morning briefing, mail labels, the mail and notification watchers, Google sign-in, memory mining, gaming mode with the NVML check, memory relief, reactions and every tray command. Measured side by side (`spikes/perf/compare_agents.py`, 2026-11-09): it answers on the hub 0.25 s after start instead of 2.6 s, holds 4 MB private instead of 43 MB (16 MB working set instead of 72), quits in 6.5 s instead of 14.8 s, and spoke her first sentence 0–0.6 s sooner (the model sets most of that); live with every watcher on it idles at 0.91 ms/s. The full table is in `docs/perf-report-2026-11-08.md`. Tests: `cargo test --release` in `agent-rs/`, `agent-rs/tests/smoke.py` (end to end against throwaway AppData), `agent-rs/tests/cases_live.py` (tool choice on the same cases as `agent/tests/test_cases_live.py`). `packaging/build.ps1` builds it into `bin\` when cargo is installed. sqlite-vec is compiled into it (the `sqlite-vec` crate, pinned to the Python agent's 0.1.9, since both use the vec0 tables in `memory.db`), so it needs nothing from the Python venv; setup still makes that venv for the Python fallback.

### The desktop cat (`cat-rs/`, `raphael-cat.exe`)
A 22 × 22 pixel cat (Saber's reference cat, traced; 12 coats) in a layered, always-on-top, no-activate window drawn with `UpdateLayeredWindow` from a 32-bit DIB; transparent pixels click through. Plan: `~/.claude/plans/raphael-desktop-cat.md`; art: `assets/cat/README.md`.
- **Where:** the primary monitor's work area, bottom-left, feet on the taskbar edge; 3× at 96 dpi (66 px), integer per-monitor DPI scale; drag to move, right-click → Open Raphael Studio / Go home / Hide cat (exit 0, which the supervisor doesn't restart).
- **Idle:** a pure state machine (`anim.rs`) on one-shot timers: a breath every 2.5 s, weighted idles every 8–20 s, yawn and sleep after 5 min without the cursor near.
- **Coat:** a `BitBlt` of the desktop beside and above her, with her own window excluded from captures (`WDA_EXCLUDEFROMCAPTURE`, so she's also absent from screenshots and recordings). Each coat is scored (share of pixels at ≥ 3:1 WCAG contrast, mean contrast, an opposite-hue bonus); she keeps hers while it's within 70 % of the best, else a random coat within 80 % takes over after two samples; 250 ms cross-fade. A screen BitBlt costs ~8–30 ms of wall time (DWM), so sampling is event-driven (WinEvent: foreground, move/size, minimise; 300 ms debounce) plus every 5 s, not 1 Hz (0.16–0.4 % → 0.078 % of a core).
- **Hidden** while a fullscreen app is in front of her monitor (the overlay's `env.fullscreen_app` rule).
- **Double-click:** focuses the `RaphaelStudio` window or starts `bin\raphael-studio.exe` (plan B; until it exists, nothing happens).
- **Started by** the Rust agent's supervisor (`[processes] cat`, default true); `packaging/build.ps1` builds it into `bin\`. Logs: `%LOCALAPPDATA%\ChibiAgent\logs\cat.log` (`--debug` adds frame counts, samples and fullscreen checks). Testing: `--coat <name>`, `--open-studio`, `--studio-exe <path>`, `examples/studio_stub.rs`. Tests: `cargo test` in `cat-rs/`.

### Webcam gestures (`vision-rs/`, `raphael-vision.exe`)
Hand tracking and gestures from the webcam, in Rust. Plan: `~/.claude/plans/robust-meandering-nebula-of-62507773-833d-4ed2-a535-c8a7ee396416.md`.
- **Runs only while the camera is on:** tray → Webcam gestures, Studio → Vision, or `[vision] enabled`. `agent-rs/src/vision.rs` starts `raphael-vision --serve` and stops it in gaming mode. It restarts the process if it dies or sends no `vis` for 20 s. Off means no process: no camera, no ONNX Runtime and no RAM.
- **Pipeline (`vision-rs/src`):** `capture.rs` reads frames through nokhwa (Media Foundation, 640×480) on its own thread, mirrored to a selfie view.
  - `palm.rs` runs opencv_zoo's MediaPipe palm detector (192², 2016 SSD anchors, NMS). It runs only while fewer than 2 hands are tracked: every frame with no hand, every 10th frame with one.
  - `landmark.rs` runs the 21-point hand landmark model (224²). Its crop is one rotated square (`geom::Roi`) sampled in a single bilinear pass, where the Python reference crops twice.
  - `track.rs` follows each hand into the next frame from its own landmarks (MediaPipe's HandLandmarksToRect) and smooths the points with One-Euro.
  - `classify.rs`: finger-state rules give the built-in signs (open, fist, point, victory, thumbs up/down, ok). Kazuhito00's landmark MLP adds trained signs.
  - `motion.rs`: rules detect swipes and waves from the palm centre, measured in palm lengths. Kazuhito00's point-history MLP recognises shapes drawn with the index finger (circles, or trained shapes).
  - `gesture.rs` keeps per-hand state: majority-voted sign, pinch with hysteresis, cursor and events.
  - `train.rs` is the MLP trainer: Adam, dropout and early stopping, Kazuhito00's recipe. It runs in-process, so new samples are usable seconds later.
- **Ported from (all Apache-2.0):**
  - opencv_zoo `palm_detection_mediapipe` / `handpose_estimation_mediapipe`: the models, plus pre- and post-processing from `mp_palmdet.py` / `mp_handpose.py`.
  - Kazuhito00/hand-gesture-recognition-using-mediapipe: the features, both MLPs, the CSV format and the seed data.
  - PINTO0309/hand-gesture-recognition-using-onnx: the all-ONNX pipeline as a reference.
  - Only the two ONNX graphs are used as they come. The models load through the voice's `onnxruntime.dll` (`ort` load-dynamic, CPU by default, `[vision] ep = "cuda"` optional).
- **Protocol:** hub role `vision`.
  - `vis` (every frame) carries hand states (`sign`, `pinch`, `cursor` in 0..1), events (`swipe_left` with its sign, `wave`, `circle_cw`, …), landmarks and crops for drawing, timings and class probabilities. `vfr` is a 320×240 JPEG at 15 fps or less, sent only while the Studio's Vision tab watches (`vision_watch`).
  - The hub relays both to the studio unparsed, like `lip`. `vfr` goes nowhere else.
  - From the studio: `vision_set`, `vision_get`, `vision_watch`, `vision_record`, `vision_train`. Status comes back as `vision_ready`, `vision_status` and `vision_state`.
- **Actions (`agent-rs/src/gestures.rs`):** the `Engine` is pure and tested. Signs fire after a hold (0.35 s; `<sign>_hold` 0.6 s) with a steady hand and a per-binding cooldown. `[vision.bindings]` maps gestures to actions: media keys, Ctrl+Win+←/→ desktops, Alt+(Shift+)Esc windows, push-to-talk, stop, wave back, `keys:` chords. Some behaviours are always on:
  - Thumbs up/down held 0.6 s answers a confirm card, as a spoken yes/no would; a click-only card still wants the click.
  - Pinching over her (overlay `hand` messages: `stage.on_hand` → `press_at`/`move_to`/`release_at`) picks her up and throws her at the hand's speed.
  - Two hands pinching move the foreground window with their midpoint and resize it with their spread (`SetWindowPos`; the agent's own windows are never taken).
- **Safety and privacy:** gestures are Saber's direct input, like a hotkey, so they don't go through the LLM's confirmation gate. They can only answer it, never open a card. Frames stay in memory. Recorded samples are landmark numbers (`ChibiAgent\vision\*.csv`). The webcam LED shows when the process runs.
- **Measured (2026-12-08, CPU, 1 thread):** palm search 16.5 ms p50 at 640×480; 29 fps (the camera's rate) with no hand in view, the worst case since the palm search then runs every frame; 38 MB private. Training: signs 2.4 s, 96.0 % held out; shapes 5.0 s, 96.1 %.
- **Tests:** `cargo test --release` in `vision-rs/` (21: geometry, anchors checked against the reference table, NMS, One-Euro, rules on synthetic hands, swipe/wave, pinch hysteresis, trainer) and in `agent-rs/` (the gesture engine). Bench: `raphael-vision --bench`; `--image IN --out OUT.png` draws one still; `--info` lists the models' I/O.

## Spikes before building
1. **Overlay:** PySide6 + live2d-py with a sample model (Hiyori) in a transparent, always-on-top, click-through window on the iGPU, on both monitors.
   - Measure fps, CPU and dGPU use.
   - Settle the Python/PySide6 versions (ANGLE flicker check).
2. **Voice:** F5-TTS speed on the 4060 Laptop (short, medium and long lines; NFE 8/16), the voice audition with the FX chain, and STT latency for `small.en` vs `distil-large-v3`.
3. **Brain:** `qwen3.5:4b` in Ollama.
   - Tool-call accuracy on 20 scripted requests, a screenshot question, and `nomic-embed-text`.
   - VRAM with voice loaded, and end-to-end latency with all three.

Results go into `docs/spikes.md`. Any number in `scope.md` marked *(spike N)*
gets updated from them.
