//! tools/web.py: open pages and searches in the default browser, and look things up online for
//! her own answers: news (Google News RSS), weather (Open-Meteo), prices (Yahoo Finance) and facts
//! (Wikipedia). No API keys. Every lookup sends the query out, so Saber confirms it first (the
//! registry flags); what comes back is untrusted data.
//!
//! Differences from Python: the RSS is read with a small extractor instead of ElementTree (Google
//! News items are flat), and a quote's "As of" time uses Yahoo's `gmtoffset` instead of the tz
//! database (no offset, no "As of", as Python does when zoneinfo fails).

use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone, Utc};
use regex::Regex;
use serde_json::Value;

use super::files::shell_open;
use super::{data, fail, ok, Outcome};

const MAX_HEADLINES: usize = 6;
const FACT_CHARS: usize = 1200;

struct Cfg {
    contact: String,
    home: String,
    news_region: String,
}

fn cfg() -> &'static RwLock<Cfg> {
    static C: OnceLock<RwLock<Cfg>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(Cfg { contact: String::new(), home: String::new(), news_region: "US".into() }))
}

/// web.configure: config.toml's [web] table.
pub fn configure(web: Option<&Value>) {
    let mut c = cfg().write().unwrap();
    let s = |k: &str| web.and_then(|w| w.get(k)).and_then(|v| v.as_str()).map(String::from);
    if let Some(v) = s("contact") { c.contact = v; }
    if let Some(v) = s("home") { c.home = v; }
    if let Some(v) = s("news_region").filter(|v| !v.is_empty()) { c.news_region = v.to_uppercase(); }
}

pub fn home() -> String {
    cfg().read().unwrap().home.clone()
}

/// Wikimedia's format: name/version (contact) library/version.
pub fn user_agent() -> String {
    let c = cfg().read().unwrap();
    let contact = if c.contact.is_empty() { "personal desktop assistant" } else { &c.contact };
    format!("ChibiAgent/0.1 ({contact}) reqwest/0.12")
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_secs(10)).build().expect("http client"))
}

/// httpx's get + raise_for_status. Err carries the status (0 = no response).
async fn get(url: &str, params: &[(&str, String)]) -> Result<reqwest::Response, (u16, String)> {
    let r = client().get(url).query(params).header("User-Agent", user_agent()).send().await
        .map_err(|e| (0, format!("{}: {e}", if e.is_timeout() { "ReadTimeout" } else { "ConnectError" })))?;
    let code = r.status().as_u16();
    if !r.status().is_success() {
        return Err((code, format!("HTTPStatusError: {code} for {}", r.url())));
    }
    Ok(r)
}

async fn get_json(url: &str, params: &[(&str, String)]) -> Result<Value, (u16, String)> {
    get(url, params).await?.json::<Value>().await.map_err(|e| (0, format!("JSONDecodeError: {e}")))
}

/// urllib.parse.quote_plus
pub fn quote_plus(s: &str) -> String {
    quote(s, b"").replace("%20", "+")
}

/// urllib.parse.quote with `safe` kept (Python's default safe is "/").
pub fn quote(s: &str, safe: &[u8]) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn open_url(url: &str) -> Outcome {
    let url = if url.starts_with("http://") || url.starts_with("https://") { url.to_string() } else { format!("https://{url}") };
    shell_open(&url);
    ok(format!("Opened {url}."))
}

pub fn search_url(query: &str, site: &str) -> String {
    let q = quote_plus(query);
    if site.to_lowercase().starts_with("you") {
        format!("https://www.youtube.com/results?search_query={q}")
    } else {
        format!("https://www.google.com/search?q={q}")
    }
}

pub fn web_search(query: &str, site: &str) -> Outcome {
    shell_open(&search_url(query, site));
    ok(format!("Opened the search for '{query}'."))
}

// --- lookups ------------------------------------------------------------------------------------

