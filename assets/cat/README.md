# The desktop cat's sprite sheet

`cat.png`: an RGBA PNG of 22 × 22 frames. The pose is traced pixel for pixel from the white cat of Saber's reference sheet
of 12 sitting pixel cats (2026-11-15), and it goes into git. `raphael-cat.exe` loads it from
`assets\cat\cat.png` beside the app, falling back to the copy built into the exe.

Layout: 12 coat blocks from top to bottom. Each block is 7 rows (animations) of up to 4 frames,
so the sheet is 88 × 1848. The coat order is `COATS` in `cat-rs/src/sheet.rs`:

| # | Coat | Pattern |
|---|---|---|
| 0 | white | solid, blue eyes |
| 1 | grey | solid, green eyes |
| 2 | ginger | tabby stripes |
| 3 | orange | tabby stripes |
| 4 | grey & white | bicolour (grey head top, back and tail) |
| 5 | silver tabby | tabby stripes |
| 6 | black | solid, yellow eyes |
| 7 | calico | dark and orange patches |
| 8 | brown tabby | tabby stripes |
| 9 | siamese | points (ears, face mask, tail) |
| 10 | pink | solid |
| 11 | tuxedo | black with white muzzle, blaze, chest and paws |

| Row | Animation | Frames |
|---|---|---|
| 0 | sit (breathe) | sit, head down 1 px |
| 1 | blink | open, closed |
| 2 | tail flick | rest, up, out |
| 3 | ear twitch | rest, right ear back |
| 4 | yawn | eyes shut, mouth open |
| 5 | groom | paw up, lick |
| 6 | sleep | head low, head up (eyes shut) |

- **Timing:** each animation's timing is in `cat-rs/src/anim.rs`, not in the sheet.
- **Shadow:** black at ~31 % alpha, one pixel to the right of the outline (as in the reference).
- **Choosing a cat:** the app scores each coat's sitting frame against the desktop behind it
  (`cat-rs/src/coat.rs`). So a hand-edited coat is scored as it now looks.

## Tools (in `cat-rs/`)
- `cargo run --example make_sheet` regenerates the sheet from its ASCII pose and the coat
  patterns. Don't run it after hand edits: it overwrites them.
- `cargo run --example preview_sheet -- out.png [RRGGBB]` draws every coat and frame on a flat
  background, to check edits.
- `cargo test print_scores -- --ignored --nocapture` prints every coat's score on a few
  backdrops.
