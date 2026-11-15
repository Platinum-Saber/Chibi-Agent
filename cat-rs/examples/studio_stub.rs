//! A stand-in for raphael-studio.exe until plan B builds it: one instance (mutex Local\RaphaelStudio)
//! with a small window of class "RaphaelStudio", so the cat's double-click can be tested.
//! `cargo build --example studio_stub`, then `raphael-cat --studio-exe <stub> [--open-studio]`.
#![windows_subsystem = "windows"]
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(h, m, w, l)
}

fn main() {
    unsafe {
        let _m = CreateMutexW(null_mut(), 0, wide("Local\\RaphaelStudio").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let inst = GetModuleHandleW(null_mut());
        let class = wide("RaphaelStudio");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = inst;
        wc.lpszClassName = class.as_ptr();
        wc.hbrBackground = 6 as _; // COLOR_WINDOW + 1
        RegisterClassW(&wc);
        let h = CreateWindowExW(0, class.as_ptr(), wide("Raphael Studio (stub)").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            200, 200, 480, 300, null_mut(), null_mut(), inst, null_mut());
        if h.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}
