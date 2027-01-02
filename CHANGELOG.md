# Changelog

## 0.2.3 (2027-01-02)
- Raphael Studio has a **Server** tab: connect your own home server to run her chat model, so your PC keeps its memory free. Fill in the address, test the connection (it says what to fix, and which models are missing), save and restart her. The setup commands are shown with your address filled in. Guide: `docs/home-server.md`.
- `[ollama.remote] connect = "direct"` uses an Ollama on your network without an SSH tunnel.
- The server setup script works for everyone now: it downloads and builds her models itself and also runs on 64-bit ARM.

## 0.2.2 (2027-01-02)
Raphael Studio, tidied up:
- Character: a card per character with her face, full name and variants (Chibi, 3D, Casual, Short sleeves), and one Wear button. Her moods are buttons under the picture, which fills the stage.
- Avatars: Vita, Victoria Rubin, Darkness Shibu, Kit and Singer have their own group after Raphael and Rimuru.
- The left pane shows who she is right now and what's running. Home lists what each tab is for.
- Larger text, calmer glass and a readable light theme. The sword switch only shows for characters who have one.

New chibi drawings:
- All five characters (Vita, Victoria, Shibu, Kit and Singer) are redrawn as proper anime chibi art in the style of Raphael's own, and all of them now follow the cursor with their eyes.

## 0.2.1 (2027-01-01)
- The five 3D characters have chibi drawings too: Vita, Victoria, Shibu, Kit and Singer (tray → Outfit → "Kit chibi" and so on). Each set has the moods, blinks, lip sync, walk, dances and poses Raphael's own chibi has, and Vita, Victoria and Shibu follow the cursor with their eyes. Their serious form is their 3D model.
- "Switch to 2D art" and "Switch to 3D model" stay with the character she's wearing.

## 0.2.0 (2027-01-01)
Speed and memory (measured 2026-11-08; `docs/perf-report-2026-11-08.md`).

### Desktop cat
- A pixel-art cat sits in the bottom-left corner of the main screen, in its own small Rust process (`bin\raphael-cat.exe`, about 2 MB of RAM). It breathes, blinks, flicks its tail, grooms, yawns and naps after 5 minutes without the mouse nearby, and wears one of 12 coats (white, grey, ginger, orange, grey & white, silver tabby, black, calico, brown tabby, siamese, pink, tuxedo): whichever stands out on the desktop behind it, changing about a second after the background does. It hides while a fullscreen app is in front. Drag it anywhere; right-click → Go home or Hide cat. Double-clicking it opens Raphael Studio. `[processes] cat = false` turns it off. Note: it doesn't appear in screenshots or recordings.

### Webcam gestures
- Raphael can watch your hands through the webcam (off by default; tray → Webcam gestures, or Raphael Studio → Vision). Pinch over her to pick her up and open your hand to toss her. Pinch with both hands to move and resize the active window. Wave and she waves back. Thumbs up or down answers her confirmation card. Hold an open palm to talk (push-to-talk) and a fist to stop her speaking. Two fingers play or pause music. Swipe with an open hand to change virtual desktop, or with two fingers to change window. Point and draw a circle to skip tracks. Every gesture can be rebound in `[vision.bindings]`, including to any key chord.
- Teach her your own hand signs or drawn shapes in Studio → Vision: record a few hundred samples (landmark numbers only, no pictures), train for a few seconds, bind the new name.
- Runs in its own small Rust process (`bin\raphael-vision.exe`, ~38 MB RAM, CPU only) that exists only while the camera is on, and pauses in gaming mode. The Studio's Vision tab shows the camera with each recognition step drawn over it.

