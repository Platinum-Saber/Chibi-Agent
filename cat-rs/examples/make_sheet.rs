//! Writes `assets/cat/cat.png`, the cat's sprite sheet: 12 coats x 7 animations, 22 x 22 frames, RGBA.
//! `cargo run --example make_sheet` (from cat-rs/).
//!
//! The pose is Saber's reference cat (the white cat of the reference sheet, 2026-11-15) traced pixel
//! for pixel: a 17 x 10 head with two-pixel ear tips, grey-then-pink inner ears, white cheek tufts
//! past the outline at eye level, 1 x 2 eyes with a faint blush beside them and a one-pixel nose, a chin
//! dip, front legs split by dark lines, pink toe beans, the tail wrapped round the right haunch, and a
//! one-pixel shadow to the right of the outline.
//!
//! After a run the PNG can be hand-edited (any RGBA editor); running this again overwrites the edits.
//! Layout: coat blocks top to bottom (order: `cat::sheet::COATS`), each 7 rows (animations) of up to
//! 4 frames; see assets/cat/README.md.
//!
//! Shape pixels: . transparent  o outline  b fur  s fur shade  e eyes  n nose/inner ears
//! k blush/toe beans  h highlight (a raised paw). Each coat colours them by region (patterns), then the
//! frame is shifted (head down) and the shadow added, so patterns move with her.

const W: usize = 22;

#[rustfmt::skip]
const BASE: [&str; W] = [
    "...oo......oo.........",
    "..osso....osso........",
    "..onbsoooosbnso.......",
    ".osnnbbbbbbnnbo.......",
    ".osnbbbbbbbbnbbo......",
    ".osbbbbbbbbbbbbo......",
    "osbbbbbbbbbbbbbbo.....",
    "sbbbbbbbbbbbbbbbo.....",
    "osbbbebbbbebbbbbs.....",
    "sbbbkebnbbekbbbo......",
    ".osbbbbbbbbbbbbb......",
    "..obbbbbbbbbbbo.......",
    "...oobbbbbbooo........",
    "..obbbbbbbbbbbo.......",
    "..obbbbbbbbbbbbo......",
    "..obbbbobbbbbobso.....",
    "..obbbbobbbbbobbo.....",
    "...obbbobbbbobbbso....",
    "...obbbobbbbobbsso....",
    "....okbobkbobbsso.....",
    ".....oooooo.oooo......",
    "......................",
];

#[derive(Clone, Copy, PartialEq)]
enum Pattern {
    Solid,
    Tabby,    // p1: stripes
    Bicolour, // p1: the dark coat over a white one (head top, back, tail)
    Tuxedo,   // p1: black everywhere but muzzle, blaze, chest and front paws
    Calico,   // p1: dark patch, p2: orange patches
    Points,   // p1: the points (ears, face mask, tail)
}

struct Coat {
    o: u32, b: u32, s: u32, e: u32, n: u32, h: u32,
    pat: Pattern, p1: u32, p2: u32,
}

/// The same order as cat::sheet::COATS.
fn coats() -> Vec<Coat> {
    use Pattern::*;
    let c = |o, b, s, e, n, h, pat, p1, p2| Coat { o, b, s, e, n, h, pat, p1, p2 };
    vec![
        c(0x484848, 0xfdfdfd, 0xdddcdc, 0x5096c4, 0xd6989e, 0xffffff, Solid, 0, 0),           // white
        c(0x3c3a42, 0x9a9ea7, 0x80848e, 0x3d8f74, 0xd8a0ad, 0xadb1b9, Solid, 0, 0),           // grey
        c(0x7a4618, 0xf4b860, 0xe39c42, 0x5e8f2e, 0xf0a49c, 0xfad08a, Tabby, 0xd8862f, 0),    // ginger
        c(0x6a2e16, 0xe8935e, 0xd27a48, 0x4a3226, 0xf2a29a, 0xf4b48a, Tabby, 0xc4663a, 0),    // orange
        c(0x3a3436, 0xfaf8f6, 0xe2dde2, 0x3f72d6, 0xf0a2b2, 0xffffff, Bicolour, 0x6e686c, 0), // grey & white
        c(0x4c4c54, 0xe6e8ec, 0xcfd2d8, 0x5f8f6a, 0xeaa6b2, 0xf6f7f9, Tabby, 0x858a93, 0),    // silver tabby
        c(0x0c0a0d, 0x221e24, 0x161318, 0xe8b23a, 0xc98e9c, 0x2e2a30, Solid, 0, 0),           // black
        c(0x3e3434, 0xfaf8f4, 0xe4dfda, 0x5e8f2e, 0xf0a2ae, 0xffffff, Calico, 0x3e3636, 0xea995a), // calico
        c(0x5a3a26, 0xba8c68, 0xa07352, 0x55621f, 0xe89a96, 0xd6b08e, Tabby, 0x86583a, 0),    // brown tabby
        c(0x4a3a30, 0xf3ebda, 0xe0d4bc, 0x5fa6e4, 0x8a6a5a, 0xf8f2e6, Points, 0x6a4e3e, 0),   // siamese
        c(0x86586a, 0xf7d6de, 0xebbcc8, 0x64a2e2, 0xe98aa6, 0xfbe6ec, Solid, 0, 0),           // pink
        c(0x0b0a0c, 0xf6f6f4, 0xdedcdc, 0xc89c3c, 0xe2a0ae, 0xffffff, Tuxedo, 0x1e1b1f, 0),   // tuxedo
    ]
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let mut c = 0;
    for sh in [16, 8, 0] {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        c |= ((x + (y - x) * t).round() as u32) << sh;
    }
    c
}
fn shade(c: u32) -> u32 {
    mix(c, 0x000000, 0.15)
}

