import datetime as dt

import httpx
import pytest

from chibi_agent import tools
from chibi_agent.persona import system_prompt
from chibi_agent.tools import web
from chibi_agent.tools.runner import Gate, Runner

REG = tools.load_all()
LOOKUPS = ("news", "weather", "price", "look_up")

RSS = """<?xml version="1.0"?><rss><channel>
<item><title>Rates held steady - Reuters</title><pubDate>Tue, 27 Oct 2026 09:00:00 GMT</pubDate>
<source url="https://reuters.com">Reuters</source></item>
<item><title>~^%#@[[PPTV Live]] PAK vs SL Live Ｔｖ</title><pubDate>Tue, 27 Oct 2026 11:00:00 GMT</pubDate></item>
<item><title>Free live stream: how to watch the final</title></item>
<item><title>PAK vs SL ODI: """ + "Every team has two wins apiece as we go into the final weeks. " * 4 + """</title></item>
<item><title>Monsoon arrives early &amp; heavy</title><pubDate>Sun, 25 Oct 2026 12:00:00 GMT</pubDate></item>
</channel></rss>"""

FORECAST = {"current": {"temperature_2m": 29.4, "apparent_temperature": 34.1, "weather_code": 2,
                        "wind_speed_10m": 11.6},
            "daily": {"time": ["2026-10-27", "2026-10-28", "2026-10-29"], "weather_code": [95, 61, 0],
                      "temperature_2m_min": [25.2, 24.8, 25.0], "temperature_2m_max": [31.0, 30.4, 31.6],
                      "precipitation_probability_max": [80, 55, None]}}


def api(seen: list[str]):
    def handler(req: httpx.Request) -> httpx.Response:
        seen.append(str(req.url))
        host, path = req.url.host, req.url.path
        if host == "news.google.com":
            return httpx.Response(200, text=RSS)
        if host == "geocoding-api.open-meteo.com":
            return httpx.Response(200, json={"results": [
                {"name": "Kandy", "country": "United States", "admin1": "Ohio", "country_code": "US",
                 "latitude": 1, "longitude": 1},
                {"name": "Kandy", "country": "Sri Lanka", "admin1": "Central", "admin2": "Kandy District", "country_code": "LK",
                 "latitude": 7.29, "longitude": 80.63}]})
        if host == "api.open-meteo.com":
            return httpx.Response(200, json=FORECAST)
        if path.endswith("/finance/search"):
            return httpx.Response(200, json={"quotes": [{"symbol": "NVDA"}]})
        if "/finance/chart/" in path:
            sym = path.rsplit("/", 1)[1]
            if sym == "NVDA":
                return httpx.Response(200, json={"chart": {"result": [{"meta": {
                    "symbol": "NVDA", "longName": "NVIDIA Corporation", "currency": "USD",
                    "regularMarketPrice": 216.0, "chartPreviousClose": 210.96, "regularMarketTime": 1793044800,
                    "fullExchangeName": "NasdaqGS", "exchangeTimezoneName": "America/New_York"}}]}})
            if sym == "USDLKR=X":
                return httpx.Response(200, json={"chart": {"result": [{"meta": {
                    "symbol": "USDLKR=X", "currency": "LKR", "instrumentType": "CURRENCY",
                    "regularMarketPrice": 332.3534, "regularMarketChangePercent": 0.0662,
                    "regularMarketTime": 1793095416, "exchangeTimezoneName": "Europe/London"}}]}})
            return httpx.Response(404, json={"chart": {"error": {"code": "Not Found"}}})
        if path.endswith("/search/page"):
            return httpx.Response(200, json={"pages": [{"key": "Transistor", "title": "Transistor"},
                                                       {"key": "MOSFET", "title": "MOSFET"}]})
        if "/page/summary/" in path:
            return httpx.Response(200, json={"extract": "A transistor is a semiconductor device. " * 60})
        return httpx.Response(500)
    return handler


@pytest.fixture
def seen(monkeypatch):
    calls: list[str] = []
    monkeypatch.setattr(web, "TRANSPORT", httpx.MockTransport(api(calls)))
    monkeypatch.setattr(web, "HOME", "")
    return calls


