//! Text for F5: `calm` and `speakable` (voice/chibi_voice/tts.py, same rules in the same order) and
//! F5's character tokenizer (f5_tts.model.utils convert_char_to_pinyin + list_str_to_idx, for the
//! non-Chinese text she speaks). Checked against Python's output in fixtures/texts.json.

use std::collections::HashMap;
use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// Python's re.sub with a function: fancy-regex's replace_all, plus the haystack for lookbacks.
fn sub(r: &Regex, s: &str, f: impl Fn(&Captures, &str) -> String) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut last = 0;
    for c in r.captures_iter(s) {
        let c = c.expect("regex backtrack limit");
        let m = c.get(0).unwrap();
        out.push_str(&s[last..m.start()]);
        out.push_str(&f(&c, s));
        last = m.end();
    }
    out.push_str(&s[last..]);
    out
}

fn g<'a>(c: &'a Captures, i: usize) -> &'a str {
    c.get(i).map(|m| m.as_str()).unwrap_or("")
}

// --- calm ------------------------------------------------------------------------------------------

static CALM: LazyLock<[Regex; 3]> = LazyLock::new(|| [re(r"[!?]*!+[!?]*"), re(r"\.{2,}|…"), re(r"\s+")]);

/// Exclamations become full stops (F5 reads '!' as excitement), runs of dots one dot, spaces one space.
pub fn calm(text: &str) -> String {
    let s = sub(&CALM[0], text, |c, _| if g(c, 0).contains('?') { "?".into() } else { ".".into() });
    let s = sub(&CALM[1], &s, |_, _| ".".into());
    let s = sub(&CALM[2], &s, |_, _| " ".into());
    s.trim().to_string()
}

// --- numbers in words --------------------------------------------------------------------------------

