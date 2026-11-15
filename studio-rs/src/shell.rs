//! The studio window: the Splat to Model layout (Figma boards 01-06) on egui. Ribbon with tabs and
//! captioned groups; Project / Pipeline / Live processes on the left; document views, the viewport and
//! the stat cards in the middle; Scene and Properties on the right; a status bar. Plan B step 1: the
//! shell with static data; later steps wire each tab to the agent, overlay, voice and Godot.

use std::time::Instant;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, TextureOptions,
};

use crate::backdrop;
use crate::data::{self, Icon, Item, Page, Prop, Tab};
use crate::glass::{self, Glass};
use crate::link::{self, Link, Live};
use crate::settings::Settings;
use crate::theme::{self, ACCENT, CONTEXT, FAINT, GOOD, INK, MUTED, PLAY};

pub struct App {
    tab: Tab,
    last_tab: Tab,
    step: usize,
    pages: Vec<Page>,
    settings: Settings,
    sharp: Option<TextureHandle>,
    frost: Option<TextureHandle>,
    soft: Option<TextureHandle>,
    img_aspect: f32,
    backdrop_note: String,
    show_appearance: bool,
    link: Link,
    live: Live,
    voice: crate::voice::VoiceTab,
    agent: crate::agent::AgentTab,
    character: crate::character::CharacterTab,
    anims: crate::anims::AnimTab,
    demo_anims: bool,
    demo_fbx: Option<std::path::PathBuf>,
    wheel_edit: Option<Vec<crate::wheel::Slot>>,
    wheel_saved: Option<Vec<crate::wheel::Slot>>,
    wheel_moods: Vec<String>,
    wheel_icons: std::collections::HashMap<String, (Option<std::time::SystemTime>, TextureHandle)>,
    wheel_render: Option<(usize, std::sync::mpsc::Receiver<Result<(String, u128), String>>)>,
    wheel_note: String,
    demo_wheel: bool,
    char_tex: Option<(std::path::PathBuf, TextureHandle, u128)>, // the 2D preview: image, texture, ms to load
    demo_character: bool,
    char_ribbon_sword: bool,
    p3d: Option<crate::preview3d::Preview3d>,
    p3d_failed: Option<((std::path::PathBuf, std::path::PathBuf), String)>, // don't retry a key that failed
    p3d_yaw: f32,
    p3d_wire: bool,
    p3d_msaa: u32, // what Godot draws with now
    p3d_grid: bool,
    p3d_frame: bool, // "Frame her" was pressed: tell Godot with the next view message
    p3d_rect: Option<Rect>, // where the Godot window goes this frame (points), set by the viewport
    overlay3d: Option<std::path::PathBuf>,
    studio_hwnd: isize,
    demo_say: bool,
    demo_agent: bool,
    status: String,
    renderer: &'static str,
    t0: Instant,
    first_frame: Option<u128>,
    frames: u64,
    debug: bool,
    frames_reported: u64,
    input_frames: u64,
    update_us: u64,
    spin: bool,
    dwm_pacing: bool,
    frames_report_at: u64,
    wheel_sel: usize,
}

/// The 3D preview's frame rate with the studio focused / not (measured in plan B step 6).
const PREVIEW_FPS: u32 = 30;
const PREVIEW_FPS_AWAY: u32 = 5;

pub fn log(msg: &str) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("ChibiAgent").join("logs")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("studio.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {msg}");
    }
}

/// Which plan B step wires a tab's actions (for the "not wired yet" status line).
fn step_of(tab: Tab) -> u8 {
    match tab {
        Tab::Home => 2,
        Tab::Character => 5,
        Tab::Voice => 3,
        Tab::Animations => 7,
        Tab::Wheel => 8,
        Tab::Agent => 4,
    }
}

