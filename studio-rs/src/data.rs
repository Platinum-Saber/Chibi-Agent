//! What each tab shows: the ribbon, document views, stat cards, scene rows and properties, as on the
//! Figma boards (file BiZXcg1mK9TdtDukLXd7ke). Step 1 of plan B: static values; later steps fill them
//! from the agent, the overlay and the config.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Home,
    Character,
    Voice,
    Animations,
    Wheel,
    Agent,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Home, Tab::Character, Tab::Voice, Tab::Animations, Tab::Wheel, Tab::Agent];
    pub fn name(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::Character => "Character",
            Tab::Voice => "Voice",
            Tab::Animations => "Animations",
            Tab::Wheel => "Wheel",
            Tab::Agent => "Agent",
        }
    }
    /// A contextual tab shown beside it (gold), as Splat to Model's Sculpt tools.
    pub fn context(self) -> Option<&'static str> {
        (self == Tab::Animations).then_some("Clip tools")
    }
}

/// The pipeline steps on the left (label, tab it opens, the value beside it).
pub const STEPS: [(&str, Tab, &str); 6] = [
    ("Character", Tab::Character, "3D · raphael"),
    ("Clothes", Tab::Character, "outfits 3"),
    ("Voice", Tab::Voice, "F5 · TRT"),
    ("Animations", Tab::Animations, "27 slots"),
    ("Pose wheel", Tab::Wheel, "8 / 8"),
    ("Agent model", Tab::Agent, "qwen3.5 4B"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Box,
    Dot,
    Add,
    Play,
}

#[derive(Clone, Debug)]
pub enum Item {
    Big { label: String, icon: Icon, on: bool, width: f32 },
    Smalls(Vec<String>),
    Checks(Vec<(String, bool)>),
    Fields { label_w: f32, field_w: f32, rows: Vec<(String, String)> },
}

#[derive(Clone, Debug)]
pub struct Group {
    pub caption: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Prop {
    Section(String),
    Text(String, String),
    Link(String, String),
    Choice(String, usize, Vec<String>),
    Slider(String, f32, f32, f32, &'static str), // label, value, min, max, format suffix
    Check(String, bool),
    Note(String),
    Button(String),
}

#[derive(Clone, Debug)]
pub struct SceneRow {
    pub label: String,
    pub meta: String,
    pub check: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub ribbon: Vec<Group>,
    pub views: [&'static str; 3],
    pub view: usize,
    pub desc: &'static str,
    pub pill: &'static str,
    pub vp_title: &'static str,
    pub vp_sub: &'static str,
    pub hint: &'static str,
    pub hint_r: &'static str,
    pub metrics: [(&'static str, &'static str, &'static str); 4],
    pub scene_title: &'static str,
    pub scene: Vec<SceneRow>,
    pub selected: usize,
    pub prop_head: &'static str,
    pub props: Vec<Prop>,
    pub status: &'static str,
}

fn s(v: &str) -> String {
    v.to_string()
}
fn big(label: &str, icon: Icon, on: bool, width: f32) -> Item {
    Item::Big { label: s(label), icon, on, width }
}
fn smalls(v: &[&str]) -> Item {
    Item::Smalls(v.iter().map(|x| s(x)).collect())
}
fn checks(v: &[(&str, bool)]) -> Item {
    Item::Checks(v.iter().map(|(a, b)| (s(a), *b)).collect())
}
fn fields(label_w: f32, field_w: f32, v: &[(&str, &str)]) -> Item {
    Item::Fields { label_w, field_w, rows: v.iter().map(|(a, b)| (s(a), s(b))).collect() }
}
fn group(caption: &str, items: Vec<Item>) -> Group {
    Group { caption: s(caption), items }
}
fn row(label: &str, meta: &str, check: Option<bool>) -> SceneRow {
    SceneRow { label: s(label), meta: s(meta), check }
}
fn choice(label: &str, sel: usize, opts: &[&str]) -> Prop {
    Prop::Choice(s(label), sel, opts.iter().map(|x| s(x)).collect())
}

pub fn page(tab: Tab) -> Page {
    use Icon::*;
    match tab {
        Tab::Home => Page {
            ribbon: vec![
                group("View", vec![big("Appearance", Dot, false, 70.0), smalls(&["Backdrop…", "Windows wallpaper"])]),
                group("Raphael", vec![smalls(&["Show / hide her", "Mute her voice", "Restart Raphael"])]),
                group("Settings", vec![smalls(&["Open config.toml", "Open logs folder", "Classic Customize…"])]),
            ],
            views: ["Overview", "Processes", "Logs"],
            view: 0,
            desc: "Raphael at a glance",
            pill: "step 2 · hub link",
            vp_title: "Raphael Studio",
            vp_sub: "Pick a tab or a pipeline step on the left",
            hint: "Home → Appearance: background image, dim, glass tint and refraction",
            hint_r: "Live processes on the left come from the agent every 5 s",
            metrics: [("IDLE", "2.2 GB", "her measured footprint"), ("PROCESSES", "5", "agent, overlay, voice, Godot, cat"), ("STUDIO", "Rust", "egui; closes to zero"), ("STEP", "2 / 10", "plan B: the hub link")],
            scene_title: "Scene",
            scene: vec![row("Background", "wallpaper", Some(true)), row("Glass panes", "", Some(true)), row("Hub link", "studio role", Some(true))],
            selected: 0,
            prop_head: "BACKGROUND",
            props: vec![
                Prop::Text(s("Image"), s("Windows wallpaper")),
                Prop::Note(s("The wallpaper stays sharp; each glass pane blurs and bends what's behind it. Appearance sets the image, dim, tint and refraction.")),
                Prop::Button(s("Appearance…")),
            ],
            status: "Raphael Studio · step 1 shell",
        },
        Tab::Character => Page {
            ribbon: vec![
                group("Body", vec![big("2D art", Box, false, 60.0), big("3D body", Dot, true, 60.0)]),
                group("Outfit", vec![smalls(&["Wear outfit…", "Add VRM model…", "Add sprite pack…"])]),
                group("Form", vec![big("Chibi", Box, true, 52.0), big("Serious", Box, false, 56.0), checks(&[("Chibi only", false), ("Auto serious", false), ("Hold sword", true)])]),
                group("Render · 3D", vec![fields(52.0, 70.0, &[("Scale", "2.0"), ("MSAA", "2"), ("Height", "100 %")])]),
                group("Preview", vec![big("Show on desktop", Play, false, 92.0), checks(&[("Eyes follow cursor", true), ("Turntable", true), ("Floor grid", true)])]),
                group("Apply", vec![big("Apply", Box, false, 56.0), big("Save", Box, false, 56.0)]),
            ],
            views: ["3D body", "2D sprite", "Wireframe"],
            view: 0,
            desc: "Her bodies, outfits and forms",
            pill: "live · applies on Apply",
            vp_title: "Live preview",
            vp_sub: "raphael / raphael.vrm · serious form",
            hint: "Drag orbit · Right-drag pan · Wheel zoom · Home frame her",
            hint_r: "Godot preview instance (plan B step 6)",
            metrics: [("OUTFITS", "3", "usable of 3 configured"), ("BODY", "3D", "Godot 4.7 renderer box"), ("RENDER", "2.0 × 2", "~580 MiB GPU on desktop"), ("CHANGES", "0", "Save writes character.toml")],
            scene_title: "Scene",
            scene: vec![row("Raphael · raphael.vrm", "3D", Some(true)), row("Chibi form", "godot", Some(true)), row("Serious form", "godot", Some(true)), row("Sword at hip", "", Some(true)), row("Floor & grid", "", Some(true))],
            selected: 0,
            prop_head: "OUTFIT",
            props: vec![
                choice("Outfit", 1, &["chibi", "raphael", "rimuru"]),
                choice("Body", 1, &["2D art", "3D model"]),
                Prop::Text(s("Chibi rig"), s("godot:overlay3d#raphael.vrm")),
                Prop::Text(s("Serious rig"), s("godot:overlay3d#raphael.vrm")),
                Prop::Link(s("Map"), s("rigs/raphael_3d.toml")),
                Prop::Section(s("SIZE & PACE")),
                Prop::Slider(s("Height"), 100.0, 50.0, 200.0, " %"),
                Prop::Slider(s("Walk pace"), 1.0, 0.5, 2.0, "×"),
                Prop::Section(s("PANEL")),
                choice("Font", 0, &["Electroharmonix", "OCR A Extended", "Consolas"]),
                Prop::Note(s("Switching plays her transform puff on the desktop; form, mood and facing stay.")),
                Prop::Button(s("Wear on desktop")),
            ],
            status: "Character · raphael (3D)",
        },
        Tab::Voice => Page {
            ribbon: vec![
                group("Engine", vec![big("F5 clone", Dot, true, 60.0), big("Kokoro", Box, false, 60.0)]),
                group("Voice", vec![smalls(&["Reference clips", "Kokoro voices", "Use config.toml's voice"])]),
                group("Tuning", vec![fields(66.0, 60.0, &[("Speed", "0.90"), ("NFE", "8"), ("Idle unload", "600 s")])]),
                group("F5 runtime", vec![fields(52.0, 110.0, &[("Engine", "onnx · TensorRT"), ("EP", "trt16ln"), ("Status", "—")])]),
                group("Test", vec![big("Say line", Play, false, 60.0), smalls(&["Stop", "Replay last", "Clear history"])]),
                group("Apply", vec![big("Apply", Box, false, 56.0), big("Save", Box, false, 56.0)]),
            ],
            views: ["Say a line", "History", "Runtime"],
            view: 0,
            desc: "Swap and test her voice",
            pill: "voice_tune → raphael-voice",
            vp_title: "Say this line",
            vp_sub: "",
            hint: "Enter says the line · Say applies a changed voice first",
            hint_r: "Times come from the agent: asked → first audio → end",
            metrics: [("ENGINE", "F5", "TensorRT worker"), ("SPEED", "0.90×", "Kokoro speaks at 1.0"), ("NFE", "8", "flow steps a sentence"), ("LAST TEST", "—", "say a line to measure")],
            scene_title: "Voices",
            scene: vec![row("F5 · reference clip", "active", None), row("Kokoro · bf_emma", "preset", None), row("Kokoro · bf_isabella", "preset", None), row("Kokoro · af_heart", "preset", None), row("Whisper STT · small.en", "ct2rs", None)],
            selected: 0,
            prop_head: "VOICE",
            props: vec![
                choice("Engine", 0, &["F5 (own voice)", "Kokoro"]),
                Prop::Slider(s("Speed"), 0.9, 0.5, 1.5, "×"),
                Prop::Slider(s("NFE"), 8.0, 4.0, 32.0, ""),
                Prop::Section(s("RUNTIME (restart voice)")),
                choice("F5 engine", 1, &["torch", "onnx · TensorRT"]),
                choice("Execution", 0, &["trt16ln", "trt16", "cuda", "cpu"]),
                Prop::Section(s("KOKORO")),
                choice("Voice", 0, &["bf_emma", "bf_isabella", "af_heart"]),
                Prop::Note(s("Apply sends voice_tune through the agent to the voice process.")),
                Prop::Button(s("Say test line")),
            ],
            status: "Voice",
        },
        Tab::Animations => Page {
            ribbon: vec![
                group("Library", vec![big("Add Mixamo FBX…", Add, false, 96.0), smalls(&["Add keyed clip…", "Open anims folder", "Rebake this take"])]),
                group("Slot", vec![smalls(&["New slot", "Duplicate slot", "Reset to keyed"])]),
                group("Take", vec![fields(44.0, 70.0, &[("Start", "0.00 s"), ("End", "0 · full"), ("Lift", "0.00 m")])]),
                group("Options", vec![checks(&[("Loop", true), ("Keep height", false), ("Vary takes", true)])]),
                group("Play", vec![big("Play", Play, false, 52.0), big("Play on desktop", Box, false, 92.0)]),
                group("Apply", vec![big("Save cfg", Box, false, 60.0)]),
            ],
            views: ["3D body", "2D sprite", "Skeleton"],
            view: 0,
            desc: "Clip slots, Mixamo takes and keyed clips",
            pill: "overlay3d/clip_sources.cfg",
            vp_title: "Talk · happy hand gesture.fbx",
            vp_sub: "take 2 of 5 · loops · a new take each loop",
            hint: "Space play/pause · , . step frame · drag the trim handles",
            hint_r: "New takes go in anims/mixamo/<group>/",
            metrics: [("SLOTS", "27", "in clip_sources.cfg"), ("TAKES", "5", "in Talk"), ("LENGTH", "2.6 s", "trimmed 0.0 – 0.0"), ("FALLBACK", "keyed", "clips.gd when files missing")],
            scene_title: "Clip slots",
            scene: ["Idle", "Talk", "AnswerPoint", "Answer", "Think", "Analyse", "Notice", "Happy", "Surprised", "Pout", "Upset", "Held"]
                .iter()
                .map(|n| row(n, "", None))
                .collect(),
            selected: 1,
            prop_head: "SLOT · TALK",
            props: vec![
                choice("Selected", 1, &["Talking-normal.fbx", "happy hand gesture.fbx", "acknowledging.fbx", "lengthy head nod.fbx", "head nod yes.fbx"]),
                Prop::Text(s("Start"), s("0.00 s")),
                Prop::Text(s("End"), s("0 (to the end)")),
                Prop::Check(s("Loop"), true),
                Prop::Check(s("Keep height"), false),
                Prop::Check(s("Vary"), true),
                Prop::Slider(s("Lift"), 0.0, -0.5, 0.5, " m"),
                Prop::Note(s("Saving rewrites only this slot in your copy of clip_sources.cfg (AppData), so a redeploy keeps it.")),
                Prop::Button(s("Save slot")),
            ],
            status: "Animations",
        },
        Tab::Wheel => Page {
            ribbon: vec![
                group("Slot", vec![big("Assign", Dot, true, 60.0), big("Clear", Box, false, 56.0), smalls(&["Move left", "Move right", "Reset all 8"])]),
                group("Selected slot", vec![fields(44.0, 96.0, &[("Slot", "3 of 8"), ("Label", "Think"), ("Hold", "6 s")])]),
                group("Icon", vec![smalls(&["Render from 3D body", "Use 2D pose frame", "Pick image…"])]),
                group("2D fallback", vec![fields(44.0, 110.0, &[("Pose", "think"), ("Mood", "thinking")])]),
                group("Test", vec![big("Open wheel on desktop", Play, false, 120.0)]),
                group("Apply", vec![big("Apply", Box, false, 56.0), big("Save", Box, false, 56.0)]),
            ],
            views: ["Wheel", "Preview pose", "2D fallback"],
            view: 0,
            desc: "8 fixed slots · pick a library item, then a slot",
            pill: "character.toml [wheel]",
            vp_title: "Animation wheel",
            vp_sub: "Right-click on her opens it · clockwise from the top",
            hint: "Click a segment to select it",
            hint_r: "Icons: silhouettes rendered from her 3D body",
            metrics: [("SLOTS", "8 / 8", "fixed ring"), ("3D TAKES", "0", "Mixamo, baked once"), ("2D FALLBACKS", "8", "sprite poses"), ("CHANGED", "0", "Apply to try it")],
            scene_title: "Animation library",
            scene: ["Wave", "Cheer", "Think", "Look around", "Stretch", "Dance", "Sit", "Sleep", "Happy · clip", "Surprised · clip"]
                .iter()
                .map(|n| row(n, if n.contains("clip") { "clip slot" } else { "pose" }, None))
                .collect(),
            selected: 2,
            prop_head: "SLOT 3",
            props: vec![
                Prop::Text(s("Label"), s("Think")),
                choice("Plays", 2, &["wave · pose", "cheer · pose", "think · pose", "look_around · pose", "stretch · pose", "dance · pose", "sit · pose", "sleep · pose"]),
                Prop::Slider(s("Hold"), 6.0, 1.0, 30.0, " s"),
                Prop::Section(s("2D BODY")),
                choice("Fallback", 2, &["wave", "cheer", "think", "look_around", "stretch", "dance", "sit", "sleep"]),
                Prop::Note(s("A 3D-only take still needs a 2D pose here so the slot works with the sprite body. Always 8 slots.")),
                Prop::Button(s("Apply wheel")),
            ],
            status: "Pose wheel · slot 3 selected",
        },
        Tab::Agent => Page {
            ribbon: vec![
                group("Model", vec![fields(50.0, 130.0, &[("Chat", "qwen3.5-text:4b"), ("Vision", "qwen3.5:4b"), ("Embed", "nomic-embed-text")]), smalls(&["Refresh from Ollama"])]),
                group("Sampling", vec![fields(76.0, 60.0, &[("Temperature", "0.4"), ("Context", "8192"), ("Keep alive", "120s")])]),
                group("Tools", vec![checks(&[("Per-turn selection", true), ("Quick replies", true), ("Embed on GPU", false)])]),
                group("Selection", vec![fields(56.0, 50.0, &[("Families", "3"), ("Margin", "0.03"), ("Min sim", "0.35")])]),
                group("Test", vec![big("Send test turn", Play, false, 84.0)]),
                group("Apply", vec![big("Apply", Box, false, 56.0), big("Restart agent", Box, false, 76.0)]),
            ],
            views: ["Test chat", "Tool trace", "Timings"],
            view: 0,
            desc: "Her model, sampling and tools",
            pill: "%APPDATA%\\ChibiAgent\\config.toml",
            vp_title: "Test turn",
            vp_sub: "A real turn, as typing in her panel: tools still confirm on her HUD, and it goes into her history",
            hint: "Enter sends · confirmations show on her HUD",
            hint_r: "Live: temperature, keep-alive, tools · model: next turn",
            metrics: [("MODEL", "4B", "qwen3.5-text · Ollama"), ("TEMPERATURE", "0.4", "steadier tool choice"), ("KEEP ALIVE", "120 s", "then unloaded"), ("TOOLS SENT", "3", "families a turn (of 14)")],
            scene_title: "Tool families",
            scene: ["windows", "files", "mail", "calendar", "memory", "reminders", "media", "web", "lookup", "system", "screen", "clipboard", "shell", "recycle"]
                .iter()
                .map(|n| row(n, "", Some(*n != "shell")))
                .collect(),
            selected: 6,
            prop_head: "MODEL",
            props: vec![
                choice("Chat model", 0, &["qwen3.5-text:4b", "qwen3.5:4b"]),
                Prop::Slider(s("Temperature"), 0.4, 0.0, 1.5, ""),
                choice("num_ctx", 1, &["4096", "8192", "16384"]),
                choice("Keep alive", 1, &["30s", "120s", "10m", "forever"]),
                Prop::Section(s("TOOL SELECTION")),
                Prop::Slider(s("Families"), 3.0, 1.0, 8.0, ""),
                Prop::Slider(s("Margin"), 0.03, 0.0, 0.2, ""),
                Prop::Slider(s("Min sim"), 0.35, 0.0, 1.0, ""),
                Prop::Check(s("Quick replies"), true),
                Prop::Note(s("Writes overrides to your config.toml; the shipped defaults stay.")),
                Prop::Button(s("Apply to agent")),
            ],
            status: "Agent · qwen3.5-text:4b",
        },
    }
}
