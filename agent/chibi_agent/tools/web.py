"""Open pages and searches in the default browser, and look things up online for her
own answers: news (Google News RSS), weather (Open-Meteo), prices (Yahoo Finance) and
facts (Wikipedia). No API keys. Every lookup sends the query out, so Saber confirms
it first; what comes back is untrusted data."""
from __future__ import annotations

import datetime as dt
import html
import re
import urllib.parse
import webbrowser
import xml.etree.ElementTree as ET
from email.utils import parsedate_to_datetime

import httpx

from . import Result, tool

TRANSPORT: httpx.AsyncBaseTransport | None = None  # tests swap in httpx.MockTransport
CONTACT = ""          # [web] contact: Wikimedia's User-Agent policy wants an email or URL, or it 403s
HOME = ""             # [web] home: the place for "what's the weather" with no place given
NEWS_REGION = "US"    # [web] news_region: Google News edition (US, GB, IN, LK, ...)
MAX_HEADLINES = 6
FACT_CHARS = 1200

# WMO weather codes (Open-Meteo), grouped.
_WMO = {0: "clear sky", 1: "mostly clear", 2: "partly cloudy", 3: "overcast", 45: "fog", 48: "freezing fog",
        51: "light drizzle", 53: "drizzle", 55: "heavy drizzle", 56: "freezing drizzle", 57: "freezing drizzle",
        61: "light rain", 63: "rain", 65: "heavy rain", 66: "freezing rain", 67: "freezing rain",
        71: "light snow", 73: "snow", 75: "heavy snow", 77: "snow grains", 80: "light showers",
        81: "showers", 82: "violent showers", 85: "snow showers", 86: "heavy snow showers",
        95: "thunderstorms", 96: "thunderstorms with hail", 99: "thunderstorms with heavy hail"}
_PAIR = re.compile(r"^\s*([a-z]{3})(?:\s*(?:to|/|in|-)\s*|\s+)([a-z]{3})\s*$", re.I)  # not 'nvidia'
_TICKER = re.compile(r"^[A-Z0-9^][A-Z0-9.\-=^]{0,11}$")
# Live-stream spam that Google News lets through: symbol runs, fullwidth letters, zero-width joiners.
_SPAM = re.compile(r"[~^%#@$!™【】\[\]]{2,}|[！-～]|‍|\blive ?stream", re.I)


def configure(cfg: dict) -> None:
    global CONTACT, HOME, NEWS_REGION
    CONTACT = cfg.get("contact", CONTACT)
    HOME = cfg.get("home", HOME)
    NEWS_REGION = (cfg.get("news_region") or NEWS_REGION).upper()


def user_agent() -> str:
    """Wikimedia's format: name/version (contact) library/version."""
    return f"ChibiAgent/0.1 ({CONTACT or 'personal desktop assistant'}) python-httpx/{httpx.__version__}"


async def _get(url: str, params: dict | None = None) -> httpx.Response:
    async with httpx.AsyncClient(transport=TRANSPORT, timeout=10, follow_redirects=True,
                                 headers={"User-Agent": user_agent()}) as c:
        r = await c.get(url, params=params)
        r.raise_for_status()
        return r


@tool("open_url", "Open a web page in the browser.", {"url": ("The full URL", True)},
      side_effect=True, summary=lambda a: f"Open {a.get('url')}")
def open_url(url: str) -> Result:
    if not url.startswith(("http://", "https://")):
        url = "https://" + url
    webbrowser.open(url)
    return Result(f"Opened {url}.")


@tool("web_search", "Search the web or YouTube.",
      {"query": ("What to search for", True), "site": ("'web' (default) or 'youtube'", False)},
      side_effect=True, summary=lambda a: f"Search {a.get('site') or 'the web'} for '{a.get('query')}'")
def web_search(query: str, site: str = "web") -> Result:
    q = urllib.parse.quote_plus(query)
    url = (f"https://www.youtube.com/results?search_query={q}" if site.lower().startswith("you")
           else f"https://www.google.com/search?q={q}")
    webbrowser.open(url)
    return Result(f"Opened the search for '{query}'.")


# --- lookups ------------------------------------------------------------------------------------

