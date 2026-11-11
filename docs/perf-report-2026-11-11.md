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

### Still to measure
- Private memory and CPU per process, live in 3D mode, idle and right after a spoken turn. It needs Raphael started by Saber: a start from the Claude app writes her data into the app's own folder.