// regions, in the unshifted pose (eyes at x 5 and 10, rows 8-9; nose x 7, row 9)
fn muzzle(x: usize, y: usize) -> bool { (9..=11).contains(&y) && (4..=11).contains(&x) }
fn blaze(x: usize, y: usize) -> bool { (6..=8).contains(&y) && (6..=9).contains(&x) }
fn chest(x: usize, y: usize) -> bool { (12..=16).contains(&y) && (4..=11).contains(&x) }
fn front(x: usize, y: usize) -> bool { (17..=19).contains(&y) && (4..=11).contains(&x) }
fn tail(x: usize, y: usize) -> bool { x >= 13 && y >= 15 }

/// The colour of shape pixel `ch` at (x, y) for `c`; None = transparent.
fn colour(c: &Coat, ch: char, x: usize, y: usize) -> Option<u32> {
    let fur = |base: u32| Some(if ch == 's' { shade(base) } else { base });
    match ch {
        '.' => None,
        'o' => Some(c.o),
        'e' => Some(c.e),
        'n' => {
            if c.pat == Pattern::Points && y <= 4 { Some(mix(c.p1, c.n, 0.35)) } else { Some(c.n) }
        }
        'k' => Some(mix(c.n, c.b, 0.55)),
        'b' | 's' | 'h' => {
            let own = match ch { 'b' => c.b, 's' => c.s, _ => c.h };
            match c.pat {
                Pattern::Solid => Some(own),
                Pattern::Tabby => {
                    let stripe = (y == 4 && [5, 7, 8, 10].contains(&x))
                        || (y == 5 && [6, 9].contains(&x))
                        || ((y == 8 || y == 10) && (x <= 1 || x >= 15))
                        || ((y == 14 || y == 16) && (12..=13).contains(&x))
                        || (tail(x, y) && (x + y) % 2 == 0)
                        || (y == 18 && x == 5);
                    if stripe && ch != 'h' { fur(c.p1) } else { Some(own) }
                }
                Pattern::Bicolour => {
                    let white = muzzle(x, y) || chest(x, y) || front(x, y) || ch == 'h';
                    let dark = !white && (y <= 7 || (y <= 10 && (x <= 2 || x >= 14)) || (y >= 13 && x >= 12));
                    if dark { fur(c.p1) } else { Some(own) }
                }
                Pattern::Tuxedo => {
                    let white = muzzle(x, y) || blaze(x, y) || chest(x, y) || (y == 19 && (4..=11).contains(&x)) || ch == 'h';
                    if white { Some(own) } else { fur(c.p1) }
                }
                Pattern::Calico => {
                    if ch == 'h' {
                        Some(own)
                    } else if tail(x, y) {
                        if x >= 15 && y <= 17 { fur(c.p1) } else { fur(c.p2) }
                    } else if y <= 7 && x <= 7 {
                        fur(c.p1)
                    } else if (y <= 8 && x >= 9) || ((14..=17).contains(&y) && (11..=12).contains(&x)) {
                        fur(c.p2)
                    } else {
                        Some(own)
                    }
                }
                Pattern::Points => {
                    let core = y <= 4 || ((7..=10).contains(&y) && (3..=12).contains(&x)) || tail(x, y);
                    let ring = (y == 6 && (3..=12).contains(&x)) || ((7..=10).contains(&y) && (x == 2 || x == 13));
                    if core { fur(c.p1) } else if ring { fur(mix(c.p1, c.b, 0.5)) } else { Some(own) }
                }
            }
        }
        _ => panic!("bad pixel {ch:?}"),
    }
}

type Shape = Vec<String>;

