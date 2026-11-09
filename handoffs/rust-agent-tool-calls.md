# Rust agent: why live requests don't call the right tool

**Goal:** make the Rust agent (`raphael-agent.exe`) call tools at least as reliably as the Python agent on Saber's real requests, starting with screenshots.

## Decisions so far
- Parity first: the Rust agent copies the Python agent (same prompt, families, descriptors, CORE, thresholds). Changing those also needs a measurement on both agents.
- Only Saber's real logs count, not smoke.py alone. Read them at `//localhost/C$/Users/User/AppData/Local/ChibiAgent/logs/agent.log` (the MSIX redirect hides the plain path).
- The user folder is now in each turn's context, in both agents (she had guessed `C:\Users\Saber`).
- Commit before every change, one commit per step (memory note).

## What the live log shows (deployed 10:31 on 2026-11-09, build 09326d6)
- `look_at_screen` is in CORE, so it was offered on every turn, yet she never called it: "create a screenshot and explain", "…is on my screen" (she said she can't see the screen; the widen retry also produced no call), and the STT mishearing "David's screenshot…", which got `run_shell`.
- The same failure ("Take screenshot", 10:14) happened before the picker, with all 32 tools offered, so the picker may not be the cause. Unproven.
- The picker scores are flat (0.49–0.62), so it often picks 6–9 families. With nomic-embed, the margin cut rarely narrows the list.
- Window tools work: focus/close Spotify was confirmed and done. `close_window` with title "Desktop" was a model guess.
- `smoke.py` called every checked tool in 2 of 3 runs; the misses were the model choosing (words, or `run_shell` for a screenshot).

## Files
- `agent-rs/src/orch.rs`: turn loop, `system_prompt(names)`, CANT/WIDEN retry, context line, reactions hookup.
- `agent-rs/src/tools/select.rs`: picker port (families, CORE, PREV_WEIGHT, sticky).
- `agent-rs/src/tools/mod.rs`: registry (32 local tools), `execute` (timeout, cap, audit), `schemas(names)`.
- `agent-rs/src/llm.rs`: chat and model routing (vision model for images, kept for keep-alive afterwards).
- `agent-rs/src/reactions.rs`: poke/lift/idle voice lines. Ported; not yet confirmed live.
- `agent/chibi_agent/{orchestrator.py,persona.py,tools/select.py}`: the Python behaviour to match.
- `agent/tests/test_cases_live.py`: Python's live tool-call cases (needs Ollama). A ready-made phrase set.
- `agent-rs/tests/smoke.py`: Rust end-to-end test (throwaway AppData; run from `agent/` with `uv run --no-sync python ../agent-rs/tests/smoke.py`).
- `handoffs/rust-agent-completion.md`: the overall port plan (steps 1–2 marked done, reactions from step 9 done).

## Next step
Measure before changing anything. Run the same phrase set through both agents, many trials each, and compare tool-call rates. Use `test_cases_live.py`'s cases plus "take a screenshot and explain", "what is on my screen", "list my Downloads by size", "close spotify". Run the Python agent with its picker on and off, and the Rust agent the same way (`[tools] select = false` turns it off). Look at the exact messages and schemas each agent sends to Ollama for one screenshot request. Is there any difference in prompt, schema or chat options (think, temperature, num_ctx in `llm.rs` vs `llm.py`)? Then fix whatever the numbers point to, and redeploy with `powershell -File packaging\deploy.ps1` after Saber quits Raphael.
