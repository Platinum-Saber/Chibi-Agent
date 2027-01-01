# Raphael (Chibi-Agent)

<p align="center"><img src="docs/media/raphael.png" alt="Raphael, a chibi with long light-blue hair, a navy coat and a fur scarf, waving, thinking, standing, pointing and sitting" width="760"></p>

Raphael is a desktop companion for Windows that runs entirely on your PC. She lives on your taskbar as a chibi, talks with you by voice or text, remembers what you tell her, reads your calendar and mail when you ask, looks at your screen on request, and uses desktop tools (always asking before anything with side effects).

Current version: **0.2.2** ([changelog](CHANGELOG.md)).

## Install
1. Download `Raphael-0.2.2-setup.exe` from the [Releases page](https://github.com/Platinum-Saber/Chibi-Agent/releases) and run it. It isn't code-signed, so Windows SmartScreen may warn you: choose **More info → Run anyway**. It installs for your Windows account only (no admin) into `%LOCALAPPDATA%\Programs\Raphael`.
2. Leave **"Download her models now"** ticked. Setup opens a console and:
   - builds her Python environments (uv brings its own Python 3.12);
   - installs [Ollama](https://ollama.com) with winget if it isn't there, then pulls `qwen3.5:4b` and `nomic-embed-text` and builds `qwen3.5-text:4b` from `qwen3.5:4b` (the same model without its vision part: she uses it for everyday chat, and `qwen3.5:4b` only when she reads the screen or an image);
   - downloads the Kokoro voice and Whisper `small.en`.

   That's about 4.5 GB and needs internet once. If it stops, run **Start → Raphael setup (repair)**; every step skips what's already done.
3. Start **Raphael** from the Start menu or the desktop icon.

### Requirements
- Windows 10 (2004) or 11, 64-bit.
- An NVIDIA GPU with 8 GB is recommended (her language model, speech recognition and the 3D body use it); she works slower on CPU only.
- About 10 GB of free disk space, and 16 GB of RAM.

## Using her
- **Talk:** hold **Alt+1** anywhere, speak, release. Or type in her text panel.
- **Look at the screen:** say "look at this", or press **Ctrl+Alt+S**.
- **Right-click her** for the pose wheel; drag and throw her; **Alt+drag** sets her home spot.
- **The cat** in the bottom-left corner picks one of 12 coats that stands out on what's behind it; double-click it for Raphael Studio, right-click for Go home / Hide cat. `[processes] cat = false` turns it off.
- **Tray icon:** show/hide, mute, gaming mode, outfit, Customize Raphael (moods, look, behaviour, voice), memory, Google accounts, restart, quit.
- **Settings:** `%APPDATA%\ChibiAgent\config.toml` overrides the defaults in the app's `config.toml` (copy a `[section]` and the keys you want to change).

## What ships, and what you can add
| Part | Shipped | Add your own |
|---|---|---|
| Chibi (2D sprite art) | yes | — |
| Voice | Kokoro (54 preset voices, Customize → Voice) | a custom F5-TTS voice: [docs/custom-voice.md](docs/custom-voice.md) |
| 3D body | five characters: Vita, Victoria, Shibu, Kit, Singer ([credits](packaging/characters.json)) | your own VRM: [docs/add-3d-model.md](docs/add-3d-model.md) |
| Panel font | system fonts | Customize → Look → Add font file |

<p align="center"><img src="docs/media/characters.png" alt="The chibi drawings of Vita, Victoria, Shibu, Kit and Singer" width="760"></p>

Tray → Outfit wears one of the 3D characters, or its chibi drawings ("Kit chibi"); Switch to 2D art / 3D model goes between the two. In the chibi outfit she stays in her chibi form unless you add a `raphael.vrm`: the task panel and confirm buttons show beside the chibi.

## Privacy
Everything runs locally. Nothing leaves the PC except the Google Calendar/Gmail reads you sign in to (read-only), web searches you ask for, and model downloads. Memory, chats and settings are in `%APPDATA%\ChibiAgent`; logs in `%LOCALAPPDATA%\ChibiAgent\logs`. Uninstalling keeps them.

## For developers
- Run from the repo: `uv sync` in `agent/`, `overlay/`, `voice/` (add `--extra f5` in `voice/` for F5), then `python chibi.py` (the Rust agent when `agent-rs/target/release/raphael-agent.exe` is built, `cargo build --release` in `agent-rs/`; else the Python agent; `--agent-py` / `--agent-rs` pick one).
- Tests: `uv run pytest` in each package.
- Build the installer: `powershell -ExecutionPolicy Bypass -File packaging\build.ps1` (needs Inno Setup 6, uv, the sprite pack and Godot 4.7.2; see the script's parameters).
- Design docs: `docs/scope.md`, `docs/architecture.md`, `docs/character.md`.

Licence: Apache 2.0 for the code ([LICENSE](LICENSE)).