fn base() -> Shape {
    BASE.iter().map(|s| s.to_string()).collect()
}
fn with(mut f: Shape, rows: &[(usize, &str)]) -> Shape {
    for (r, s) in rows {
        assert_eq!(s.len(), W, "row {r}: {s}");
        f[*r] = s.to_string();
    }
    f
}
fn set(mut f: Shape, r: usize, x: usize, c: char) -> Shape {
    f[r].replace_range(x..x + 1, &c.to_string());
    f
}
/// Eyes shut: the eyes' upper row becomes fur, the lower a dark line.
fn closed(f: Shape) -> Shape {
    let rows: Vec<usize> = (0..f.len()).filter(|&r| f[r].contains('e')).collect();
    let top = rows.first().copied();
    f.into_iter()
        .enumerate()
        .map(|(r, line)| if Some(r) == top && rows.len() > 1 { line.replace('e', "b") } else { line.replace('e', "o") })
        .collect()
}

/// A frame: its shape, and whether the head (rows 0-11) sits one pixel lower (a breath, asleep).
struct Spec {
    shape: Shape,
    down: bool,
}
fn up(shape: Shape) -> Spec { Spec { shape, down: false } }
fn down(shape: Shape) -> Spec { Spec { shape, down: true } }

const SHADOW: u32 = 0x5000_0000; // black at ~31 %: same as cat::render's premultiplied shadow

/// Colour a frame for a coat: ARGB (non-premultiplied), shifted, with its shadow.
fn render(c: &Coat, s: &Spec) -> Vec<u32> {
    let mut px = vec![0u32; W * W];
    for (y, line) in s.shape.iter().enumerate() {
        assert_eq!(line.len(), W, "line {y}: {line}");
        for (x, ch) in line.chars().enumerate() {
            if let Some(rgb) = colour(c, ch, x, y) {
                px[y * W + x] = 0xff00_0000 | rgb;
            }
        }
    }
    if s.down {
        let src = px.clone();
        for x in 0..W {
            px[x] = 0;
        }
        for y in 1..=12 {
            for x in 0..W {
                px[y * W + x] = src[(y - 1) * W + x];
            }
        }
    }
    // the reference's shadow: one pixel to the right of the drawn pixels
    let solid = px.clone();
    for y in 0..W {
        for x in 1..W {
            if solid[y * W + x] == 0 && solid[y * W + x - 1] != 0 {
                px[y * W + x] = SHADOW;
            }
        }
    }
    px
}

fn main() {
    let tail_up = with(base(), &[
        (13, "..obbbbbbbbbbbo.oo...."),
        (14, "..obbbbbbbbbbbboso...."),
        (15, "..obbbbobbbbbobsso...."),
    ]);
    let tail_out = with(base(), &[
        (17, "...obbbobbbbobbbsoooo."),
        (18, "...obbbobbbbobbssssso."),
        (19, "....okbobkbobbsssssso."),
        (20, ".....oooooo.ooooooooo."),
    ]);
    let ear = with(base(), &[(0, "...oo................."), (1, "..osso....oooo........")]);
    let yawn = closed(with(base(), &[(10, ".osbbbokobbbbbbb......")]));
    // groom: the left paw up at her mouth
    let mut paw = closed(with(base(), &[
        (10, ".osbbohhobbbbbbb......"),
        (11, "..obbohhobbbbbo......."),
        (12, "...ooohhobbooo........"),
    ]));
    for r in 15..=18 {
        paw = set(paw, r, 7, 'b');
    }
    paw = set(paw, 19, 5, 'b');
    let lick = set(paw.clone(), 10, 7, 'n');
    let rows: Vec<Vec<Spec>> = vec![
        vec![up(base()), down(base())],                 // 0 sit: breathe
        vec![up(base()), up(closed(base()))],           // 1 blink
        vec![up(base()), up(tail_up), up(tail_out)],    // 2 tail flick
        vec![up(base()), up(ear)],                      // 3 ear twitch
        vec![up(closed(base())), up(yawn)],             // 4 yawn
        vec![up(paw), up(lick)],                        // 5 groom
        vec![down(closed(base())), up(closed(base()))], // 6 sleep (head low, breathing)
    ];
    let coats = coats();
    let (cols, per) = (4usize, rows.len());
    let (w, h) = (cols * W, coats.len() * per * W);
    let mut img = vec![0u8; w * h * 4];
    for (ci, coat) in coats.iter().enumerate() {
        for (ri, row) in rows.iter().enumerate() {
            assert!(row.len() <= cols);
            for (fi, spec) in row.iter().enumerate() {
                let px = render(coat, spec);
                for y in 0..W {
                    for x in 0..W {
                        let p = px[y * W + x];
                        let (gx, gy) = (fi * W + x, (ci * per + ri) * W + y);
                        let i = (gy * w + gx) * 4;
                        img[i..i + 4].copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
                    }
                }
            }
        }
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/cat/cat.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&img).unwrap();
    println!("wrote {} ({w} x {h}: {} coats x {per} animations)", out.display(), coats.len());
}
