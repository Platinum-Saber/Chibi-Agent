# Raphael (Chibi-Agent)

<p align="center"><img src="docs/media/raphael.png" alt="Raphael, a chibi with long light-blue hair, a navy coat and a fur scarf, waving, thinking, standing, pointing and sitting" width="760"></p>

Raphael is a desktop companion for Windows that runs entirely on your PC. She lives on your taskbar as a chibi, talks with you by voice or text, remembers what you tell her, reads your calendar and mail when you ask, looks at your screen on request, and uses desktop tools (always asking before anything with side effects).

Current version: **0.2.3** ([changelog](CHANGELOG.md)).

## Install
1. Download `Raphael-0.2.3-setup.exe` from the [Releases page](https://github.com/Platinum-Saber/Chibi-Agent/releases) and run it. It isn't code-signed, so Windows SmartScreen may warn you: choose **More info → Run anyway**. It installs for your Windows account only (no admin) into `%LOCALAPPDATA%\Programs\Raphael`.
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
- **Home server (optional):** another computer at home can run her chat model, so your PC keeps its memory free. Set it up in Raphael Studio → **Server** ([guide](docs/home-server.md)).
- **Tray icon:** show/hide, mute, gaming mode, outfit, Customize Raphael (moods, look, behaviour, voice), memory, Google accounts, restart, quit.
- **Settings:** `%APPDATA%\ChibiAgent\config.toml` overrides the defaults in the app's `config.toml` (copy a `[section]` and the keys you want to change).

## Characters
Besides Raphael's own chibi, five characters ship with her. Each comes as a 3D model and as a set of chibi drawings.

| | Vita | Victoria Rubin | Darkness Shibu | Kit | Singer |
|---|:---:|:---:|:---:|:---:|:---:|
| **3D** | <img src="packaging/characters/vita.png" alt="Vita, 3D model" width="140"> | <img src="packaging/characters/victoria.png" alt="Victoria Rubin, 3D model" width="140"> | <img src="packaging/characters/shibu.png" alt="Darkness Shibu, 3D model" width="140"> | <img src="packaging/characters/kit.png" alt="Kit, 3D model" width="140"> | <img src="packaging/characters/singer.png" alt="Singer, 3D model" width="140"> |
| **Chibi** | <img src="docs/media/chibi-vita.png" alt="Vita, chibi drawing" width="140"> | <img src="docs/media/chibi-victoria.png" alt="Victoria Rubin, chibi drawing" width="140"> | <img src="docs/media/chibi-shibu.png" alt="Darkness Shibu, chibi drawing" width="140"> | <img src="docs/media/chibi-kit.png" alt="Kit, chibi drawing" width="140"> | <img src="docs/media/chibi-singer.png" alt="Singer, chibi drawing" width="140"> |
| **Outfits** | `vita`, `vita-chibi` | `victoria`, `victoria-chibi` | `shibu`, `shibu-chibi` | `kit`, `kit-chibi` | `singer`, `singer-chibi` |
| **Model by** | VRoid Project (pixiv) | VRoid Project (pixiv) | VRoid Project (pixiv) | [Almighty](https://almighty.you), made with AI | [Almighty](https://almighty.you), made with AI |
| **Licence** | CC0 1.0 | CC0 1.0 | CC0 1.0 | free with credit¹ | free with credit¹ |

¹ Free to use, change and pass on; credit Almighty; no sexual or violent content. Sources and checksums of all five: [packaging/characters.json](packaging/characters.json).

- **Choose one:** tray → **Outfit** ("Kit" is the 3D model, "Kit chibi" the drawings), or Raphael Studio → **Character**. **Switch to 2D art / 3D model** goes between the two.
- **Chibi drawings:** 53 per character: nine moods, blinking, talking, looking at the cursor, walking, sitting, sleeping and two dances. In serious mode a chibi turns into its 3D model. They were made with Google Gemini from the 3D models.
- **3D models:** Vita, Victoria and Shibu follow the cursor with their eyes; Kit's and Singer's eyes are painted on.
- **Raphael herself** stays in her chibi form unless you add a `raphael.vrm` ([how](docs/add-3d-model.md)): the task panel and confirm buttons show beside the chibi.

## What ships, and what you can add
| Part | Shipped | Add your own |
|---|---|---|
| Chibi (2D sprite art) | Raphael and the five characters above | — |
| Voice | Kokoro (54 preset voices, Customize → Voice) | a custom F5-TTS voice: [docs/custom-voice.md](docs/custom-voice.md) |
| 3D body | the five characters above | your own VRM: [docs/add-3d-model.md](docs/add-3d-model.md) |
| Panel font | system fonts | Customize → Look → Add font file |

## Privacy
Everything runs locally. Nothing leaves the PC except the Google Calendar/Gmail reads you sign in to (read-only), web searches you ask for, and model downloads. Memory, chats and settings are in `%APPDATA%\ChibiAgent`; logs in `%LOCALAPPDATA%\ChibiAgent\logs`. Uninstalling keeps them.

## For developers
- Run from the repo: `uv sync` in `agent/`, `overlay/`, `voice/` (add `--extra f5` in `voice/` for F5), then `python chibi.py` (the Rust agent when `agent-rs/target/release/raphael-agent.exe` is built, `cargo build --release` in `agent-rs/`; else the Python agent; `--agent-py` / `--agent-rs` pick one).
- Tests: `uv run pytest` in each package.
- Build the installer: `powershell -ExecutionPolicy Bypass -File packaging\build.ps1` (needs Inno Setup 6, uv, the sprite pack and Godot 4.7.2; see the script's parameters).
- Design docs: `docs/scope.md`, `docs/architecture.md`, `docs/character.md`.

Licence: Apache 2.0 for the code ([LICENSE](LICENSE)).
