//! raphael-cat.exe: the desktop cat's window (plan A, ~/.claude/plans/raphael-desktop-cat.md).
//! A Win32 layered window drawn with UpdateLayeredWindow from a 32-bit DIB: no GPU context.
//! Per-pixel alpha makes the transparent pixels click-through by themselves.
#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::io::Write;
use std::ptr::null_mut;

use cat::palette::{Coat, Palette};
use cat::sheet::Sheet;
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
    pal: Palette,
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
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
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

    /// The 1 Hz tick: is the cursor near her?
    fn world(&mut self) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        let half = render::side(self.scale) as i32 / 2;
        let (cx, cy) = (self.pos.0 + half, self.pos.1 + half);
        let r = NEAR_DIP * self.dpi as i32 / 96;
        if (p.x - cx).pow(2) + (p.y - cy).pow(2) <= r * r {
            let now = self.now();
            self.brain.near(now);
        }
        self.step();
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
        let frame = self.sheet.rows.get(row).and_then(|r| r.get(i)).or_else(|| self.sheet.rows[0].first()).copied().unwrap_or([0; 256]);
        self.presents += 1;
        self.pixels.resize(side * side, 0);
        render::draw(&frame, &self.pal, self.scale, &mut self.pixels);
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

    fn menu(&mut self) {
        unsafe {
            let m = CreatePopupMenu();
            AppendMenuW(m, MF_STRING, MENU_STUDIO, wide("Open Raphael Studio").as_ptr());
            AppendMenuW(m, MF_STRING | if self.at_home { MF_GRAYED } else { 0 }, MENU_HOME, wide("Go home").as_ptr());
            AppendMenuW(m, MF_SEPARATOR, 0, null_mut());
            AppendMenuW(m, MF_STRING, MENU_HIDE, wide("Hide cat (until Raphael restarts)").as_ptr());
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            SetForegroundWindow(self.hwnd); // or the menu won't close when clicking elsewhere
            let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, p.x, p.y, 0, self.hwnd, null_mut());
            DestroyMenu(m);
            match cmd as usize {
                MENU_STUDIO => open_studio(),
                MENU_HOME => self.place(true),
                MENU_HIDE => {
                    log("hidden from its menu: exiting (code 0)");
                    PostQuitMessage(0);
                }
                _ => {}
            }
        }
    }
}

/// Double-click / menu: Raphael Studio (plan B). Wired in step 6.
fn open_studio() {
    log("open studio: not built yet");
}

fn lparam_pt(l: LPARAM) -> (i32, i32) {
    ((l & 0xffff) as i16 as i32, ((l >> 16) & 0xffff) as i16 as i32)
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
            with_app(|a| a.menu());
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
                _ => None,
            };
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => {
            let _ = lparam_pt(l);
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // one cat at a time
        let _mutex = CreateMutexW(null_mut(), 0, wide("Local\\RaphaelCat").as_ptr());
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
        let sheet = Sheet::load();
        let debug = std::env::args().any(|a| a == "--debug");
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd, sheet, pal: Coat::White.palette(), anim: (0, 0), dpi: 96, scale: 4, pos: (0, 0),
                at_home: true, drag: None, dragged: false, pixels: Vec::new(),
                brain: Brain::new(0, seed), t0, debug, presents: 0, report_at: 10_000,
            })
        });
        with_app(|a| a.place(true));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_WORLD, WORLD_MS, None);
        with_app(|a| a.step());
        with_app(|a| log(&format!("up in {} ms: {}x at {} dpi, at {:?}", t0.elapsed().as_millis(), a.scale, a.dpi, a.pos)));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
