//! The three coats (assets/cat/README.md). Colours are 0xRRGGBB per sheet index 0-4.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coat {
    White,
    Black,
    Orange,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub rgb: [u32; 5],
}

impl Coat {
    pub const ALL: [Coat; 3] = [Coat::White, Coat::Black, Coat::Orange];

    pub fn palette(self) -> Palette {
        Palette {
            rgb: match self {
                Coat::White => [0, 0x2a2a33, 0xf4f1ea, 0x3a7d44, 0xe89aa6],
                Coat::Black => [0, 0xcfc8bd, 0x17161b, 0xf2c14e, 0xb56576],
                Coat::Orange => [0, 0x2a1608, 0xb5531c, 0x6fbf73, 0xf0a07a],
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Coat::White => "white",
            Coat::Black => "black",
            Coat::Orange => "dark orange",
        }
    }
}

/// `a` towards `b` by `t` (0..=1), channel by channel: the cross-fade between coats.
pub fn lerp(a: &Palette, b: &Palette, t: f32) -> Palette {
    let t = t.clamp(0.0, 1.0);
    let mut rgb = [0u32; 5];
    for i in 0..5 {
        let mut c = 0u32;
        for sh in [16, 8, 0] {
            let (x, y) = (((a.rgb[i] >> sh) & 0xff) as f32, ((b.rgb[i] >> sh) & 0xff) as f32);
            c |= ((x + (y - x) * t).round() as u32) << sh;
        }
        rgb[i] = c;
    }
    Palette { rgb }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_ends_and_middle() {
        let (w, b) = (Coat::White.palette(), Coat::Black.palette());
        assert_eq!(lerp(&w, &b, 0.0), w);
        assert_eq!(lerp(&w, &b, 1.0), b);
        let m = lerp(&w, &b, 0.5);
        assert_eq!(m.rgb[2] >> 16, (0xf4 + 0x17 + 1) / 2);
    }
}
