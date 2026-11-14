//! Text to IPA as kokoro-onnx 0.6.1 gets it: phonemizer 3.4's espeak backend with
//! preserve_punctuation=True, with_stress=True, the default separator (word " ", phone ""), strip=False,
//! language_switch keep-flags, words_mismatch ignore. The punctuation split/restore below is
//! phonemizer.punctuation.Punctuation; espeak itself runs through espeak-ng's C API (the same DLL).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use fancy_regex::Regex;

type Init = unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int;
type SetVoice = unsafe extern "C" fn(*const c_char) -> c_int;
type TextToPhonemes = unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char;

/// espeak-ng holds process-global state: one instance, used under a lock.
pub struct Espeak {
    _lib: libloading::Library,
    ttp: TextToPhonemes,
}

static ESPEAK: Mutex<Option<Espeak>> = Mutex::new(None);

impl Espeak {
    /// Load espeak-ng.dll, initialise it on `data` (espeak-ng-data) and select the en-us voice.
    pub fn init(dll: &Path, data: &Path) -> anyhow::Result<()> {
        let mut g = ESPEAK.lock().unwrap();
        if g.is_some() {
            return Ok(());
        }
        unsafe {
            let lib = libloading::Library::new(dll)?;
            let init: Init = *lib.get(b"espeak_Initialize\0")?;
            let set: SetVoice = *lib.get(b"espeak_SetVoiceByName\0")?;
            let ttp: TextToPhonemes = *lib.get(b"espeak_TextToPhonemes\0")?;
            let d = CString::new(data.to_string_lossy().as_bytes())?;
            if init(2, 0, d.as_ptr(), 0) <= 0 {
                anyhow::bail!("espeak_Initialize failed ({})", data.display());
            }
            // phonemizer maps "en-us" to that voice's identifier, gmw/en-US in espeak-ng 1.5x
            let ok = ["gmw/en-US", "en-us"].iter().any(|v| set(CString::new(*v).unwrap().as_ptr()) == 0);
            if !ok {
                anyhow::bail!("espeak-ng has no en-us voice");
            }
            *g = Some(Espeak { _lib: lib, ttp });
        }
        Ok(())
    }
}

/// EspeakWrapper.text_to_phonemes: UTF-8 text (mode 1), IPA with '_' between phonemes, called until
/// espeak has consumed the text; the pieces joined with spaces.
fn text_to_phonemes(e: &Espeak, text: &str) -> String {
    let c = CString::new(text.replace('\0', " ")).unwrap();
    let mut ptr = c.as_ptr() as *const c_void;
    let mode = (('_' as c_int) << 8) | 2;
    let mut out = vec![];
    while !ptr.is_null() {
        let r = unsafe { (e.ttp)(&mut ptr, 1, mode) };
        if !r.is_null() {
            let s = unsafe { CStr::from_ptr(r) }.to_string_lossy().into_owned();
            if !s.is_empty() {
                out.push(s);
            }
        }
    }
    out.join(" ")
}

static UNDERSCORES: LazyLock<Regex> = LazyLock::new(|| Regex::new("_+").unwrap());

/// EspeakBackend._postprocess_line with strip=False and no tie: every word ends in " ".
fn postprocess(line: &str) -> String {
    let line = line.trim().replace('\n', " ").replace("  ", " ");
    let line = UNDERSCORES.replace_all(&line, "_").replace("_ ", " ");
    if line.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for word in line.split(' ') {
        // the "_" each word gets, and the ones inside, become the (empty) phone separator
        out.push_str(&word.trim().replace('_', ""));
        out.push(' ');
    }
    out
}

const MARKS: &str = ";:,.!?¡¿—…\"«»“”(){}[]";

static MARKS_RE: LazyLock<Regex> = LazyLock::new(|| {
    // decimal separators only count away from digits ("3.14" stays a number)
    let others: String = MARKS.chars().filter(|c| *c != ',' && *c != '.').collect();
    let others = fancy_regex::escape(&others); // escapes the brackets and parentheses too
    Regex::new(&format!(r"(\s*(?:[{others}]|(?<![0-9])[,.]|[,.](?![0-9]))+\s*)+")).unwrap()
});

