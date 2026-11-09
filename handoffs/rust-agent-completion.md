# Completing the Rust agent (agent-rs → the default agent)

**Goal:** bring `agent-rs/` (`raphael-agent.exe`) to feature parity with the Python agent (`agent/chibi_agent/`), so it can become the default and the Python agent can be retired. The overlay and voice stay Python: Qt, live2d-py and F5-TTS have no practical Rust path. They already talk to the Rust agent unchanged, through the same protocol.

**Why:** Saber's goal is speed and RAM (memory note `optimization-goal`). Measured live on 2026-11-08 (`docs/perf-report-2026-11-08.md`, "phase B"):

| | Python agent | Rust agent |
|---|---|---|
| Private memory | 46 MB | 6 MB |
| CPU while idle | ~1 ms/s | ~0 ms/s |
| Start → voice connected | 3.1 s | 1.7 s |

Reply speed is set by the model and the voice, not the agent.

## Decisions so far (2026-11-08)
- **Measure, then keep:** a Rust version replaces Python only if it's faster or lighter. With the Python agent, small calls into Rust lost to Python's C code (`re`, pydantic-core, numpy): the briefing composer, sentence splitter, orchestrator patterns and lip message all measured slower. Inside the Rust agent there's no Python boundary, so ported logic runs natively there.
- **Same protocol, no overlay/voice changes:** messages are `shared/chibi_shared/protocol.py`'s JSON. Pydantic uses `extra="forbid"`, so the Rust agent must never send a field the protocol doesn't define. `agent-rs/tests/smoke.py` decodes everything it sends.
- **Same data:** `%APPDATA%\ChibiAgent\memory.db` (sqlite-vec compiled in since 2026-11-09: the `sqlite-vec` crate, pinned to Python's 0.1.9), the same tables (the schema is created if missing), WAL mode, and `config.toml` merged with `%APPDATA%\ChibiAgent\config.toml`.
- **Opt-in until parity:** the "Raphael (Rust agent)" Start menu shortcut (made by `deploy.ps1`), or `[processes] agent = "rust"` (which `Raphael.exe` honours), or `python chibi.py --agent-rs`. The normal "Raphael" stays on the Python agent.
- **Windows GUI-subsystem exe:** no console. It quits from the tray (`command quit`), with no Ctrl+C handler.
- **Reminder times:** `native/src/when.rs` is shared by both crates. It matches dateparser for her phrases, except dateparser's year-end bug (a time on 31 Dec that rolls to tomorrow becomes 1 Dec of the next year), which Rust gets right. Unknown phrases currently fail ("could not understand") instead of falling back to dateparser.

## State (main @ 1b85245, pushed)
- **In `agent-rs/src/`:**
  - `hub.rs`: `run.json` and the token, lip relay.
  - `supervisor.rs`: kill-on-close job, backoff, Ollama breakaway.
  - `hotkey.rs`: `WH_KEYBOARD_LL` hold-to-talk.
  - `llm.rs`: streamed chat, text/vision routing, warm, embed.
  - `memory.rs`: recall, remember, conversation log, reminders.
  - `tools.rs`: get_time, open_app, remember, recall_memory, set_reminder, look_at_screen, run_shell.
  - `screen.rs`: GDI capture.
  - `orch.rs`: the turn loop, gate, markers, URGENT, claim nudge, barge-in, reminders loop.
  - `util.rs`: config, log (`agent.log`, `chibi_agent_rs.*`), message envelopes.
- **Tested:**
  - `cargo test --release` (8 tests);
  - `agent-rs/tests/smoke.py`, run from `agent/` with `uv run --no-sync python ../agent-rs/tests/smoke.py`: throwaway AppData, a fake overlay and voice, needs Ollama; all pass;
  - live: a question, remember, a reminder, look at the screen; all worked.
- **Not in it yet:** see the plan below.
- **Related fixes already in main:**
  - the overlay startup crash (Qt QRhi on the monitor hop): fixed in `overlay/chibi_overlay/main.py` / `window.py`;
  - faulthandler is on in the overlay;
  - `sprites._alpha` use-after-free: fixed.

## Plan (each step: commit before and after; parity test; extend smoke.py; deploy; Saber checks live)
1. **Done 2026-11-09 (2c2630a..c3cb788), awaiting Saber's live check after deploy.** `agent-rs/src/tools/` has all 32 local tools; `same_tools_as_python` checks them against `agent-rs/tests/registry.json` (regenerate it with a `tools.load_all()` dump if the Python registry changes). Also added: runner.py's per-tool timeouts, the 4000-char cap and `audit.jsonl`. Differences from Python: search_files doesn't use the Search index (a walk is faster here), and connections are listed IPv4 first. `system_info` now takes several parts (`"battery, ram"`, `"cpu and gpu"`) in both agents; before, that returned "Nothing to report.". The original step 1 was:
   **Remaining local tools** (`agent/chibi_agent/tools/*.py` → `agent-rs/src/tools/`, split `tools.rs` into modules). Same names, descriptions, parameters, `side_effect`/`confirm` and summaries as the Python registry:
   - `apps.py`: close_window, focus_window, arrange_window (EnumWindows, SetForegroundWindow, MoveWindow);
   - `system.py`: system_info, running_apps, focused_window (port psutil-style data from `native/src/win.rs` and `lib.rs` `procs`);
   - `clipboard.py`: get/set_clipboard;
   - `media.py`: media, set_volume (media keys; Core Audio endpoint volume);
   - `files.py`: search_files, grep_files, list_folder, read_file, open_path, create_folder, create_file, move_file, copy_file. Keep `allowed_roots`, never overwrite, no delete (house rule), and mark contents as untrusted;
   - `recycle_bin.py`: recycle_bin (list), recycle_bin_action (open/restore via the Shell namespace, no empty);
   - `network.py`: network (connections by process, rates, ping, Wi-Fi);
   - `memory_tools.py`: list_reminders, cancel_reminder, forget_memory;
   - `open_app`: add difflib-like close matching (a SequenceMatcher-ratio port, cutoff 0.6).
2. **Done 2026-11-09, after Saber's first live test** (most tool requests got no tool call with all 32 schemas sent): `agent-rs/src/tools/select.rs` (Python's families and descriptors, CORE, PREV_WEIGHT, sticky turns, margin/min_sim, warmed at startup) and the CANT/WIDEN retry in `orch.rs`; the turn context now names the user folder in both agents (she guessed `C:\Users\Saber`). Reactions (`reactions.py`, from step 9) are ported too: pokes, lifts and idle moments speak again. Smoke: 2 of 3 runs called every tool; the misses were the model's (words instead of `list_folder`, `run_shell` for a screenshot). The original step 2 was:
   **The tool picker** (`tools/select.py`): families, CORE, sticky turns, margin/min_sim, the retry with every tool on CANT/WIDEN. Embed the family descriptors once (`llm.embed`), cosine as in `native/src/lib.rs` `CosineIndex`. Then port `persona.system_prompt(partial=True)` and `_LOOKUPS`.