### Chat
- Her chat model can run on a home server instead of the laptop (`[ollama.remote]` in `config.toml`, off by default; server setup: `packaging/homeserver/setup.sh`). Everyday turns, memory mining and embeddings go to the server's Ollama through an SSH tunnel the agent keeps open. The tunnel tries the hosts in order (a direct Ethernet cable, then Wi-Fi) and goes back to the cable once it returns. Screen reading stays on the laptop. When the server stops or can't be reached, the laptop answers by itself, and turns go back to the server when it returns. Measured on Saber's laptop: no chat or embedding models loaded between screen reads, saving about 3.4 GB of GPU memory, 1.6 GB of RAM and 5.4 GB of commit. Replies start as fast as before: 0.65–0.95 s to the tool call. Studio shows where the model runs. `--bench-llm remote` benches the server.
- A simple tool that worked (media keys, volume, opening an app, focusing, arranging or closing a window) answers with its own result line, "Confirmed. Opened Calculator.", instead of a second model call: the reply ends ~0.28 s sooner after the tool (290 → 10 ms), and the marker is the right one ("Confirmed." where the model said "Answer."). `[tools] quick_replies = false` brings the second call back.
- Everyday turns use `qwen3.5-text:4b`, which setup builds from `qwen3.5:4b` without its vision projector: 5.4 s cold load instead of 6.6–7.9 s, 3.1 GB of VRAM instead of 4.0 GB. A turn with an image (screen reading) switches to `qwen3.5:4b`. Re-run setup to create the new model.
- The chat model starts loading when you press push-to-talk, so it loads while you speak: her first word after the model unloads came 11.35 s → 5.86 s after you let go.

### Voice
- F5 loads faster and lighter: imported without its training and transcription stacks (load 37.8 → 22.2 s) and run without cuDNN (0.81–0.96 s per sentence instead of 1.24–1.43 s). F5 is ready 32 s after the voice connects instead of 48 s.
- numpy's OpenBLAS uses one thread in the voice and overlay processes: about −1.1 GB of RAM in the voice process and −0.56 GB in the overlay. The voice process went from ~6.2 GB to ~3.9 GB after four replies.

- F5 runs in a process of its own, which ends after 10 minutes without speech (`[voice] f5_idle_s`) and gives back about 2.8 GB of RAM; before, unloading F5 kept torch in the voice process. Push-to-talk starts it again, and Kokoro speaks for the ~30 s it takes to load.

- F5 can run on ONNX Runtime with TensorRT instead of PyTorch (`[voice] f5_engine = "onnx"`): a sentence takes 0.3-0.4 s instead of 0.8-0.9 s and F5 loads in about 13 s instead of 27-33 s, at the same memory. It needs the one-time export (`tools/export_f5_onnx.py`), ONNX Runtime 1.31 GPU and TensorRT 10, so it is off by default.

### Bodies
- Five 3D characters ship with Raphael: Vita, Victoria, Shibu, Kit and Singer (tray → Outfit). Credits and licences: `docs/add-3d-model.md`.
- Characters without a face for a mood borrow one they have, so angry, surprised and relaxed still show.
- Avatars: 49 extra 3D bodies (the first 4 personas of each Rise of Eros family) can be worn from Raphael Studio → Avatars ("Avatar selection"). Each one idles with its own game idles and does everything else with her Mixamo clips. They're personal-use conversions made on Saber's machine (`overlay3d/tools/import_avatars.ps1`); none ship with Raphael. Their skin and hair use the game's own shading (skin LUT and translucency, Kajiya-Kay hair highlights) under GAA's studio light, on the desktop and in the studio preview.
- The overlay and the 3D renderer draw at 30 fps while she's calm and at 60 fps while she moves (5 fps while the 3D window is hidden). The overlay no longer repaints its window while there's nothing in it to draw, and stays vsync-paced while she's carried, turned, thrown or falling.
- The 3D body's coat clearance costs 0.3 ms a frame instead of 2.6–2.9 ms.
- Her idle CPU in 3D mode went from about 1,020 to about 360 ms per second (one core to a third of one).