def test_lookups_are_confirmed_and_in_their_own_family():
    from chibi_agent.tools.select import FAMILY_OF
    for name in LOOKUPS:
        assert REG[name].side_effect and REG[name].confirm  # the query leaves the PC: Saber says yes first
        assert FAMILY_OF[name] == "lookup"


def test_prompt_tells_her_to_look_up_only_when_lookups_are_listed():
    rule = "look it up online instead of guessing"
    assert rule in system_prompt(tools.listing())
    assert rule not in system_prompt(tools.listing(["open_app", "remember"]))


def test_headlines_drop_spam_strip_the_source_and_say_how_old():
    now = dt.datetime(2026, 10, 27, 12, 0, tzinfo=dt.timezone.utc)
    assert web.headlines(RSS, now) == ["Rates held steady (Reuters, 3 h ago)",
                                       "Monsoon arrives early & heavy (2 days ago)"]


async def test_news_is_untrusted_and_scoped_to_a_week(seen):
    res = await web.news("interest rates")
    assert res.untrusted and res.text.startswith("News about interest rates:")
    assert "when%3A7d" in seen[0] and "gl=US" in seen[0]


async def test_weather_picks_the_place_matching_the_country(seen):
    res = await web.weather("Kandy, Sri Lanka")
    assert "latitude=7.29" in seen[1]
    lines = res.text.splitlines()
    assert lines[0] == "Kandy, Sri Lanka now: 29 degrees (feels 34), partly cloudy, wind 12 km/h."
    assert lines[1] == "Today: 25 to 31 degrees, thunderstorms, 80% chance of rain."
    assert lines[3] == "Thursday: 25 to 32 degrees, clear sky."


async def test_weather_without_a_place_or_home_asks(seen):
    res = await web.weather("")
    assert "Ask Saber which city" in res.text and not seen


@pytest.mark.parametrize("what,sym", [("USD to LKR", "USDLKR=X"), ("usd/lkr", "USDLKR=X"),
                                      ("NVDA", "NVDA"), ("nvidia", None), ("Apple", None)])
def test_guess_symbol(what, sym):
    assert web.guess_symbol(what) == sym


async def test_price_by_name_searches_then_quotes(seen):
    res = await web.price("nvidia")
    assert res.untrusted
    assert res.text.startswith("NVIDIA Corporation (NVDA, NasdaqGS): 216.00 USD, +2.39% today.")
    assert "New York time" in res.text


async def test_currency_pair_reads_as_a_rate(seen):
    res = await web.price("USD to LKR")
    assert res.text.startswith("1 USD = 332.4 LKR, +0.07% today.")
    assert len(seen) == 1  # no search needed


async def test_unknown_ticker_falls_back_to_search(seen):
    res = await web.price("NVDIA")  # looks like a ticker, Yahoo 404s, the search finds NVDA
    assert "NVIDIA Corporation" in res.text


async def test_look_up_trims_to_whole_sentences(seen):
    res = await web.look_up("who invented the transistor")
    assert res.untrusted
    first, others = res.text.split("\n")
    assert first.startswith("Wikipedia, Transistor: ") and first.endswith(".")
    assert len(first) < web.FACT_CHARS + 40
    assert others == "Other articles: MOSFET."


async def test_wikipedia_403_without_contact_says_what_to_set(monkeypatch):
    monkeypatch.setattr(web, "CONTACT", "")
    monkeypatch.setattr(web, "TRANSPORT", httpx.MockTransport(lambda r: httpx.Response(403)))
    res = await web.look_up("transistor")
    assert res.failed and "[web] contact" in res.text


def test_user_agent_follows_wikimedia_format(monkeypatch):
    monkeypatch.setattr(web, "CONTACT", "me@example.org")
    assert web.user_agent() == f"ChibiAgent/0.1 (me@example.org) python-httpx/{httpx.__version__}"


async def test_declined_lookup_never_goes_online(seen, tmp_path):
    class No(Gate):
        async def ask(self, tool, args):
            return False
    res = await Runner(No(None), audit_file=tmp_path / "audit.jsonl").run("weather", {"place": "Colombo"})
    assert "declined" in res.text and not seen


async def test_weather_place_hint_can_be_a_district(seen):
    await web.weather("Kandy, Kandy District")
    assert "latitude=7.29" in seen[1]
