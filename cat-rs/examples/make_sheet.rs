//! Writes `assets/cat/cat.png`, the cat's sprite sheet, from the ASCII frames below.
//! `cargo run --example make_sheet` (from cat-rs/). After that the PNG is the source: edit it in any
//! pixel editor that keeps indexed colour (palette order: transparent, outline, body, eyes, nose).
//! Rows are animations, columns frames (16 x 16 each); see assets/cat/README.md.

const BASE: [&str; 16] = [
    "................",
    "..o........o....",
    ".obo......obo...",
    ".obnoooooonbo...",
    ".obbbbbbbbbbo...",
    ".obebbbbbbebo...",
    ".obbbbbnbbbbo...",
    "..obbbbbbbbo....",
    "...obbbbbbo.....",
    "..obbbbbbbbo....",
    ".obbbbbbbbbbo.o.",
    ".obbbbbbbbbbobbo",
    ".obbbbbbbbbbbbo.",
    ".obbobbbbobbbo..",
    "..oo.oooo.ooo...",
    "................",
];

type Frame = [String; 16];

fn base() -> Frame {
    BASE.map(String::from)
}
fn with(mut f: Frame, rows: &[(usize, &str)]) -> Frame {
    for (r, s) in rows {
        assert_eq!(s.len(), 16, "row {r}: {s}");
        f[*r] = s.to_string();
    }
    f
}
fn closed(f: Frame) -> Frame {
    f.map(|r| r.replace('e', "o"))
}
/// The head (rows 1-7) one pixel lower, over the neck: a breath, or her head on her paws asleep.
fn head_down(f: Frame) -> Frame {
    let mut g = f.clone();
    g[1] = ".".repeat(16);
    for r in 2..=8 {
        g[r] = f[r - 1].clone();
    }
    g
}

fn main() {
    let sit = base();
    let tail_up = with(base(), &[(9, "..obbbbbbbbo.o.."), (10, ".obbbbbbbbbbobo."), (11, ".obbbbbbbbbbbo..")]);
    let tail_out = with(base(), &[(10, ".obbbbbbbbbbo..."), (11, ".obbbbbbbbbbo..."), (12, ".obbbbbbbbbbbbbo"), (13, ".obbobbbbobbbooo")]);
    let ear = with(base(), &[(1, "..o............."), (2, ".obo.......oo..."), (3, ".obnooooooobo...")]);
    let yawn = closed(with(base(), &[(7, "..obbbonobbo....")]));
    let paw = closed(with(base(), &[(7, "..obobobbbbo...."), (8, "...obobbbbo....."), (13, ".obbbbbbbobbbo..")]));
    let lick = with(paw.clone(), &[(7, "..obobnbbbbo....")]);
    let rows: Vec<Vec<Frame>> = vec![
        vec![sit.clone(), head_down(base())],                  // 0 sit: breathe
        vec![sit.clone(), closed(base())],                     // 1 blink
        vec![sit.clone(), tail_up, tail_out],                  // 2 tail flick
        vec![sit.clone(), ear],                                // 3 ear twitch
        vec![closed(base()), yawn],                            // 4 yawn
        vec![paw, lick],                                       // 5 groom
        vec![closed(head_down(base())), closed(base())],       // 6 sleep (loaf, breathing)
    ];
    let (cols, n) = (4usize, rows.len());
    let (w, h) = (cols * 16, n * 16);
    let mut px = vec![0u8; w * h];
    for (ri, row) in rows.iter().enumerate() {
        assert!(row.len() <= cols);
        for (ci, f) in row.iter().enumerate() {
            for (y, line) in f.iter().enumerate() {
                assert_eq!(line.len(), 16, "row {ri} frame {ci} line {y}: {line}");
                for (x, c) in line.chars().enumerate() {
                    px[(ri * 16 + y) * w + ci * 16 + x] = match c {
                        '.' => 0, 'o' => 1, 'b' => 2, 'e' => 3, 'n' => 4,
                        _ => panic!("bad pixel {c:?}"),
                    };
                }
            }
        }
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/cat/cat.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    // the white palette, so the sheet looks right in an editor; the app swaps palettes itself
    enc.set_palette(vec![0, 0, 0, 0x2a, 0x2a, 0x33, 0xf4, 0xf1, 0xea, 0x3a, 0x7d, 0x44, 0xe8, 0x9a, 0xa6]);
    enc.set_trns(vec![0]);
    let mut wr = enc.write_header().unwrap();
    wr.write_image_data(&px).unwrap();
    println!("wrote {} ({w} x {h}, {n} rows)", out.display());
}
