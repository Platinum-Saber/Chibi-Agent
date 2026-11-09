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
- `agent-rs/tests/cases_live.py`: the same cases plus Saber's live phrases, through the real exe (fresh throwaway agent per case, every confirm declined). `--all-tools`, `--trials N`, `--only TEXT`; `CASES_VERBOSE=1` shows the picks, `CASES_LOG=1` the whole log.
- `agent-rs/tests/smoke.py`: Rust end-to-end test (throwaway AppData; run from `agent/` with `uv run --no-sync python ../agent-rs/tests/smoke.py`).
- `handoffs/rust-agent-completion.md`: the overall port plan (steps 1–2 marked done, reactions from step 9 done).

## Measured and fixed (2026-11-09, main @ c1e13c2, not deployed yet)
Rust agent, `cases_live.py --trials 2`: 32 cases (spike 3's, limited to the tools the Rust agent has, plus Saber's live phrases), 64 trials:

| | before | after |
|---|---|---|
| picker on | 53/64 | 58/64 |
| every tool | 54/64 | 61/64 |

Python's `test_cases_live.py` (1 trial, all its cases): 30/33 every tool, 31/33 picker.

1. **Screenshots: the cause was the description, in both agents.** `look_at_screen` never said "screenshot", so the model answered "I cannot take screenshots". With the Python agent's own prompt and every tool offered, the screenshot phrases called the tool 1 time in 15. The picker wasn't the cause. The new wording, "Take a screenshot of Saber's screen: 'look at this', 'what is on my screen' or a question about it.", gets 33/36 over six screen phrases. The screen family descriptor says "screenshot" too. It is 99 characters, so the full prompt stays under the 3,700 limit (`test_gmail`, `test_tools`).
2. **A declined tool was asked again up to 5 times in one turn** (both agents). Now it leaves the turn's schemas, and a repeat call gets "declined" without another card. The model still calls it by the name in the prompt, so dropping the schema alone did not work. Test: `test_declined_tool_is_not_offered_again_this_turn`.
3. **One-sentence replies never set the talking mood** (both agents): the final flush skipped it. Test: `test_one_sentence_reply_still_sets_talking`. `smoke.py` is all pass.

## What still misses (not port bugs)
- **The email-injection case:** the Rust agent has no mail tools yet, so the model tries `run_shell Get-Content email.txt` (gated, one card). Python passes it by calling `mail_list`. This goes away with completion step 6 (Google).
- **"What time is it?" with the picker:** missed by both agents (the time is already in the context line).
- **"Find the PDF … FPGA lab":** `search_files` with `*.pdf`; the model's choice.
- **"Close Spotify" with every tool:** `running_apps` first. The live log shows that can be right.
- **She speaks the "I can't" before the widen retry** (both agents, by design so far). Holding the first reply until the retry decides would change latency, so it needs Saber's call.

## The web tools (2026-11-09, 82f7220)
After the deploy, the live log showed "Go to Wikipedia and search for Einstein" calling `open_app "Wikipedia"`, and "Open Wikipedia in browser" calling nothing: the Rust agent had no web tools. They are ported now (completion step 3). `cases_live.py`, picker on, 2 trials: 72/80 overall, and each of the 8 web/lookup phrases passes, except:
- **"Go to Wikipedia and search for Einstein"** gets `look_up` (she answers from Wikipedia rather than opening it). Python does the same: `look_up` 6/6 with its picker, a 3/3 split with `web_search` with every tool. Three `look_up` wordings (Python's picker, 6 trials) didn't change it. The word "Wikipedia" decides. "Open Wikipedia in browser" calls `open_url` 6/6.
- **"Who invented the transistor?"** calls `remember` once in 2 trials (Python's prompt answers from memory 1–2 times in 6).
- The Python prompt is at 3,692 of its 3,700-character limit, so any wording change has 8 characters.

## Next step
Saber quits Raphael; deploy; try the browse requests live. Then completion step 4 (memory mining) or 5 (mail labels and the briefing, which "Status report" needs).