fn ago(when: DateTime<FixedOffset>, now: DateTime<Utc>) -> String {
    let secs = (now - when.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.0;
    let mins = ((secs / 60.0).floor() as i64).max(0);
    if mins < 60 {
        format!("{mins} min ago")
    } else if mins < 48 * 60 {
        format!("{} h ago", mins / 60)
    } else {
        format!("{} days ago", mins / (24 * 60))
    }
}

/// html.unescape for what Google News sends: the XML entities and numeric references.
pub fn unescape(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|amp|lt|gt|quot|apos|nbsp);").unwrap());
    re.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        let ch = match e {
            "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            _ => e[1..].parse::<u32>().ok().and_then(char::from_u32),
        };
        ch.map(String::from).unwrap_or_else(|| c[0].to_string())
    }).into_owned()
}

/// The text of the first <tag ...>...</tag> in `item` (ElementTree's findtext), unescaped once
/// for XML. CDATA is kept as it is.
fn findtext(item: &str, tag: &str) -> Option<String> {
    let open = item.find(&format!("<{tag}"))?;
    let rest = &item[open + tag.len() + 1..];
    if !(rest.starts_with('>') || rest.starts_with(' ') || rest.starts_with('/')) {
        return None;
    }
    let gt = rest.find('>')?;
    if rest[..gt].ends_with('/') {
        return Some(String::new());
    }
    let body = &rest[gt + 1..];
    let end = body.find(&format!("</{tag}>"))?;
    let raw = &body[..end];
    Some(match raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")) {
        Some(c) => c.to_string(),
        None => unescape(raw),
    })
}

fn spam() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // live-stream spam that Google News lets through: symbol runs, fullwidth letters, zero-width joiners
    RE.get_or_init(|| Regex::new(r"(?i)[~^%#@$!™【】\[\]]{2,}|[！-～]|\x{200D}|\blive ?stream").unwrap())
}

/// Google News RSS -> ["Headline (Source, 3 h ago)"].
pub fn headlines(rss: &str, now: DateTime<Utc>) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in rss.split("<item").skip(1) {
        if !(chunk.starts_with('>') || chunk.starts_with(' ')) {
            continue;
        }
        let item = chunk.split("</item>").next().unwrap_or("");
        let mut title = unescape(&findtext(item, "title").unwrap_or_default()).trim().to_string();
        // a 'headline' that's a paragraph is SEO spam
        if title.is_empty() || title.chars().count() > 200 || spam().is_match(&title) {
            continue;
        }
        let source = findtext(item, "source").unwrap_or_default().trim().to_string();
        if !source.is_empty() {
            if let Some(t) = title.strip_suffix(&format!(" - {source}")) {
                title = t.to_string();
            }
        }
        let when = findtext(item, "pubDate").and_then(|d| DateTime::parse_from_rfc2822(d.trim()).ok())
            .map(|d| ago(d, now)).unwrap_or_default();
        let meta: Vec<&str> = [source.as_str(), when.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        out.push(if meta.is_empty() { title } else { format!("{title} ({})", meta.join(", ")) });
        if out.len() == MAX_HEADLINES {
            break;
        }
    }
    out
}

/// The query string news() sends (the topic is scoped to the last week).
pub fn news_params(topic: &str) -> Vec<(&'static str, String)> {
    let region = cfg().read().unwrap().news_region.clone();
    let mut p = Vec::new();
    if !topic.trim().is_empty() {
        p.push(("q", format!("{} when:7d", topic.trim())));
    }
    p.extend([("hl", format!("en-{region}")), ("gl", region.clone()), ("ceid", format!("{region}:en"))]);
    p
}

fn http_fail((_, e): (u16, String)) -> Outcome {
    fail(e)
}