/// How the window opens (testing and screenshots).
pub struct Start {
    pub tab: Option<String>,
    pub appearance: bool,
    pub demo_say: bool, // testing: once connected, pick Kokoro and press Say (the buttons' own code)
    pub demo_agent: bool, // testing: once connected, change two settings and send a test turn (the tab's own code)
    pub demo_character: bool, // testing: once the overlay answered, change the height and the form (the tab's own code)
    pub overlay3d: Option<String>, // testing: the overlay3d project for the 3D preview instead of the app's
    pub yaw: Option<f32>,          // testing: turn the 3D preview this many degrees
    pub view: Option<usize>,       // testing: the opening tab's document view (Character: 2 = Wireframe)
    pub demo_anims: bool,          // testing: add a take to Wave, save and reload (the tab's own code)
    pub demo_fbx: Option<String>,  // testing: add this FBX to the group studio-test (no dialog)
    pub demo_wheel: bool,          // testing: slot 8 = one take (Happy.fbx), render its icon, apply
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, t0: Instant, renderer: &'static str, start: Start) -> App {
        theme::apply(&cc.egui_ctx);
        let mut app = App {
            tab: Tab::Character,
            last_tab: Tab::Character,
            step: 0,
            pages: Tab::ALL.iter().map(|&t| data::page(t)).collect(),
            settings: Settings::load(),
            sharp: None,
            frost: None,
            soft: None,
            img_aspect: 16.0 / 9.0,
            backdrop_note: String::new(),
            show_appearance: false,
            link: { let c = cc.egui_ctx.clone(); link::start(move || c.request_repaint()) },
            live: Live { why: "connecting…".into(), ..Live::default() },
            voice: crate::voice::VoiceTab::new(),
            agent: crate::agent::AgentTab::default(),
            character: crate::character::CharacterTab::default(),
            anims: crate::anims::AnimTab::default(),
            demo_anims: false,
            demo_fbx: None,
            wheel_edit: None,
            wheel_saved: None,
            wheel_moods: Vec::new(),
            wheel_icons: Default::default(),
            wheel_render: None,
            wheel_note: String::new(),
            demo_wheel: false,
            char_tex: None,
            demo_character: false,
            char_ribbon_sword: true,
            p3d: None,
            p3d_failed: None,
            p3d_yaw: 0.0,
            p3d_wire: false,
            p3d_msaa: 0,
            p3d_grid: true,
            p3d_frame: false,
            p3d_rect: None,
            overlay3d: None,
            studio_hwnd: 0,
            demo_say: false,
            demo_agent: false,
            status: "Raphael Studio · Voice, Agent and Character are live; Animations and Wheel come next".into(),
            renderer,
            t0,
            first_frame: None,
            frames: 0,
            debug: std::env::args().any(|a| a == "--debug"),
            frames_reported: 0,
            input_frames: 0,
            update_us: 0,
            spin: std::env::args().any(|a| a == "--spin"),
            dwm_pacing: !std::env::args().any(|a| a == "--gl-vsync"),
            frames_report_at: 10,
            wheel_sel: 2,
        };
        app.rebuild_backdrop(&cc.egui_ctx);
        if let Some(t) = start.tab.and_then(|n| Tab::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(&n))) {
            app.tab = t;
            app.last_tab = t;
            app.step = data::STEPS.iter().position(|s| s.1 == t).unwrap_or(0);
        }
        app.show_appearance = start.appearance;
        app.demo_say = start.demo_say;
        app.demo_agent = start.demo_agent;
        app.demo_character = start.demo_character;
        app.demo_anims = start.demo_anims;
        app.demo_fbx = start.demo_fbx.map(std::path::PathBuf::from);
        app.demo_wheel = start.demo_wheel;
        app.overlay3d = start.overlay3d.map(std::path::PathBuf::from);
        app.p3d_yaw = start.yaw.unwrap_or(0.0);
        if let (Some(v), Some(i)) = (start.view, Tab::ALL.iter().position(|&t| t == app.tab)) {
            app.pages[i].view = v;
        }
        app
    }

    fn page(&mut self) -> &mut Page {
        let i = Tab::ALL.iter().position(|&t| t == self.tab).unwrap_or(0);
        &mut self.pages[i]
    }

    /// Decode the wallpaper (sharp layer), get the frost layer (cached), and the softened layer when
    /// Background blur is on. The CPU copies are dropped once uploaded.
    fn rebuild_backdrop(&mut self, ctx: &egui::Context) {
        let t = Instant::now();
        let b = backdrop::build(self.settings.backdrop.as_deref());
        let up = |name: &str, img: &backdrop::Image| ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([img.w, img.h], &img.rgba), TextureOptions::LINEAR);
        self.img_aspect = b.sharp.w as f32 / b.sharp.h.max(1) as f32;
        self.sharp = Some(up("backdrop-sharp", &b.sharp));
        self.frost = Some(up("backdrop-frost", &b.frost));
        self.soft = (self.settings.blur > 0).then(|| up("backdrop-soft", &backdrop::soften(&b.sharp, self.settings.blur)));
        self.backdrop_note = format!(
            "{} · {}x{} decoded in {} ms, frost {} in {} ms",
            b.source, b.sharp.w, b.sharp.h, b.ms_sharp, if b.frost_cached { "cached" } else { "built" }, b.ms_frost
        );
        log(&format!("backdrop: {} (all layers {} ms)", self.backdrop_note, t.elapsed().as_millis()));
    }

    fn glass(&self, ctx: &egui::Context) -> Option<Glass> {
        Some(Glass {
            sharp: self.sharp.as_ref()?.id(),
            frost: self.frost.as_ref()?.id(),
            soft: self.soft.as_ref().map(|t| t.id()),
            img_aspect: self.img_aspect,
            screen: ctx.content_rect(),
            dim: self.settings.dim,
            refraction: self.settings.refraction,
            tint: glass::TINTS[self.settings.tint.min(glass::TINTS.len() - 1)].1,
            opaque: self.settings.opaque,
        })
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.status = format!("Couldn't save the studio settings: {e}");
        }
    }

    fn pick_backdrop(&mut self, ctx: &egui::Context) {
        if let Some(p) = open_image_dialog() {
            self.settings.backdrop = Some(p);
            self.save_and_rebuild(ctx);
        }
    }

    fn save_and_rebuild(&mut self, ctx: &egui::Context) {
        self.save_settings();
        self.rebuild_backdrop(ctx);
    }

    fn action(&mut self, ctx: &egui::Context, label: &str) {
        match label {
            "Appearance" | "Appearance…" => self.show_appearance = true,
            "Backdrop…" => self.pick_backdrop(ctx),
            "Windows wallpaper" => {
                self.settings.backdrop = None;
                self.save_and_rebuild(ctx);
                self.status = "Backdrop: Windows' wallpaper".into();
            }
            // the Voice tab's ribbon and buttons
            "F5 clone" if self.tab == Tab::Voice => self.set_engine(false),
            "Kokoro" if self.tab == Tab::Voice => self.set_engine(true),
            "Say line" | "Say test line" => self.say_line_now(),
            "Clear history" => {
                self.voice.history.clear();
                self.status = "Test history cleared".into();
            }
            "Replay last" => match self.voice.history.first().map(|t| t.text.clone()) {
                Some(line) => {
                    self.voice.line = line;
                    self.say_line_now();
                }
                None => self.status = "No test line yet".into(),
            },
            "Reference clips" | "Kokoro voices" => self.status = "Pick a voice in the list on the right (it follows the engine)".into(),
            "Stop" if self.tab == Tab::Voice => self.status = "Stop: not wired yet (the studio may only set the voice and say test lines)".into(),
            "Apply" | "Save" | "Apply voice" if self.tab == Tab::Voice => self.apply_voice(),
            "Apply" if self.tab == Tab::Agent => self.status = "Agent settings apply as you change them (and go into your config.toml)".into(),
            // the Character tab's ribbon: the same messages as its right pane
            "2D art" | "3D body" if self.tab == Tab::Character => self.char_send(serde_json::json!({"t": "body", "body": if label == "2D art" { "2d" } else { "3d" }})),
            "Chibi" | "Serious" if self.tab == Tab::Character => self.char_send(serde_json::json!({"t": "form", "form": label.to_lowercase()})),
            "Wear outfit" => {
                let sel = self.character.selected.clone();
                if sel.is_empty() {
                    self.status = "Pick an outfit on the right first".into();
                } else {
                    self.char_send(serde_json::json!({"t": "outfit", "outfit": sel, "keep": true}));
                }
            }
            "Frame her" if self.tab == Tab::Character => self.p3d_frame = true,
            "Add Mixamo FBX…" => self.anims_add_fbx(),
            "Save cfg" => self.anims_save(),
            "Apply wheel" => self.wheel_apply(),
            "Reset all 8" => {
                self.wheel_edit = Some(crate::wheel::defaults());
                self.status = "The built-in eight: Apply to use them".into();
            }
            "Render icon" => self.wheel_render_icon(),
            "Play" if self.tab == Tab::Animations => {
                self.anims.take.clear();
                self.status = format!("Playing {} (a random take each time)", self.anims.selected);
            }
            "Open anims folder" => {
                if let Some(p) = &self.anims.project {
                    let _ = std::process::Command::new("explorer").arg(p.join("anims").join("mixamo")).spawn();
                }
            }
            "Apply" if self.tab == Tab::Character => self.status = "Character changes apply as you make them (and go into her character.toml)".into(),
            "Send test turn" => self.send_test_turn(),
            "Refresh from Ollama" => self.status = "The model list is read when the studio connects: reopen the studio to refresh it".into(),
            "Restart agent" => self.status = "Restart: not wired yet (use the tray's Restart for now)".into(),
            "Use config.toml's voice" => {
                self.voice.reset();
                self.status = "Voice: config.toml's own (Apply to use it)".into();
            }
            _ => self.status = format!("{label}: not wired yet (plan B step {})", step_of(self.tab)),
        }
    }

    fn send(&mut self, m: serde_json::Value) {
        if self.link.send.send(m).is_err() {
            self.status = "The hub link has stopped".into();
        }
    }

    fn set_engine(&mut self, kokoro: bool) {
        let have_f5 = self.voice.config.as_ref().map(|c| c.f5).unwrap_or(true);
        if !kokoro && !have_f5 {
            self.status = "F5 is off in config.toml ([voice] f5): only Kokoro can speak".into();
            return;
        }
        let mut e = self.voice.edit.clone().unwrap_or_else(|| self.voice.config_tune());
        if e.kokoro != kokoro {
            e.kokoro = kokoro;
            e.voice = if kokoro { self.voice.kokoro.iter().find(|v| *v == "bf_emma").cloned().or_else(|| self.voice.kokoro.first().cloned()).unwrap_or_else(|| "bf_emma".into()) } else { String::new() };
            if kokoro && e.speed < 0.95 {
                e.speed = 1.0; // F5's 0.90 drags in Kokoro (as Customize does)
            }
        }
        self.voice.edit = Some(e);
        self.status = format!("Voice: {} (Apply or Say to use it)", if kokoro { "Kokoro" } else { "F5 clone" });
    }

    fn apply_voice(&mut self) {
        if !self.live.up {
            self.status = format!("Can't apply the voice: {}", self.live.why);
            return;
        }
        if let Some(m) = self.voice.apply() {
            let label = self.voice.current.as_ref().map(|t| t.label()).unwrap_or_default();
            self.send(m);
            self.status = format!("Voice applied: {label} (saved in character.toml by the overlay)");
        }
    }

    /// The Agent tab's ribbon shows the settings in use.
    fn char_send(&mut self, m: serde_json::Value) {
        if !self.live.up {
            self.status = format!("Can't change her: {}", self.live.why);
            return;
        }
        self.character.note.clear();
        self.send(m);
    }

    /// The Character tab's ribbon shows her body and form; its Hold sword box edits the selected outfit.
    fn sync_character_ribbon(&mut self) {
        let Some(w) = self.character.worn.clone() else { return };
        let Some(i) = Tab::ALL.iter().position(|&t| t == Tab::Character) else { return };
        let mut ribbon_sword = self.char_ribbon_sword;
        for g in self.pages[i].ribbon.iter_mut() {
            for it in g.items.iter_mut() {
                match it {
                    Item::Big { label, on, .. } if label == "2D art" => *on = w.body == "2d",
                    Item::Big { label, on, .. } if label == "3D body" => *on = w.body == "3d",
                    Item::Big { label, on, .. } if label == "Chibi" => *on = w.form != "serious",
                    Item::Big { label, on, .. } if label == "Serious" => *on = w.form == "serious",
                    Item::Checks(v) => {
                        for (l, b) in v.iter_mut() {
                            if l == "Hold sword" {
                                if let Some(e) = self.character.edit.as_mut() {
                                    // ticked in the ribbon since the last frame: that's an edit; else show the edit
                                    if *b != ribbon_sword { e.sword = *b } else { *b = e.sword }
                                }
                                ribbon_sword = *b;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.char_ribbon_sword = ribbon_sword;
    }

    /// The Character ribbon's Floor grid box (the 3D preview's grid).
    fn char_floor_grid(&self) -> bool {
        let Some(i) = Tab::ALL.iter().position(|&t| t == Tab::Character) else { return true };
        for g in &self.pages[i].ribbon {
            for it in &g.items {
                if let Item::Checks(v) = it {
                    if let Some((_, b)) = v.iter().find(|(l, _)| l == "Floor grid") {
                        return *b;
                    }
                }
            }
        }
        true
    }

    fn sync_agent_ribbon(&mut self) {
        let Some(s) = self.agent.got.clone() else { return };
        let Some(i) = Tab::ALL.iter().position(|&t| t == Tab::Agent) else { return };
        for g in self.pages[i].ribbon.iter_mut() {
            for it in g.items.iter_mut() {
                match it {
                    Item::Fields { rows, .. } => {
                        for (l, v) in rows.iter_mut() {
                            match l.as_str() {
                                "Chat" => *v = s.model.clone(),
                                "Vision" => *v = s.vision_model.clone(),
                                "Embed" => *v = s.embed_model.clone(),
                                "Temperature" => *v = format!("{:.2}", s.temperature),
                                "Context" => *v = s.num_ctx.to_string(),
                                "Keep alive" => *v = s.keep_alive.clone(),
                                "Families" => *v = s.families.to_string(),
                                "Margin" => *v = format!("{:.3}", s.margin),
                                "Min sim" => *v = format!("{:.2}", s.min_sim),
                                _ => {}
                            }
                        }
                    }
                    Item::Checks(v) => {
                        for (l, b) in v.iter_mut() {
                            match l.as_str() {
                                "Per-turn selection" => *b = s.select,
                                "Quick replies" => *b = s.quick_replies,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// The Voice tab's ribbon shows the voice being edited (engine buttons, speed, NFE, runtime).
    fn sync_voice_ribbon(&mut self) {
        let Some(e) = self.voice.edit.clone() else { return };
        let cfg = self.voice.config.clone();
        let voice_up = self.live.has("voice");
        let Some(i) = Tab::ALL.iter().position(|&t| t == Tab::Voice) else { return };
        for g in self.pages[i].ribbon.iter_mut() {
            for it in g.items.iter_mut() {
                match it {
                    Item::Big { label, on, .. } if label == "F5 clone" => *on = !e.kokoro,
                    Item::Big { label, on, .. } if label == "Kokoro" => *on = e.kokoro,
                    Item::Fields { rows, .. } => {
                        for (l, v) in rows.iter_mut() {
                            match l.as_str() {
                                "Speed" => *v = format!("{:.2}", e.speed),
                                "NFE" => *v = if e.kokoro { "—".into() } else { e.nfe.to_string() },
                                "Engine" => if let Some(c) = &cfg { *v = c.f5_engine.clone() },
                                "EP" => if let Some(c) = &cfg { *v = c.f5_onnx_ep.clone() },
                                "Status" => *v = if voice_up { "connected".into() } else { "not connected".into() },
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn say_line_now(&mut self) {
        if !self.live.up {
            self.status = format!("Can't say it: {}", self.live.why);
            return;
        }
        if !self.live.has("voice") {
            self.status = "Her voice process isn't connected".into();
            return;
        }
        let msgs = self.voice.say();
        let applied = msgs.len() > 1;
        for m in msgs {
            self.send(m);
        }
        self.status = if applied { "Speaking… (the new voice loads first)".into() } else { "Speaking…".into() };
    }
}

// --- the Win32 file picker (no extra crate) ----------------------------------------------------
fn open_image_dialog() -> Option<std::path::PathBuf> {
    open_dialog("Images (*.jpg, *.jpeg, *.png)\0*.jpg;*.jpeg;*.png\0\0", "Studio backdrop")
}

/// The Windows open-file dialog: `filter` in its "name\0pattern\0\0" form.
fn open_dialog(filter: &str, title: &str) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title: Vec<u16> = format!("{title}\0").encode_utf16().collect();
    let mut file = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let n = file.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&file[..n]).into())
}

// --- small painted widgets ----------------------------------------------------------------------
fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon) {
    match icon {
        Icon::Play => {
            p.circle_filled(r.center(), r.width() / 2.0, PLAY);
            let (c, s) = (r.center(), r.width() * 0.22);
            p.add(Shape::convex_polygon(vec![pos2(c.x - s * 0.8, c.y - s), pos2(c.x + s, c.y), pos2(c.x - s * 0.8, c.y + s)], Color32::WHITE, Stroke::NONE));
        }
        _ => {
            p.rect(r, CornerRadius::same(5), Color32::from_rgba_unmultiplied(0x7d, 0xb4, 0xff, 30), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
            let inner = r.shrink(r.width() * 0.28);
            match icon {
                Icon::Dot => {
                    p.circle_filled(r.center(), r.width() * 0.2, ACCENT);
                }
                Icon::Add => {
                    let c = r.center();
                    let s = r.width() * 0.25;
                    p.line_segment([pos2(c.x - s, c.y), pos2(c.x + s, c.y)], Stroke::new(2.0_f32, ACCENT));
                    p.line_segment([pos2(c.x, c.y - s), pos2(c.x, c.y + s)], Stroke::new(2.0_f32, ACCENT));
                }
                _ => {
                    p.rect_filled(inner, CornerRadius::same(2), ACCENT.gamma_multiply(0.85));
                }
            }
        }
    }
}

fn big_button(ui: &mut egui::Ui, label: &str, icon: Icon, on: bool, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 66.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), theme::hover());
    }
    paint_icon(p, Rect::from_center_size(pos2(rect.center().x, rect.top() + 17.0), vec2(22.0, 22.0)), icon);
    let mut job = egui::text::LayoutJob::simple(label.to_string(), FontId::proportional(11.0), INK, width - 4.0);
    job.halign = Align::Center;
    let g = p.layout_job(job);
    p.galley(pos2(rect.center().x, rect.top() + 32.0), g, INK);
    resp
}

fn small_command(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let font = FontId::proportional(11.0);
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), INK).size().x + 24.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(3), theme::hover());
    }
    p.rect_filled(Rect::from_min_size(pos2(rect.left() + 3.0, rect.center().y - 6.0), vec2(12.0, 12.0)), CornerRadius::same(3), ACCENT.gamma_multiply(0.5));
    p.text(pos2(rect.left() + 20.0, rect.center().y), Align2::LEFT_CENTER, label, font, INK);
    resp
}

fn caption(ui: &mut egui::Ui, text: &str, color: Color32, size: f32) {
    ui.label(egui::RichText::new(text).color(color).size(size));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::semibold(12.5)).color(INK));
}

fn kicker(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(9.5).color(FAINT).strong());
}

fn pill(ui: &mut egui::Ui, text: &str) {
    let font = FontId::proportional(10.0);
    let w = ui.painter().layout_no_wrap(text.to_string(), font.clone(), GOOD).size().x + 20.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), theme::good_fill());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, GOOD);
}

// --- the stand-in figure (the 3D/2D preview arrives in plan B steps 5-6) ------------------------
fn figure(p: &egui::Painter, cx: f32, feet: f32, h: f32, alpha: f32) {
    let c = |r: u8, g: u8, b: u8| Color32::from_rgba_unmultiplied(r, g, b, (255.0 * alpha) as u8);
    let r = |x: f32, y: f32, w: f32, hh: f32| Rect::from_min_size(pos2(cx + x * h, feet + y * h), vec2(w * h, hh * h));
    p.add(Shape::ellipse_filled(pos2(cx, feet), vec2(h * 0.28, h * 0.04), Color32::from_black_alpha((90.0 * alpha) as u8)));
    p.rect_filled(r(-0.11, -0.80, 0.22, 0.62), CornerRadius::same(10), c(0xc9, 0xd1, 0xe3));
    p.rect_filled(r(-0.07, -0.24, 0.05, 0.22), CornerRadius::same(2), c(0x1d, 0x24, 0x33));
    p.rect_filled(r(0.02, -0.24, 0.05, 0.22), CornerRadius::same(2), c(0x1d, 0x24, 0x33));
    p.rect_filled(r(-0.17, -0.66, 0.34, 0.46), CornerRadius::same(10), c(0x28, 0x34, 0x4d));
    p.rect_filled(r(-0.22, -0.62, 0.06, 0.30), CornerRadius::same(6), c(0x28, 0x34, 0x4d));
    p.rect_filled(r(0.16, -0.62, 0.06, 0.30), CornerRadius::same(6), c(0x28, 0x34, 0x4d));
    p.rect_filled(r(-0.15, -0.68, 0.30, 0.06), CornerRadius::same(6), c(0x2f, 0xb7, 0xa8));
    p.rect_filled(r(-0.025, -0.60, 0.05, 0.36), CornerRadius::same(2), c(0xd9, 0xb4, 0x5a));
    p.add(Shape::ellipse_filled(pos2(cx, feet - h * 0.79), vec2(h * 0.10, h * 0.11), c(0xf1, 0xd9, 0xc8)));
    p.rect_filled(r(-0.12, -0.93, 0.24, 0.09), CornerRadius::same(8), c(0xdf, 0xe5, 0xf1));
    p.circle_filled(pos2(cx - h * 0.04, feet - h * 0.78), h * 0.015, c(0xc2, 0x28, 0x3b));
    p.circle_filled(pos2(cx + h * 0.04, feet - h * 0.78), h * 0.015, c(0xc2, 0x28, 0x3b));
}

fn gizmo(p: &egui::Painter, o: Pos2) {
    for (d, col, l) in [(vec2(-14.0, -30.0), Color32::from_rgb(0x3d, 0x7f, 0xe0), "Z"), (vec2(14.0, -14.0), Color32::from_rgb(0x7a, 0xa4, 0x3a), "Y"), (vec2(20.0, 12.0), Color32::from_rgb(0xd8, 0x4a, 0x4a), "X")] {
        p.line_segment([o, o + d], Stroke::new(1.5_f32, col.gamma_multiply(0.7)));
        p.circle_filled(o + d, 10.0, col);
        p.text(o + d, Align2::CENTER_CENTER, l, theme::semibold(11.0), Color32::WHITE);
    }
}

/// An annulus segment as thin convex quads (egui fills convex polygons only).
fn ring_segment(p: &egui::Painter, c: Pos2, r_in: f32, r_out: f32, a0: f32, a1: f32, fill: Color32, edge: Stroke) {
    let n = 10;
    let at = |r: f32, a: f32| pos2(c.x + r * a.cos(), c.y + r * a.sin());
    for i in 0..n {
        let (s, e) = (a0 + (a1 - a0) * i as f32 / n as f32, a0 + (a1 - a0) * (i + 1) as f32 / n as f32);
        p.add(Shape::convex_polygon(vec![at(r_in, s), at(r_out, s), at(r_out, e), at(r_in, e)], fill, Stroke::NONE));
    }
    let mut outline: Vec<Pos2> = (0..=n).map(|i| at(r_out, a0 + (a1 - a0) * i as f32 / n as f32)).collect();
    outline.extend((0..=n).rev().map(|i| at(r_in, a0 + (a1 - a0) * i as f32 / n as f32)));
    outline.push(outline[0]);
    p.add(Shape::line(outline, edge));
}

/// A glass pane around `add`: its glass is painted under the contents (a placeholder shape is
/// reserved first, then filled once the pane's size is known).
fn pane<R>(g: Option<Glass>, ui: &mut egui::Ui, radius: u8, margin: Margin, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let idx = ui.painter().add(Shape::Noop);
    let r = egui::Frame::new().inner_margin(margin).show(ui, add);
    let rect = r.response.rect;
    let shapes = match g {
        Some(g) => g.pane(rect, radius, 0.55),
        None => vec![Shape::rect_filled(rect, CornerRadius::same(radius), theme::pane())],
    };
    ui.painter().set(idx, Shape::Vec(shapes));
    r.inner
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [0.10, 0.14, 0.19, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let frame_t = Instant::now();
        self.frames += 1;
        // frames drawn per 10 s, logged with --debug: the studio should only redraw on input or news.
        // Also counts the frames that had input, and why egui asked for the next one.
        if self.debug {
            if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
                self.input_frames += 1;
            }
            let s = self.t0.elapsed().as_secs();
            if s >= self.frames_report_at {
                let cause = ctx.repaint_causes().iter().map(|c| c.to_string()).collect::<Vec<_>>().join("; ");
                let n = (self.frames - self.frames_reported).max(1);
                log(&format!("debug: {} frames in the last 10 s ({} with input), update() {} us a frame; repaint causes: {cause}", self.frames - self.frames_reported, self.input_frames, self.update_us / n));
                self.update_us = 0;
                self.frames_reported = self.frames;
                self.input_frames = 0;
                self.frames_report_at = s + 10;
            }
            if self.spin {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(10));
            }
        }
        while let Ok(ev) = self.link.events.try_recv() {
            self.live.apply(&ev);
            if let link::Event::Message(m) = &ev {
                self.voice.on_message(m);
                self.agent.on_message(m);
                self.character.on_message(m);
            }
        }
        if self.demo_say && self.live.up && self.live.has("voice") && self.voice.config.is_some() {
            self.demo_say = false;
            self.set_engine(true);
            self.say_line_now();
        }
        if self.demo_agent && self.live.up && self.agent.got.is_some() {
            self.demo_agent = false;
            if let Some(e) = self.agent.edit.as_mut() {
                e.temperature = 0.55;
                e.keep_alive = "10m".into();
            }
            self.agent.line = "What's on tomorrow?".into();
            self.send_test_turn();
        }
        if self.demo_character && self.live.up && self.character.character.is_some() && self.character.worn.is_some() {
            self.demo_character = false;
            self.character.refresh_moods();
            self.character.sync_edit();
            if let Some(e) = self.character.edit.as_mut() {
                e.height += 20;
            }
            // the form there and back, so she ends as she started
            let now = self.character.worn.as_ref().map(|w| w.form.clone()).filter(|f| !f.is_empty()).unwrap_or_else(|| "chibi".into());
            let other = if now == "serious" { "chibi" } else { "serious" };
            self.send(serde_json::json!({"t": "form", "form": other}));
            self.send(serde_json::json!({"t": "form", "form": now}));
            self.status = "demo: height +20, form there and back".into();
        }
        self.sync_voice_ribbon();
        self.sync_agent_ribbon();
        self.sync_character_ribbon();
        self.sync_wheel();
        self.poll_wheel_render(ctx);
        if self.tab == Tab::Wheel && self.anims.project.is_none() {
            // the clip and take choices come from the Animations tab's data
            if let Some(p) = self.anim_project() {
                self.anims.load(&p);
            }
        }
        if self.demo_wheel && self.wheel_edit.is_some() && self.anims.project.is_some() && self.wheel_render.is_none() {
            let happy = self.anims.library.iter().find(|(_, r)| r.ends_with("Happy.fbx")).map(|x| x.1.clone());
            if let (Some(h), Some(e)) = (happy, self.wheel_edit.as_mut()) {
                if e[7].plays != format!("take:{h}") {
                    e[7] = crate::wheel::Slot { label: "Happy take".into(), plays: format!("take:{h}"), hold_s: Some(4.0), fallback_2d: "happy".into(), icon: String::new() };
                    self.wheel_sel = 7;
                    self.wheel_render_icon();
                } else if !e[7].icon.is_empty() {
                    self.demo_wheel = false;
                    self.wheel_apply();
                }
            }
        }
        if self.tab == Tab::Animations {
            if let Some(p) = self.anim_project().filter(|p| self.anims.project.as_ref() != Some(p)) {
                self.anims.load(&p);
                log(&format!("animations: {} ({} slots, {} takes in the library, {})", p.display(), self.anims.slots.len(), self.anims.library.len(), if self.anims.from_user { "your copy" } else { "the shipped cfg" }));
            }
            if self.anims.import.is_some() {
                if let Some(rel) = self.anims.poll_import() {
                    log(&format!("animations: imported {rel} in {} ms", self.anims.import_ms.unwrap_or(0)));
                }
                self.status = self.anims.note.clone();
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            if self.anims.reload_at.is_some() && self.anims.bake_ms.is_none() {
                if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
                    self.anims.read_bake(&std::path::PathBuf::from(dir).join("ChibiAgent").join("logs").join("godot-studio.log"));
                }
                if let Some(ms) = self.anims.bake_ms {
                    log(&format!("animations: the preview's Godot rebaked in {ms} ms"));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(500));
                }
            }
            if let Some(f) = self.demo_fbx.take().filter(|_| self.anims.project.is_some() && !self.character.godot_exe.is_empty()) {
                self.anims.group = "studio-test".into();
                let exe = self.character.godot_exe.clone();
                self.anims.add_fbx(&f, &exe);
            }
            if self.demo_anims && self.p3d.as_ref().map(|g| g.ready()).unwrap_or(false) && !self.anims.slots.is_empty() {
                self.demo_anims = false;
                self.anims.selected = "Wave".into();
                let mut f = self.anims.files("Wave");
                if let Some((_, extra)) = self.anims.library.iter().find(|(_, r)| r.ends_with("Happy.fbx")).cloned() {
                    f.push(extra.clone());
                    self.anims.set_files("Wave", &f);
                    self.anims.take = extra;
                }
                self.anims_save();
            }
        }
        let g = self.glass(ctx);
        // the wallpaper, sharp (or softened by Background blur), dimmed, cropped to cover the window
        if let Some(g) = &g {
            g.backdrop(&ctx.layer_painter(egui::LayerId::background()));
        }
        // the ribbon and status bar are panels: reserve their glass under them, fill it after
        let bg = ctx.layer_painter(egui::LayerId::background());
        let (ribbon_glass, status_glass) = (bg.add(Shape::Noop), bg.add(Shape::Noop));
        let ribbon_rect = self.ribbon(ctx);
        let status_rect = self.status_bar(ctx);
        if let Some(g) = &g {
            bg.set(ribbon_glass, Shape::Vec(g.pane(ribbon_rect, 0, 0.45)));
            bg.set(status_glass, Shape::Vec(g.pane(status_rect, 0, 0.7)));
        }
        self.left(ctx, g);
        self.right(ctx, g);
        self.p3d_rect = None;
        self.centre(ctx, g);
        self.appearance(ctx);
        self.drive_preview3d(ctx);
        if self.tab != self.last_tab {
            self.last_tab = self.tab;
            self.status = self.page().status.to_string();
        }
        self.update_us += frame_t.elapsed().as_micros() as u64;
        // pace frames on the compositor instead of GL vsync: the NVIDIA driver spin-waits in a vsynced swap
        // (measured: 77 % of a core redrawing at 58 fps, vs 0.6 ms of our own work a frame). DwmFlush
        // blocks until the next composition without spinning.
        if self.dwm_pacing {
            unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() };
        }
        if self.first_frame.is_none() {
            let ms = self.t0.elapsed().as_millis();
            self.first_frame = Some(ms);
            log(&format!("first frame built {ms} ms after start (renderer {})", self.renderer));
        }
    }
}