### Agent
- Her agent is now a Rust program (`agent-rs/`, `bin\raphael-agent.exe`) instead of a Python process: it does everything the Python agent did, with the same tools, memory, Google sign-ins and settings, and, measured side by side, uses 4 MB of memory instead of 43 MB, answers 0.25 s after starting instead of 2.6 s and quits in 6.5 s instead of 14.8 s (`docs/perf-report-2026-11-08.md`). `[processes] agent = "python"` in your `%APPDATA%\ChibiAgent\config.toml` brings back the Python agent; an installer built without a Rust toolchain falls back to it by itself.
- `Raphael.exe` is a small Rust program now (596 KB instead of 8.4 MB): it starts her in 70 ms instead of 855 ms and no longer unpacks itself into a temp folder, so the "Failed to remove temporary directory" warning is gone for good.
- Gaming mode follows a fullscreen app only once it has stood for 5 s, so clicking between a fullscreen film on one monitor and work on the other no longer unloads and reloads her models each time. The tray's toggle is still immediate.
- A fullscreen film (a browser or video player) hides her and keeps her quiet, but her models stay loaded, so she answers at once afterwards. A game still frees the VRAM. `[gaming] keep_models_for` in config.toml lists the film apps.
- The embedding model (408 MB of RAM in Ollama) is released 2 minutes after its last use instead of 30 (`[ollama] embed_keep_alive`).
- Restart from the tray works with the Rust agent (it used to quit and not come back).
- Memory writes and tool selection take less time on each turn (memory writes ~6 → ~1.3 ms each).
- Memory relief no longer freezes her for ~1.9 s while it lists processes (25–35 ms with the Rust module).
- Optional Rust modules (`native/`, `overlay3d/native/`) for the process list, tool scoring and coat clearance. `packaging/deploy.ps1` builds them when a Rust toolchain is installed; the installer doesn't include them yet, and without them the same work runs in Python/GDScript.

### Safety (Rust agent; the Python fallback is unchanged)
- After she has read outside content in a turn (a mail, a web page, the screen, a file, command output), she asks before any further tool that reads your data or sends text out. The card says "After reading outside content:".
- Confirm cards show what you approve: the whole path, the text of a new file or the clipboard, and "Run the program …" for programs and scripts.
- A spoken yes has to be the whole answer ("yes", "okay, go ahead"). Shell commands and programs need a click on the card.
- She never reads or writes `AppData` or credential folders such as `.ssh` (`[tools] denied_paths` adds more).
- A shell command or ping that runs past its time is stopped for real.
- Logs no longer hold what you said or the text of files and the clipboard, and stop growing at about 10 MB each.
- A card left open by an interrupted request no longer swallows your next sentence.
- She asks before taking a screenshot you didn't ask for. "Look at this", "what's on my screen" and "take a screenshot" still work at once.

## 0.1.1 (2026-10-27)
The first installable release.

### Install
- `Raphael-0.1.1-setup.exe`: a per-user installer (no admin) with Start-menu and desktop shortcuts, her own icon, and an uninstaller that keeps your memory, settings and added 3D models.
- `Raphael.exe` launcher: runs first-run setup when needed, then starts her.
- First-run setup (`packaging/setup.ps1`): Python environments through uv, Ollama (winget) with `qwen3.5:4b` and `nomic-embed-text`, the Kokoro voice, Whisper `small.en`. Safe to re-run (Start → Raphael setup (repair)).

### Her bodies
- Default rigs: the 2D sprite chibi, with the 3D body as her serious form when a VRM is installed. Without one she stays chibi-only.
- Outfits are now **chibi**, **Rimuru** (was teen_3d) and **Raphael** (was teen_3d_ruby); saved Customize settings carry over. The robe, ANIYA and sample outfits are gone from the defaults.
- Outfits whose model files are missing are left out of the tray instead of failing.
- No 3D models ship ([docs/add-3d-model.md](docs/add-3d-model.md)).

### Voice
- Kokoro is the shipped voice. F5-TTS is an optional extra for a voice of your own ([docs/custom-voice.md](docs/custom-voice.md)); without it, or without a reference clip, she falls back to Kokoro.
- Whisper finds CUDA through NVIDIA's own wheels, so the voice no longer needs torch.

### Other
- The config's paths may use `%VARS%`, `~` and paths relative to the app folder.
- Quitting closes the 3D renderer cleanly (no more "renderer link closed" errors in the log).
- UI sounds ship; the panel font falls back to system fonts (add your own in Customize).

## 0.1.0
Development builds on the `v1` / `svg-rig` branches: the agent, voice, overlay, memory, tools, briefings, the 2D and 3D bodies (`docs/`).