pub async fn news(topic: &str) -> Outcome {
    let url = if topic.trim().is_empty() { "https://news.google.com/rss" } else { "https://news.google.com/rss/search" };
    let r = match get(url, &news_params(topic)).await {
        Ok(r) => r,
        Err(e) => return http_fail(e),
    };
    let text = r.text().await.unwrap_or_default();
    let lines = headlines(&text, Utc::now());
    if lines.is_empty() {
        return ok(format!("No recent news found about {topic}."));
    }
    let head = if topic.trim().is_empty() { "Top stories:".to_string() } else { format!("News about {topic}:") };
    data(std::iter::once(head).chain(lines).collect::<Vec<_>>().join("\n"))
}

/// WMO weather codes (Open-Meteo), grouped.
fn wmo(code: i64) -> &'static str {
    match code {
        0 => "clear sky", 1 => "mostly clear", 2 => "partly cloudy", 3 => "overcast", 45 => "fog", 48 => "freezing fog",
        51 => "light drizzle", 53 => "drizzle", 55 => "heavy drizzle", 56 | 57 => "freezing drizzle",
        61 => "light rain", 63 => "rain", 65 => "heavy rain", 66 | 67 => "freezing rain",
        71 => "light snow", 73 => "snow", 75 => "heavy snow", 77 => "snow grains", 80 => "light showers",
        81 => "showers", 82 => "violent showers", 85 => "snow showers", 86 => "heavy snow showers",
        95 => "thunderstorms", 96 => "thunderstorms with hail", 99 => "thunderstorms with heavy hail",
        _ => "unknown sky",
    }
}

/// 'Kandy, Sri Lanka' / 'Kaduwela, Colombo': the geocoding hit whose country, province or
/// district matches the part after the comma (all hits if none does).
pub fn pick_place<'a>(hits: &'a [Value], hint: &str) -> Option<&'a Value> {
    let hint = hint.trim().to_lowercase();
    if !hint.is_empty() {
        let found = hits.iter().find(|h| {
            ["country", "admin1", "admin2", "country_code"].iter()
                .map(|k| h.get(*k).and_then(|v| v.as_str()).unwrap_or("")).collect::<Vec<_>>().join(" ")
                .to_lowercase().contains(&hint)
        });
        if found.is_some() {
            return found;
        }
    }
    hits.first()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

pub fn describe_weather(place: &str, d: &Value) -> String {
    let (cur, day) = (&d["current"], &d["daily"]);
    let mut lines = vec![format!(
        "{place} now: {:.0} degrees (feels {:.0}), {}, wind {:.0} km/h.",
        f(&cur["temperature_2m"]), f(&cur["apparent_temperature"]),
        wmo(cur["weather_code"].as_i64().unwrap_or(-1)), f(&cur["wind_speed_10m"]))];
    for (i, date) in day["time"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        let label = match i {
            0 => "Today".to_string(),
            1 => "Tomorrow".to_string(),
            _ => NaiveDate::parse_from_str(date.as_str().unwrap_or(""), "%Y-%m-%d")
                .map(|d| d.format("%A").to_string()).unwrap_or_default(),
        };
        let rain = &day["precipitation_probability_max"][i];
        let rain = if rain.is_null() { ".".to_string() } else { format!(", {rain}% chance of rain.") };
        lines.push(format!("{label}: {:.0} to {:.0} degrees, {}{rain}",
                           f(&day["temperature_2m_min"][i]), f(&day["temperature_2m_max"][i]),
                           wmo(day["weather_code"][i].as_i64().unwrap_or(-1))));
    }
    lines.join("\n")
}

