"""The output stream closes after a quiet spell and opens again for the next sentence."""
import asyncio

import numpy as np

from chibi_voice import player as pl


class FakeStream:
    opened = 0

    def __init__(self, callback=None, **kw):
        self.callback, self.active, self.latency = callback, False, 0.01
        FakeStream.opened += 1

    def start(self):
        self.active = True

    def abort(self):
        self.active = False

    def close(self):
        self.active = False


def test_idle_stream_closes_and_reopens(monkeypatch):
    monkeypatch.setattr(pl.sd, "OutputStream", FakeStream)
    monkeypatch.setattr(pl.sd, "query_devices", lambda kind=None: {"name": "fake"})
    clock = [100.0]
    monkeypatch.setattr(pl.time, "monotonic", lambda: clock[0])
    p = pl.Player()
    p.open()
    assert FakeStream.opened == 1
    clock[0] += 10
    assert not p.close_if_idle(30)  # 10 s quiet: stays open
    clock[0] += 25
    assert p.close_if_idle(30) and p._stream is None  # 35 s quiet: closed
    assert not p.close_if_idle(30)  # already closed

    async def speak():
        task = asyncio.create_task(p.play(np.zeros(240, np.float32), 24000))
        await asyncio.sleep(0)
        p._stream.callback(np.zeros((240, 1), np.float32), 240, None, None)  # PortAudio pulls the samples
        clock[0] += 1
        await task
    asyncio.run(speak())
    assert FakeStream.opened == 2 and p._stream is not None  # reopened for the sentence
    clock[0] += 5
    assert not p.close_if_idle(30)  # just spoke: stays open
