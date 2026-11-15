//! Glass panes over a sharp wallpaper (Saber, 2026-11-15: "the background image shouldn't be blurred;
//! the panels are glass panels with refraction and blur effects", as Splat to Model's Appearance does).
//!
//! The wallpaper is drawn sharp and dimmed. Each pane draws a heavily blurred copy of the wallpaper
//! region under it (the frost), magnified a little around its centre and bent more strongly in a band
//! along each edge (a stylised refraction, not ray tracing), then its tint and a rim light on top.
//! Everything is texture lookups: no per-frame CPU work beyond a few shapes per pane.

use eframe::egui::{epaint::RectShape, pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, TextureId};

pub const TINTS: [(&str, [u8; 3]); 3] = [("Glacier blue", [22, 34, 48]), ("Iris violet", [32, 26, 52]), ("Sea glass", [16, 40, 40])];

#[derive(Clone, Copy)]
pub struct Glass {
    pub sharp: TextureId,
    pub frost: TextureId,
    pub soft: Option<TextureId>, // the background-blur layer, when the blur slider is above 0
    pub img_aspect: f32,
    pub screen: Rect,
    pub dim: f32,
    pub refraction: f32, // 0-1
    pub tint: [u8; 3],
    pub opaque: bool,
}

impl Glass {
    /// The part of the image that covers the window (cropped, never stretched).
    fn cover(&self) -> Rect {
        let sa = self.screen.width() / self.screen.height().max(1.0);
        if sa > self.img_aspect {
            let h = self.img_aspect / sa;
            Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
        } else {
            let w = sa / self.img_aspect;
            Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
        }
    }

    /// Texture coordinate under a screen point.
    pub fn uv_at(&self, p: Pos2) -> Pos2 {
        let c = self.cover();
        let t = (p - self.screen.min) / self.screen.size();
        pos2(c.min.x + t.x * c.width(), c.min.y + t.y * c.height())
    }

    fn uv_rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.uv_at(r.min), self.uv_at(r.max))
    }

    fn shade(&self, extra: f32) -> Color32 {
        let v = (255.0 * (1.0 - (self.dim + extra).clamp(0.0, 0.95))) as u8;
        Color32::from_rgb(v, v, v)
    }

    /// The window's background: the sharp (or softened) wallpaper, dimmed.
    pub fn backdrop(&self, p: &Painter) {
        let tex = self.soft.unwrap_or(self.sharp);
        p.add(RectShape::filled(self.screen, CornerRadius::ZERO, self.shade(0.0)).with_texture(tex, self.cover()));
    }

    /// The shapes of one pane at `r` (draw them under its contents).
    pub fn pane(&self, r: Rect, radius: u8, alpha: f32) -> Vec<Shape> {
        let [tr, tg, tb] = self.tint;
        let mut out = Vec::new();
        if self.opaque {
            out.push(Shape::Rect(RectShape::filled(r, CornerRadius::same(radius), Color32::from_rgb(tr, tg, tb))));
            out.push(Shape::Rect(RectShape::stroke(r, CornerRadius::same(radius), Stroke::new(1.0_f32, rim()), StrokeKind::Inside)));
            return out;
        }
        // frost, magnified about the pane's centre
        let k = 0.06 * self.refraction;
        let src = Rect::from_center_size(r.center(), r.size() * (1.0 - k));
        out.push(Shape::Rect(RectShape::filled(r, CornerRadius::same(radius), self.shade(0.08)).with_texture(self.frost, self.uv_rect(src))));
        // the edges bend harder: a band along each side samples from further in
        let band = (6.0 + 6.0 * self.refraction).min(r.width() / 4.0).min(r.height() / 4.0);
        let pull = 10.0 * self.refraction;
        let inset = radius as f32;
        if band > 2.0 && self.refraction > 0.01 {
            let edges = [
                (Rect::from_min_max(pos2(r.left() + inset, r.top()), pos2(r.right() - inset, r.top() + band)), vec2(0.0, pull)),
                (Rect::from_min_max(pos2(r.left() + inset, r.bottom() - band), pos2(r.right() - inset, r.bottom())), vec2(0.0, -pull)),
                (Rect::from_min_max(pos2(r.left(), r.top() + inset), pos2(r.left() + band, r.bottom() - inset)), vec2(pull, 0.0)),
                (Rect::from_min_max(pos2(r.right() - band, r.top() + inset), pos2(r.right(), r.bottom() - inset)), vec2(-pull, 0.0)),
            ];
            for (e, d) in edges {
                if e.width() > 1.0 && e.height() > 1.0 {
                    // compress the band: it shows a strip twice its size, pulled inwards
                    let s = Rect::from_center_size(e.center() + d, vec2(e.width() * if d.x != 0.0 { 2.0 } else { 1.0 }, e.height() * if d.y != 0.0 { 2.0 } else { 1.0 }));
                    out.push(Shape::Rect(RectShape::filled(e, CornerRadius::ZERO, self.shade(0.02)).with_texture(self.frost, self.uv_rect(s))));
                }
            }
        }
        // tint, rim and a light along the top edge
        out.push(Shape::Rect(RectShape::filled(r, CornerRadius::same(radius), Color32::from_rgba_unmultiplied(tr, tg, tb, (255.0 * alpha) as u8))));
        out.push(Shape::Rect(RectShape::stroke(r, CornerRadius::same(radius), Stroke::new(1.0_f32, rim()), StrokeKind::Inside)));
        let hl = Color32::from_rgba_unmultiplied(255, 255, 255, (34.0 + 40.0 * self.refraction) as u8);
        out.push(Shape::line_segment([pos2(r.left() + inset, r.top() + 1.5), pos2(r.right() - inset, r.top() + 1.5)], Stroke::new(1.0_f32, hl)));
        out
    }
}

pub fn rim() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 38)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(img_aspect: f32) -> Glass {
        Glass { sharp: TextureId::default(), frost: TextureId::default(), soft: None, img_aspect, screen: Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0)), dim: 0.3, refraction: 0.6, tint: TINTS[0].1, opaque: false }
    }

    #[test]
    fn cover_crops_instead_of_stretching() {
        // a 16:9 image in a 16:10 window: full height, sides cropped
        let c = g(16.0 / 9.0).cover();
        assert!((c.height() - 1.0).abs() < 1e-5 && c.width() < 1.0);
        assert!((g(1.6).cover().width() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn uv_maps_the_window_corners_to_the_cover() {
        let gl = g(1.6);
        assert_eq!(gl.uv_at(pos2(0.0, 0.0)), pos2(0.0, 0.0));
        let e = gl.uv_at(pos2(1600.0, 1000.0));
        assert!((e.x - 1.0).abs() < 1e-5 && (e.y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn opaque_panes_have_no_frost() {
        let mut gl = g(1.6);
        gl.opaque = true;
        let shapes = gl.pane(Rect::from_min_size(pos2(10.0, 10.0), vec2(200.0, 100.0)), 8, 0.6);
        assert_eq!(shapes.len(), 2);
        gl.opaque = false;
        assert!(gl.pane(Rect::from_min_size(pos2(10.0, 10.0), vec2(200.0, 100.0)), 8, 0.6).len() > 4);
    }
}