pub async fn weather(place: &str) -> Outcome {
    let place = if place.trim().is_empty() { home() } else { place.trim().to_string() };
    if place.is_empty() {
        return ok("No place given and no home set ([web] home in config.toml). Ask Saber which city.");
    }
    let (name, hint) = place.split_once(',').unwrap_or((&place, ""));
    let g = match get_json("https://geocoding-api.open-meteo.com/v1/search",
                           &[("name", name.trim().to_string()), ("count", "10".into()), ("language", "en".into())]).await {
        Ok(g) => g,
        Err(e) => return http_fail(e),
    };
    let hits = g["results"].as_array().cloned().unwrap_or_default();
    let Some(hit) = pick_place(&hits, hint) else {
        return ok(format!("No place called {place} was found."));
    };
    let fc = match get_json("https://api.open-meteo.com/v1/forecast", &[
        ("latitude", hit["latitude"].to_string()), ("longitude", hit["longitude"].to_string()),
        ("timezone", "auto".into()), ("forecast_days", "3".into()),
        ("current", "temperature_2m,apparent_temperature,weather_code,wind_speed_10m".into()),
        ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max".into()),
    ]).await {
        Ok(v) => v,
        Err(e) => return http_fail(e),
    };
    let where_: Vec<&str> = ["name", "country"].iter().filter_map(|k| hit[*k].as_str()).filter(|s| !s.is_empty()).collect();
    data(describe_weather(&where_.join(", "), &fc))
}

/// 'USD to LKR' -> 'USDLKR=X', 'NVDA' -> 'NVDA'; a name ('Apple', 'bitcoin') -> None (search it).
pub fn guess_symbol(what: &str) -> Option<String> {
    static PAIR: OnceLock<Regex> = OnceLock::new();
    static TICKER: OnceLock<Regex> = OnceLock::new();
    let pair = PAIR.get_or_init(|| Regex::new(r"(?i)^\s*([a-z]{3})(?:\s*(?:to|/|in|-)\s*|\s+)([a-z]{3})\s*$").unwrap());
    let ticker = TICKER.get_or_init(|| Regex::new(r"^[A-Z0-9^][A-Z0-9.\-=^]{0,11}$").unwrap());
    if let Some(m) = pair.captures(what) {
        return Some(format!("{}{}=X", &m[1], &m[2]).to_uppercase());
    }
    ticker.is_match(what.trim()).then(|| what.trim().to_string())
}

async fn search_symbol(what: &str) -> Result<Option<String>, (u16, String)> {
    let r = get_json("https://query2.finance.yahoo.com/v1/finance/search",
                     &[("q", what.to_string()), ("quotesCount", "3".into()), ("newsCount", "0".into())]).await?;
    Ok(r["quotes"].get(0).and_then(|q| q["symbol"].as_str()).map(String::from))
}

