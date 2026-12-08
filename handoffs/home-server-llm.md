# Handoff: Raphael's LLM on the home server (2026-12-08)

**Goal:** run her chat model and embeddings on the home server (`dummy`, RTX 3050 Ti 4 GB) to save laptop RAM and VRAM, with the laptop taking over automatically.

## Decisions
- Chat, `complete_json` and embeddings go to the server; vision stays on the laptop (`vision_on = "local"`). On the server vision was 21 tok/s against 60, and it would evict the text model.
- Model stays `qwen3.5-text:4b` with `num_gpu 99` (100% on the GPU, 53 tok/s). It scored 32/32 on 16 hard turns × 2. Qwen3.5-9B (18/32, made up answers, 10 tok/s) and Gemma 4 E4B (28/32, skipped `remember`) were rejected; their files are deleted.
- Transport: an SSH tunnel the agent supervises (`127.0.0.1:11436` → server `127.0.0.1:11435`). Hosts: Ethernet `169.254.10.1`, then Wi-Fi `192.168.1.10`, with `HostKeyAlias=192.168.1.10`.
- Fallback to the laptop only before the server starts answering (connect error, timeout, any error status), never mid-stream.
- The tunnel goes back to the cable once port 22 answers twice, 10 s apart, and no remote request is in flight.
- colibri on the server is stopped and disabled.

## Files
- `agent-rs/src/llm.rs`: `Host`/`Kind`/`route()`, `Remote`, probe and probe loop, `post_with_fallback`, `ka_json`, and the `REMOTE_BUSY`/`remote_idle` in-flight counter.
- `agent-rs/src/supervisor.rs`: tunnel child (`tunnel_child`, `tunnel_argvs`), host rotation (`next_argv`), cable return (`preferred_back`).
- `agent-rs/src/vram.rs`, `main.rs`, `orch.rs`: gaming-mode budget, startup probe, `llm_host` in Studio status.
- `agent-rs/src/bench_llm.rs`: `--bench-llm remote`.
- `config.toml` `[ollama.remote]` (off); Saber's copy is `ChibiAgent\config-saber.toml` (on, `num_gpu = 99`).
- `packaging/homeserver/setup.sh`: idempotent server setup (user unit `raphael-ollama`, linger, models).
- `D:\HomeLab\server_info\09-raphael-ollama.md`: service, tunnel, all measurements, failover results, models tried.
- Bench scripts (scratchpad; may be gone): `model_bench.py` (16 hard turns), `summarize.py`, `turns.jsonl`.

## State
- Deployed and live: `Deployments\Raphael\bin\raphael-agent.exe` = e774e3a. Pushed through e774e3a; docs commit 44e8574 isn't pushed yet.
- Verified live:
  - laptop holds no models between screen reads;
  - stopping the server's Ollama makes the laptop answer, and starting it moves her back;
  - cable pull moves the tunnel to Wi-Fi in 3 s, and it returns to the cable.
- 112 `cargo test` pass.
- Untested: a turn in gaming mode with a fullscreen game while the server answers.
- Server still has unused `qwen3.5:4b` (0.7 GB beyond the text model), kept in case vision moves there later. `~/ollama-dl` (3.9 GB) is still on the server, and the laptop's colibri files (~22.6 GB) are still there. Delete either only with Saber's OK.
- Unrelated and not ours: `overlay3d/main.gd` edit, `electroharmonix.zip`, `handoffs/memory-speed-round.md`.

## Next step
Push 44e8574, then run the gaming-mode check: start a fullscreen game, hold Alt+1, and confirm in `\\localhost\C$\Users\User\AppData\Local\ChibiAgent\logs\agent.log` that the turn is answered from the home server with no laptop model load.