const ONES: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
const TENS: [&str; 10] = ["_", "_", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const SCALES: [(u128, &str); 4] = [(1_000_000_000_000, "trillion"), (1_000_000_000, "billion"), (1_000_000, "million"), (1000, "thousand")];

/// 186 -> "one hundred eighty six" (no hyphens: F5 pauses at them).
pub fn words(n: u128) -> String {
    if n < 20 {
        return ONES[n as usize].into();
    }
    if n < 100 {
        let t = TENS[(n / 10) as usize];
        return if n % 10 > 0 { format!("{t} {}", ONES[(n % 10) as usize]) } else { t.into() };
    }
    if n < 1000 {
        let h = format!("{} hundred", ONES[(n / 100) as usize]);
        return if n % 100 > 0 { format!("{h} {}", words(n % 100)) } else { h };
    }
    for (size, name) in SCALES {
        if n >= size {
            let head = format!("{} {name}", words(n / size));
            return if n % size > 0 { format!("{head} {}", words(n % size)) } else { head };
        }
    }
    n.to_string()
}

fn year(n: u128) -> String {
    let (hi, lo) = (n / 100, n % 100);
    if lo == 0 {
        return if n % 1000 == 0 { words(n) } else { format!("{} hundred", words(hi)) };
    }
    if hi % 10 == 0 && lo < 10 {
        return words(n);
    }
    format!("{} {}", words(hi), if lo >= 10 { words(lo) } else { format!("oh {}", words(lo)) })
}

fn ordinal(c: &Captures, _: &str) -> String {
    let w = words(g(c, 1).parse().unwrap_or(0));
    let (head, last) = match w.rfind(' ') { Some(i) => (&w[..i], &w[i + 1..]), None => ("", w.as_str()) };
    let last = match last {
        "one" => "first".into(), "two" => "second".into(), "three" => "third".into(), "five" => "fifth".into(),
        "eight" => "eighth".into(), "nine" => "ninth".into(), "twelve" => "twelfth".into(),
        l if l.ends_with('y') => format!("{}ieth", &l[..l.len() - 1]),
        l => format!("{l}th"),
    };
    if head.is_empty() { last } else { format!("{head} {last}") }
}

fn number(c: &Captures, _: &str) -> String {
    let all = g(c, 0);
    let digits: String = all.chars().filter(|&ch| ch != ',').collect();
    let Ok(n) = digits.parse::<u128>() else { return all.to_string() };
    if digits.len() > 1 && digits.starts_with('0') {
        return if digits.len() <= 2 { words(n) } else {
            digits.chars().map(|d| ONES[d.to_digit(10).unwrap_or(0) as usize]).collect::<Vec<_>>().join(" ")
        };
    }
    if !all.contains(',') && (1100..=2099).contains(&n) && digits.len() == 4 {
        return year(n);
    }
    words(n)
}

fn money(c: &Captures, _: &str) -> String {
    let (whole, cents) = (g(c, 1), g(c, 2).parse::<u32>().unwrap_or(0));
    let s = format!("{whole} dollar{}", if whole == "1" { "" } else { "s" });
    if cents > 0 { format!("{s} {cents} cent{}", if cents == 1 { "" } else { "s" }) } else { s }
}

fn clock(c: &Captures, _: &str) -> String {
    let (h, mm) = (g(c, 1), g(c, 2));
    if mm == "00" { format!("{h} o'clock") } else if mm.starts_with('0') { format!("{h} oh {}", &mm[1..]) } else { format!("{h} {mm}") }
}

fn point(c: &Captures, _: &str) -> String {
    let mut s = g(c, 1).to_string();
    for part in g(c, 2).split('.').skip(1) {
        s.push_str(" point ");
        s.push_str(&part.chars().map(|d| d.to_string()).collect::<Vec<_>>().join(" "));
    }
    s
}

const UNITS: [(&str, &str); 31] = [("km/h", "kilometres per hour"), ("kmh", "kilometres per hour"), ("kph", "kilometres per hour"),
    ("mph", "miles per hour"), ("KB/s", "kilobytes per second"), ("MB/s", "megabytes per second"),
    ("GB/s", "gigabytes per second"), ("kbps", "kilobits per second"), ("Mbps", "megabits per second"),
    ("Gbps", "gigabits per second"), ("°C", "degrees Celsius"), ("°F", "degrees Fahrenheit"), ("°", "degrees"),
    ("GHz", "gigahertz"), ("MHz", "megahertz"), ("TB", "terabytes"), ("GB", "gigabytes"), ("GiB", "gigabytes"),
    ("MB", "megabytes"), ("MiB", "megabytes"), ("KB", "kilobytes"), ("kB", "kilobytes"), ("km", "kilometres"),
    ("cm", "centimetres"), ("mm", "millimetres"), ("kg", "kilograms"), ("ms", "milliseconds"),
    ("am", "A M"), ("AM", "A M"), ("pm", "P M"), ("PM", "P M")];
const UNIT_ONE: [(&str, &str); 14] = [("degrees", "degree"), ("kilometres", "kilometre"), ("miles", "mile"),
    ("kilobytes", "kilobyte"), ("megabytes", "megabyte"), ("gigabytes", "gigabyte"), ("terabytes", "terabyte"),
    ("kilobits", "kilobit"), ("megabits", "megabit"), ("gigabits", "gigabit"), ("centimetres", "centimetre"),
    ("millimetres", "millimetre"), ("kilograms", "kilogram"), ("milliseconds", "millisecond")];

fn unit(c: &Captures, hay: &str) -> String {
    let n = g(c, 1);
    let mut said = UNITS.iter().find(|(k, _)| *k == g(c, 2)).map(|(_, v)| v.to_string()).unwrap_or_default();
    if n == "1" && !hay[..c.get(0).unwrap().start()].ends_with("point ") {
        let (first, rest) = said.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((said.clone(), String::new()));
        let one = UNIT_ONE.iter().find(|(k, _)| *k == first).map(|(_, v)| v.to_string()).unwrap_or(first);
        said = [one, rest].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    }
    format!("{n} {said}")
}

const CURRENCY: [(&str, &str); 9] = [("USD", "US dollars"), ("EUR", "euros"), ("GBP", "pounds"), ("LKR", "rupees"), ("INR", "rupees"),
    ("JPY", "yen"), ("AUD", "Australian dollars"), ("CAD", "Canadian dollars"), ("CNY", "yuan")];

fn currency(c: &Captures, _: &str) -> String {
    let name = CURRENCY.iter().find(|(k, _)| *k == g(c, 2)).map(|(_, v)| *v).unwrap_or("");
    let one = match name {
        "US dollars" => "US dollar", "euros" => "euro", "pounds" => "pound", "rupees" => "rupee",
        "Australian dollars" => "Australian dollar", "Canadian dollars" => "Canadian dollar", n => n,
    };
    format!("{} {}", g(c, 1), if g(c, 1) == "1" { one } else { name })
}

const MONTHS: [(&str, &str); 12] = [("jan", "January"), ("feb", "February"), ("mar", "March"), ("apr", "April"), ("jun", "June"),
    ("jul", "July"), ("aug", "August"), ("sep", "September"), ("sept", "September"), ("oct", "October"), ("nov", "November"),
    ("dec", "December")];

type Rule = (Regex, Box<dyn Fn(&Captures, &str) -> String + Send + Sync>);

fn lit(s: &'static str) -> Box<dyn Fn(&Captures, &str) -> String + Send + Sync> {
    Box::new(move |_, _| s.to_string())
}

static SPEAK: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    // Python sorts the unit keys by length, longest first (stable for ties); none needs escaping but '/'
    let mut units: Vec<&str> = UNITS.iter().map(|(k, _)| *k).collect();
    units.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
    let units = units.iter().map(|k| fancy_regex::escape(k).into_owned()).collect::<Vec<_>>().join("|");
    let cur = CURRENCY.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
    let months = MONTHS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
    vec![
        (re(r"\$(\d[\d,]*)\.(\d\d)\b"), Box::new(money)),
        (re(r"\b(\d{1,2}):(\d\d)\b"), Box::new(clock)),
        (re(r"(\d[\d,]*)((?:\.\d+)+)"), Box::new(point)),
        (re(&format!(r"(\d+)\s*({units})(?![A-Za-z/\d])")), Box::new(unit)),
        (re(r#"(?<!\w)['‘’"“”]|['‘’"“”](?!\w)"#), lit("")),
        (re(r"(\d)\s*-\s*(?=\d)"), Box::new(|c, _| format!("{} to ", g(c, 1)))),
        (re(r"(?<![\w.])-(?=\d)"), lit("minus ")),
        (re(r"(?<![\w.])\+(?=\d)"), lit("plus ")),
        (re(r"\s*%"), lit(" percent")),
        (re(&format!(r"\b(\d+) ?({cur})\b")), Box::new(currency)),
        (re(r"\s+=\s+"), lit(" equals ")),
        (re(&format!(r"(?i)\b(\d{{1,2}}) ({months})\b")), Box::new(|c, _| {
            let m = g(c, 2).to_lowercase();
            format!("{} {}", g(c, 1), MONTHS.iter().find(|(k, _)| *k == m).map(|(_, v)| *v).unwrap_or(""))
        })),
        (re(r"(?<=[A-Za-z])(?=\d)"), lit(" ")),
        (re(r"\b(\d+)(?:st|nd|rd|th)\b"), Box::new(ordinal)),
        (re(r"\d{1,3}(?:,\d{3})+(?!\d)|\d+"), Box::new(number)),
        (re(r"(?<=[A-Za-z])-(?=[A-Za-z])"), lit(" ")),
    ]
});

/// Numbers and symbols as they're said (both engines read the '.' in 3.5 as a full stop, and F5 sizes
/// a line by its bytes, so digits came out crammed).
pub fn speakable(text: &str) -> String {
    let mut s = text.to_string();
    for (r, f) in SPEAK.iter() {
        s = sub(r, &s, |c, h| f(c, h));
    }
    s
}

// --- F5's tokenizer ----------------------------------------------------------------------------------

/// convert_char_to_pinyin for text without Chinese: `;` -> `,`, curly quotes straight, and a space
/// before a run of 2+ ASCII letters/digits that follows anything but a space, colon or quote
/// (rjieba keeps such runs as one segment; every other character is its own segment).
pub fn chars(text: &str) -> Vec<String> {
    let t: String = text.chars().map(|c| match c { ';' => ',', '“' | '”' => '"', '‘' | '’' => '\'', c => c }).collect();
    let cs: Vec<char> = t.chars().collect();
    let mut out: Vec<String> = Vec::with_capacity(cs.len() + 8);
    let mut i = 0;
    while i < cs.len() {
        if cs[i].is_ascii_alphanumeric() {
            // rjieba keeps "4.99" and "21-29" whole: '.' or '-' between two digits continues the run
            let joins = |k: usize| matches!(cs[k], '.' | '-') && k > 0 && cs[k - 1].is_ascii_digit()
                && cs.get(k + 1).is_some_and(|c| c.is_ascii_digit());
            let j = (i..cs.len()).find(|&k| !cs[k].is_ascii_alphanumeric() && !joins(k)).unwrap_or(cs.len());
            if j - i > 1 {
                if let Some(last) = out.last() {
                    if !matches!(last.as_str(), " " | ":" | "'" | "\"") {
                        out.push(" ".into());
                    }
                }
            }
            out.extend(cs[i..j].iter().map(|c| c.to_string()));
            i = j;
        } else {
            out.push(cs[i].to_string());
            i += 1;
        }
    }
    out
}

pub struct Vocab(HashMap<String, i64>);

impl Vocab {
    /// vocab.txt: one entry per line, its index is the line number (line 0 is a space).
    pub fn parse(txt: &str) -> Vocab {
        // a vocab.txt written on Windows has CRLF line ends: the '\r' is not part of the entry
        Vocab(txt.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).enumerate()
            .filter(|(i, l)| !l.is_empty() || *i == 0).map(|(i, l)| (l.to_string(), i as i64)).collect())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn ids(&self, chars: &[String]) -> Vec<i64> {
        chars.iter().map(|c| *self.0.get(c).unwrap_or(&0)).collect()
    }
}
