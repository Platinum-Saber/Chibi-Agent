"""Python vs Rust for each ported function (branch rust/everything), in the agent's venv:
    cd agent && uv run --no-sync python ../spikes/perf/bench_rust_modules.py
Each row runs the same realistic input through the Python original and the public (Rust-backed)
function, reporting microseconds per call."""
import datetime as dt
import random
import time

from chibi_agent import briefing as b, llm, mail_labels as ml, memrelief as mr, orchestrator as o, schedulers


def per_call(f, n):
    f()
    t = time.perf_counter()
    for _ in range(n):
        f()
    return (time.perf_counter() - t) / n * 1e6


def row(name, py, rs, n, unit="us"):
    a, c = per_call(py, n), per_call(rs, n)
    print(f"{name:34} python {a:10.1f} {unit}  rust {c:10.1f} {unit}  x{a / c:6.2f}")


now = dt.datetime(2026, 11, 9, 19, 30)
tz = dt.timezone(dt.timedelta(hours=5, minutes=30))
nt = now.replace(tzinfo=tz)
mail = ml.MailIn("k", "Bob", "bob@uni.ac.lk", "Exam hall changed for tomorrow", "Please reply with your index number" * 3)
events = [b.Event("e1", "EXAM: EN4554 Deep Learning", nt + dt.timedelta(hours=20)), b.Event("e2", "Team sync", nt + dt.timedelta(hours=1))]
mails = [b.Mail(f"m{i}", "Alice", "Please confirm the hall", lab, nt) for i, lab in enumerate(["urgent", "reply", "bill", "info"] * 3)]
reply = ("Answer. The capital of Japan is Tokyo, Saber. It has been the capital since 1868, when the emperor moved "
         "there from Kyoto. Shall I look up anything else?")
tokens = [reply[i:i + 4] for i in range(0, len(reply), 4)]

row("mail_labels.rules_fallback", lambda: ml._rules_fallback_py(mail), lambda: ml.rules_fallback(mail), 20000)
# (ported, measured slower or equal, back in Python) row("briefing.compose", lambda: b._compose_py(nt, events, mails), lambda: b.compose(nt, events, mails), 3000)
saved = schedulers._rs_when
schedulers._rs_when = None
import dateparser  # noqa: E402,F401  (loaded once, so the Python row is the per-phrase cost)
py_when = lambda: schedulers.parse_when("tomorrow at 9am", now)  # noqa: E731
a = per_call(py_when, 50)
schedulers._rs_when = saved
c = per_call(lambda: schedulers.parse_when("tomorrow at 9am", now), 5000)
print(f"{'schedulers.parse_when':34} python {a:10.1f} us  rust {c:10.1f} us  x{a / c:6.2f}")


def stream(cls):
    s = cls()
    for t in tokens:
        s.feed(t)
    s.flush()


# (ported, measured slower or equal, back in Python) row("SentenceSplitter, one reply", lambda: stream(llm._SentenceSplitterPy), lambda: stream(llm.SentenceSplitter), 3000)
import re  # noqa: E402
py_urgent = re.compile(o.URGENT.pattern, re.I)
# (ported, measured slower or equal, back in Python) row("URGENT.search (per turn)", lambda: py_urgent.search(reply), lambda: o.URGENT.search(reply), 20000)
procs = mr.snapshot()
# (ported, measured slower or equal, back in Python) row("memrelief.own_stack (~320 procs)", lambda: mr._own_stack_py(procs), lambda: mr.own_stack(procs), 300)
# (ported, measured slower or equal, back in Python) row("memrelief.protected", lambda: mr._protected_py(procs, mr.foreground_pid()), lambda: mr.protected(procs, mr.foreground_pid()), 300)
row("memrelief.window_pids", mr._window_pids_py, mr.window_pids, 300)
row("memrelief.ram_percent", mr._ram_percent_py, mr.ram_percent, 3000)
row("memrelief.ws_mb", lambda: mr._ws_mb_py(procs and next(iter(procs))), lambda: mr.ws_mb(next(iter(procs))), 3000)