3. **Done 2026-11-09 (82f7220):** `agent-rs/src/tools/web.rs`; online, the five lookups match Python's text word for word. **Web tools** (`tools/web.py`): open_url, web_search, news (Google News RSS), weather (Open-Meteo), price (Yahoo Finance), look_up (Wikipedia, with `[web] contact` in the User-Agent). Each is confirmed and its results untrusted. `agent/tests/test_web.py` has the expected parsing.
4. **Done 2026-11-09 (3e59009):** `mining.rs`; at quit the rest is mined before the models unload. **Memory mining** (`memory/__init__.py` `extract_due` / `_extract`, `EXTRACT_PROMPT`/`EXTRACT_SCHEMA`): every 60 s, conversations quiet for `IDLE_S`, via `complete_json` (add to `llm.rs`: `format` = schema, temperature 0.2).
5. **Done 2026-11-09 (d630dab):** `briefing.rs`, `mail_labels.rs`, `report()`; test_briefing/test_mail_labels ported. **Mail labels and briefing** (`mail_labels.py`, `briefing.py`, the `BRIEFING` pattern in `orchestrator.py`, `report()`): the label rules (port `native/src/agent.rs` `rules_*`) plus the one-mail model prompt; the composer (`briefing.compose`, `urgent_sentences`). Python's tests (`agent/tests/test_briefing*.py`, `test_mail_labels*.py`) give the expected outputs; port them as Rust tests. Reuse the deleted Rust composer from git history (`ab1f46d`, `native/src/agent.rs`) as a start: it had 2,000 randomised briefings identical.
6. **Done 2026-11-09 (c8e2ff8):** `google.rs`, `tools/google.rs`; Credential Manager entries checked both ways against Python keyring. Not yet tried live: needs Saber to sign in from the tray. **Google** (`google_auth.py`, `tools/_google.py`, `calendar.py`, `gmail.py`):
   - the OAuth desktop flow with the loopback redirect;
   - refresh tokens in Credential Manager (`keyring` service `ChibiAgent`, users `google:<email>` and `google:accounts`; use `CredReadW`/`CredWriteW` so Python and Rust share them);
   - `calendar.readonly` + `gmail.readonly`, every account in parallel;
   - the tray's Google commands and `State.google_accounts`.
