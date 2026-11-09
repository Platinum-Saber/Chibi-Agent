//! tools/clipboard.py: read and write the clipboard (text only).

use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use super::{data, fail, ok, Outcome};

const CF_UNICODETEXT: u32 = 13;

/// OpenClipboard, retried briefly: another app may hold it for a moment.
fn open() -> bool {
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

pub fn read_text() -> Option<String> {
    if !open() {
        return None;
    }
    let mut text = String::new();
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
            let h = GetClipboardData(CF_UNICODETEXT);
            let p = if h.is_null() { std::ptr::null_mut() } else { GlobalLock(h) as *const u16 };
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                text = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
    }
    Some(text)
}

pub fn get_clipboard() -> Outcome {
    match read_text() {
        None => fail("error: the clipboard is busy (OpenClipboard failed)."),
        Some(t) if t.is_empty() => data("The clipboard has no text."),
        Some(t) => data(t),
    }
}

pub fn set_clipboard(text: &str) -> Outcome {
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    if !open() {
        return fail("error: the clipboard is busy (OpenClipboard failed).");
    }
    let done = unsafe {
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        let mut done = false;
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(h);
                done = !SetClipboardData(CF_UNICODETEXT, h as HANDLE).is_null();
            }
            if !done {
                GlobalFree(h); // on success the clipboard owns it
            }
        }
        CloseClipboard();
        done
    };
    if done { ok("Copied to the clipboard.") } else { fail("error: SetClipboardData failed.") }
}
