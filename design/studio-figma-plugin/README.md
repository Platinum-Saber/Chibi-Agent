# Raphael Studio · design v1 (local Figma plugin)

Six 1600 × 1000 boards for the studio UI and the desktop cat, in the dark glass ribbon look
of Saber's Splat to Model app (`D:\Projects\Gaussian Splatting\splat_to_model\ui`).

Figma file: https://www.figma.com/design/BiZXcg1mK9TdtDukLXd7ke. Boards 01–03 were built there
through the Figma MCP. The Starter plan's MCP call limit stopped the build before 04–06, so
this plugin builds all six.

## Run it

1. Open the Figma file in the **desktop** app (the browser can't load local plugins).
2. Plugins → Development → Import plugin from manifest… → pick `manifest.json` here.
3. Run **Raphael Studio · design v1**. It adds a page **Raphael Studio · v1 (plugin build)**
   with all six boards and never deletes pages. You can delete the MCP page afterwards: its play
   icons are slightly off-centre, and this build fixes them.

## Boards

| Board | Ribbon tab | Shows |
|---|---|---|
| 01 · Character & outfit | Character | 2D/3D body, outfit carousel, chibi/serious form, live preview |
| 02 · Voice | Voice | F5 / Kokoro, reference clip, speed, NFE, "say this line", test history |
| 03 · Animations | Animations + contextual *Clip tools* | clip slots of `clip_sources.cfg`, takes timeline, add Mixamo FBX |
| 04 · Pose wheel | Wheel | the 8 fixed slots, animation library, drag-to-assign, 2D fallback |
| 05 · Agent model | Agent | chat model, temperature, keep-alive, tool families, quick replies, test turn |
| 06 · Desktop cat · spec | — | 16 × 16 pixel cat, 3 palettes, idle frames, placement, budget |

Timings and sizes in the mock-ups are illustrative unless they come from `config.toml`.

Checked offline: `node --check code.js` and a run against a minimal mock of the Plugin API
(6 boards, ~3,700 nodes, no errors). It has not been run in Figma itself yet.
