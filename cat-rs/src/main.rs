//! raphael-cat.exe: the desktop cat's window (plan A, ~/.claude/plans/raphael-desktop-cat.md).
//! A Win32 layered window drawn with UpdateLayeredWindow from a 32-bit DIB: no GPU context.
//! Per-pixel alpha makes the transparent pixels click-through by themselves.
#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::io::Write;
use std::ptr::null_mut;

use cat::coat::{self, Look, Picker};
use cat::sheet::{Sheet, SIZE};
use cat::anim::Brain;
use cat::{place, render};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const MENU_STUDIO: usize = 1;
const MENU_HOME: usize = 2;
const MENU_HIDE: usize = 3;
const DRAG_PX: i32 = 3; // a press that moves less than this is a click, not a drag
const SPI_SETWORKAREA: u32 = 0x002F;
const TIMER_ANIM: usize = 1; // one-shot, set to the brain's next deadline
const TIMER_WORLD: usize = 2; // 1 Hz: cursor nearby (and, later, the background sample)
const WORLD_MS: u32 = 1_000;
const NEAR_DIP: i32 = 150; // a cursor this close (96-dpi px from her centre) keeps her awake
const TIMER_FADE: usize = 3;
const TIMER_WORLD_SOON: usize = 4; // one-shot: a desktop event asked for an early sample
const FADE_MS: u64 = 250; // cross-fade between coats
const FADE_STEP_MS: u32 = 42; // ~6 frames
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11; // Win10 2004+: screen captures see behind her
// A screen BitBlt costs ~22 ms of wall time (waiting on DWM) and a few ms of CPU, so she samples when
// the desktop changes (foreground, move/size, minimise/restore: a WinEvent hook) and every 5 s
// regardless (wallpaper slideshows, video), not every second.
const SAMPLE_EVERY_MS: u64 = 5_000;
const SAMPLE_AFTER_EVENT_MS: u64 = 300; // debounce
const SAMPLE_CONFIRM_MS: u64 = 500; // a coat change is pending: look again soon
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// --- log: %LOCALAPPDATA%\ChibiAgent\logs\cat.log ----------------------------------------------
fn log(msg: &str) {
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("ChibiAgent").join("logs")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("cat.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {msg}");
    }
}

struct App {
    hwnd: HWND,
    sheet: Sheet,
    looks: Vec<Look>,         // per coat, for scoring against the backdrop
    pinned: Option<usize>,    // --coat <name|index>: always this coat
    anim: (usize, usize), // (sheet row, frame) on screen
    dpi: u32,
    scale: usize,
    pos: (i32, i32),
    at_home: bool,
    drag: Option<(i32, i32, i32, i32)>, // cursor and window position at the press
    dragged: bool,
    pixels: Vec<u32>,
    brain: Brain,
    t0: std::time::Instant,
    debug: bool,
    presents: u32, // frames handed to the window since the last debug report
    report_at: u64,
    picker: Picker,
    fade: Option<(usize, u64)>, // the coat fading out, start
    excluded: bool,                         // WDA_EXCLUDEFROMCAPTURE took
    sample_px: Vec<u32>,
    captureblt: bool, // --captureblt: BitBlt with CAPTUREBLT (no difference measured; off)
    sample_due: u64,
    hidden: bool, // a fullscreen app covers her monitor
}

/// The lower-case exe name of a window's process ("" when it can't be read).
fn exe_of(h: HWND) -> String {
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let ph = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if ph.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 260];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(ph);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit('\\').next().unwrap_or("").to_lowercase()
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the app state. Windows can call back into the window procedure while `f` runs (a modal
/// loop such as the menu's dispatches timers and WinEvents); such a nested call is skipped (None)
/// rather than borrowing twice, which panicked and aborted the cat (2026-11-15, first live run).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

/// The primary monitor's work area and DPI.
fn primary() -> ((i32, i32, i32, i32), u32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let w = mi.rcWork;
        ((w.left, w.top, w.right, w.bottom), dx)
    }
}

