//! tools/media.py: media keys and volume. Side effects, but harmless and frequent: no confirmation.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::keybd_event;

use super::{fail, ok, Outcome};

fn tap(vk: u8) {
    unsafe {
        keybd_event(vk, 0, 0, 0);
        keybd_event(vk, 0, 2, 0);
    }
}

pub fn media(action: &str) -> Outcome {
    let a = action.to_lowercase();
    let a = a.trim();
    let a = if a.starts_with("prev") || a == "back" { "previous" } else if a == "skip" || a == "next" { "next" } else { a };
    let vk = match a {
        "play" | "pause" | "toggle" => 0xB3,
        "next" => 0xB0,
        "previous" => 0xB1,
        "stop" => 0xB2,
        _ => return ok(format!("Unknown media action '{action}'.")),
    };
    tap(vk);
    ok(format!("Sent {a}."))
}

/// The default speakers' endpoint volume (pycaw's AudioUtilities.GetSpeakers().EndpointVolume).
fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // S_FALSE when this thread already is
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        en.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)
    }
}

pub fn set_volume(level: &str) -> Outcome {
    let ev = match endpoint() {
        Ok(e) => e,
        Err(e) => return fail(format!("OSError: {e}")),
    };
    let lv = level.to_lowercase();
    let lv = lv.trim().trim_end_matches('%');
    let res = unsafe {
        if lv == "mute" || lv == "unmute" {
            return match ev.SetMute(lv == "mute", std::ptr::null()) {
                Ok(()) => ok(if lv == "mute" { "Muted." } else { "Unmuted." }),
                Err(e) => fail(format!("OSError: {e}")),
            };
        }
        let new = if lv == "up" || lv == "down" {
            match ev.GetMasterVolumeLevelScalar() {
                Ok(cur) => (cur as f64 + if lv == "up" { 0.1 } else { -0.1 }).clamp(0.0, 1.0),
                Err(e) => return fail(format!("OSError: {e}")),
            }
        } else {
            match lv.trim().parse::<f64>() {
                Ok(v) if !v.is_nan() => v.clamp(0.0, 100.0) / 100.0,
                _ => return ok(format!("'{level}' is not a volume level.")),
            }
        };
        ev.SetMasterVolumeLevelScalar(new as f32, std::ptr::null()).map(|_| new)
    };
    match res {
        Ok(new) => ok(format!("Volume {}%.", (new * 100.0).round())),
        Err(e) => fail(format!("OSError: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_actions_and_bad_levels() {
        assert_eq!(media("dance").text, "Unknown media action 'dance'.");
        assert_eq!(set_volume("loud").text, "'loud' is not a volume level.");
        // reading the volume works (no change made)
        assert!(unsafe { endpoint().unwrap().GetMasterVolumeLevelScalar() }.is_ok());
    }
}
