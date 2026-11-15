# The desktop cat's sprite sheet

`cat.png`: 8-bit **indexed** PNG, 16 × 16 frames, one row per animation, up to 4 frames a row.
Our own art (Saber, 2026-11-15: it goes into git). `raphael-cat.exe` loads it from
`assets\cat\cat.png` beside the app, falling back to the copy built into the exe.

| Index | Meaning | White | Black | Dark orange |
|---|---|---|---|---|
| 0 | transparent | | | |
| 1 | outline (and the mouth) | `#2a2a33` | `#cfc8bd` | `#2a1608` |
| 2 | body | `#f4f1ea` | `#17161b` | `#b5531c` |
| 3 | eyes | `#3a7d44` | `#f2c14e` | `#6fbf73` |
| 4 | nose, inner ears, tongue | `#e89aa6` | `#b56576` | `#f0a07a` |

The PNG's own palette is the white one; the app swaps palettes itself, so **only the indices
matter**. Keep the file indexed when editing (Aseprite: Indexed mode), and use indices 0–4 only.
The loader refuses anything else and falls back to the built-in sheet.

| Row | Animation | Frames |
|---|---|---|
| 0 | sit (breathe) | sit, head down 1 px |
| 1 | blink | open, closed |
| 2 | tail flick | rest, up, out |
| 3 | ear twitch | rest, right ear back |
| 4 | yawn | eyes shut, mouth open |
| 5 | groom | paw up, lick |
| 6 | sleep (loaf) | head down, head up (eyes shut) |

The timing of each animation is in `cat-rs/src/anim.rs`, not in the sheet.

- `cargo run --example make_sheet` (in `cat-rs/`) regenerates the sheet from its ASCII source.
  Don't run it after hand edits: it overwrites them.
- `cargo run --example preview_sheet -- out.png` draws every frame in all three palettes, to
  check edits.