impl App {
    fn now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    /// Ask the brain what to show, draw it if it changed, and sleep until its next deadline.
    fn step(&mut self) {
        let now = self.now();
        let (frame, next) = self.brain.update(now);
        if frame != self.anim {
            self.anim = frame;
            self.present();
        }
        let wait = (next.saturating_sub(now)).clamp(10, 0x7fff_ffff) as u32;
        unsafe { SetTimer(self.hwnd, TIMER_ANIM, wait, None) };
        if self.debug && now >= self.report_at {
            log(&format!("debug: {} frames in the last 10 s, asleep={}", self.presents, self.brain.asleep()));
            self.presents = 0;
            self.report_at = now + 10_000;
        }
    }

    /// Is a fullscreen app in front, on her monitor? (Not the desktop or the taskbar.)
    fn fullscreen_in_front(&self) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() || fg == self.hwnd {
                return false;
            }
            // the same rule as the overlay's env.fullscreen_app: shell windows and the screen snip don't count
            if matches!(class_of(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow") {
                return false;
            }
            if matches!(exe_of(fg).as_str(), "snippingtool.exe" | "screenclippinghost.exe" | "screensketch.exe") {
                return false;
            }
            let (mf, mc) = (MonitorFromWindow(fg, MONITOR_DEFAULTTONULL), MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY));
            if mf.is_null() || mf != mc {
                return false;
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(fg, &mut r);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mc, &mut mi);
            let m = mi.rcMonitor;
            place::covers((r.left, r.top, r.right, r.bottom), (m.left, m.top, m.right, m.bottom))
        }
    }

    /// Hide while a fullscreen app is in front; back (and on top) when it isn't. True while hidden.
    fn fullscreen_check(&mut self) -> bool {
        let fs = self.fullscreen_in_front();
        unsafe {
            if self.debug && (fs || self.hidden) {
                let fg = GetForegroundWindow();
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(fg, &mut r);
                log(&format!("debug: foreground {} {:?} ({},{})-({},{}) fullscreen={fs}", class_of(fg), fg, r.left, r.top, r.right, r.bottom));
            }
            if fs && !self.hidden {
                self.hidden = true;
                ShowWindow(self.hwnd, SW_HIDE);
                KillTimer(self.hwnd, TIMER_ANIM);
                log("hidden: a fullscreen app is in front");
            } else if !fs && self.hidden {
                self.hidden = false;
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.sample_due = 0;
                log("back: no fullscreen app in front");
            }
            if !self.hidden && self.drag.is_none() {
                // the taskbar and other topmost windows can end up over her
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
        self.hidden
    }

    /// The 1 Hz tick: fullscreen, the cursor near her, the backdrop.
    fn world(&mut self) {
        if self.fullscreen_check() {
            return;
        }
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        let half = render::side(self.scale) as i32 / 2;
        let (cx, cy) = (self.pos.0 + half, self.pos.1 + half);
        let r = NEAR_DIP * self.dpi as i32 / 96;
        if (p.x - cx).pow(2) + (p.y - cy).pow(2) <= r * r {
            let now = self.now();
            self.brain.near(now);
        }
        let now = self.now();
        if self.drag.is_none() && now >= self.sample_due {
            let t = std::time::Instant::now();
            self.sample_due = now + SAMPLE_EVERY_MS;
            if let Some(bg) = self.sample() {
                let took = t.elapsed().as_micros();
                let scores: Vec<f32> = self.looks.iter().map(|l| l.score(&bg)).collect();
                let before = self.picker.coat;
                let changed = if self.pinned.is_some() { None } else { self.picker.offer(&scores) };
                if changed.is_none() && self.pinned.is_none() && self.picker.unhappy(&scores) {
                    self.sample_due = now + SAMPLE_CONFIRM_MS;
                    unsafe { SetTimer(self.hwnd, TIMER_WORLD_SOON, SAMPLE_CONFIRM_MS as u32, None) };
                }
                if self.debug {
                    let best = (0..scores.len()).max_by(|&a, &b| scores[a].total_cmp(&scores[b])).unwrap_or(0);
                    log(&format!("debug: sample lum {:.3} hue {:.0} sat {:.2}: {} {:.2}, best {} {:.2} ({} us)",
                        bg.lum, bg.hue, bg.sat, Sheet::name(self.picker.coat), scores[self.picker.coat], Sheet::name(best), scores[best], took));
                }
                if let Some(c) = changed {
                    log(&format!("coat: {} (was {}; backdrop lum {:.3}, hue {:.0}, sat {:.2})", Sheet::name(c), Sheet::name(before), bg.lum, bg.hue, bg.sat));
                    self.fade = Some((before, self.now()));
                    unsafe { SetTimer(self.hwnd, TIMER_FADE, FADE_STEP_MS, None) };
                }
            }
        }
        self.step();
    }

    /// The desktop around her: 3 widths wide, from one height above her to her feet (not the taskbar
    /// under her), clipped to her monitor. Her own window is excluded from captures when Windows allows;
    /// otherwise only the parts beside and above her count.
    fn sample(&mut self) -> Option<coat::Backdrop> {
        let side = render::side(self.scale) as i32;
        let (mut l, mut t) = (self.pos.0 - side, self.pos.1 - side);
        let (mut r, mut b) = (self.pos.0 + 2 * side, self.pos.1 + side - self.scale as i32);
        unsafe {
            let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mon, &mut mi);
            let m = mi.rcMonitor;
            l = l.max(m.left);
            t = t.max(m.top);
            r = r.min(m.right);
            b = b.min(m.bottom);
            let (w, h) = (r - l, b - t);
            if w <= 0 || h <= 0 {
                return None;
            }
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let mut ok = false;
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(mem, bmp);
                let rop = if self.captureblt { SRCCOPY | CAPTUREBLT } else { SRCCOPY };
                ok = BitBlt(mem, 0, 0, w, h, screen, l, t, rop) != 0;
                if ok {
                    let src = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
                    self.sample_px.clear();
                    if self.excluded {
                        self.sample_px.extend_from_slice(src);
                    } else {
                        // skip her own rect: the capture would contain her
                        for y in 0..h {
                            for x in 0..w {
                                let (sx, sy) = (l + x, t + y);
                                if sx >= self.pos.0 && sx < self.pos.0 + side && sy >= self.pos.1 && sy < self.pos.1 + side {
                                    continue;
                                }
                                self.sample_px.push(src[(y * w + x) as usize]);
                            }
                        }
                    }
                }
                SelectObject(mem, old);
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen);
            if !ok {
                return None;
            }
        }
        Some(coat::backdrop(&self.sample_px))
    }

    fn fade_tick(&mut self) {
        let Some((_, t0)) = self.fade else {
            unsafe { KillTimer(self.hwnd, TIMER_FADE) };
            return;
        };
        if self.now() - t0 >= FADE_MS {
            self.fade = None;
            unsafe { KillTimer(self.hwnd, TIMER_FADE) };
        }
        self.present();
    }

    /// Re-read the primary monitor; rescale, and go back home if she's there (or always, with `force`).
    fn place(&mut self, force: bool) {
        let (work, dpi) = primary();
        self.dpi = dpi;
        self.scale = place::scale_for_dpi(dpi);
        if self.at_home || force {
            self.pos = place::home(work, dpi, self.scale);
            self.at_home = true;
        }
        self.present();
    }

    /// Draw the current frame and hand it to the layered window (position, size and pixels at once).
    fn present(&mut self) {
        let side = render::side(self.scale);
        let (row, i) = self.anim;
        let get = |c: usize| -> [u32; SIZE * SIZE] {
            let coat = &self.sheet.coats[c.min(self.sheet.coats.len() - 1)];
            coat.get(row).and_then(|r| r.get(i).or(r.first())).copied().unwrap_or(coat[0][0])
        };
        let mut frame = get(self.picker.coat);
        if let Some((from, t0)) = self.fade {
            let t = (self.now() - t0) as f32 / FADE_MS as f32;
            frame = render::blend(&get(from), &frame, t);
        }
        self.presents += 1;
        self.pixels.resize(side * side, 0);
        render::draw(&frame, self.scale, &mut self.pixels);
        unsafe {
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = side as i32;
            bi.bmiHeader.biHeight = -(side as i32); // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                std::ptr::copy_nonoverlapping(self.pixels.as_ptr(), bits as *mut u32, side * side);
                let old = SelectObject(mem, bmp);
                let pt = POINT { x: self.pos.0, y: self.pos.1 };
                let sz = SIZE { cx: side as i32, cy: side as i32 };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(self.hwnd, screen, &pt, &sz, mem, &src, 0, &blend, ULW_ALPHA);
                SelectObject(mem, old);
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen);
        }
    }

}

