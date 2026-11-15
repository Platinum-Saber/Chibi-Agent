# Handoff · Raphael Studio + desktop cat (design round, 2026-11-15)

## Update, later on 2026-11-15: the cat is built (Plan A steps 1–8)
`cat-rs/` → `bin\raphael-cat.exe`, started by the Rust agent (`[processes] cat`, default on), built by
`packaging/build.ps1`. It has the 12 cats of Saber's reference sheet, the pose traced pixel for pixel,
and picks whichever stands out on the desktop behind it. Docs: `docs/architecture.md` → The desktop
cat, `assets/cat/README.md`; status and measurements at the top of the Plan A file.
- **Deployed and live-checked (15:41):** the agent starts it.
  - The first live run crashed on right-click (the menu's modal loop re-borrowed the state); fixed in
    41b1057 and redeployed.
  - Since then it has run clean through Saber's drag and menu tries: 0 ms CPU over 30 s idle,
    2.6 MB private.
  - Still unchecked: a display-scaling (DPI) change.
- **Double-click:** does nothing until Plan B's studio exists. `cat-rs/examples/studio_stub.rs`
  stands in for it.
- **Studio contract:** the studio must own the window class `RaphaelStudio` and the mutex
  `Local\RaphaelStudio`, and ship as `bin\raphael-studio.exe`.

The original design-round note follows.

## Design
- Figma: https://www.figma.com/design/BiZXcg1mK9TdtDukLXd7ke ("Raphael Studio").
  - Boards 01 Character & outfit, 02 Voice and 03 Animations were built through the Figma MCP.
  - The Starter plan's MCP call limit stopped the build there.
- `design/studio-figma-plugin/` (manifest, code.js, README) builds **all six boards** as a local
  Figma plugin: Figma desktop → Plugins → Development → Import plugin from manifest. That adds
  04 Pose wheel, 05 Agent model and 06 Desktop cat spec, and fixes the off-centre play icons on the
  MCP boards.
  - Checked: `node --check` and a run against a minimal mock of the Plugin API (6 boards, no
    errors).
  - Not yet run in real Figma.
- The look follows Saber's Splat to Model app (`D:\Projects\Gaussian Splatting\splat_to_model\ui`,
  dark tokens in `desktop/src/style.css`): glass panes over a blurred backdrop, a ribbon with a
  contextual tab, Project/Pipeline 01–06 on the left, a viewport with view toggles and a gizmo,
  Scene + Properties on the right, stat cards and a status bar.

## Plans (where this repo keeps plans: `C:\Users\User\.claude\plans\`)
- **Plan A, the cat:** `raphael-desktop-cat.md`.
  - Its own Rust process, `raphael-cat.exe` (`cat-rs/`): a Win32 layered window with no GPU
    context, supervised by agent-rs (`[processes] cat`).
  - It samples the desktop under it with a 1 Hz GDI BitBlt, excludes itself from capture
    (`WDA_EXCLUDEFROMCAPTURE`) and picks white / black / dark orange by WCAG contrast with
    hysteresis.
  - Idle animations run at 6–8 fps and stop between idles.
  - Targets: ≤ 8 MB private and ≤ 0.1 % CPU idle, to be measured.
  - Double-click spawns or focuses the studio.
- **Plan B, the studio:** `raphael-studio-ui.md`.
  - `raphael-studio.exe` (`studio-rs/`, egui/eframe, DWM Acrylic or a blurred wallpaper), started
    on demand. It exits when closed.
  - It is a third WS hub client (`role:"studio"`), with one writer per file:
    - character.toml through the overlay (`character_patch`);
    - config.toml through the agent (`config_set`, toml_edit);
    - voice through the existing `voice_tune` / `voice_test`;
    - a user copy of `clip_sources.cfg`, because deploy's `/MIR` would overwrite edits in the
      deployment.
  - 2D preview in Rust, from a `sprites-core` crate split out of `native/`. The 3D preview
    (a second Godot instance vs "show on her real body") is decided by measurement.
  - The wheel's 8 slots move into `character.toml [wheel]`.
  - `customize.py` is retired at the end.
  - Ten steps, each verified; step 0 is a memory baseline.

## Things found while reading
- The `_bake_key` in `overlay3d/raphael.gd` hashes the whole cfg, so any slot edit rebakes every
  Mixamo take. Plan B measures that before deciding whether per-take caching is worth it.
- `packaging/deploy.ps1` mirrors the app with `/MIR`, so any studio edit has to live in AppData,
  not in the deployment.
- The pose wheel is hard-coded: `wheel.py POSES` + `stage.py PERFORM`.

## Decided (Saber, 2026-11-15; folded into both plans)
1. Cat art goes into git.
2. The cat has no hub link and no Customize fallback: its double-click connects only once the
   studio UI is done.
3. Studio backdrop: a blurred wallpaper that can be changed (Windows wallpaper by default,
   Backdrop… to pick another), not Acrylic.
4. 3D preview: a second Godot instance is OK (still measured and recorded).
5. The wheel is fixed at 8 slots.
6. New Mixamo takes live in separate grouped folders, `overlay3d/anims/mixamo/<group>/`. No Godot
   change is needed, because cfg entries take `group/file.fbx`.
7. `customize.py` is kept one release as a fallback ("Classic Customize…"), then deleted.

## Still open
- Cat size: 16 × 16 at 4×, or bigger?
- Should the cat follow a left or top taskbar?
- Should the cat show while Raphael is hidden?
- Purple or teal title bar?
- Can a wheel slot hold a sequence?
- Default take-group names?
