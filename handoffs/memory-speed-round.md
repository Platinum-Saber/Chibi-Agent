# Handoff: memory and speed round (2026-11-11)

**Goal:** cut Raphael's idle private memory and her time to first/last word, measure-first, per the plan in `C:\Users\User\.claude\plans\composed-humming-wozniak.md` (steps 0-6).

## Decisions
- Branch `perf/memory-speed`, one commit per step, keep a change only if its number improves; numbers go in the perf report.
- F5 moves to its own worker process and is dropped after idle time (`[voice] f5_idle_s = 600`), Kokoro/clips speak while it reloads.
- Gaming mode follows a fullscreen app only after it has stood 5 s; a film (browsers/players) keeps her models, a game frees them; the tray toggle is immediate.
- Dropped after measuring: live2d lazy import (0.3 MB), `_fix_duration` caching (3 ms), prompt-prefix reordering (Ollama re-evaluates everything).
- Proposed, **not yet confirmed by Saber**: drop step 2 (in-process embeddings); the embedding runner is 408 MB, not 1.2 GB. Prefer a shorter keep-alive.
- Screenshots the model chooses now need a card (on `main`, deployed).

## Files that matter
- `docs/perf-report-2026-11-11.md`: step 0 baseline (start-up, turns, live per-process memory) and the gaming-mode finding.
- `agent-rs/src/vram.rs`: `SETTLE`, `KEEP_MODELS_FOR`, `Vram::report/settled/wants`, `freed()`.
- `agent-rs/tests/smoke.py`: end-to-end test; new Fullscreen checks after the tray gaming check.
- `config.toml`: new `[gaming] keep_models_for`.
- `voice/chibi_voice/tts.py`, `main.py`: where step 1's F5 worker goes (`Tts`, `VoiceApp`).
- `spikes/perf/`: `compare_agents.py`, `cpu_sample.ps1`, `bench_f5.py`.

## State
- `main` = `db0a28a`, pushed, deployed to `Deployments\Raphael` (2026-11-11 14:55).
- `perf/memory-speed` tip `f87f800`: not merged, pushed or deployed. 89 unit tests pass.
- **Smoke run on `f87f800`: SOME FAILED.** The four new Fullscreen checks pass; the existing "gaming mode on and off from the tray" check failed (it passed on `db0a28a`). Cause not investigated: suspect the rewritten `update()` in `vram.rs` (manual path: `State`, `Visibility`, voice `unload all`, then `State` off within 30 s), or timing.
- **Half-done:** `docs/architecture.md` and `CHANGELOG.md` don't mention the film rule; the perf report's "Left open" line about browser video is stale.
- Missing from the baseline: a true idle sample (10 quiet minutes, Raphael started by Saber).
- Baseline facts to design against: all of her 13.3 GB private (chat runner 5.9-6.9, voice 5.0, Godot 0.6, embed 0.4, overlay 0.3), commit 27.9 of 30.4 GB; overlay needs 12.6 s to its first log line; Godot runs render scale 2.0 + MSAA 2; Whisper's load starts ~18 s late; a fresh-process F5 load took 45.6 s in one cold sample.
- Known gaps, not fixed: memory relief still skips during a film; the injected-email case in `cases_live.py` passed 3/5 on the security branch and was never repeated on `main`.

## Gotchas
- Never start Raphael from the Claude app (AppData is virtualized). Real logs: `//localhost/C$/Users/User/AppData/Local/ChibiAgent/logs`.
- The Bash tool halves backslashes and mangles non-ASCII in heredocs: edit Rust with the Edit tool. Use absolute paths in shell commands.
- Deploy with `packaging\deploy.ps1` only when Raphael is quit. Tests need Ollama up (`OLLAMA_MODELS=D:\Projects\Chibi-Agent-Project\ChibiAgent\ollama`).

## Next step
On `perf/memory-speed`: rerun `cd agent && uv run --no-sync python ../agent-rs/tests/smoke.py` (the release exe is already the `f87f800` build) and find why the tray gaming check fails: print which of `on`/`hid`/`unl`/`off` is missing. Fix, then update the two docs and the report line, commit. Then ask Saber about dropping step 2 and start step 1 (F5 worker process).