/// Right-click menu. Runs with the app state NOT borrowed: TrackPopupMenu is a modal loop that keeps
/// dispatching the cat's timers and WinEvents, which need the state.
fn menu(hwnd: HWND) {
    let Some(at_home) = with_app(|a| a.at_home) else { return };
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, MENU_STUDIO, wide("Open Raphael Studio").as_ptr());
        AppendMenuW(m, MF_STRING | if at_home { MF_GRAYED } else { 0 }, MENU_HOME, wide("Go home").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null_mut());
        AppendMenuW(m, MF_STRING, MENU_HIDE, wide("Hide cat (until Raphael restarts)").as_ptr());
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd); // or the menu won't close when clicking elsewhere
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, p.x, p.y, 0, hwnd, null_mut());
        DestroyMenu(m);
        match cmd as usize {
            MENU_STUDIO => open_studio(),
            MENU_HOME => {
                with_app(|a| a.place(true));
            }
            MENU_HIDE => {
                log("hidden from its menu: exiting (code 0)");
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
}

/// Where raphael-studio.exe is: `--studio-exe <path>`, else beside this exe (the deployed bin\),
/// else a dev build in studio-app\src-tauri\target\release next to cat-rs.
fn studio_exe() -> Option<std::path::PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(p) = args.iter().position(|a| a == "--studio-exe").and_then(|i| args.get(i + 1)) {
        return Some(p.into());
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("raphael-studio.exe"), dir.join("../../../studio-app/src-tauri/target/release/raphael-studio.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

/// Double-click / menu: bring Raphael Studio (plan B) to the front, or start it. The studio keeps
/// itself to one instance (mutex Local\RaphaelStudio); its window is titled "Raphael Studio".
fn open_studio() {
    unsafe {
        // the studio (eframe: no custom window class) is the "Raphael Studio" window of raphael-studio.exe;
        // the class "RaphaelStudio" is the test stub's
        let mut h = FindWindowW(null_mut(), wide("Raphael Studio").as_ptr());
        if !h.is_null() && exe_of(h) != "raphael-studio.exe" {
            h = null_mut();
        }
        if h.is_null() {
            h = FindWindowW(wide("RaphaelStudio").as_ptr(), null_mut());
        }
        if !h.is_null() {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
            log("studio: already open, brought to the front");
            return;
        }
    }
    let Some(exe) = studio_exe() else {
        log("studio: raphael-studio.exe isn't installed yet");
        return;
    };
    use std::os::windows::process::CommandExt;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000; // outlive the cat if the agent restarts it
    let spawn = |flags| std::process::Command::new(&exe).creation_flags(flags).spawn();
    match spawn(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(0)) {
        Ok(c) => log(&format!("studio: started {} (pid {})", exe.display(), c.id())),
        Err(e) => log(&format!("studio: couldn't start {}: {e}", exe.display())),
    }
}

/// WinEvent hook (out of context, on this thread's message loop): the desktop changed, sample soon.
unsafe extern "system" fn on_desktop_event(_h: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, _ev: u32, _w: HWND, _obj: i32, _child: i32, _thread: u32, _t: u32) {
    with_app(|a| {
        let due = a.now() + SAMPLE_AFTER_EVENT_MS;
        if due < a.sample_due {
            a.sample_due = due;
            // the 1 Hz world tick is too coarse for this: come back at the due time
            SetTimer(a.hwnd, TIMER_WORLD_SOON, SAMPLE_AFTER_EVENT_MS as u32, None);
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            with_app(|a| {
                a.drag = Some((p.x, p.y, a.pos.0, a.pos.1));
                a.dragged = false;
                let now = a.now();
                a.brain.near(now);
                a.step();
            });
            SetCapture(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            with_app(|a| {
                if let Some((cx, cy, wx, wy)) = a.drag {
                    let (dx, dy) = (p.x - cx, p.y - cy);
                    if a.dragged || dx.abs() >= DRAG_PX || dy.abs() >= DRAG_PX {
                        a.dragged = true;
                        a.at_home = false;
                        a.pos = (wx + dx, wy + dy);
                        SetWindowPos(hwnd, null_mut(), a.pos.0, a.pos.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            with_app(|a| a.drag = None);
            ReleaseCapture();
            0
        }
        WM_LBUTTONDBLCLK => {
            open_studio();
            0
        }
        WM_RBUTTONUP => {
            menu(hwnd);
            0
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with_app(|a| a.place(false));
            0
        }
        WM_SETTINGCHANGE => {
            if w as u32 == SPI_SETWORKAREA {
                with_app(|a| a.place(false));
            }
            0
        }
        WM_TIMER => {
            match w {
                TIMER_ANIM => with_app(|a| a.step()),
                TIMER_WORLD => with_app(|a| a.world()),
                TIMER_FADE => with_app(|a| a.fade_tick()),
                TIMER_WORLD_SOON => with_app(|a| {
                    KillTimer(hwnd, TIMER_WORLD_SOON);
                    a.world()
                }),
                _ => None,
            };
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // --open-studio: run the double-click's action once and exit (testing; no cat)
        if std::env::args().any(|a| a == "--open-studio") {
            open_studio();
            return;
        }
        // one cat at a time
        // --test-instance: a second cat beside the running one (testing a build while Raphael runs)
        let lock = if std::env::args().any(|a| a == "--test-instance") { "Local\\RaphaelCatTest" } else { "Local\\RaphaelCat" };
        let _mutex = CreateMutexW(null_mut(), 0, wide(lock).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let inst = GetModuleHandleW(null_mut());
        let class = wide("RaphaelCat");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("Raphael's cat").as_ptr(),
            WS_POPUP,
            0, 0, 1, 1,
            null_mut(), null_mut(), inst, null_mut(),
        );
        if hwnd.is_null() {
            log("CreateWindowExW failed");
            return;
        }
        let t0 = std::time::Instant::now();
        let (sheet, note) = Sheet::load();
        if let Some(n) = note {
            log(&n);
        }
        let looks: Vec<Look> = sheet.coats.iter().map(|c| Look::of(&c[0][0])).collect();
        let args: Vec<String> = std::env::args().collect();
        let debug = args.iter().any(|a| a == "--debug");
        // --coat <name|index>: always this coat (testing)
        let pinned = args.iter().position(|a| a == "--coat").and_then(|i| args.get(i + 1)).and_then(|v| {
            v.parse::<usize>().ok().filter(|&i| i < sheet.coats.len())
                .or_else(|| (0..sheet.coats.len()).find(|&i| Sheet::name(i).eq_ignore_ascii_case(v)))
        });
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd, sheet, looks, pinned, anim: (0, 0), dpi: 96, scale: 3, pos: (0, 0),
                at_home: true, drag: None, dragged: false, pixels: Vec::new(),
                brain: Brain::new(0, seed), t0, debug, presents: 0, report_at: 10_000,
                picker: Picker::new(pinned.unwrap_or(0), seed.rotate_left(17)), fade: None, excluded: false, sample_px: Vec::new(),
                captureblt: std::env::args().any(|a| a == "--captureblt"), sample_due: SAMPLE_EVERY_MS, hidden: false,
            })
        });
        let excluded = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
        if !excluded {
            log("SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) failed: sampling around her, not behind her");
        }
        with_app(|a| a.excluded = excluded);
        with_app(|a| a.place(true));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_WORLD, WORLD_MS, None);
        use windows_sys::Win32::UI::Accessibility::SetWinEventHook;
        const WINEVENT_OUTOFCONTEXT: u32 = 0;
        const WINEVENT_SKIPOWNPROCESS: u32 = 2;
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, null_mut(), Some(on_desktop_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if hook.is_null() {
            log("SetWinEventHook failed: sampling every 5 s only");
        }
        with_app(|a| {
            // start in the right coat, without a fade
            if a.pinned.is_none() {
                if let Some(bg) = a.sample() {
                    let scores: Vec<f32> = a.looks.iter().map(|l| l.score(&bg)).collect();
                    let c = a.picker.choose(&scores);
                    a.picker.coat = c;
                    log(&format!("coat: {} (start; backdrop lum {:.3}, hue {:.0}, sat {:.2})", Sheet::name(c), bg.lum, bg.hue, bg.sat));
                }
            }
            a.present();
            a.step()
        });
        with_app(|a| log(&format!("up in {} ms: {}x at {} dpi, at {:?}", t0.elapsed().as_millis(), a.scale, a.dpi, a.pos)));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
