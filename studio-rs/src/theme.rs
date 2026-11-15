//! The look: Splat to Model's dark glass tokens (D:\Projects\Gaussian Splatting\splat_to_model\ui\desktop\
//! src\style.css, dark set) on egui, with Segoe UI when Windows has it.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

pub const INK: Color32 = Color32::from_rgb(0xe6, 0xee, 0xf7);
pub const MUTED: Color32 = Color32::from_rgb(0xa9, 0xbc, 0xcd);
pub const FAINT: Color32 = Color32::from_rgb(0x81, 0x97, 0xab);
pub const ACCENT: Color32 = Color32::from_rgb(0x7d, 0xb4, 0xff);
pub const CONTEXT: Color32 = Color32::from_rgb(0xff, 0xd2, 0x8a);
pub const GOOD: Color32 = Color32::from_rgb(0x9b, 0xe3, 0xc2);
pub const WARN: Color32 = Color32::from_rgb(0xff, 0xd2, 0x8a);
pub const PLAY: Color32 = Color32::from_rgb(0x3f, 0xae, 0x5a);

pub fn pane() -> Color32 {
    Color32::from_rgba_unmultiplied(22, 34, 48, 204) // tint 22,34,48 at 0.80
}
pub fn rim() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 38)
}
pub fn line() -> Color32 {
    Color32::from_rgba_unmultiplied(0x9a, 0xb8, 0xd0, 56)
}
pub fn hover() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 31)
}
pub fn checked() -> Color32 {
    Color32::from_rgba_unmultiplied(0x7d, 0xb4, 0xff, 51)
}
pub fn checked_line() -> Color32 {
    Color32::from_rgba_unmultiplied(0x7d, 0xb4, 0xff, 166)
}
pub fn field() -> Color32 {
    Color32::from_rgba_unmultiplied(0x0c, 0x16, 0x20, 184)
}
pub const FIELD_LINE: Color32 = Color32::from_rgb(0x58, 0x72, 0x8c);
pub fn viewport() -> Color32 {
    Color32::from_rgba_unmultiplied(0x12, 0x20, 0x30, 230)
}
pub fn context_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(0x7a, 0x4a, 0x0c, 140)
}
pub fn good_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(0x1f, 0x4a, 0x3a, 216)
}

/// Segoe UI from Windows' fonts folder (no download); egui's own fonts stay as the fallback for symbols.
fn fonts() -> egui::FontDefinitions {
    let mut f = egui::FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-semibold", "seguisb.ttf")] {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            f.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        }
    }
    if f.font_data.contains_key("segoe") {
        f.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if f.font_data.contains_key("segoe-semibold") {
        let mut fam = vec!["segoe-semibold".to_string()];
        fam.extend(f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        f.families.insert(FontFamily::Name("semibold".into()), fam);
    } else {
        let p = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        f.families.insert(FontFamily::Name("semibold".into()), p);
    }
    f
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals(egui::Visuals::dark());
    ctx.style_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(10.0)),
            (TextStyle::Body, FontId::proportional(12.0)),
            (TextStyle::Button, FontId::proportional(12.0)),
            (TextStyle::Heading, FontId::proportional(14.0)),
            (TextStyle::Monospace, FontId::monospace(11.5)),
        ]
        .into();
        let v = &mut s.visuals;
        v.override_text_color = Some(INK);
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgba_unmultiplied(0x18, 0x25, 0x33, 247);
        v.window_stroke = Stroke::new(1.0_f32, rim());
        v.extreme_bg_color = field();
        v.faint_bg_color = hover();
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x7d, 0xb4, 0xff, 90);
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        v.hyperlink_color = ACCENT;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(4);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, line());
        v.widgets.inactive.bg_fill = field();
        v.widgets.inactive.weak_bg_fill = field();
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, FIELD_LINE);
        v.widgets.hovered.weak_bg_fill = hover();
        v.widgets.hovered.bg_fill = hover();
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, checked_line());
        v.widgets.active.bg_fill = checked();
        v.widgets.active.weak_bg_fill = checked();
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        s.spacing.item_spacing = egui::vec2(6.0, 5.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
        s.spacing.slider_width = 120.0;
        s.spacing.interact_size.y = 20.0;
    });
}