7. **Done 2026-11-09 (9e54633, c8e2ff8):** `notify.rs` (14 real toasts read), `mailwatch.rs` (mail poll, warnings, morning briefing). **Watchers** (`mailwatch.py`, `notifywatch.py`):
   - Gmail every 5 min, plus urgent-mail announcements (quiet hours) and the morning briefing (`[briefing]`);
   - Windows toasts every 60 s (port `native/src/toasts.rs`), labelling ≤5 per poll with the model, then rules, the `cloud` message and `notif_access` in State;
   - the tray's `notif_access` command (request access, else open `ms-settings:privacy-notifications`).
8. **Done 2026-11-09 (2586e4a):** `vram.rs`, `memrelief.rs`, `procs.rs`; gaming mode checked in smoke.py; memory relief unit-tested only (it acts above 90 % RAM). **Memory relief and gaming mode** (`memrelief.py`, `vram.py`): RAM hysteresis, unloading her own models, F5 unload via `load{unload,tts,reason:"memory"}`, working-set trims, the offer-to-close through the gate (port `native/src/win.rs` + `lib.rs` `procs`), fullscreen → gaming mode (unload both models and the voice; reload on push-to-talk if it fits, NVML free-VRAM check).
9. **Done 2026-11-09 (485bf6d):** `control.rs`; restart fixed (it died inside the job). **The rest of the controller** (`control.py`, `reactions.py`, `main.py`):
   - memory_list/memory_delete (`MemoryItems`), autostart_on/off (the Startup shortcut), voice_test, toggle_visible, gaming_on/off;
   - React → cached voice clips (`shared/chibi_shared/reactions.py` lines and cooldowns);
   - restart via CREATE_BREAKAWAY_FROM_JOB or WMI, as in Python's `main.py`;
   - the single-instance mutex.
10. **Done 2026-11-09:** `agent = "rust"` in config.toml; Raphael.exe and chibi.py start it (Python if the exe is missing; `--agent-py`); build.ps1 builds it into `bin\` with cargo; deploy dropped the separate shortcut. sqlite-vec is compiled in (no `vec0.dll` from the venv). Still optional: stop making the agent venv if the Python fallback is dropped. **Switch the default:** `[processes] agent = "rust"` in `config.toml`, and `build.ps1` ships `raphael-agent.exe`: build it in the installer build and keep `vec0.dll` (it lives in the agent venv today; ship it beside the exe and drop the agent venv from setup once nothing else needs it). Update `README.md`, `docs/architecture.md`, `CHANGELOG.md` and the wiki (`docs/wiki/architecture.md`, then `python docs/wiki/tools/publish_wiki.py`).

## Testing and running
- **Builds:** `agent-rs`: `cargo build --release`, with `~/.cargo/bin` on PATH (PowerShell: `$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"`). `native`: `uvx maturin build --release -o target/wheels -i ..\agent\.venv\Scripts\python.exe`, then `uv pip install --reinstall` the wheel into the agent, voice and overlay venvs.
- **Never test against the live run.json or memory:** set APPDATA/LOCALAPPDATA to a temp folder, as `smoke.py` does, or you knock the running Raphael's overlay off its agent.
- **Processes started from the Claude app write AppData into the MSIX cache:** read Saber's real logs at `//localhost/C$/Users/User/AppData/Local/ChibiAgent/logs/` (`agent.log`, `overlay.log`, `voice.log`, `godot3d.log`).
- **Deploy:** Saber quits from the tray, then `powershell -File packaging\deploy.ps1` (builds `chibi_native`, `chibi_godot` and `raphael-agent`, and refreshes the "Raphael (Rust agent)" shortcut). Then Saber starts the right shortcut.
- **Measure:** `spikes/perf/cpu_sample.ps1` (idle CPU per process), `spikes/perf/bench_rust_modules.py`, `spikes/perf/bench_chat_load.ps1`. Add each step's result to the perf report.
- **House rules** (repo `CLAUDE.md`): every side-effect tool goes through the confirmation gate; no file deletes; the voice-clone files never go into git.

## Files
- `agent-rs/`: the Rust agent (`src/*.rs`, `tests/smoke.py`).
- `native/src/`: `chibi_native` (PyO3): `agent.rs` (label rules, `when_parse`), `when.rs` (shared), `win.rs`, `toasts.rs`, `sprites.rs`, `lib.rs` (snapshot, CosineIndex, levels).
- `overlay3d/native/`: `chibi_godot` (coat clearance).
- `agent/chibi_agent/`: the Python agent to port (`tools/`, `memory/`, `mailwatch.py`, `notifywatch.py`, `briefing.py`, `mail_labels.py`, `memrelief.py`, `vram.py`, `control.py`, `reactions.py`, `google_auth.py`, `main.py`), and its tests in `agent/tests/`.
- `docs/perf-report-2026-11-08.md`: every measurement and what was kept or reverted.
- `launcher/raphael.py`, `chibi.py`, `packaging/{deploy,build}.ps1`: the switches.
