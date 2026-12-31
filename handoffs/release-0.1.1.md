# Release 0.1.1: installer and launcher

**Goal:** the first installable Raphael. A per-user Inno Setup installer, a `Raphael.exe` launcher with her emblem icon, the 2D sprite chibi by default with the 3D body as her serious form, Kokoro as the shipped voice. Tagged `v0.1.1` on `svg-rig`; Saber pushes (`git push origin svg-rig v0.1.1`). Build: `dist\Raphael-0.1.1-setup.exe` (374 MB) + `.sha256`.

## Decisions (Saber, 2026-10-27)
- **Ships:** code, the casual-coat sprite pack, Kokoro (downloaded by setup), the UI sounds, the 3D props, the icon (`raphael-emblem-transparent-v02`), Godot 4.7.2, uv.
- **Never ships:** the F5 clone and references; the two VRMs (Rimuru is rurune's "Rimuru Tempest (fanmodel)", `Redistribution_Prohibited`, so its metadata stays rurune's and is not rewritten; Raphael is Saber's own, made from a CC0 model); the Electroharmonix font; Mixamo takes; the robe, ANIYA and sample outfits. `build.ps1` refuses these.
- **Outfits:** `chibi` (sprites, serious = `raphael.vrm`), `rimuru` (was teen_3d), `raphael` (was teen_3d_ruby). Without a VRM she's chibi-only.
- **Release:** a local build plus a git tag; nothing is published.
- **No 2D serious rig:** the 3D body is her serious form.

## Saber's machine (done 2026-10-27)
- He runs the deployment `D:\Projects\Chibi-Agent-Project\Deployments\Raphael` from Start menu → Raphael (no desktop shortcut, his call). `packaging\deploy.ps1` builds it: the shipped app + `raphael.vrm`/`rimuru.vrm`, the Mixamo motions, F5 (`voice\extras.txt`), Godot import. Re-run it to update (quit Raphael first).
- `%APPDATA%\ChibiAgent\config.toml` now holds only outside-the-app paths (Ollama models, voice refs, hf, Kokoro, fonts); a backup of the old one is `config.toml.bak-0.1.1`, the copy is `ChibiAgent\config-saber.toml`. Running from the repo needs the commented godot_exe / chibi_rig lines.
- The repo's own `overlay3d\models` VRMs are renamed (`rimuru.vrm`, `raphael.vrm`).
- Duplicate Kokoro/Whisper downloads in `%LOCALAPPDATA%\ChibiAgent` deleted.

## Files
- `launcher/raphael.py`: Raphael.exe.
- `packaging/setup.ps1`: first-run setup.
- `packaging/build.ps1`: the build.
- `packaging/raphael.iss`: the installer.
- `shared/chibi_shared/config.py`: path expansion.
- `overlay/chibi_overlay/outfits.py`: `usable`, `Outfit.chibi_only`.
- `stage.py`: `chibi_only` property.
- `window.py`: `_drawn_body_only`.
- `godot3d.py`: `needs_import`/`run_import`, `DEFAULT_EXE`.
- `character.py`: `RENAMED`.
- `voice/chibi_voice/env.py`: `cuda_dll_dirs`.
- `tts.py`: F5 fallback.
- Docs: `README.md`, `CHANGELOG.md`, `docs/custom-voice.md`, `docs/add-3d-model.md`, `docs/architecture.md` → Packaging.

## Tested (2026-10-27)
- Scratch install with empty APPDATA/LOCALAPPDATA: the installer, setup (exit 0), then the whole app ran live (Saber's was quit): the agent, Kokoro, Whisper on CUDA, the chibi-only overlay with only the chibi outfit listed. Uninstall leaves only `overlay3d\models`.
- Torch-free voice: Kokoro spoke a line, Whisper on CUDA heard it, torch never imported.
- The installed sprite pack picks the same walk and dance sets as the source pack.
- Found and fixed: one install had `six`/`dateutil` files missing, so the agent crashed. Setup now import-checks each environment and reinstalls it once if needed (tested by deleting `six.py`).
- Tests: shared 43, agent 198, overlay 227, voice 39, launcher 1.

## Untested
- The mixed outfit live: the transform from the sprite chibi to the 3D Raphael and back (unit tests only; no live overlay beside Saber's).
- Godot's `--import` on a fresh install with a dropped-in VRM.
- A clean second PC, an AMD/CPU-only PC, and a winget-less Ollama install.
