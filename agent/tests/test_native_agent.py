"""Rust ports of agent logic (native/src/agent.rs) against the Python originals."""
import datetime as dt
import random

import pytest

from chibi_agent import mail_labels as ml, schedulers

native = pytest.importorskip("chibi_native")
RNG = random.Random(11)
WORDS = ["exam", "Quiz", "deadline", "due today", "submission", "hall", "rescheduled", "tomorrow", "tonight", "urgent",
         "please reply", "please let us know", "RSVP", "invoice", "amount due", "bill", "50% off", "sale", "unsubscribe",
         "EN4554", "CS 2010A", "viva", "presentation", "meeting", "lunch", "Hello", "—", ":", "-", "  ", "café", "naïve"]
SENDERS = ["newsletter@x.com", "Promotions@shop.lk", "noreply@github.com", "security@bank.com", "a@accounts.google.com",
           "bob@uni.ac.lk", "notifications@slack.com", "Alice <alice@foo.org>", "deals-team@m.com", "", "x@gitlab.com"]


def _text(n):
    return " ".join(RNG.choice(WORDS) for _ in range(n))


def test_mail_rules_match_python():
    for _ in range(3000):
        m = ml.MailIn("k", "Name", RNG.choice(SENDERS), _text(RNG.randint(0, 6)), _text(RNG.randint(0, 12)))
        assert ml.rules_before(m.sender_addr) == ml._rules_before_py(m.sender_addr)
        assert ml.rules_fallback(m) == ml._rules_fallback_py(m)


PHRASES = ["in 20 minutes", "in an hour", "in 2 hours", "in 1 min", "in 30 secs", "in 3 days", "in a minute", "in 90 minutes",
           "at 6 pm", "6pm", "at 6:30 pm", "6:30pm", "18:00", "at 18:00", "7:45", "at 7:05 am", "12 am", "12pm", "noon",
           "at noon", "midnight", "tomorrow", "tomorrow 9am", "tomorrow at 9am", "9am tomorrow", "today at 9pm", "today 6 am",
           "monday 10am", "monday", "friday at 3pm", "sunday", "on tuesday at 4:15 pm", "tonight", "10 pm tonight",
           "next monday 10am", "next friday", "tomorrow morning", "in half an hour", "this evening", "at 7", "next week",
           "Tomorrow At 9AM", "  at   6 pm  "]
NOWS = [dt.datetime(2026, 11, 9, 19, 30, 12, 345678), dt.datetime(2026, 11, 10, 6, 0), dt.datetime(2026, 11, 15, 23, 59, 59),
        dt.datetime(2026, 12, 31, 11, 59), dt.datetime(2026, 11, 13, 15, 0, 0, 1)]


@pytest.mark.parametrize("now", NOWS)
def test_when_matches_dateparser(now):
    import dateparser
    settings = {"PREFER_DATES_FROM": "future", "RELATIVE_BASE": now, "RETURN_AS_TIMEZONE_AWARE": False}
    known_count = 0
    for p in PHRASES:
        known, t = native.when_parse(p, (now.year, now.month, now.day, now.hour, now.minute, now.second, now.microsecond))
        if not known:
            continue
        known_count += 1
        rs, dp = (dt.datetime(*t) if t else None), dateparser.parse(p, settings=settings)
        if rs != dp and (now.month, now.day) == (12, 31) and rs and rs.date() == now.date() + dt.timedelta(days=1):
            # dateparser's year-end bug: a time that rolls to tomorrow on 31 December lands on
            # 1 December of next year (probed 2026-11-08). Rust says 1 January, which is right.
            assert dp == rs.replace(month=12), (p, now)
            continue
        assert rs == dp, (p, now)
    assert known_count >= 35


def test_parse_when_end_to_end_matches():
    import dateparser  # noqa: F401  (the Python path's own result, for comparison)
    now = NOWS[0]
    for p in PHRASES:
        rs = schedulers.parse_when(p, now)
        saved, schedulers._rs_when = schedulers._rs_when, None
        try:
            py = schedulers.parse_when(p, now)
        finally:
            schedulers._rs_when = saved
        assert rs == py, p