def _ago(when: dt.datetime, now: dt.datetime) -> str:
    mins = max(0, int((now - when).total_seconds() // 60))
    if mins < 60:
        return f"{mins} min ago"
    if mins < 48 * 60:
        return f"{mins // 60} h ago"
    return f"{mins // (24 * 60)} days ago"


def headlines(rss: str, now: dt.datetime | None = None) -> list[str]:
    """Google News RSS -> ['Headline (Source, 3 h ago)']."""
    now = now or dt.datetime.now(dt.timezone.utc)
    out = []
    for item in ET.fromstring(rss).iter("item"):
        title = html.unescape(item.findtext("title") or "").strip()
        if not title or len(title) > 200 or _SPAM.search(title):  # a 'headline' that's a paragraph is SEO spam
            continue
        source = (item.findtext("source") or "").strip()
        if source and title.endswith(" - " + source):
            title = title[: -len(source) - 3]
        when = ""
        try:
            when = _ago(parsedate_to_datetime(item.findtext("pubDate") or ""), now)
        except (TypeError, ValueError):
            pass
        meta = ", ".join(p for p in (source, when) if p)
        out.append(f"{title} ({meta})" if meta else title)
        if len(out) == MAX_HEADLINES:
            break
    return out


@tool("news", "Latest news headlines, online.", {"topic": ("What about; empty = top stories", False)},
      side_effect=True, summary=lambda a: f"Look up news online: {a.get('topic') or 'top stories'}")
async def news(topic: str = "") -> Result:
    ed = {"hl": f"en-{NEWS_REGION}", "gl": NEWS_REGION, "ceid": f"{NEWS_REGION}:en"}
    if topic.strip():
        r = await _get("https://news.google.com/rss/search", {"q": topic.strip() + " when:7d", **ed})
    else:
        r = await _get("https://news.google.com/rss", ed)
    lines = headlines(r.text)
    if not lines:
        return Result(f"No recent news found about {topic}.")
    head = f"News about {topic}:" if topic.strip() else "Top stories:"
    return Result("\n".join([head, *lines]), untrusted=True)


async def _place(place: str) -> dict | None:
    """Open-Meteo geocoding. 'Kandy, Sri Lanka' / 'Kaduwela, Colombo' -> the one whose country,
    province or district matches."""
    name, _, hint = place.partition(",")
    r = await _get("https://geocoding-api.open-meteo.com/v1/search",
                   {"name": name.strip(), "count": 10, "language": "en"})
    hits = r.json().get("results") or []
    hint = hint.strip().lower()
    if hint:
        hits = [h for h in hits if hint in " ".join(h.get(k, "") for k in ("country", "admin1", "admin2",
                                                                            "country_code")).lower()] or hits
    return hits[0] if hits else None


def describe_weather(where: str, data: dict) -> str:
    cur, day = data["current"], data["daily"]
    lines = [f"{where} now: {cur['temperature_2m']:.0f} degrees (feels {cur['apparent_temperature']:.0f}), "
             f"{_WMO.get(cur['weather_code'], 'unknown sky')}, wind {cur['wind_speed_10m']:.0f} km/h."]
    for i, date in enumerate(day["time"]):
        label = ("Today" if i == 0 else "Tomorrow" if i == 1
                 else dt.date.fromisoformat(date).strftime("%A"))
        rain = day["precipitation_probability_max"][i]
        lines.append(f"{label}: {day['temperature_2m_min'][i]:.0f} to {day['temperature_2m_max'][i]:.0f} degrees, "
                     f"{_WMO.get(day['weather_code'][i], 'unknown sky')}"
                     + (f", {rain}% chance of rain." if rain is not None else "."))
    return "\n".join(lines)


@tool("weather", "Weather now and the next days, online.", {"place": ("City; empty = home", False)},
      side_effect=True, summary=lambda a: f"Check the weather online for {a.get('place') or HOME or 'home'}")
async def weather(place: str = "") -> Result:
    place = place.strip() or HOME
    if not place:
        return Result("No place given and no home set ([web] home in config.toml). Ask Saber which city.")
    hit = await _place(place)
    if hit is None:
        return Result(f"No place called {place} was found.")
    r = await _get("https://api.open-meteo.com/v1/forecast", {
        "latitude": hit["latitude"], "longitude": hit["longitude"], "timezone": "auto", "forecast_days": 3,
        "current": "temperature_2m,apparent_temperature,weather_code,wind_speed_10m",
        "daily": "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max"})
    where = ", ".join(p for p in (hit.get("name"), hit.get("country")) if p)
    return Result(describe_weather(where, r.json()), untrusted=True)


def guess_symbol(what: str) -> str | None:
    """'USD to LKR' -> 'USDLKR=X', 'NVDA' -> 'NVDA'; a name ('Apple', 'bitcoin') -> None (search it)."""
    if m := _PAIR.match(what):
        return f"{m[1]}{m[2]}=X".upper()
    return what.strip() if _TICKER.match(what.strip()) else None


async def _search_symbol(what: str) -> str | None:
    r = await _get("https://query2.finance.yahoo.com/v1/finance/search",
                   {"q": what, "quotesCount": 3, "newsCount": 0})
    quotes = r.json().get("quotes") or []
    return quotes[0]["symbol"] if quotes else None


async def _chart(sym: str) -> dict | None:
    """The quote's meta, or None if Yahoo has no such symbol."""
    try:
        r = await _get(f"https://query1.finance.yahoo.com/v8/finance/chart/{urllib.parse.quote(sym)}",
                       {"range": "1d", "interval": "1d"})
    except httpx.HTTPStatusError as e:
        if e.response.status_code == 404:
            return None
        raise
    result = (r.json().get("chart") or {}).get("result") or []
    return result[0]["meta"] if result else None


def describe_quote(meta: dict) -> str:
    price, cur = meta["regularMarketPrice"], meta.get("currency", "")
    pct = meta.get("regularMarketChangePercent")
    prev = meta.get("chartPreviousClose") or meta.get("previousClose")
    if pct is None and prev:
        pct = (price - prev) / prev * 100
    change = f", {pct:+.2f}% today" if pct is not None else ""
    tz = meta.get("exchangeTimezoneName") or "UTC"
    try:
        from zoneinfo import ZoneInfo
        when = dt.datetime.fromtimestamp(meta["regularMarketTime"], ZoneInfo(tz))
        asof = f" As of {when:%d %b %H:%M} {tz.split('/')[-1].replace('_', ' ')} time."
    except Exception:
        asof = ""
    sym = meta["symbol"]
    if meta.get("instrumentType") == "CURRENCY" and sym.endswith("=X") and len(sym) == 8:
        return f"1 {sym[:3]} = {price:,.4g} {sym[3:6]}{change}.{asof}"
    name = meta.get("longName") or meta.get("shortName") or sym
    venue = meta.get("fullExchangeName")
    return f"{name} ({sym}{', ' + venue if venue else ''}): {price:,.2f} {cur}{change}.{asof}"


@tool("price", "Stock, crypto or currency price, online.",
      {"what": ("e.g. 'NVDA', 'Apple', 'bitcoin', 'USD to LKR'", True)},
      side_effect=True, summary=lambda a: f"Look up the price of {a.get('what')} online")
async def price(what: str) -> Result:
    sym = guess_symbol(what)
    meta = await _chart(sym) if sym else None
    if meta is None:  # a name, or a guess Yahoo doesn't know ('BTC to USD' is BTC-USD there)
        sym = await _search_symbol(what)
        meta = await _chart(sym) if sym else None
    if meta is None:
        return Result(f"No price found for {what}.")
    return Result(describe_quote(meta), untrusted=True)


@tool("look_up", "Look up a fact you are unsure of, on Wikipedia.", {"query": ("The topic", True)},
      side_effect=True, summary=lambda a: f"Look up '{a.get('query')}' on Wikipedia")
async def look_up(query: str) -> Result:
    try:
        r = await _get("https://en.wikipedia.org/w/rest.php/v1/search/page", {"q": query, "limit": 3})
    except httpx.HTTPStatusError as e:
        if e.response.status_code == 403 and not CONTACT:
            return Result("Wikipedia refused the lookup: set [web] contact (an email or URL) in config.toml.",
                          failed=True)
        raise
    pages = r.json().get("pages") or []
    if not pages:
        return Result(f"Wikipedia has nothing on {query}.")
    s = await _get("https://en.wikipedia.org/api/rest_v1/page/summary/" + urllib.parse.quote(pages[0]["key"]))
    text = s.json().get("extract") or pages[0].get("description") or ""
    if len(text) > FACT_CHARS:
        text = text[:FACT_CHARS].rsplit(". ", 1)[0] + "."
    others = ", ".join(p["title"] for p in pages[1:])
    return Result(f"Wikipedia, {pages[0]['title']}: {text}" + (f"\nOther articles: {others}." if others else ""),
                  untrusted=True)