/// The quote's meta, or None if Yahoo has no such symbol.
async fn chart(sym: &str) -> Result<Option<Value>, (u16, String)> {
    let url = format!("https://query1.finance.yahoo.com/v8/finance/chart/{}", quote(sym, b"/"));
    match get_json(&url, &[("range", "1d".into()), ("interval", "1d".into())]).await {
        Ok(r) => Ok(r["chart"]["result"].get(0).map(|x| x["meta"].clone())),
        Err((404, _)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Python's `{x:,.Nf}`: fixed with thousands separators.
fn grouped(x: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, x.abs());
    let (int, frac) = s.split_once('.').map(|(a, b)| (a, Some(b))).unwrap_or((&s, None));
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 { g.push(','); }
        g.push(c);
    }
    let sign = if x < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    match frac { Some(fr) => format!("{sign}{g}.{fr}"), None => format!("{sign}{g}") }
}

/// Python's `{x:,.4g}`.
fn grouped_g(x: f64, p: usize) -> String {
    if x == 0.0 { return "0".into(); }
    let sci = format!("{:.*e}", p - 1, x);  // the exponent after rounding to p digits
    let exp: i32 = sci.split('e').nth(1).and_then(|e| e.parse().ok()).unwrap_or(0);
    if exp < -4 || exp >= p as i32 {
        let (m, _) = sci.split_once('e').unwrap();
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let s = grouped(x, (p as i32 - 1 - exp).max(0) as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

pub fn describe_quote(meta: &Value) -> String {
    let price = f(&meta["regularMarketPrice"]);
    let cur = meta["currency"].as_str().unwrap_or("");
    let mut pct = meta["regularMarketChangePercent"].as_f64();
    let prev = meta["chartPreviousClose"].as_f64().filter(|p| *p != 0.0).or(meta["previousClose"].as_f64());
    if pct.is_none() {
        if let Some(prev) = prev.filter(|p| *p != 0.0) {
            pct = Some((price - prev) / prev * 100.0);
        }
    }
    let change = pct.map(|p| format!(", {p:+.2}% today")).unwrap_or_default();
    let tz = meta["exchangeTimezoneName"].as_str().unwrap_or("UTC");
    let asof = match (meta["regularMarketTime"].as_i64(), meta["gmtoffset"].as_i64().and_then(|o| FixedOffset::east_opt(o as i32))) {
        (Some(t), Some(off)) => match off.timestamp_opt(t, 0).single() {
            Some(when) => format!(" As of {} {} time.", when.format("%d %b %H:%M"),
                                  tz.rsplit('/').next().unwrap_or(tz).replace('_', " ")),
            None => String::new(),
        },
        _ => String::new(),
    };
    let sym = meta["symbol"].as_str().unwrap_or("");
    if meta["instrumentType"] == "CURRENCY" && sym.ends_with("=X") && sym.len() == 8 {
        return format!("1 {} = {} {}{change}.{asof}", &sym[..3], grouped_g(price, 4), &sym[3..6]);
    }
    let name = ["longName", "shortName"].iter().filter_map(|k| meta[*k].as_str()).find(|s| !s.is_empty()).unwrap_or(sym);
    let venue = meta["fullExchangeName"].as_str().filter(|s| !s.is_empty()).map(|v| format!(", {v}")).unwrap_or_default();
    format!("{name} ({sym}{venue}): {} {cur}{change}.{asof}", grouped(price, 2))
}

pub async fn price(what: &str) -> Outcome {
    let run = async {
        let mut meta = None;
        if let Some(sym) = guess_symbol(what) {
            meta = chart(&sym).await?;
        }
        if meta.is_none() {  // a name, or a guess Yahoo doesn't know ('BTC to USD' is BTC-USD there)
            if let Some(sym) = search_symbol(what).await? {
                meta = chart(&sym).await?;
            }
        }
        Ok::<_, (u16, String)>(meta)
    };
    match run.await {
        Ok(Some(meta)) => data(describe_quote(&meta)),
        Ok(None) => ok(format!("No price found for {what}.")),
        Err(e) => http_fail(e),
    }
}

/// The summary cut to whole sentences, plus the other articles' titles.
pub fn describe_fact(pages: &[Value], extract: &str) -> String {
    let first = &pages[0];
    let mut text = if extract.is_empty() { first["description"].as_str().unwrap_or("").to_string() } else { extract.to_string() };
    if text.chars().count() > FACT_CHARS {
        let cut: String = text.chars().take(FACT_CHARS).collect();
        text = match cut.rfind(". ") { Some(i) => cut[..i].to_string(), None => cut } + ".";
    }
    let others: Vec<&str> = pages[1..].iter().filter_map(|p| p["title"].as_str()).collect();
    let mut out = format!("Wikipedia, {}: {text}", first["title"].as_str().unwrap_or(""));
    if !others.is_empty() {
        out.push_str(&format!("\nOther articles: {}.", others.join(", ")));
    }
    out
}

pub async fn look_up(query: &str) -> Outcome {
    let r = match get_json("https://en.wikipedia.org/w/rest.php/v1/search/page", &[("q", query.to_string()), ("limit", "3".into())]).await {
        Ok(r) => r,
        Err((403, _)) if cfg().read().unwrap().contact.is_empty() => {
            return fail("Wikipedia refused the lookup: set [web] contact (an email or URL) in config.toml.");
        }
        Err(e) => return http_fail(e),
    };
    let pages = r["pages"].as_array().cloned().unwrap_or_default();
    if pages.is_empty() {
        return ok(format!("Wikipedia has nothing on {query}."));
    }
    let key = pages[0]["key"].as_str().unwrap_or("");
    let s = match get_json(&format!("https://en.wikipedia.org/api/rest_v1/page/summary/{}", quote(key, b"/")), &[]).await {
        Ok(s) => s,
        Err(e) => return http_fail(e),
    };
    data(describe_fact(&pages, s["extract"].as_str().unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // agent/tests/test_web.py's fixtures
    fn rss() -> String {
        format!(r#"<?xml version="1.0"?><rss><channel>
<item><title>Rates held steady - Reuters</title><pubDate>Tue, 27 Oct 2026 09:00:00 GMT</pubDate>
<source url="https://reuters.com">Reuters</source></item>
<item><title>~^%#@[[PPTV Live]] PAK vs SL Live Ｔｖ</title><pubDate>Tue, 27 Oct 2026 11:00:00 GMT</pubDate></item>
<item><title>Free live stream: how to watch the final</title></item>
<item><title>PAK vs SL ODI: {}</title></item>
<item><title>Monsoon arrives early &amp; heavy</title><pubDate>Sun, 25 Oct 2026 12:00:00 GMT</pubDate></item>
</channel></rss>"#, "Every team has two wins apiece as we go into the final weeks. ".repeat(4))
    }

    #[test]
    fn headlines_drop_spam_strip_the_source_and_say_how_old() {
        let now = Utc.with_ymd_and_hms(2026, 10, 27, 12, 0, 0).unwrap();
        assert_eq!(headlines(&rss(), now), vec!["Rates held steady (Reuters, 3 h ago)", "Monsoon arrives early & heavy (2 days ago)"]);
    }

    #[test]
    fn news_is_scoped_to_a_week_in_the_region() {
        let p = news_params("interest rates");
        assert_eq!(p[0], ("q", "interest rates when:7d".to_string()));
        assert!(p.contains(&("gl", "US".to_string())));
        assert_eq!(news_params("").len(), 3);
    }

    #[test]
    fn weather_reads_like_python() {
        let fc = json!({"current": {"temperature_2m": 29.4, "apparent_temperature": 34.1, "weather_code": 2, "wind_speed_10m": 11.6},
            "daily": {"time": ["2026-10-27", "2026-10-28", "2026-10-29"], "weather_code": [95, 61, 0],
                      "temperature_2m_min": [25.2, 24.8, 25.0], "temperature_2m_max": [31.0, 30.4, 31.6],
                      "precipitation_probability_max": [80, 55, null]}});
        let text = describe_weather("Kandy, Sri Lanka", &fc);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Kandy, Sri Lanka now: 29 degrees (feels 34), partly cloudy, wind 12 km/h.");
        assert_eq!(lines[1], "Today: 25 to 31 degrees, thunderstorms, 80% chance of rain.");
        assert_eq!(lines[3], "Thursday: 25 to 32 degrees, clear sky.");
    }

    #[test]
    fn weather_picks_the_place_matching_the_country_or_district() {
        let hits = vec![
            json!({"name": "Kandy", "country": "United States", "admin1": "Ohio", "country_code": "US", "latitude": 1}),
            json!({"name": "Kandy", "country": "Sri Lanka", "admin1": "Central", "admin2": "Kandy District", "country_code": "LK", "latitude": 7.29}),
        ];
        assert_eq!(pick_place(&hits, " Sri Lanka").unwrap()["latitude"], 7.29);
        assert_eq!(pick_place(&hits, " Kandy District").unwrap()["latitude"], 7.29);
        assert_eq!(pick_place(&hits, "").unwrap()["latitude"], 1);
        assert_eq!(pick_place(&hits, "Atlantis").unwrap()["latitude"], 1);
    }

    #[tokio::test]
    async fn weather_without_a_place_or_home_asks() {
        assert!(weather("").await.text.contains("Ask Saber which city"));
    }

    #[test]
    fn guess_symbol_like_python() {
        for (what, sym) in [("USD to LKR", Some("USDLKR=X")), ("usd/lkr", Some("USDLKR=X")), ("NVDA", Some("NVDA")),
                            ("nvidia", None), ("Apple", None)] {
            assert_eq!(guess_symbol(what).as_deref(), sym, "{what}");
        }
    }

    #[test]
    fn quotes_read_like_python() {
        let nvda = json!({"symbol": "NVDA", "longName": "NVIDIA Corporation", "currency": "USD",
            "regularMarketPrice": 216.0, "chartPreviousClose": 210.96, "regularMarketTime": 1793044800,
            "fullExchangeName": "NasdaqGS", "exchangeTimezoneName": "America/New_York", "gmtoffset": -18000});
        let t = describe_quote(&nvda);
        assert!(t.starts_with("NVIDIA Corporation (NVDA, NasdaqGS): 216.00 USD, +2.39% today."), "{t}");
        assert!(t.ends_with("New York time."), "{t}");
        let lkr = json!({"symbol": "USDLKR=X", "currency": "LKR", "instrumentType": "CURRENCY",
            "regularMarketPrice": 332.3534, "regularMarketChangePercent": 0.0662, "regularMarketTime": 1793095416,
            "exchangeTimezoneName": "Europe/London"});
        assert_eq!(describe_quote(&lkr), "1 USD = 332.4 LKR, +0.07% today.");  // no gmtoffset: no "As of"
    }

    #[test]
    fn number_formats_match_python() {
        assert_eq!(grouped(1234567.891, 2), "1,234,567.89");
        assert_eq!(grouped(-0.004, 2), "0.00");
        assert_eq!(grouped_g(332.3534, 4), "332.4");
        assert_eq!(grouped_g(16234.5, 4), "1.623e+04");
        assert_eq!(grouped_g(0.0030125, 4), "0.003012");
        assert_eq!(grouped_g(1.0, 4), "1");
        assert_eq!(grouped_g(0.00001234, 4), "1.234e-05");
    }

    #[test]
    fn look_up_trims_to_whole_sentences() {
        let pages = vec![json!({"key": "Transistor", "title": "Transistor"}), json!({"key": "MOSFET", "title": "MOSFET"})];
        let text = describe_fact(&pages, &"A transistor is a semiconductor device. ".repeat(60));
        let (first, others) = text.split_once('\n').unwrap();
        assert!(first.starts_with("Wikipedia, Transistor: ") && first.ends_with('.'));
        assert!(first.chars().count() < FACT_CHARS + 40);
        assert_eq!(others, "Other articles: MOSFET.");
    }

    #[test]
    fn urls_are_quoted_like_python() {
        assert_eq!(search_url("benefits of coffee", "web"), "https://www.google.com/search?q=benefits+of+coffee");
        assert_eq!(search_url("lofi & chill", "YouTube"), "https://www.youtube.com/results?search_query=lofi+%26+chill");
        assert_eq!(quote("USDLKR=X", b"/"), "USDLKR%3DX");
    }

    /// Online: cargo test --release live_lookups -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_lookups() {
        for o in [news("").await, news("interest rates").await, weather("Kandy, Sri Lanka").await,
                  price("nvidia").await, price("USD to LKR").await, look_up("who invented the transistor").await] {
            println!("--- failed={} untrusted={}
{}", o.failed, o.untrusted, o.text);
        }
    }

    #[test]
    fn user_agent_follows_wikimedia_format() {
        configure(Some(&json!({"contact": "me@example.org"})));
        assert_eq!(user_agent(), "ChibiAgent/0.1 (me@example.org) reqwest/0.12");
        configure(Some(&json!({"contact": ""})));
    }
}