#[derive(Clone, Debug)]
struct Mark {
    index: usize,
    mark: String,
    position: char, // B(egin) I(nside) E(nd) A(ll)
}

fn preserve_line(line: &str, num: usize) -> (Vec<String>, Vec<Mark>) {
    let matches: Vec<(usize, usize, String)> = MARKS_RE.find_iter(line).filter_map(|m| m.ok())
        .map(|m| (m.start(), m.end(), m.as_str().to_string())).collect();
    if matches.is_empty() {
        return (vec![line.to_string()], vec![]);
    }
    if matches.len() == 1 && matches[0].2 == line {
        return (vec![], vec![Mark { index: num, mark: line.to_string(), position: 'A' }]);
    }
    let last = matches.len() - 1;
    let marks: Vec<Mark> = matches.iter().enumerate().map(|(i, (_, _, g))| {
        let position = if i == 0 && line.starts_with(g.as_str()) { 'B' } else if i == last && line.ends_with(g.as_str()) { 'E' } else { 'I' };
        Mark { index: num, mark: g.clone(), position }
    }).collect();
    let mut rest = line.to_string();
    let mut out = vec![];
    for m in &marks {
        // line.split(mark) -> prefix, the rest joined back with the mark (Python's semantics)
        let (prefix, suffix) = match rest.find(&m.mark) {
            Some(i) => (rest[..i].to_string(), rest[i + m.mark.len()..].to_string()),
            None => (rest.clone(), String::new()),
        };
        out.push(prefix);
        rest = suffix;
    }
    out.push(rest);
    (out, marks)
}

fn restore(mut text: Vec<String>, mut marks: Vec<Mark>) -> Vec<String> {
    let sep = " ";
    let mut out = vec![];
    let mut pos = 0;
    while !text.is_empty() || !marks.is_empty() {
        if marks.is_empty() {
            for mut line in std::mem::take(&mut text) {
                if !line.ends_with(sep) {
                    line.push_str(sep);
                }
                out.push(line);
            }
        } else if text.is_empty() {
            out.push(marks.iter().map(|m| m.mark.as_str()).collect::<String>());
            marks.clear();
        } else if marks[0].index == pos {
            let m = marks.remove(0);
            let mark = m.mark.clone();
            if text[0].ends_with(sep) {
                let l = text[0].len() - sep.len();
                text[0].truncate(l);
            }
            match m.position {
                'B' => text[0] = format!("{mark}{}", text[0]),
                'E' => {
                    let t = text.remove(0);
                    out.push(format!("{t}{mark}{}", if mark.ends_with(sep) { "" } else { sep }));
                    pos += 1;
                }
                'A' => {
                    out.push(format!("{mark}{}", if mark.ends_with(sep) { "" } else { sep }));
                    pos += 1;
                }
                _ if text.len() == 1 => text[0].push_str(&mark),
                _ => {
                    let first = text.remove(0);
                    text[0] = format!("{first}{mark}{}", text[0]);
                }
            }
        } else {
            out.push(text.remove(0));
            pos += 1;
        }
    }
    out
}

/// phonemizer.phonemize(text, "en-us", preserve_punctuation=True, with_stress=True) for one string.
pub fn phonemize(text: &str) -> anyhow::Result<String> {
    let g = ESPEAK.lock().unwrap();
    let e = g.as_ref().ok_or_else(|| anyhow::anyhow!("espeak-ng not initialised"))?;
    // str2list / _phonemize: lines split on os.linesep, stripped of it, empty ones dropped
    let lines: Vec<String> = text.trim_matches(|c| c == '\r' || c == '\n').split("\r\n")
        .map(|l| l.trim_matches(|c| c == '\r' || c == '\n').to_string()).filter(|l| !l.trim().is_empty()).collect();
    let (mut chunks, mut marks) = (vec![], vec![]);
    for (num, line) in lines.iter().enumerate() {
        let (c, m) = preserve_line(line, num);
        chunks.extend(c);
        marks.extend(m);
    }
    let chunks: Vec<String> = chunks.into_iter().filter(|c| !c.is_empty()).collect();
    let phon: Vec<String> = chunks.iter().map(|c| postprocess(&text_to_phonemes(e, c))).collect();
    Ok(restore(phon, marks).join("\r\n"))
}
