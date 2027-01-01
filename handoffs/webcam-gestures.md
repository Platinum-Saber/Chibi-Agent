# Handoff: webcam hand gestures (2026-12-08)

**Goal:** webcam hand gestures for Raphael, in Rust: candidate repos reimplemented, wired into the agent, and a Studio tab that shows the feed and the recognition. Plan: `~/.claude/plans/robust-meandering-nebula-of-62507773-833d-4ed2-a535-c8a7ee396416.md`.

## Decisions
- Ported from four Apache-2.0 projects:
  - opencv_zoo's MediaPipe palm + hand-landmark ONNX models and their pre- and post-processing;
  - Kazuhito00's landmark MLP, point-history MLP and seed CSVs;
  - PINTO0309's all-ONNX pipeline, as a reference.
- Only the two ONNX graphs come from outside. Everything else is Rust, including the trainer.
- Separate process `raphael-vision.exe` (hub role `vision`). It runs only while the camera toggle is on and stops in gaming mode. CPU EP by default.
- Gestures count as Saber's direct input, like a hotkey, so they skip the confirmation gate. Thumbs up/down only *answers* a card.
- The Studio tab is front-end only (`studio-app/src/vision.ts`, through the existing `send` command). The plan's `studio-core/src/vision.rs` wasn't needed.
- No hotkey toggle yet: tray, Studio and `[vision] enabled` only (`hotkey.rs` handles PTT only).

## Files
- `vision-rs/`: capture, geom, palm, landmark, track, classify, motion, gesture, train, link, serve, main (`--serve/--bench/--image/--info/--train/--list`).
- `agent-rs/src/vision.rs` (process), `gestures.rs` (Engine + actions), plus `hub.rs` (role, `vis`/`vfr` relay, `studio_watch`), `orch.rs` (vision messages, `gesture_answer`, `wave_back`, `set_vision`, `push_vision`, tray `vision_on/off`) and `main.rs`.
- `shared/chibi_shared/protocol.py`: `Hand`, `Pose`, `State.vision`. Overlay: `stage.on_hand`/`hand_over_her`, `hud._hand` ring, tray "Webcam gestures".
- `config.toml` `[vision]` + `[vision.bindings]`; `packaging/build.ps1` builds the exe and ships `models\vision`.
- Data out of git: `ChibiAgent\models\vision\*.onnx`, `ChibiAgent\vision\` (seed CSVs, labels, `sign_mlp.json`, `motion_mlp.json`, Kazuhito00 LICENSE).

## State
- Committed eb76543..a15353f, not pushed, not deployed.
- Tests: vision-rs 21, agent-rs 119 (7 new), shared 51, overlay 250; all pass.
- Bench on the real camera (CPU, 1 thread, no hand in view): 29 fps, palm search 16.5 ms p50, 38 MB.
- Smoke test of `--serve` against a stand-in hub: handshake, `vis` ~27 fps, `vfr` 15 fps, in-process training and quit all work.
- **Not verified with a real hand yet:**
  - the palm and landmark accuracy of the Rust port (no golden test against the Python reference: no OpenCV in Python here, and no hand stills);
  - every binding live;
  - the overlay hand-cursor coordinates (assumed physical desktop px, as `win32.cursor_pos`);
  - the Studio tab in the real Tauri window.
- Seed sign data covers open/fist/point only. Thumbs/victory/ok come from the rules. Custom classes need recording.

## Next step
1. Quit Raphael and run `packaging\deploy.ps1`.
2. In Raphael Studio → Vision, turn the camera on.
3. Show a hand: check the skeleton sits on the hand and the signs read right. Then try pinch-grab-toss, two-hand Notepad move/resize, a thumbs-up on a real confirm, open-palm PTT, victory play/pause and the swipes.
4. Watch `\\localhost\C$\Users\User\AppData\Local\ChibiAgent\logs\agent.log` (`gestures` lines) and `vision.log`.
5. Tune `PINCH_ON/OFF`, the swipe length and the hold times from what you see.
