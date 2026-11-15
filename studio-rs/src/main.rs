//! raphael-studio.exe: Raphael Studio (plan B, ~/.claude/plans/raphael-studio-ui.md).
//! One instance (mutex Local\RaphaelStudio): a second start brings the open window to the front.
//! Renderer: glow (measured against wgpu in step 1). Connects to Raphael's agent as `role: "studio"` (link.rs).
#![windows_subsystem = "windows"]

mod backdrop;
mod data;
mod glass;
mod link;
mod voice;
mod agent;
mod character;
mod clipcfg;
mod anims;
mod wheel;
mod preview3d;
mod settings;
mod shell;
mod theme;

use std::ptr::null_mut;
use std::time::Instant;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Bring an already open studio to the front (its window title is "Raphael Studio").
fn focus_existing() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        let h = FindWindowW(null_mut(), wide("Raphael Studio").as_ptr());
        if !h.is_null() {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
        }
    }
}

fn main() -> eframe::Result {
    let t0 = Instant::now();
    unsafe {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let _m = CreateMutexW(null_mut(), 0, wide("Local\\RaphaelStudio").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            focus_existing();
            return Ok(());
        }
    }
    // glow (OpenGL), measured against wgpu on 2026-11-15: 126 vs 418 MB private, 43+19 vs 98+173 MB of
    // GPU memory (dedicated + shared), first frame 0.70 vs 3.1 s, idle 0 vs 0.78 % CPU; wgpu was dropped.
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    // testing / screenshots: --tab <name> opens on that tab, --appearance with the Appearance dialog open
    let start = shell::Start { tab: arg("--tab"), appearance: args.iter().any(|a| a == "--appearance"), demo_say: args.iter().any(|a| a == "--demo-say"), demo_agent: args.iter().any(|a| a == "--demo-agent"), demo_character: args.iter().any(|a| a == "--demo-character"), overlay3d: arg("--overlay3d"), yaw: arg("--yaw").and_then(|y| y.parse().ok()), view: arg("--view").and_then(|v| v.parse().ok()), demo_anims: args.iter().any(|a| a == "--demo-anims"), demo_fbx: arg("--demo-fbx"), demo_wheel: args.iter().any(|a| a == "--demo-wheel") };
    shell::log("start: renderer glow");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Raphael Studio")
            .with_inner_size([1600.0, 1000.0])
            .with_min_inner_size([1100.0, 700.0]),
        renderer: eframe::Renderer::Glow,
        // frames are paced with DwmFlush (shell.rs), not GL vsync, unless --gl-vsync (for comparison)
        vsync: args.iter().any(|a| a == "--gl-vsync"),
        ..Default::default()
    };
    eframe::run_native("Raphael Studio", options, Box::new(move |cc| Ok(Box::new(shell::App::new(cc, t0, "glow", start)))))
}