impl App {
    fn ribbon(&mut self, ctx: &egui::Context) -> Rect {
        let frame = egui::Frame::new().inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 4 });
        let shown = egui::TopBottomPanel::top("ribbon").exact_height(134.0).frame(frame).show(ctx, |ui| {
            // tabs
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                for t in Tab::ALL {
                    let font = if t == self.tab { theme::semibold(12.0) } else { FontId::proportional(12.0) };
                    let w = ui.painter().layout_no_wrap(t.name().into(), font.clone(), INK).size().x + 26.0;
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
                    let p = ui.painter();
                    if t == self.tab {
                        p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                    }
                    p.text(rect.center(), Align2::CENTER_CENTER, t.name(), font, if t == self.tab { ACCENT } else { INK });
                    if resp.clicked() {
                        self.tab = t;
                        self.step = data::STEPS.iter().position(|s| s.1 == t).unwrap_or(self.step);
                    }
                }
                if let Some(ctx_name) = self.tab.context() {
                    let font = FontId::proportional(12.0);
                    let w = ui.painter().layout_no_wrap(ctx_name.into(), font.clone(), CONTEXT).size().x + 30.0;
                    ui.add_space(6.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::context_fill());
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, ctx_name, font, CONTEXT);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    caption(ui, "Raphael  /  Studio · Saber's desktop", MUTED, 11.0);
                });
            });
            let y = ui.cursor().top();
            ui.painter().line_segment([pos2(ui.max_rect().left() - 8.0, y), pos2(ui.max_rect().right() + 8.0, y)], Stroke::new(1.0_f32, theme::line()));
            ui.add_space(4.0);
            // groups
            let mut clicked: Option<String> = None;
            let tab = self.tab;
            let page = self.page();
            ui.horizontal_top(|ui| {
                for g in page.ribbon.iter_mut() {
                    let r = ui
                        .vertical(|ui| {
                            let items = ui
                                .horizontal_top(|ui| {
                                    ui.set_min_height(70.0);
                                    for it in g.items.iter_mut() {
                                        match it {
                                            Item::Big { label, icon, on, width } => {
                                                if big_button(ui, label, *icon, *on, *width).clicked() {
                                                    clicked = Some(label.clone());
                                                }
                                            }
                                            Item::Smalls(v) => {
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 2.0;
                                                    for l in v.iter() {
                                                        if small_command(ui, l).clicked() {
                                                            clicked = Some(l.clone());
                                                        }
                                                    }
                                                });
                                            }
                                            Item::Checks(v) => {
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 2.0;
                                                    for (l, b) in v.iter_mut() {
                                                        ui.checkbox(b, egui::RichText::new(l.as_str()).size(11.0));
                                                    }
                                                });
                                            }
                                            Item::Fields { label_w, field_w, rows } => {
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    for (l, v) in rows.iter_mut() {
                                                        ui.horizontal(|ui| {
                                                            ui.add_sized([*label_w, 18.0], egui::Label::new(egui::RichText::new(l.as_str()).size(11.0).color(FAINT)));
                                                            ui.add(egui::TextEdit::singleline(v).desired_width(*field_w).font(FontId::proportional(11.0)));
                                                        });
                                                    }
                                                });
                                            }
                                        }
                                    }
                                })
                                .response
                                .rect;
                            ui.allocate_ui_with_layout(vec2(items.width(), 14.0), Layout::top_down(Align::Center), |ui| {
                                caption(ui, &g.caption, FAINT, 10.0);
                            });
                        })
                        .response
                        .rect;
                    let x = r.right() + 5.0;
                    ui.painter().line_segment([pos2(x, r.top() + 2.0), pos2(x, r.bottom() - 2.0)], Stroke::new(1.0_f32, theme::line()));
                    ui.add_space(10.0);
                }
            });
            let _ = tab;
            if let Some(l) = clicked {
                self.action(ctx, &l);
            }
        });
        shown.response.rect
    }

    fn status_bar(&mut self, ctx: &egui::Context) -> Rect {
        let frame = egui::Frame::new().inner_margin(Margin { left: 12, right: 12, top: 3, bottom: 3 });
        let shown = egui::TopBottomPanel::bottom("status").exact_height(24.0).frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                caption(ui, &self.status, INK, 11.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ff = self.first_frame.map(|m| format!("first frame {m} ms")).unwrap_or_default();
                    caption(ui, &format!("{} · {ff}", self.renderer), MUTED, 11.0);
                    ui.add_space(14.0);
                    if self.live.up {
                        let who = if self.live.muted { "● Connected to Raphael · muted" } else { "● Connected to Raphael" };
                        caption(ui, who, GOOD, 11.0);
                    } else {
                        caption(ui, &format!("○ Not connected: {}", self.live.why), theme::WARN, 11.0);
                    }
                });
            });
        });
        shown.response.rect
    }

    /// Appearance (as Splat to Model's): tint, background image, dim, background blur, refraction,
    /// reduced motion, opaque panes. Saved in studio-settings.txt.
    fn appearance(&mut self, ctx: &egui::Context) {
        if !self.show_appearance {
            return;
        }
        let mut open = true;
        let (mut pick, mut use_default, mut rebuild_soft, mut changed) = (false, false, false, false);
        let s = &mut self.settings;
        egui::Window::new(egui::RichText::new("Appearance").font(theme::semibold(16.0)))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(700.0)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(700.0);
                ui.spacing_mut().slider_width = 300.0;
                caption(ui, "Glass and background settings are stored on this computer. Refraction is a stylised displacement effect, not physical ray tracing.", MUTED, 11.5);
                ui.add_space(6.0);
                egui::Grid::new("appearance").num_columns(2).spacing([24.0, 10.0]).min_col_width(300.0).show(ui, |ui| {
                    caption(ui, "Theme", INK, 12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(false, |ui| egui::ComboBox::from_id_salt("theme").selected_text("Dark").width(110.0).show_ui(ui, |_| {}));
                    });
                    ui.end_row();
                    caption(ui, "Tint", INK, 12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("tint").selected_text(glass::TINTS[s.tint].0).width(110.0).show_ui(ui, |ui| {
                            for (i, (n, _)) in glass::TINTS.iter().enumerate() {
                                changed |= ui.selectable_value(&mut s.tint, i, *n).changed();
                            }
                        });
                    });
                    ui.end_row();
                    ui.vertical(|ui| {
                        caption(ui, "Background image", INK, 12.0);
                        let name = s.backdrop.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Windows wallpaper".into());
                        caption(ui, &name, MUTED, 10.5);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        use_default = ui.add_enabled(s.backdrop.is_some(), egui::Button::new("Use default")).clicked();
                        pick = ui.button("Choose image…").clicked();
                    });
                    ui.end_row();
                    caption(ui, "Dim background", INK, 12.0);
                    changed |= ui.add(egui::Slider::new(&mut s.dim, 0.0..=0.9).show_value(false)).changed();
                    ui.end_row();
                    caption(ui, "Background blur", INK, 12.0);
                    let r = ui.add(egui::Slider::new(&mut s.blur, 0..=20).show_value(false));
                    rebuild_soft |= r.drag_stopped() || (r.changed() && !r.dragged());
                    ui.end_row();
                    caption(ui, "Refraction strength", INK, 12.0);
                    changed |= ui.add(egui::Slider::new(&mut s.refraction, 0.0..=1.0).show_value(false)).changed();
                    ui.end_row();
                    changed |= ui.checkbox(&mut s.reduce_motion, "Reduce motion").changed();
                    ui.end_row();
                    changed |= ui.checkbox(&mut s.opaque, "Opaque panels for readability").changed();
                    ui.end_row();
                });
            });
        self.show_appearance = open;
        if pick {
            self.pick_backdrop(ctx);
        } else if use_default {
            self.settings.backdrop = None;
            self.save_and_rebuild(ctx);
        } else if rebuild_soft {
            self.save_and_rebuild(ctx);
        } else if changed {
            self.save_settings();
        }
    }

    fn left(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        egui::SidePanel::left("project").exact_width(244.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "Project");
                kicker(ui, "RAPHAEL");
                caption(ui, "v0.1.1 · deployed build · 5 processes", MUTED, 11.0);
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                kicker(ui, "PIPELINE");
                for (i, (label, tab, meta)) in data::STEPS.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let p = ui.painter();
                    let active = i == self.step && self.tab == *tab;
                    if active {
                        p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                    }
                    p.text(pos2(rect.left() + 6.0, rect.center().y), Align2::LEFT_CENTER, format!("0{}", i + 1), FontId::proportional(10.0), FAINT);
                    paint_icon(p, Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(14.0, 14.0)), if active { Icon::Dot } else { Icon::Box });
                    p.text(pos2(rect.left() + 48.0, rect.center().y), Align2::LEFT_CENTER, *label, if active { theme::semibold(12.0) } else { FontId::proportional(12.0) }, INK);
                    p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, *meta, FontId::proportional(10.0), MUTED);
                    if resp.clicked() {
                        self.step = i;
                        self.tab = *tab;
                    }
                }
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                kicker(ui, "LIVE PROCESSES");
                // (name, up?, what it says on the right): from the agent's studio_status
                let l = &self.live;
                let pid = |n: &str| l.pid(n).map(|p| format!(" · pid {p}")).unwrap_or_default();
                let rows: [(&str, Option<bool>, String); 6] = [
                    ("raphael-agent", Some(l.up), if l.up { format!("hub{}", if l.agent_pid > 0 { format!(" · pid {}", l.agent_pid) } else { String::new() }) } else { "not running".into() }),
                    ("overlay", l.up.then(|| l.has("overlay")), if l.has("overlay") { format!("connected{}", pid("overlay")) } else { "not connected".into() }),
                    ("raphael-voice", l.up.then(|| l.has("voice")), if l.has("voice") { format!("connected{}", pid("voice")) } else { "not connected".into() }),
                    ("Godot renderer", None, "the overlay's child".into()),
                    ("raphael-cat", l.up.then(|| l.pid("cat").is_some()), if l.pid("cat").is_some() { format!("running{}", pid("cat")) } else { "not running".into() }),
                    ("Ollama", l.up.then_some(l.ollama), if l.ollama { l.model.clone() } else { "not answering".into() }),
                ];
                for (name, up, what) in rows {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
                        match up {
                            Some(true) => ui.painter().circle_filled(r.center(), 3.5, GOOD),
                            Some(false) => ui.painter().circle_filled(r.center(), 3.5, theme::WARN),
                            None => ui.painter().circle_stroke(r.center(), 3.5, Stroke::new(1.2_f32, FAINT)),
                        };
                        caption(ui, name, INK, 11.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| caption(ui, &what, MUTED, 10.0));
                    });
                }
                if !l.up {
                    caption(ui, &l.why, FAINT, 10.0);
                }
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                kicker(ui, "LATER");
                caption(ui, "Keyed clip editor · planned for a later phase", MUTED, 11.0);
            });
        });
    }

    /// The stat cards: live for the wired tabs, the page's static values for the rest.
    fn metrics(&mut self) -> Vec<(String, String, String)> {
        if self.tab == Tab::Voice {
            let v = self.voice.current.clone().unwrap_or_else(|| self.voice.config_tune());
            let runtime = self.voice.config.as_ref().map(|c| if c.f5_engine == "onnx" { "TensorRT worker".to_string() } else { format!("{} worker", c.f5_engine) }).unwrap_or_else(|| "—".into());
            let last = self.voice.history.iter().find(|t| t.first_ms.is_some());
            return vec![
                ("ENGINE".into(), if v.kokoro { "Kokoro".into() } else { "F5".into() }, if v.kokoro { "CPU preset voices".into() } else { runtime }),
                ("SPEED".into(), format!("{:.2}×", v.speed), if self.voice.dirty() { "changes not applied".into() } else { "in use".into() }),
                ("NFE".into(), if v.kokoro { "—".into() } else { v.nfe.to_string() }, if v.kokoro { "F5 only".into() } else { "flow steps a sentence".into() }),
                ("LAST TEST".into(), last.and_then(|t| t.first_ms).map(|m| format!("{:.2} s", m as f64 / 1000.0)).unwrap_or_else(|| "—".into()),
                 if last.is_some() { "to first audio".into() } else { "say a line to measure".into() }),
            ];
        }
        if self.tab == Tab::Character && (self.character.worn.is_some() || !self.character.rigs.is_empty()) {
            let c = &self.character;
            let w = c.worn.clone().unwrap_or_default();
            let look = c.edit.clone().unwrap_or_else(|| c.look());
            let rig = c.rig().unwrap_or_default();
            return vec![
                ("WEARING".into(), if w.outfit.is_empty() { "—".into() } else { w.outfit.clone() }, format!("{} · {}", if w.body.is_empty() { "?" } else { &w.body }, if w.form.is_empty() { "chibi" } else { &w.form })),
                ("HEIGHT".into(), format!("{} dip", look.height), format!("{} (selected)", c.selected)),
                ("WALK".into(), format!("{} dip/s", look.walk), "walking home, wandering".into()),
                if rig.kind == "godot" {
                    match &self.p3d {
                        Some(g) if g.ready() => ("3D PREVIEW".into(), g.private_mb().map(|m| format!("{m:.0} MB")).unwrap_or_else(|| "—".into()), format!("Godot private · open {} ms", g.open_ms.unwrap_or(0))),
                        Some(_) => ("3D PREVIEW".into(), "…".into(), "Godot starting".into()),
                        None => ("3D PREVIEW".into(), "off".into(), "no Godot running".into()),
                    }
                } else {
                    ("PREVIEW".into(), self.char_tex.as_ref().map(|t| format!("{} ms", t.2)).unwrap_or_else(|| "—".into()),
                     if rig.kind == "sprites" { "image decode + scale".into() } else { format!("{} rig: no preview", if rig.kind.is_empty() { "no" } else { &rig.kind }) })
                },
            ];
        }
        if self.tab == Tab::Wheel {
            let e = self.wheel_edit.clone().unwrap_or_else(crate::wheel::defaults);
            let changed = self.wheel_saved.as_ref().map(|s| s.iter().zip(&e).filter(|(a, b)| a != b).count()).unwrap_or(0);
            let count = |k: &str| e.iter().filter(|s| crate::wheel::kind(&s.plays).0 == k).count();
            return vec![
                ("SLOTS".into(), "8 / 8".into(), "fixed ring, clockwise from the top".into()),
                ("POSES".into(), count("perform").to_string(), format!("{} clip slot(s), {} take(s)", count("clip"), count("take"))),
                ("ICONS".into(), e.iter().filter(|s| !s.icon.is_empty()).count().to_string(), "rendered from her 3D body".into()),
                ("CHANGED".into(), changed.to_string(), if changed > 0 { "Apply to use them".into() } else { "as Raphael has it".into() }),
            ];
        }
        if self.tab == Tab::Animations && self.anims.project.is_some() {
            let a = &self.anims;
            let with = a.slots.iter().filter(|s| !a.files(&s.0).is_empty()).count();
            let groups = a.library.iter().map(|x| x.0.as_str()).collect::<std::collections::BTreeSet<_>>().len();
            return vec![
                ("SLOTS".into(), format!("{with} / {}", a.slots.len()), "with Mixamo takes (the rest keyed)".into()),
                ("TAKES".into(), a.library.len().to_string(), format!("in anims/mixamo, {groups} group{}", if groups == 1 { "" } else { "s" })),
                ("REBAKE".into(), a.bake_ms.map(|m| format!("{:.1} s", m as f64 / 1000.0)).unwrap_or_else(|| if a.reload_at.is_some() { "…".into() } else { "—".into() }), "the preview's Godot, after Save".into()),
                ("IMPORT".into(), a.import_ms.map(|m| format!("{:.1} s", m as f64 / 1000.0)).unwrap_or_else(|| if a.import.is_some() { "…".into() } else { "—".into() }), "a new FBX, headless".into()),
            ];
        }
        if self.tab == Tab::Agent {
            if let Some(s) = self.agent.got.clone() {
                let size = s.model.split(':').nth(1).map(|t| t.to_uppercase()).unwrap_or_else(|| s.model.clone());
                let last = self.agent.turns.iter().rev().find(|t| t.first_ms.is_some());
                return vec![
                    ("MODEL".into(), size, s.model.clone()),
                    ("TEMPERATURE".into(), format!("{:.2}", s.temperature), "lower: steadier tool choice".into()),
                    ("KEEP ALIVE".into(), s.keep_alive.clone(), "then Ollama unloads her".into()),
                    match last {
                        Some(t) => ("LAST TURN".into(), format!("{:.2} s", t.first_ms.unwrap_or(0) as f64 / 1000.0), "to first words".into()),
                        None => ("TOOLS SENT".into(), if s.select { format!("{}", s.families) } else { "all".into() }, if s.select { format!("families a turn (of {})", self.agent.family_names.len()) } else { "selection off".into() }),
                    },
                ];
            }
        }
        self.page().metrics.iter().map(|(k, v, d)| (k.to_string(), v.to_string(), d.to_string())).collect()
    }

    /// The Agent tab's right side: tool families (the last pick lit) and the settings (Properties).
    /// Each change is sent as soon as it's made (a slider when it's let go).
    fn right_agent(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let a = &mut self.agent;
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "Tool families");
                ui.separator();
                if a.family_names.is_empty() {
                    caption(ui, "Waiting for Raphael…", MUTED, 11.0);
                }
                let last = a.turns.iter().rev().find_map(|t| t.picked.clone()).unwrap_or_else(|| a.last_pick.clone());
                egui::ScrollArea::vertical().id_salt("families").max_height(250.0).show(ui, |ui| {
                    for name in &a.family_names {
                        let score = last.split(", ").find(|p| p.split(' ').next() == Some(name.as_str())).and_then(|p| p.split(' ').nth(1)).map(String::from);
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                        let p = ui.painter();
                        if score.is_some() {
                            p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                        }
                        paint_icon(p, Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0)), if score.is_some() { Icon::Dot } else { Icon::Box });
                        p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, name, FontId::proportional(11.5), INK);
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, score.unwrap_or_default(), FontId::proportional(10.0), MUTED);
                    }
                });
                if last.starts_with("all") {
                    caption(ui, &format!("Last turn: {last}"), MUTED, 10.5);
                }
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                let Some(e) = a.edit.as_mut() else {
                    caption(ui, "Waiting for Raphael's settings…", MUTED, 11.0);
                    return;
                };
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                        add(ui);
                    });
                };
                kicker(ui, "MODEL");
                let models = a.models.clone();
                row(ui, "Chat model", &mut |ui| {
                    egui::ComboBox::from_id_salt("chat-model").width(ui.available_width()).selected_text(e.model.clone()).show_ui(ui, |ui| {
                        for m in &models {
                            ui.selectable_value(&mut e.model, m.clone(), m);
                        }
                    });
                });
                row(ui, "Temperature", &mut |ui| {
                    ui.add(egui::Slider::new(&mut e.temperature, 0.0..=1.5).step_by(0.05));
                });
                row(ui, "Context", &mut |ui| {
                    egui::ComboBox::from_id_salt("num-ctx").width(ui.available_width()).selected_text(format!("{} tokens", e.num_ctx)).show_ui(ui, |ui| {
                        for n in [4096u32, 8192, 16384, 32768] {
                            ui.selectable_value(&mut e.num_ctx, n, format!("{n} tokens"));
                        }
                    });
                });
                row(ui, "Keep alive", &mut |ui| {
                    egui::ComboBox::from_id_salt("keep-alive").width(ui.available_width()).selected_text(e.keep_alive.clone()).show_ui(ui, |ui| {
                        for k in ["30s", "60s", "120s", "5m", "10m", "30m", "-1"] {
                            ui.selectable_value(&mut e.keep_alive, k.to_string(), if k == "-1" { "forever (-1)" } else { k });
                        }
                    });
                });
                row(ui, "Vision", &mut |ui| caption(ui, &format!("{} (config.toml; restart)", e.vision_model), MUTED, 10.5));
                ui.add_space(4.0);
                kicker(ui, "TOOL SELECTION");
                row(ui, "Per turn", &mut |ui| {
                    ui.checkbox(&mut e.select, "send only the likely families");
                });
                row(ui, "Families", &mut |ui| {
                    ui.add_enabled(e.select, egui::Slider::new(&mut e.families, 1..=14));
                });
                row(ui, "Margin", &mut |ui| {
                    ui.add_enabled(e.select, egui::Slider::new(&mut e.margin, 0.0..=0.2).step_by(0.005));
                });
                row(ui, "Min sim", &mut |ui| {
                    ui.add_enabled(e.select, egui::Slider::new(&mut e.min_sim, 0.0..=1.0).step_by(0.01));
                });
                row(ui, "Sticky turns", &mut |ui| {
                    ui.add_enabled(e.select, egui::Slider::new(&mut e.sticky_turns, 0..=6));
                });
                row(ui, "Quick replies", &mut |ui| {
                    ui.checkbox(&mut e.quick_replies, "a simple tool answers itself");
                });
                row(ui, "Log content", &mut |ui| {
                    ui.checkbox(&mut e.log_content, "full text in agent.log (debug)");
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new("Each change goes into your %APPDATA%\\ChibiAgent\\config.toml (the shipped one stays) and applies from her next request.").size(10.5).color(MUTED)).wrap());
                if !a.note.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(a.note.as_str()).size(10.5).color(GOOD)).wrap());
                }
            });
        });
        // send what changed, once no slider is being dragged
        if ctx.dragged_id().is_none() && self.live.up {
            let changes = self.agent.changes();
            if !changes.is_empty() {
                if let (Some(g), Some(e)) = (self.agent.got.as_mut(), self.agent.edit.as_ref()) {
                    *g = e.clone(); // shown as sent; the agent's studio_agent reply confirms it
                }
                for m in changes {
                    self.send(m);
                }
            }
        }
    }

    /// The Character tab's right side: her outfits (Wear), body and form, and the selected outfit's look.
    fn right_character(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        let mut send: Vec<serde_json::Value> = Vec::new();
        self.character.refresh_moods();
        self.character.sync_edit();
        let up = self.live.up;
        let mut yaw = self.p3d_yaw;
        let mut msaa = self.settings.msaa;
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let c = &mut self.character;
            let worn = c.worn.clone().unwrap_or_default();
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "Outfits");
                ui.separator();
                let names = c.outfits();
                if names.is_empty() {
                    caption(ui, if up { "Waiting for the overlay…" } else { "Not connected to Raphael" }, MUTED, 11.0);
                }
                egui::ScrollArea::vertical().id_salt("outfits").max_height(200.0).show(ui, |ui| {
                    for n in &names {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                        let p = ui.painter();
                        if *n == c.selected {
                            p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                        } else if resp.hovered() {
                            p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                        }
                        let wearing = *n == worn.outfit;
                        paint_icon(p, Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0)), if wearing { Icon::Dot } else { Icon::Box });
                        p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, n, if *n == c.selected { theme::semibold(11.5) } else { FontId::proportional(11.5) }, INK);
                        let kind = worn.kinds.get(n).cloned().unwrap_or_default();
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, format!("{kind}{}", if wearing { " · wearing" } else { "" }), FontId::proportional(10.0), MUTED);
                        if resp.clicked() {
                            c.selected = n.clone();
                        }
                        if resp.double_clicked() && up && !wearing {
                            send.push(serde_json::json!({"t": "outfit", "outfit": n, "keep": true}));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let can = up && !c.selected.is_empty() && c.selected != worn.outfit;
                    if ui.add_enabled(can, egui::Button::new(egui::RichText::new("Wear").color(ACCENT).strong()).stroke(Stroke::new(1.0_f32, theme::checked_line()))).clicked() {
                        send.push(serde_json::json!({"t": "outfit", "outfit": c.selected, "keep": true}));
                    }
                    caption(ui, "and keep it (character.toml)", MUTED, 10.5);
                });
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                        add(ui);
                    });
                };
                kicker(ui, "HER");
                row(ui, "Body", &mut |ui| {
                    for (b, l) in [("2d", "2D"), ("3d", "3D")] {
                        if ui.add_enabled(up, egui::Button::selectable(worn.body == b, l)).clicked() && worn.body != b {
                            send.push(serde_json::json!({"t": "body", "body": b}));
                        }
                    }
                });
                row(ui, "Form", &mut |ui| {
                    for (f, l) in [("chibi", "Chibi"), ("serious", "Serious")] {
                        if ui.add_enabled(up, egui::Button::selectable(worn.form == f, l)).clicked() && worn.form != f {
                            send.push(serde_json::json!({"t": "form", "form": f}));
                        }
                    }
                });
                ui.add_space(4.0);
                kicker(ui, &format!("OUTFIT · {}", if c.selected.is_empty() { "—" } else { &c.selected }));
                let drawn = c.rig().map(|r| r.kind == "sprites").unwrap_or(false);
                let moods: Vec<String> = c.moods.iter().map(|m| m.0.clone()).collect();
                let mut mood = c.mood.clone();
                let mut form = c.form.clone();
                row(ui, "Preview", &mut |ui| {
                    for (f, l) in [("chibi", "Chibi"), ("serious", "Serious")] {
                        if ui.add(egui::Button::selectable(form == f, l)).clicked() {
                            form = f.into();
                        }
                    }
                });
                row(ui, "Mood", &mut |ui| {
                    egui::ComboBox::from_id_salt("char-mood").width(ui.available_width()).selected_text(mood.clone()).show_ui(ui, |ui| {
                        for m in &moods {
                            ui.selectable_value(&mut mood, m.clone(), m);
                        }
                    });
                });
                c.mood = mood;
                c.form = form;
                if c.rig().map(|r| r.kind == "godot").unwrap_or(false) {
                    row(ui, "Turn", &mut |ui| {
                        ui.add(egui::Slider::new(&mut yaw, 0.0..=359.0).suffix("°"));
                    });
                    row(ui, "Antialias", &mut |ui| {
                        for (m, l) in [(0, "Off"), (2, "2×"), (4, "4×"), (8, "8×")] {
                            if ui.add(egui::Button::selectable(msaa == m, l)).clicked() {
                                msaa = m;
                            }
                        }
                    });
                }
                let has = c.character.is_some();
                if let Some(e) = c.edit.as_mut() {
                    row(ui, "Height", &mut |ui| {
                        ui.add_enabled(has, egui::Slider::new(&mut e.height, 160..=640).suffix(" dip"));
                    });
                    row(ui, "Walk pace", &mut |ui| {
                        ui.add_enabled(has, egui::Slider::new(&mut e.walk, 30..=240).suffix(" dip/s"));
                    });
                    if drawn {
                        row(ui, "Sword", &mut |ui| {
                            ui.add_enabled(has, egui::Checkbox::new(&mut e.sword, "sheathed at her hip"));
                        });
                    }
                    ui.add_space(4.0);
                    kicker(ui, "TEXT PANEL");
                    row(ui, "Font size", &mut |ui| {
                        ui.add_enabled(has, egui::Slider::new(&mut e.font_size, 8.0..=20.0).step_by(0.5).suffix(" pt"));
                    });
                }
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new("Changes apply to her at once and are saved in her character.toml. Double-click an outfit to wear it.").size(10.5).color(MUTED)).wrap());
                if !c.note.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(c.note.as_str()).size(10.5).color(theme::WARN)).wrap());
                }
            });
        });
        self.p3d_yaw = yaw;
        if msaa != self.settings.msaa {
            self.settings.msaa = msaa;
            self.save_settings();
        }
        if ctx.dragged_id().is_none() && up {
            send.extend(self.character.changes());
        }
        if !send.is_empty() {
            self.character.note.clear();
        }
        for m in send {
            self.send(m);
        }
    }

    /// The Character viewport: the selected outfit's 2D preview (its sprite pack image for the mood),
    /// or a note for 3D and other rigs (step 6).
    fn character_view(&mut self, ctx: &egui::Context, p: &egui::Painter, vp: Rect, resp: &egui::Response) {
        if self.character.rig().map(|r| r.kind == "godot").unwrap_or(false) {
            return self.character_view_3d(p, vp, resp);
        }
        let want = self.character.preview_path();
        if want.as_ref() != self.char_tex.as_ref().map(|t| &t.0) {
            self.char_tex = None;
            if let Some(path) = want {
                let t = Instant::now();
                match crate::character::load_preview(&path) {
                    Ok((w, h, rgba)) => {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                        let tex = ctx.load_texture("char-preview", img, egui::TextureOptions::LINEAR);
                        let ms = t.elapsed().as_millis();
                        log(&format!("character preview {} loaded in {ms} ms ({w}x{h})", path.display()));
                        self.char_tex = Some((path, tex, ms));
                    }
                    Err(e) => self.character.note = format!("Can't load {}: {e}", path.display()),
                }
            }
        }
        let feet = vp.top() + vp.height() * 0.86;
        let h = vp.height() * 0.74;
        p.add(Shape::ellipse_stroke(pos2(vp.center().x, feet), vec2(h * 0.3, h * 0.05), Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.35))));
        if let Some((_, tex, _)) = &self.char_tex {
            let [tw, th] = tex.size();
            let w = h * tw as f32 / th as f32;
            let r = Rect::from_min_max(pos2(vp.center().x - w / 2.0, feet - h), pos2(vp.center().x + w / 2.0, feet));
            p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            let rig = self.character.rig().unwrap_or_default();
            let msg = match rig.kind.as_str() {
                "godot" => "A 3D outfit: its live preview comes with plan B step 6 (a second Godot)".to_string(),
                "" => "No rig for this outfit and form".to_string(),
                "sprites" => "No image in the sprite pack for this mood".to_string(),
                k => format!("A {k} rig: no preview in the studio"),
            };
            figure(p, vp.center().x, feet, h * 0.8, 0.35);
            p.text(pos2(vp.center().x, vp.top() + 70.0), Align2::CENTER_TOP, msg, FontId::proportional(12.0), MUTED);
        }
        let mood = self.character.moods.iter().find(|m| m.0 == self.character.mood).cloned().unwrap_or_default();
        let caption = format!("{} · {} · {}{}", self.character.selected, self.character.form, mood.0, if mood.1.is_empty() { String::new() } else { format!(" ({} / {})", mood.1, mood.2) });
        p.text(pos2(vp.left() + 12.0, vp.bottom() - 30.0), Align2::LEFT_BOTTOM, caption, FontId::proportional(10.5), MUTED);
    }


    /// A 3D outfit in the Character viewport: the second Godot's window covers its middle (placed by
    /// drive_preview3d); here only what's around it, and dragging turns her.
    fn character_view_3d(&mut self, p: &egui::Painter, vp: Rect, resp: &egui::Response) {
        let _ = resp;
        let mood = self.character.moods.iter().find(|m| m.0 == self.character.mood).cloned().unwrap_or_default();
        let caption = format!("{} · {} · {} ({} / {}) · turned {:.0}° · drag or middle-drag orbit · right-drag pan · wheel zoom · double-click frames her", self.character.selected, self.character.form, mood.0, mood.1, mood.2, self.p3d_yaw);
        self.view_3d(p, vp, caption, "The 3D preview starts while this tab shows a 3D outfit");
    }

    /// The wheel as Raphael has it (character_state), and the edit following it while nothing's changed.
    fn sync_wheel(&mut self) {
        let saved = self.character.character.as_ref().map(crate::wheel::from_character);
        if saved != self.wheel_saved {
            let clean = self.wheel_edit == self.wheel_saved;
            self.wheel_saved = saved.clone();
            if clean || self.wheel_edit.is_none() {
                self.wheel_edit = saved;
            }
        }
        if self.wheel_moods.is_empty() {
            // the 2D fallback choices: the moods of a drawn outfit's rig map
            if let Some((r, _)) = self.character.rigs.values().find(|(r, _)| r.kind == "sprites") {
                self.wheel_moods = crate::character::read_moods(std::path::Path::new(&r.map)).into_iter().map(|m| m.0).collect();
            }
        }
    }

    /// overlay/icons/wheel (the built-in silhouettes), found beside the rig maps (overlay/rigs/*.toml).
    fn builtin_icons(&self) -> Option<std::path::PathBuf> {
        let (r, _) = self.character.rigs.values().find(|(r, _)| !r.map.is_empty())?;
        Some(std::path::Path::new(&r.map).parent()?.parent()?.join("icons").join("wheel"))
    }

    fn slot_icon_path(&self, s: &crate::wheel::Slot) -> Option<std::path::PathBuf> {
        if !s.icon.is_empty() && std::path::Path::new(&s.icon).is_file() {
            return Some(s.icon.clone().into());
        }
        let (kind, arg) = crate::wheel::kind(&s.plays);
        let p = self.builtin_icons()?.join(format!("{}.png", if kind == "perform" { arg } else { "" }));
        p.is_file().then_some(p)
    }

    fn icon_texture(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<TextureHandle> {
        let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let key = path.display().to_string();
        if let Some((st, t)) = self.wheel_icons.get(&key) {
            if *st == stamp {
                return Some(t.clone());
            }
        }
        let dec = png::Decoder::new(std::fs::File::open(path).ok()?);
        let mut r = dec.read_info().ok()?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).ok()?;
        if info.color_type != png::ColorType::Rgba {
            return None;
        }
        let (w, h) = (info.width as usize, info.height as usize);
        let tex = ctx.load_texture(key.clone(), egui::ColorImage::from_rgba_unmultiplied([w, h], &buf[..w * h * 4]), egui::TextureOptions::LINEAR);
        self.wheel_icons.insert(key, (stamp, tex.clone()));
        Some(tex)
    }

    /// Apply: the slots go to the overlay (character_patch, saved in character.toml); take slots also
    /// get their [Wheel<n>] section in the studio's clip_sources.cfg, saved with a clips_reload.
    fn wheel_apply(&mut self) {
        let Some(slots) = self.wheel_edit.clone() else { return };
        if !self.live.up {
            self.status = format!("Can't apply the wheel: {}", self.live.why);
            return;
        }
        if self.wheel_take_sections(&slots) && self.anims.dirty() {
            self.anims_save();
        }
        self.send(crate::wheel::patch(&slots));
        self.wheel_note = "Sent to Raphael: right-click her to try it".into();
        self.status = self.wheel_note.clone();
        log("wheel: slots applied");
    }

    /// Write each take slot's [Wheel<n>] section (that one file) into the Animations tab's cfg; false
    /// when there's no overlay3d to write to.
    fn wheel_take_sections(&mut self, slots: &[crate::wheel::Slot]) -> bool {
        if !slots.iter().any(|s| crate::wheel::kind(&s.plays).0 == "take") {
            return false;
        }
        if let Some(p) = self.anim_project().filter(|p| self.anims.project.as_ref() != Some(p)) {
            self.anims.load(&p);
        }
        if self.anims.cfg.is_none() {
            self.status = "No overlay3d project for the take slots (needs a 3D outfit)".into();
            return false;
        }
        for (i, s) in slots.iter().enumerate() {
            if let ("take", file) = crate::wheel::kind(&s.plays) {
                let sec = format!("Wheel{}", i + 1);
                if self.anims.files(&sec) != [file.to_string()] {
                    self.anims.set_files(&sec, &[file.to_string()]);
                }
            }
        }
        true
    }

    fn wheel_render_icon(&mut self) {
        let i = self.wheel_sel;
        let Some(s) = self.wheel_edit.as_ref().and_then(|v| v.get(i)).cloned() else { return };
        let (Some(rig), Some(project)) = (self.anim_rig(), self.anim_project()) else {
            self.status = "Rendering an icon needs a 3D outfit".into();
            return;
        };
        if self.character.godot_exe.is_empty() {
            self.status = "No [overlay] godot_exe in config.toml".into();
            return;
        }
        let (kind, arg) = crate::wheel::kind(&s.plays);
        let (clip, take) = match kind {
            "clip" => (arg.to_string(), String::new()),
            "take" => {
                // the take plays through its [Wheel<n>] section: write and save it first
                let mut slots = self.wheel_edit.clone().unwrap_or_default();
                slots.truncate(crate::wheel::SLOTS);
                if self.wheel_take_sections(&slots) && self.anims.dirty() {
                    self.anims_save();
                }
                (format!("Wheel{}", i + 1), String::new())
            }
            _ => {
                self.status = "Built-in poses keep their own icons".into();
                return;
            }
        };
        let model = std::path::Path::new(&rig.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let at = s.hold_s.unwrap_or(8.0).min(1.5);
        self.wheel_render = Some((i, crate::wheel::render_icon(std::path::Path::new(&self.character.godot_exe), &project, &model, &clip, &take, at, i + 1)));
        self.wheel_note = format!("Rendering slot {}'s icon from her 3D body (a few seconds)…", i + 1);
        self.status = self.wheel_note.clone();
    }

    fn poll_wheel_render(&mut self, ctx: &egui::Context) {
        let Some((i, rx)) = &self.wheel_render else { return };
        let i = *i;
        match rx.try_recv() {
            Ok(Ok((path, ms))) => {
                self.wheel_render = None;
                if let Some(s) = self.wheel_edit.as_mut().and_then(|v| v.get_mut(i)) {
                    s.icon = path.clone();
                }
                self.wheel_note = format!("Slot {}'s icon rendered in {:.1} s: Apply to use it", i + 1, ms as f64 / 1000.0);
                log(&format!("wheel: slot {} icon {path} in {ms} ms", i + 1));
                self.status = self.wheel_note.clone();
            }
            Ok(Err(e)) => {
                self.wheel_render = None;
                self.wheel_note = format!("The icon render failed: {e}");
                self.status = self.wheel_note.clone();
            }
            Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
        }
    }

    /// The Wheel tab's right side: the 8 slots, and the selected one's label, what it plays, how long,
    /// its 2D fallback and its icon.
    fn right_wheel(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        let mut act: Option<&'static str> = None;
        let up = self.live.up;
        let clip_slots: Vec<String> = self.anims.slots.iter().map(|s| s.0.clone()).collect();
        let takes: Vec<(String, String)> = self.anims.library.clone();
        let moods = self.wheel_moods.clone();
        let saved = self.wheel_saved.clone();
        let rendering = self.wheel_render.is_some();
        let note = self.wheel_note.clone();
        let sel = &mut self.wheel_sel;
        let Some(edit) = self.wheel_edit.as_mut() else {
            egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
                pane(g, ui, 8, Margin::same(10), |ui| {
                    ui.set_width(ui.available_width());
                    heading(ui, "Wheel slots");
                    ui.separator();
                    caption(ui, if up { "Waiting for the overlay…" } else { "Not connected to Raphael" }, MUTED, 11.0);
                });
            });
            return;
        };
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "Wheel slots");
                ui.separator();
                for (i, s) in edit.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                    let p = ui.painter();
                    if i == *sel {
                        p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                    }
                    let changed = saved.as_ref().and_then(|v| v.get(i)).map(|o| o != s).unwrap_or(false);
                    p.text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, format!("{}", i + 1), FontId::proportional(10.5), FAINT);
                    p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, format!("{}{}", s.label, if changed { " •" } else { "" }), if i == *sel { theme::semibold(11.5) } else { FontId::proportional(11.5) }, INK);
                    let (k, a) = crate::wheel::kind(&s.plays);
                    let meta = match k { "perform" => "pose".to_string(), "clip" => format!("clip {a}"), _ => format!("take {}", a.rsplit('/').next().unwrap_or(a)) };
                    p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, meta, FontId::proportional(10.0), MUTED);
                    if resp.clicked() {
                        *sel = i;
                    }
                }
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                let i = (*sel).min(edit.len().saturating_sub(1));
                kicker(ui, &format!("SLOT {} OF 8", i + 1));
                let s = &mut edit[i];
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        add(ui);
                    });
                };
                row(ui, "Label", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.label).char_limit(24).desired_width(ui.available_width()));
                });
                let (kind, arg) = { let (k, a) = crate::wheel::kind(&s.plays); (k.to_string(), a.to_string()) };
                let mut new_kind = kind.clone();
                row(ui, "Plays", &mut |ui| {
                    for (k, l) in [("perform", "Pose"), ("clip", "Clip slot"), ("take", "One take")] {
                        if ui.add(egui::Button::selectable(new_kind == k, l)).clicked() {
                            new_kind = k.to_string();
                        }
                    }
                });
                let mut new_arg = if new_kind == kind { arg.clone() } else { String::new() };
                if new_arg.is_empty() {
                    new_arg = match new_kind.as_str() {
                        "perform" => "wave".into(),
                        "clip" => clip_slots.first().cloned().unwrap_or_else(|| "Happy".into()),
                        _ => takes.first().map(|t| t.1.clone()).unwrap_or_default(),
                    };
                }
                let choices: Vec<(String, String)> = match new_kind.as_str() {
                    "perform" => crate::wheel::PERFORM.iter().map(|(k, l)| (k.to_string(), l.to_string())).collect(),
                    "clip" => clip_slots.iter().map(|c| (c.clone(), c.clone())).collect(),
                    _ => takes.iter().map(|(gname, r)| (r.clone(), format!("{} / {}", gname, r.rsplit('/').next().unwrap_or(r)))).collect(),
                };
                row(ui, "", &mut |ui| {
                    let shown = choices.iter().find(|c| c.0 == new_arg).map(|c| c.1.clone()).unwrap_or_else(|| new_arg.clone());
                    egui::ComboBox::from_id_salt("wheel-plays").width(ui.available_width()).selected_text(shown).show_ui(ui, |ui| {
                        for (v, l) in &choices {
                            ui.selectable_value(&mut new_arg, v.clone(), l);
                        }
                    });
                });
                if choices.is_empty() && new_kind != "perform" {
                    caption(ui, "Open the Animations tab once to list her clips and takes", MUTED, 10.0);
                }
                let plays = format!("{new_kind}:{new_arg}");
                if plays != s.plays && !new_arg.is_empty() {
                    if new_kind == "perform" {
                        s.icon.clear();
                        s.hold_s = None;
                        s.fallback_2d.clear();
                    }
                    s.plays = plays;
                }
                if new_kind != "perform" {
                    let mut hold = s.hold_s.unwrap_or(8.0);
                    row(ui, "Hold", &mut |ui| {
                        ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                        ui.add(egui::Slider::new(&mut hold, 1.0..=60.0).step_by(0.5).suffix(" s"));
                    });
                    s.hold_s = if (hold - 8.0).abs() < 1e-9 && s.hold_s.is_none() { None } else { Some(hold) };
                    row(ui, "2D fallback", &mut |ui| {
                        let shown = if s.fallback_2d.is_empty() { "happy (default)".to_string() } else { s.fallback_2d.clone() };
                        egui::ComboBox::from_id_salt("wheel-2d").width(ui.available_width()).selected_text(shown).show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.fallback_2d, String::new(), "happy (default)");
                            for m in &moods {
                                ui.selectable_value(&mut s.fallback_2d, m.clone(), m);
                            }
                        });
                    });
                    row(ui, "Icon", &mut |ui| {
                        if ui.add_enabled(!rendering, egui::Button::new(if rendering { "Rendering…" } else { "Render from 3D body" })).clicked() {
                            act = Some("render");
                        }
                        if !s.icon.is_empty() && ui.small_button("default").on_hover_text("Back to the built-in icon").clicked() {
                            s.icon.clear();
                        }
                    });
                }
                ui.add_space(6.0);
                let dirty = saved.as_ref() != Some(&*edit);
                ui.horizontal(|ui| {
                    if ui.add_enabled(dirty && up, egui::Button::new(egui::RichText::new("Apply wheel").color(ACCENT).strong()).stroke(Stroke::new(1.0_f32, theme::checked_line()))).clicked() {
                        act = Some("apply");
                    }
                    if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                        act = Some("revert");
                    }
                    if ui.button("Reset all 8").clicked() {
                        act = Some("reset");
                    }
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new("Apply saves the slots in her character.toml; a take slot also gets a [Wheel<n>] section in your clip_sources.cfg. On the 2D art a clip or take slot plays its fallback mood.").size(10.5).color(MUTED)).wrap());
                if !note.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(note.as_str()).size(10.5).color(GOOD)).wrap());
                }
            });
        });
        match act {
            Some("apply") => self.wheel_apply(),
            Some("revert") => self.wheel_edit = self.wheel_saved.clone(),
            Some("reset") => {
                self.wheel_edit = Some(crate::wheel::defaults());
                self.status = "The built-in eight: Apply to use them".into();
            }
            Some("render") => self.wheel_render_icon(),
            _ => {}
        }
    }

    /// The 3D outfit the Animations tab previews on: the one she wears if it's 3D, else the first 3D one.
    fn anim_rig(&self) -> Option<crate::character::Rig> {
        let c = &self.character;
        let pick = |n: &String| c.rigs.get(n).map(|(a, _)| a.clone()).filter(|r| r.kind == "godot");
        let worn = c.worn.as_ref().map(|w| w.outfit.clone()).unwrap_or_default();
        pick(&worn).or_else(|| c.order.iter().find_map(pick))
    }

    /// The overlay3d project the Animations tab edits (the --overlay3d test override, else the 3D rig's).
    fn anim_project(&self) -> Option<std::path::PathBuf> {
        self.overlay3d.clone().or_else(|| {
            let r = self.anim_rig()?;
            std::path::Path::new(&r.path).parent()?.parent().map(|p| p.to_path_buf())
        })
    }

    fn anims_save(&mut self) {
        if self.anims.save() {
            log("animations: clip_sources.cfg saved; clips_reload sent");
            self.send(crate::anims::AnimTab::reload_msg());
            if let Some(g) = self.p3d.as_mut() {
                g.send(&crate::anims::AnimTab::reload_msg());
            }
        }
        self.status = self.anims.note.clone();
    }

    fn anims_add_fbx(&mut self) {
        if self.character.godot_exe.is_empty() {
            self.status = "No [overlay] godot_exe in config.toml: can't import takes".into();
            return;
        }
        if let Some(p) = open_dialog("Mixamo FBX (*.fbx)\0*.fbx\0\0", "Add a Mixamo take") {
            let exe = self.character.godot_exe.clone();
            self.anims.add_fbx(&p, &exe);
            self.status = self.anims.note.clone();
        }
    }

    /// The Animations tab's right side: clips.gd's slots (Mixamo takes or keyed), and the selected slot's
    /// takes and settings, edited in the studio's copy of clip_sources.cfg until Save.
    fn right_anims(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        let mut act: Option<&'static str> = None;
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let a = &mut self.anims;
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, "Clip slots");
                ui.separator();
                if a.slots.is_empty() {
                    caption(ui, "Waiting for Raphael (her 3D outfit's overlay3d)…", MUTED, 11.0);
                }
                egui::ScrollArea::vertical().id_salt("slots").max_height(230.0).show(ui, |ui| {
                    for (name, _) in a.slots.clone() {
                        let n = a.files(&name).len();
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                        let p = ui.painter();
                        if name == a.selected {
                            p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                        } else if resp.hovered() {
                            p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                        }
                        paint_icon(p, Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0)), if n > 0 { Icon::Dot } else { Icon::Box });
                        p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, &name, if name == a.selected { theme::semibold(11.5) } else { FontId::proportional(11.5) }, INK);
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, if n > 0 { format!("{n} take{}", if n == 1 { "" } else { "s" }) } else { "keyed".into() }, FontId::proportional(10.0), MUTED);
                        if resp.clicked() && a.selected != name {
                            a.selected = name.clone();
                            a.take.clear();
                        }
                    }
                });
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                let slot = a.selected.clone();
                if slot.is_empty() {
                    return;
                }
                kicker(ui, &format!("SLOT · {}", slot.to_uppercase()));
                let mut files = a.files(&slot);
                let mut changed_files = false;
                if files.is_empty() {
                    caption(ui, "No takes: she plays the clip keyed in clips.gd", MUTED, 10.5);
                }
                let mut remove = None;
                for (i, f) in files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let previewing = a.take == *f;
                        if ui.add(egui::Button::selectable(previewing, "▶").min_size(vec2(22.0, 18.0))).on_hover_text("Preview this take").clicked() {
                            a.take = if previewing { String::new() } else { f.clone() };
                        }
                        let missing = !a.library.iter().any(|(_, r)| r == f);
                        ui.add(egui::Label::new(egui::RichText::new(f.as_str()).size(11.0).color(if missing { theme::WARN } else { INK })).truncate()).on_hover_text(if missing { "not in anims/mixamo: skipped" } else { "" });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("remove").on_hover_text("Remove from this slot (the file stays)").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = remove {
                    if a.take == files[i] {
                        a.take.clear();
                    }
                    files.remove(i);
                    changed_files = true;
                }
                ui.horizontal(|ui| {
                    let lib: Vec<String> = a.library.iter().filter(|(_, r)| !files.contains(r)).map(|(_, r)| r.clone()).collect();
                    egui::ComboBox::from_id_salt("add-take").width(ui.available_width() - 48.0).selected_text(if a.add_pick.is_empty() { "Add a take…".to_string() } else { a.add_pick.clone() }).show_ui(ui, |ui| {
                        let mut last = String::new();
                        for (gname, r) in a.library.iter().filter(|(_, r)| lib.contains(r)) {
                            if *gname != last {
                                ui.label(egui::RichText::new(gname.as_str()).size(10.0).color(FAINT));
                                last = gname.clone();
                            }
                            ui.selectable_value(&mut a.add_pick, r.clone(), r.rsplit('/').next().unwrap_or(r));
                        }
                    });
                    if ui.add_enabled(!a.add_pick.is_empty() && !files.contains(&a.add_pick), egui::Button::new("Add")).clicked() {
                        files.push(std::mem::take(&mut a.add_pick));
                        changed_files = true;
                    }
                });
                if changed_files {
                    a.set_files(&slot, &files);
                }
                ui.add_space(4.0);
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        add(ui);
                    });
                };
                let keyed_loop = a.slots.iter().find(|s| s.0 == slot).map(|s| s.1).unwrap_or(true);
                let (mut lp, mut vary, mut keep) = (a.loops(&slot), a.flag(&slot, "vary", true), a.flag(&slot, "keep_height", false));
                let (mut start, mut end, mut lift) = (a.number(&slot, "start"), a.number(&slot, "end"), a.number(&slot, "lift"));
                row(ui, "Loop", &mut |ui| {
                    ui.checkbox(&mut lp, "");
                });
                row(ui, "Vary", &mut |ui| {
                    ui.checkbox(&mut vary, "a new take each loop");
                });
                row(ui, "Keep height", &mut |ui| {
                    ui.checkbox(&mut keep, "her hips at standing height");
                });
                row(ui, "Start", &mut |ui| {
                    ui.add(egui::DragValue::new(&mut start).speed(0.01).range(0.0..=60.0).suffix(" s"));
                });
                row(ui, "End", &mut |ui| {
                    ui.add(egui::DragValue::new(&mut end).speed(0.01).range(0.0..=60.0).suffix(" s"));
                    caption(ui, "0 = to the end", MUTED, 10.0);
                });
                row(ui, "Lift", &mut |ui| {
                    ui.add(egui::DragValue::new(&mut lift).speed(0.005).range(-1.0..=1.0).suffix(" m"));
                });
                let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
                // only what was changed: a value equal to the default but written out stays as it is
                let j = |v: f64| serde_json::json!(r3(v));
                if lp != a.loops(&slot) { a.set(&slot, "loop", serde_json::json!(lp), serde_json::json!(keyed_loop)); }
                if vary != a.flag(&slot, "vary", true) { a.set(&slot, "vary", serde_json::json!(vary), serde_json::json!(true)); }
                if keep != a.flag(&slot, "keep_height", false) { a.set(&slot, "keep_height", serde_json::json!(keep), serde_json::json!(false)); }
                if r3(start) != r3(a.number(&slot, "start")) { a.set(&slot, "start", j(start), serde_json::json!(0.0)); }
                if r3(end) != r3(a.number(&slot, "end")) { a.set(&slot, "end", j(end), serde_json::json!(0.0)); }
                if r3(lift) != r3(a.number(&slot, "lift")) { a.set(&slot, "lift", j(lift), serde_json::json!(0.0)); }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let dirty = a.dirty();
                    if ui.add_enabled(dirty, egui::Button::new(egui::RichText::new("Save & reload").color(ACCENT).strong()).stroke(Stroke::new(1.0_f32, theme::checked_line()))).clicked() {
                        act = Some("save");
                    }
                    if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                        act = Some("revert");
                    }
                });
                ui.add_space(6.0);
                kicker(ui, "NEW TAKE");
                row(ui, "Group", &mut |ui| {
                    ui.add(egui::TextEdit::singleline(&mut a.group).hint_text("idle, talk, react, emotes, dance…").desired_width(ui.available_width()));
                });
                let busy = a.import.is_some();
                if ui.add_enabled(!busy, egui::Button::new(if busy { "Importing…" } else { "Add Mixamo FBX…" })).clicked() {
                    act = Some("fbx");
                }
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(if a.from_user { "Editing your copy: %APPDATA%\\ChibiAgent\\clip_sources.cfg (a redeploy keeps it)." } else { "Editing the shipped clip_sources.cfg: Save makes your own copy in %APPDATA%\\ChibiAgent." }).size(10.5).color(MUTED)).wrap());
                if !a.note.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(a.note.as_str()).size(10.5).color(GOOD)).wrap());
                }
            });
        });
        match act {
            Some("save") => self.anims_save(),
            Some("revert") => {
                self.anims.revert();
                self.status = "Animations: back to the saved clip_sources.cfg".into();
            }
            Some("fbx") => self.anims_add_fbx(),
            _ => {}
        }
    }

    /// The 3D viewport's surroundings (Character and Animations): the Godot window covers the middle.
    fn view_3d(&mut self, p: &egui::Painter, vp: Rect, caption: String, idle: &str) {
        let inner = Rect::from_min_max(pos2(vp.left() + 1.0, vp.top() + 50.0), pos2(vp.right() - 1.0, vp.bottom() - 46.0));
        self.p3d_rect = Some(inner);
        let state = match (&self.p3d, &self.p3d_failed) {
            (Some(g), _) if g.ready() => String::new(),
            (Some(g), _) if !g.failed.is_empty() => format!("The 3D preview failed: {}", g.failed),
            (Some(_), _) => "Starting the 3D preview (a second Godot)…".into(),
            (None, Some((_, why))) => format!("The 3D preview failed: {why}"),
            (None, None) if self.character.godot_exe.is_empty() => "No [overlay] godot_exe in config.toml: no 3D preview".into(),
            (None, None) => idle.to_string(),
        };
        if !state.is_empty() {
            figure(p, inner.center().x, inner.bottom() - 20.0, inner.height() * 0.7, 0.35);
            p.text(pos2(inner.center().x, inner.top() + 20.0), Align2::CENTER_TOP, state, FontId::proportional(12.0), MUTED);
        }
        p.text(pos2(vp.left() + 12.0, vp.bottom() - 30.0), Align2::LEFT_BOTTOM, caption, FontId::proportional(10.5), MUTED);
    }



    /// Start, place, drive and stop the second Godot: it runs while the Character tab shows a 3D outfit,
    /// hides under the Appearance dialog, and ends when the tab or the outfit changes (another model
    /// restarts it) or the studio closes.
    fn drive_preview3d(&mut self, ctx: &egui::Context) {
        let rig = match self.tab {
            Tab::Character => self.character.rig().filter(|r| r.kind == "godot"),
            Tab::Animations => self.anim_rig(),
            _ => None,
        };
        let key = rig.as_ref().and_then(|r| {
            let model = std::path::Path::new(&r.path);
            let project = self.overlay3d.clone().or_else(|| model.parent()?.parent().map(|p| p.to_path_buf()))?;
            Some((project, std::path::PathBuf::from(model.file_name()?)))
        });
        let Some(key) = key.filter(|_| !self.character.godot_exe.is_empty()) else {
            self.p3d = None;
            return;
        };
        if self.p3d.as_ref().map(|g| g.key != key).unwrap_or(false) {
            self.p3d = None;
        }
        if self.p3d.is_none() && self.p3d_failed.as_ref().map(|f| f.0 != key).unwrap_or(true) {
            let c = theme::viewport();
            match crate::preview3d::Preview3d::start(std::path::Path::new(&self.character.godot_exe), &key.0, &key.1.to_string_lossy(), [c.r().saturating_sub(2), c.g().saturating_sub(3), c.b().saturating_sub(4)], self.settings.msaa) {
                Ok(g) => {
                    log(&format!("3D preview: Godot started (pid {}) for {}", g.pid(), key.1.display()));
                    self.p3d = Some(g);
                }
                Err(e) => {
                    log(&format!("3D preview: {e}"));
                    self.p3d_failed = Some((key.clone(), e));
                }
            }
            self.p3d_wire = false;
            self.p3d_msaa = self.settings.msaa;
        }
        let grid = self.char_floor_grid();
        let Some(g) = self.p3d.as_mut() else { return };
        if self.studio_hwnd == 0 {
            // not on the first frame: the window isn't visible yet
            self.studio_hwnd = crate::preview3d::own_window();
        }
        if self.studio_hwnd == 0 && !g.ready() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return; // keep Godot's hello until there's a window to put it in
        }
        let was_ready = g.ready();
        if g.poll(self.studio_hwnd) {
            if g.ready() && !was_ready {
                log(&format!("3D preview: Godot ready {} ms after start ({:.2} m tall)", g.open_ms.unwrap_or(0), g.height_m));
            }
            if !g.failed.is_empty() {
                log(&format!("3D preview: {}", g.failed));
                self.p3d_failed = Some((key, g.failed.clone()));
                self.p3d = None;
                return;
            }
            ctx.request_repaint();
        }
        if !g.ready() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100)); // until it says hello
            return;
        }
        match self.p3d_rect.filter(|_| !self.show_appearance) {
            Some(r) => {
                let ppp = ctx.pixels_per_point();
                let px = (r.left() * ppp).round() as i32;
                let py = (r.top() * ppp).round() as i32;
                let pw = (r.width() * ppp).round() as i32;
                let ph = (r.height() * ppp).round() as i32;
                g.place((px, py, pw, ph));
                let (motion, expression, take) = if self.tab == Tab::Animations {
                    (self.anims.selected.clone(), "neutral".to_string(), crate::anims::take_name(&self.anims.take))
                } else {
                    let (_, m, e) = self.character.moods.iter().find(|m| m.0 == self.character.mood).cloned().unwrap_or_default();
                    (m, e, String::new())
                };
                let motion = if motion.is_empty() { "Idle".to_string() } else { motion };
                // 30 fps while the studio has focus, 5 behind other windows (Godot's CPU follows its frame rate)
                let fps = if ctx.input(|i| i.viewport().focused.unwrap_or(true)) { PREVIEW_FPS } else { PREVIEW_FPS_AWAY };
                g.send(&crate::preview3d::frame(pw as f32, ph as f32, 0.86, &motion, &expression, &take, self.p3d_yaw, fps));
                let wire = self.tab == Tab::Character && Tab::ALL.iter().position(|&t| t == Tab::Character).map(|i| self.pages[i].view == 2).unwrap_or(false);

                if wire != self.p3d_wire || self.settings.msaa != self.p3d_msaa || grid != self.p3d_grid || self.p3d_frame {
                    let frame = std::mem::take(&mut self.p3d_frame);
                    self.p3d_wire = wire;
                    self.p3d_msaa = self.settings.msaa;
                    self.p3d_grid = grid;
                    g.send(&serde_json::json!({"t": "view", "wireframe": wire, "msaa": self.p3d_msaa, "grid": grid, "frame": frame}));
                }
            }
            None => g.hide(),
        }
    }

    fn send_test_turn(&mut self) {
        if !self.live.up {
            self.status = format!("Can't send it: {}", self.live.why);
            return;
        }
        if let Some(m) = self.agent.send_turn() {
            self.send(m);
            self.status = "Sent to Raphael: her reply streams in here and on her panel".into();
        }
    }

    /// The Voice tab's right side: its voices (Scene) and the voice being edited (Properties).
    fn right_voice(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        let mut clicked: Option<&'static str> = None;
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let v = &mut self.voice;
            let cfg = v.config.clone();
            let mut e = v.edit.clone().unwrap_or_else(|| v.config_tune());
            let in_use = v.current.clone().unwrap_or_else(|| v.config_tune());
            // Scene: the voices of the engine being edited
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, if e.kokoro { "Kokoro voices" } else { "F5 reference clips" });
                ui.separator();
                let rows: Vec<(String, String, String)> = if e.kokoro {
                    v.kokoro.iter().map(|id| (id.clone(), id.clone(), crate::voice::group_of(id).to_string())).collect()
                } else {
                    std::iter::once((String::new(), "config.toml's reference".to_string(), "default".to_string()))
                        .chain(v.refs.iter().map(|p| (p.display().to_string(), p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), String::new())))
                        .collect()
                };
                if rows.is_empty() || (e.kokoro && v.kokoro.is_empty()) {
                    caption(ui, if cfg.is_none() { "Waiting for Raphael's voice settings…" } else { "Kokoro's voices-v1.0.bin isn't in [voice] kokoro_dir" }, MUTED, 11.0);
                }
                egui::ScrollArea::vertical().id_salt("voice-rows").max_height(260.0).show(ui, |ui| {
                    for (value, label, meta) in rows {
                        let sel = e.voice == value;
                        let used = in_use.kokoro == e.kokoro && in_use.voice == value;
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                        let p = ui.painter();
                        if sel {
                            p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                        } else if resp.hovered() {
                            p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                        }
                        paint_icon(p, Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0)), if used { Icon::Dot } else { Icon::Box });
                        p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, &label, if sel { theme::semibold(11.5) } else { FontId::proportional(11.5) }, INK);
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, if used { "in use".to_string() } else { meta }, FontId::proportional(10.0), MUTED);
                        if resp.clicked() {
                            e.voice = value;
                        }
                    }
                });
            });
            // Properties: the voice being edited
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                kicker(ui, "VOICE");
                let full = ui.available_width();
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        add(ui);
                    });
                };
                let have_f5 = cfg.as_ref().map(|c| c.f5).unwrap_or(true);
                row(ui, "Engine", &mut |ui| {
                    let text = if e.kokoro { "Kokoro (preset voices)" } else { "F5 (her own voice)" };
                    egui::ComboBox::from_id_salt("voice-engine").width(ui.available_width()).selected_text(text).show_ui(ui, |ui| {
                        if ui.add_enabled(have_f5, egui::Button::selectable(!e.kokoro, "F5 (her own voice)")).clicked() {
                            clicked = Some("F5 clone");
                        }
                        if ui.selectable_label(e.kokoro, "Kokoro (preset voices)").clicked() {
                            clicked = Some("Kokoro");
                        }
                    });
                });
                row(ui, "Speed", &mut |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                    ui.add(egui::Slider::new(&mut e.speed, 0.5..=1.6).step_by(0.05).suffix("×"));
                });
                row(ui, "NFE", &mut |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                    ui.add_enabled(!e.kokoro, egui::Slider::new(&mut e.nfe, 4..=32));
                });
                if !have_f5 {
                    caption(ui, "F5 is off in config.toml ([voice] f5 = false).", theme::WARN, 10.5);
                }
                ui.add_space(6.0);
                kicker(ui, "RUNTIME (config.toml; restart the voice to change)");
                if let Some(c) = &cfg {
                    row(ui, "F5 engine", &mut |ui| caption(ui, &c.f5_engine, INK, 11.0));
                    if c.f5_engine == "onnx" {
                        row(ui, "Execution", &mut |ui| caption(ui, &c.f5_onnx_ep, INK, 11.0));
                    }
                    row(ui, "Speech to text", &mut |ui| caption(ui, &c.stt_model, INK, 11.0));
                } else {
                    caption(ui, "Waiting for Raphael…", MUTED, 11.0);
                }
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new("Apply sends the voice through the agent to the voice process; the overlay keeps it in character.toml. Switching F5 clips reloads the model (~15 s).").size(10.5).color(MUTED)).wrap());
                ui.add_space(4.0);
                if ui.add_sized([full, 26.0], egui::Button::new(egui::RichText::new("Apply voice").color(ACCENT).strong()).stroke(Stroke::new(1.0_f32, theme::checked_line()))).clicked() {
                    clicked = Some("Apply voice");
                }
                if ui.add_sized([full, 22.0], egui::Button::new(egui::RichText::new("Use config.toml's voice").size(11.0))).clicked() {
                    clicked = Some("Use config.toml's voice");
                }
            });
            // nothing is edited until Raphael has said what her voice is (config + the voice in use)
            if v.config.is_some() {
                v.edit = Some(e);
            }
        });
        if let Some(c) = clicked {
            self.action(ctx, c);
        }
    }

    fn right(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        if self.tab == Tab::Voice {
            return self.right_voice(ctx, g);
        }
        if self.tab == Tab::Agent {
            return self.right_agent(ctx, g);
        }
        if self.tab == Tab::Character {
            return self.right_character(ctx, g);
        }
        if self.tab == Tab::Animations && self.anims.project.is_some() {
            return self.right_anims(ctx, g);
        }
        if self.tab == Tab::Wheel {
            return self.right_wheel(ctx, g);
        }
        let tab = self.tab;
        let mut clicked: Option<String> = None;
        let note = self.backdrop_note.clone();
        egui::SidePanel::right("scene").exact_width(284.0).resizable(false).frame(egui::Frame::NONE.inner_margin(Margin::same(6))).show_separator_line(false).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let page = self.page();
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                heading(ui, page.scene_title);
                ui.separator();
                egui::ScrollArea::vertical().id_salt("scene-rows").max_height(260.0).show(ui, |ui| {
                    for (i, r) in page.scene.iter_mut().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                        let p = ui.painter();
                        if i == page.selected {
                            p.rect(rect, CornerRadius::same(4), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                        } else if resp.hovered() {
                            p.rect_filled(rect, CornerRadius::same(4), theme::hover());
                        }
                        let bx = Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0));
                        match r.check {
                            Some(on) => {
                                p.rect(bx, CornerRadius::same(3), if on { ACCENT } else { theme::field() }, Stroke::new(1.0_f32, theme::FIELD_LINE), StrokeKind::Inside);
                                if on {
                                    p.text(bx.center(), Align2::CENTER_CENTER, "✓", theme::semibold(10.0), Color32::from_rgb(0x0c, 0x16, 0x20));
                                }
                            }
                            None => paint_icon(p, bx, Icon::Box),
                        }
                        p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, &r.label, if i == page.selected { theme::semibold(11.5) } else { FontId::proportional(11.5) }, INK);
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, &r.meta, FontId::proportional(10.0), MUTED);
                        if resp.clicked() {
                            if r.check.is_some() && resp.interact_pointer_pos().map(|q| q.x < rect.left() + 22.0).unwrap_or(false) {
                                r.check = r.check.map(|b| !b);
                            }
                            page.selected = i;
                        }
                    }
                });
            });
            pane(g, ui, 8, Margin::same(10), |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(ui.available_height() - 20.0);
                heading(ui, "Properties");
                ui.separator();
                kicker(ui, page.prop_head);
                // label | value rows (a 90 px label column), with sections, notes and buttons full width
                let full = ui.available_width();
                let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 20.0], egui::Label::new(egui::RichText::new(label).size(11.0).color(FAINT)).truncate());
                        add(ui);
                    });
                };
                for (i, pr) in page.props.iter_mut().enumerate() {
                    match pr {
                        Prop::Section(t) => {
                            ui.add_space(6.0);
                            kicker(ui, t);
                        }
                        Prop::Text(l, v) => {
                            let text = if tab == Tab::Home && l == "Image" { note.clone() } else { v.clone() };
                            row(ui, l, &mut |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(text.as_str()).size(11.0)).wrap());
                            });
                        }
                        Prop::Link(l, v) => row(ui, l, &mut |ui| caption(ui, v, ACCENT, 11.0)),
                        Prop::Choice(l, sel, opts) => row(ui, l, &mut |ui| {
                            egui::ComboBox::from_id_salt((tab.name(), i)).width(ui.available_width()).selected_text(opts.get(*sel).cloned().unwrap_or_default()).show_ui(ui, |ui| {
                                for (k, o) in opts.iter().enumerate() {
                                    ui.selectable_value(sel, k, o);
                                }
                            });
                        }),
                        Prop::Slider(l, v, lo, hi, suffix) => row(ui, l, &mut |ui| {
                            ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(40.0);
                            ui.add(egui::Slider::new(v, *lo..=*hi).suffix(*suffix));
                        }),
                        Prop::Check(l, b) => row(ui, l, &mut |ui| {
                            ui.checkbox(b, "");
                        }),
                        Prop::Note(t) => {
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(egui::RichText::new(t.as_str()).size(10.5).color(MUTED)).wrap());
                        }
                        Prop::Button(t) => {
                            ui.add_space(4.0);
                            if ui.add_sized([full, 26.0], egui::Button::new(egui::RichText::new(t.as_str()).color(ACCENT).strong()).stroke(Stroke::new(1.0_f32, theme::checked_line()))).clicked() {
                                clicked = Some(t.clone());
                            }
                        }
                    }
                }
            });
        });
        if let Some(c) = clicked {
            self.action(ctx, &c);
        }
    }

    fn centre(&mut self, ctx: &egui::Context, g: Option<Glass>) {
        egui::CentralPanel::default().frame(egui::Frame::NONE.inner_margin(Margin { left: 0, right: 0, top: 6, bottom: 6 })).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let tab = self.tab;
            // document views
            {
                let page = self.page();
                pane(g, ui, 8, Margin::symmetric(8, 3), |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        for (i, v) in page.views.iter().enumerate() {
                            let r = ui.selectable_label(page.view == i, egui::RichText::new(*v).size(11.5));
                            if r.clicked() {
                                page.view = i;
                            }
                        }
                        ui.add_space(8.0);
                        caption(ui, page.desc, MUTED, 11.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| pill(ui, page.pill));
                    });
                });
            }
            // viewport and stat cards
            let avail = ui.available_rect_before_wrap();
            let vp = Rect::from_min_max(avail.min, pos2(avail.max.x, avail.max.y - 60.0));
            let cards = Rect::from_min_max(pos2(avail.min.x, vp.max.y + 6.0), avail.max);
            let resp = ui.allocate_rect(vp, Sense::click());
            self.viewport(ui, vp, &resp, tab);
            ui.allocate_rect(cards, Sense::hover());
            let metrics = self.metrics();
            let p = ui.painter();
            match g {
                Some(g) => p.extend(g.pane(cards, 8, 0.55)),
                None => {
                    p.rect(cards, CornerRadius::same(8), theme::pane(), Stroke::new(1.0_f32, theme::rim()), StrokeKind::Inside);
                }
            }
            let w = cards.width() / 4.0;
            for (i, (k, v, d)) in metrics.iter().enumerate() {
                let x = cards.left() + i as f32 * w + 12.0;
                if i > 0 {
                    p.line_segment([pos2(x - 12.0, cards.top() + 10.0), pos2(x - 12.0, cards.bottom() - 10.0)], Stroke::new(1.0_f32, theme::line()));
                }
                p.text(pos2(x, cards.top() + 8.0), Align2::LEFT_TOP, k, FontId::proportional(9.5), FAINT);
                let r = p.text(pos2(x, cards.top() + 21.0), Align2::LEFT_TOP, v, theme::semibold(18.0), INK);
                p.text(pos2(r.right() + 8.0, r.center().y + 2.0), Align2::LEFT_CENTER, d, FontId::proportional(10.0), MUTED);
            }
        });
    }

    fn viewport(&mut self, ui: &mut egui::Ui, vp: Rect, resp: &egui::Response, tab: Tab) {
        let p = ui.painter_at(vp);
        p.rect(vp, CornerRadius::same(6), theme::viewport(), Stroke::new(1.0_f32, theme::rim()), StrokeKind::Inside);
        let grid = Color32::from_rgba_unmultiplied(0x2a, 0x3b, 0x4d, 90);
        let mut x = vp.left();
        while x < vp.right() {
            p.line_segment([pos2(x, vp.top()), pos2(x, vp.bottom())], Stroke::new(1.0_f32, grid));
            x += 44.0;
        }
        let mut y = vp.top();
        while y < vp.bottom() {
            p.line_segment([pos2(vp.left(), y), pos2(vp.right(), y)], Stroke::new(1.0_f32, grid));
            y += 44.0;
        }
        let (title, sub, hint, hint_r) = {
            let pg = self.page();
            (pg.vp_title, pg.vp_sub, pg.hint, pg.hint_r)
        };
        let title = if tab == Tab::Animations && self.anims.project.is_some() { self.anims.selected.clone() } else { title.to_string() };
        p.text(vp.min + vec2(12.0, 12.0), Align2::LEFT_TOP, title, theme::semibold(12.5), INK);
        let sub = if tab == Tab::Animations && self.anims.project.is_some() {
            let n = self.anims.files(&self.anims.selected).len();
            let rig = self.anim_rig().map(|r| std::path::Path::new(&r.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).unwrap_or_default();
            format!("{} · on {rig}", if n == 0 { "keyed in clips.gd".to_string() } else if self.anims.take.is_empty() { format!("{n} take{}, a random one each time", if n == 1 { "" } else { "s" }) } else { format!("previewing {}", self.anims.take) })
        } else if tab == Tab::Character && self.character.worn.is_some() {
            let r = self.character.rig().unwrap_or_default();
            let file = std::path::Path::new(&r.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            format!("{} · {} form · {} rig {}", self.character.selected, self.character.form, if r.kind.is_empty() { "no" } else { &r.kind }, file)
        } else if tab == Tab::Voice {
            let v = self.voice.current.clone().unwrap_or_else(|| self.voice.config_tune());
            format!("In use: {} · speed {:.2}{}", v.label(), v.speed, if v.kokoro { String::new() } else { format!(" · NFE {}", v.nfe) })
        } else {
            sub.to_string()
        };
        p.text(vp.min + vec2(12.0, 30.0), Align2::LEFT_TOP, sub, FontId::proportional(10.5), MUTED);
        let c = vp.center();
        match tab {
            Tab::Home => {
                let lines = [
                    format!("Backdrop: {}", self.backdrop_note),
                    format!("Renderer: {} · first frame {} ms · {} frames drawn", self.renderer, self.first_frame.unwrap_or(0), self.frames),
                    if self.live.up { format!("Hub: connected · {} status updates · clients: {}", self.live.statuses, self.live.clients.join(", ")) } else { format!("Hub: not connected ({})", self.live.why) },
                    "Plan B step 2: the studio watches Raphael; the tabs are wired one by one from step 3 (voice) on.".to_string(),
                ];
                for (i, l) in lines.iter().enumerate() {
                    p.text(pos2(vp.left() + 40.0, vp.top() + 90.0 + i as f32 * 22.0), Align2::LEFT_TOP, l, FontId::proportional(12.0), if i < 2 { INK } else { MUTED });
                }
            }
            Tab::Character if self.character.worn.is_some() || !self.character.rigs.is_empty() => {
                self.character_view(ui.ctx(), &p, vp, resp);
            }
            Tab::Character => {
                let h = vp.height() * 0.62;
                let feet = vp.top() + vp.height() * 0.78;
                p.add(Shape::ellipse_stroke(pos2(c.x, feet), vec2(h * 0.55, h * 0.11), Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.35))));
                figure(&p, c.x, feet, h, 1.0);
                gizmo(&p, pos2(vp.right() - 60.0, vp.top() + 70.0));
            }
            Tab::Animations if self.anims.project.is_some() => {
                let slot = self.anims.selected.clone();
                let take = if self.anims.take.is_empty() { format!("{} takes, a random one each time", self.anims.files(&slot).len()) } else { self.anims.take.clone() };
                let caption = format!("{slot} · {take} · {} · drag orbit · right-drag pan · wheel zoom · double-click frames her", if self.anims.loops(&slot) { "loops" } else { "plays once" });
                self.view_3d(&p, vp, caption, "The 3D preview starts while this tab is open (it needs a 3D outfit)");
            }
            Tab::Animations => {
                let h = vp.height() * 0.5;
                figure(&p, c.x, vp.top() + vp.height() * 0.62, h, 1.0);
                let tl = Rect::from_min_max(pos2(vp.left() + 12.0, vp.bottom() - 190.0), pos2(vp.right() - 12.0, vp.bottom() - 32.0));
                p.rect(tl, CornerRadius::same(8), theme::pane(), Stroke::new(1.0_f32, theme::rim()), StrokeKind::Inside);
                for (i, (n, w)) in [("Idle-breathing.fbx", 0.62), ("Talking-normal.fbx", 0.74), ("happy hand gesture.fbx", 0.66), ("acknowledging.fbx", 0.5), ("lengthy head nod.fbx", 0.55)].iter().enumerate() {
                    let y = tl.top() + 22.0 + i as f32 * 25.0;
                    let sel = i == 2;
                    p.text(pos2(tl.left() + 12.0, y + 9.0), Align2::LEFT_CENTER, *n, if sel { theme::semibold(10.5) } else { FontId::proportional(10.5) }, if sel { INK } else { MUTED });
                    let bar = Rect::from_min_size(pos2(tl.left() + 160.0, y), vec2((tl.width() - 180.0) * w, 18.0));
                    p.rect(bar, CornerRadius::same(4), if sel { ACCENT.gamma_multiply(0.45) } else { theme::FIELD_LINE.gamma_multiply(0.45) }, if sel { Stroke::new(1.0_f32, ACCENT) } else { Stroke::NONE }, StrokeKind::Inside);
                }
                let ph = tl.left() + 160.0 + (tl.width() - 180.0) * 0.4;
                p.line_segment([pos2(ph, tl.top() + 14.0), pos2(ph, tl.bottom() - 8.0)], Stroke::new(2.0_f32, CONTEXT));
                gizmo(&p, pos2(vp.right() - 60.0, vp.top() + 70.0));
            }
            Tab::Wheel => {
                let (r_out, r_in) = (vp.height().min(vp.width()) * 0.36, vp.height().min(vp.width()) * 0.18);
                let wc = pos2(c.x, c.y + 10.0);
                let slots = self.wheel_edit.clone().unwrap_or_else(crate::wheel::defaults);
                if resp.clicked() {
                    if let Some(q) = resp.interact_pointer_pos() {
                        let d = q - wc;
                        let r = d.length();
                        if r > r_in && r < r_out {
                            let a = (d.y.atan2(d.x).to_degrees() + 90.0 + 22.5).rem_euclid(360.0);
                            self.wheel_sel = (a / 45.0) as usize % 8;
                        }
                    }
                }
                let ctx = ui.ctx().clone();
                for (i, s) in slots.iter().enumerate() {
                    let mid = (-90.0 + i as f32 * 45.0).to_radians();
                    let (gap, half) = (1.6f32.to_radians(), 22.5f32.to_radians());
                    let sel = i == self.wheel_sel;
                    ring_segment(&p, wc, r_in, r_out, mid - half + gap, mid + half - gap,
                        if sel { Color32::from_rgba_unmultiplied(0x2f, 0xb7, 0xa8, 150) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 30) },
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 90)));
                    let rm = (r_in + r_out) / 2.0;
                    let lp = pos2(wc.x + rm * mid.cos(), wc.y + rm * mid.sin());
                    let size = (r_out - r_in) * if sel { 0.62 } else { 0.56 };
                    let tex = self.slot_icon_path(s).and_then(|path| self.icon_texture(&ctx, &path));
                    match tex {
                        Some(t) => {
                            let [tw, th] = t.size();
                            let k = size / tw.max(th) as f32;
                            let r = Rect::from_center_size(lp - vec2(0.0, 6.0), vec2(tw as f32 * k, th as f32 * k));
                            p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(if sel { 255 } else { 220 }));
                        }
                        None => {
                            p.circle_filled(lp - vec2(0.0, 14.0), 6.0, Color32::from_white_alpha(120));
                            p.rect_filled(Rect::from_center_size(lp - vec2(0.0, 2.0), vec2(14.0, 16.0)), CornerRadius::same(6), Color32::from_white_alpha(120));
                        }
                    }
                    p.text(lp + vec2(0.0, size * 0.5 + 4.0), Align2::CENTER_CENTER, &s.label, if sel { theme::semibold(11.0) } else { FontId::proportional(11.0) }, INK);
                    p.text(pos2(wc.x + (r_out + 14.0) * mid.cos(), wc.y + (r_out + 14.0) * mid.sin()), Align2::CENTER_CENTER, format!("{}", i + 1), FontId::proportional(11.0), FAINT);
                }
                let s = &slots[self.wheel_sel.min(7)];
                p.text(wc, Align2::CENTER_CENTER, &s.label, theme::semibold(16.0), Color32::WHITE);
                p.text(wc + vec2(0.0, 20.0), Align2::CENTER_CENTER, &s.plays, FontId::proportional(10.0), MUTED);
            }
            Tab::Voice => {
                // the line to say, and the test history with the agent's timings
                let field = Rect::from_min_size(vp.min + vec2(40.0, 70.0), vec2(vp.width() - 180.0, 32.0));
                let button = Rect::from_min_size(pos2(field.right() + 10.0, field.top()), vec2(90.0, 32.0));
                let enter = ui.put(field, egui::TextEdit::singleline(&mut self.voice.line).hint_text("A line for her to say").font(FontId::proportional(14.0)));
                let can = self.live.up && self.live.has("voice");
                let say = ui.put(button, egui::Button::new(egui::RichText::new("▶ Say").strong()).fill(PLAY.gamma_multiply(if can { 0.7 } else { 0.25 })));
                if say.clicked() || (enter.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    self.say_line_now();
                }
                let p = ui.painter_at(vp);
                let mut y = field.bottom() + 24.0;
                let note = if !self.live.up {
                    format!("Not connected to Raphael: {}", self.live.why)
                } else if !self.live.has("voice") {
                    "Her voice process isn't connected, so nothing can be said yet.".into()
                } else {
                    let v = self.voice.edit.clone().unwrap_or_else(|| self.voice.config_tune());
                    format!("Says it as {} at {:.2}×{}{}", v.label(), v.speed, if v.kokoro { String::new() } else { format!(", NFE {}", v.nfe) }, if self.voice.dirty() { " (applied first)" } else { "" })
                };
                p.text(pos2(field.left(), y), Align2::LEFT_TOP, note, FontId::proportional(11.0), MUTED);
                y += 34.0;
                p.text(pos2(field.left(), y), Align2::LEFT_TOP, "TEST HISTORY", FontId::proportional(9.5), FAINT);
                y += 18.0;
                let cols = [field.left(), field.left() + vp.width() * 0.46, field.left() + vp.width() * 0.68, field.left() + vp.width() * 0.80];
                for (x, h) in cols.iter().zip(["Line", "Voice", "First audio", "Whole line"]) {
                    p.text(pos2(*x, y), Align2::LEFT_TOP, h, FontId::proportional(10.0), FAINT);
                }
                y += 20.0;
                if self.voice.history.is_empty() {
                    p.text(pos2(field.left(), y), Align2::LEFT_TOP, "Say a line: the times come from the agent (asked → first audio → end).", FontId::proportional(11.0), MUTED);
                }
                let secs = |ms: Option<u64>| ms.map(|m| format!("{:.2} s", m as f64 / 1000.0)).unwrap_or_else(|| "…".into());
                for t in self.voice.history.iter().take(12) {
                    let line: String = if t.text.chars().count() > 60 { t.text.chars().take(58).collect::<String>() + "…" } else { t.text.clone() };
                    p.text(pos2(cols[0], y), Align2::LEFT_TOP, line, FontId::proportional(11.0), INK);
                    p.text(pos2(cols[1], y), Align2::LEFT_TOP, &t.tune, FontId::proportional(11.0), MUTED);
                    p.text(pos2(cols[2], y), Align2::LEFT_TOP, secs(t.first_ms), FontId::proportional(11.0), MUTED);
                    let end = if t.cancelled { "stopped".to_string() } else { secs(t.total_ms) };
                    p.text(pos2(cols[3], y), Align2::LEFT_TOP, end, FontId::proportional(11.0), MUTED);
                    y += 22.0;
                }
            }
            Tab::Agent => {
                // the test turns, newest at the bottom, with the input under them
                let field = Rect::from_min_size(pos2(vp.left() + 40.0, vp.bottom() - 74.0), vec2(vp.width() - 180.0, 32.0));
                let button = Rect::from_min_size(pos2(field.right() + 10.0, field.top()), vec2(90.0, 32.0));
                let enter = ui.put(field, egui::TextEdit::singleline(&mut self.agent.line).hint_text("Type a test line for her… (it's a real turn: tools ask on her HUD)").font(FontId::proportional(14.0)));
                let send = ui.put(button, egui::Button::new(egui::RichText::new("▶ Send").strong()).fill(PLAY.gamma_multiply(if self.live.up { 0.7 } else { 0.25 })));
                if send.clicked() || (enter.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    self.send_test_turn();
                }
                let p = ui.painter_at(vp);
                let area = Rect::from_min_max(pos2(vp.left() + 40.0, vp.top() + 56.0), pos2(vp.right() - 40.0, field.top() - 12.0));
                if self.agent.turns.is_empty() {
                    p.text(area.min, Align2::LEFT_TOP, "Type a line and Send: her reply streams in here, with the tool families picked and the times (measured here: sent → first words → done).", FontId::proportional(11.0), MUTED);
                }
                // lay the turns out from the bottom up
                let mut y = area.bottom();
                let secs = |ms: Option<u128>| ms.map(|m| format!("{:.2} s", m as f64 / 1000.0)).unwrap_or_else(|| "…".into());
                for t in self.agent.turns.iter().rev() {
                    let reply = if t.reply.is_empty() { "…".to_string() } else { t.reply.clone() };
                    let rg = p.layout(reply, FontId::proportional(13.0), INK, area.width() * 0.72);
                    let meta = format!("tools: {} · first words {} · done {}", t.picked.clone().unwrap_or_else(|| "—".into()), secs(t.first_ms), secs(t.done_ms));
                    let block = rg.size().y + 52.0;
                    if y - block < area.top() {
                        break;
                    }
                    y -= 16.0;
                    p.text(pos2(area.left(), y), Align2::LEFT_TOP, meta, FontId::proportional(10.0), FAINT);
                    y -= rg.size().y + 4.0;
                    let rb = Rect::from_min_size(pos2(area.left() - 8.0, y - 4.0), vec2(rg.size().x + 16.0, rg.size().y + 8.0));
                    p.rect(rb, CornerRadius::same(8), theme::pane(), Stroke::new(1.0_f32, theme::rim()), StrokeKind::Inside);
                    p.galley(pos2(area.left(), y), rg, INK);
                    y -= 30.0;
                    let ag = p.layout(t.asked.clone(), FontId::proportional(13.0), INK, area.width() * 0.6);
                    let ab = Rect::from_min_size(pos2(area.right() - ag.size().x - 8.0, y - 4.0), vec2(ag.size().x + 16.0, ag.size().y + 8.0));
                    p.rect(ab, CornerRadius::same(8), theme::checked(), Stroke::new(1.0_f32, theme::checked_line()), StrokeKind::Inside);
                    p.galley(pos2(area.right() - ag.size().x, y), ag, INK);
                    y -= 10.0;
                }
            }
        }
        let bar = Rect::from_min_max(pos2(vp.left(), vp.bottom() - 26.0), vp.max);
        p.rect_filled(bar, CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 }, Color32::from_rgba_unmultiplied(0x0c, 0x16, 0x20, 150));
        p.text(pos2(bar.left() + 12.0, bar.center().y), Align2::LEFT_CENTER, hint, FontId::proportional(10.0), MUTED);
        p.text(pos2(bar.right() - 12.0, bar.center().y), Align2::RIGHT_CENTER, hint_r, FontId::proportional(10.0), MUTED);
    }
}
