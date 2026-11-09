//! tools/recycle_bin.py: the Recycle Bin through Windows' Shell (namespace 10): see what's in it,
//! open it, restore an item. Emptying it deletes files for good, which v1 doesn't do: she opens
//! the bin and Saber empties it himself.

use windows::core::{IUnknown, VARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{FolderItem, IShellDispatch, Shell};

use super::files::{human, shell_open};
use super::{data, fail, ok, Outcome};

const BIN: i32 = 10; // ShellSpecialFolderConstants.ssfBITBUCKET
// Details columns of a Recycle Bin item (Windows 10/11): original location, date deleted, size
const COL_FROM: i32 = 1;
const COL_DELETED: i32 = 2;
const COL_SIZE: i32 = 3;

struct Row {
    name: String,
    from: String,
    deleted: String,
    size: String,
    bytes: u64,
    item: FolderItem,
}

/// Explorer wraps dates in invisible left-to-right marks; drop them.
fn clean(s: &str) -> String {
    s.replace(['\u{200e}', '\u{200f}'], "")
}

/// The item as a VT_DISPATCH VARIANT, as GetDetailsOf wants it.
fn as_variant(item: &FolderItem) -> VARIANT {
    unsafe {
        let unk: IUnknown = std::mem::transmute(item.clone()); // a FolderItem pointer is an IDispatch (an IUnknown)
        let mut v = VARIANT::from(unk);
        *(&mut v as *mut VARIANT as *mut u16) = 9; // vt: VT_UNKNOWN -> VT_DISPATCH, same pointer
        v
    }
}

fn items(shell: &IShellDispatch) -> windows::core::Result<Vec<Row>> {
    unsafe {
        let ns = shell.NameSpace(&VARIANT::from(BIN))?;
        let all = ns.Items()?;
        let mut out = Vec::new();
        for i in 0..all.Count()? {
            let it = all.Item(&VARIANT::from(i))?;
            let v = as_variant(&it);
            let col = |c: i32| ns.GetDetailsOf(&v, c).map(|b| clean(&b.to_string())).unwrap_or_default();
            out.push(Row {
                name: it.Name().map(|b| b.to_string()).unwrap_or_default(),
                from: col(COL_FROM),
                deleted: col(COL_DELETED),
                size: col(COL_SIZE),
                bytes: it.Size().map(|s| s as u32 as u64).unwrap_or(0),
                item: it,
            });
        }
        Ok(out)
    }
}

/// Run `f` with the Shell on its own single-threaded apartment, as Explorer's objects expect.
fn with_shell<T: Send + 'static>(f: impl FnOnce(&IShellDispatch) -> windows::core::Result<T> + Send + 'static) -> windows::core::Result<T> {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let res = CoCreateInstance::<_, IShellDispatch>(&Shell, None, CLSCTX_INPROC_SERVER).and_then(|s| f(&s));
        CoUninitialize();
        res
    }).join().unwrap_or_else(|_| Err(windows::core::Error::from_win32()))
}

fn listing(rows: &[Row]) -> Outcome {
    if rows.is_empty() {
        return ok("The Recycle Bin is empty.");
    }
    let total: u64 = rows.iter().map(|r| r.bytes).sum();
    let lines: Vec<String> = rows.iter().take(40).map(|r| format!("{}  {}  from {}  deleted {}", r.name, r.size, r.from, r.deleted)).collect();
    let more = if rows.len() > 40 { format!("\n... and {} more", rows.len() - 40) } else { String::new() };
    data(format!("{} items, {} in all:\n{}{more}\n(I can open the bin or restore an item; emptying it is for Saber.)",
                 rows.len(), human(total as f64), lines.join("\n")))
}

pub fn recycle_bin() -> Outcome {
    match with_shell(|s| Ok(listing(&items(s)?))) {
        Ok(o) => o,
        Err(e) => fail(format!("I couldn't read the Recycle Bin: {e}")),
    }
}

fn restore(shell: &IShellDispatch, name: &str) -> windows::core::Result<Outcome> {
    let rows = items(shell)?;
    let q = name.to_lowercase();
    let exact: Vec<&Row> = rows.iter().filter(|r| r.name.to_lowercase() == q).collect();
    let matches = if exact.is_empty() { rows.iter().filter(|r| r.name.to_lowercase().contains(&q)).collect() } else { exact };
    match matches.as_slice() {
        [] => Ok(ok(format!("Nothing called '{name}' is in the Recycle Bin."))),
        [r] => unsafe {
            let verbs = r.item.Verbs()?;
            for i in 0..verbs.Count()? {
                let verb = verbs.Item(&VARIANT::from(i))?;
                // its text is localised; English "R&estore"
                if verb.Name()?.to_string().replace('&', "").to_lowercase().contains("restore") {
                    verb.DoIt()?;
                    return Ok(ok(format!("Restored {} to {}.", r.name, r.from)));
                }
            }
            Ok(fail(format!("Windows offered no Restore for {}.", r.name)))
        },
        many => Ok(ok(format!("Several items match: {}. Which one?",
                              many.iter().take(8).map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

pub fn recycle_bin_action(action: &str, name: &str) -> Outcome {
    match action.to_lowercase().as_str() {
        "open" => {
            shell_open("shell:RecycleBinFolder");
            ok("Opened the Recycle Bin. Saber can empty it from there.")
        }
        "restore" if name.is_empty() => ok("Which item? Give its name from the Recycle Bin list."),
        "restore" => {
            let name = name.to_string();
            with_shell(move |s| restore(s, &name)).unwrap_or_else(|e| fail(format!("OSError: {e}")))
        }
        _ => ok("Use action 'open' or 'restore'. Emptying the bin is for Saber to do."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_bin() {
        let o = recycle_bin();
        assert!(!o.failed, "{}", o.text);
        assert!(o.text == "The Recycle Bin is empty." || o.text.contains(" items, "), "{}", o.text);
        assert!(recycle_bin_action("empty", "").text.contains("for Saber"));
    }
}
