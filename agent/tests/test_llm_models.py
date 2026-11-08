"""Ollama client: the text model for everyday turns, the vision model for images (llm.py)."""
import json

import httpx
import pytest

from chibi_agent.llm import Ollama, seconds

CFG = {"url": "http://ollama", "model": "qwen3.5-text:4b", "vision_model": "qwen3.5:4b", "keep_alive": "120s"}


class Clock:
    def __init__(self):
        self.t = 1000.0

    def __call__(self):
        return self.t


def _client(cfg=CFG):
    calls = []

    def handle(req: httpx.Request) -> httpx.Response:
        body = json.loads(req.content)
        calls.append((req.url.path, body.get("model"), body.get("keep_alive")))
        if req.url.path == "/api/chat":
            line = json.dumps({"message": {"content": "hi"}, "done": True})
            return httpx.Response(200, content=(line + "\n").encode())
        return httpx.Response(200, json={})

    clock = Clock()
    llm = Ollama(cfg, clock=clock)
    llm._client = httpx.AsyncClient(transport=httpx.MockTransport(handle))
    return llm, calls, clock


async def _chat(llm, messages):
    return [c async for c in llm.chat(messages)]


def _chats(calls):
    return [m for path, m, _ in calls if path == "/api/chat"]


def _unloads(calls):
    return [m for path, m, ka in calls if path == "/api/generate" and ka == 0]


def test_keep_alive_seconds():
    assert seconds("120s") == 120 and seconds("5m") == 300 and seconds("1h") == 3600 and seconds(30) == 30
    assert seconds("90") == 90 and seconds("nonsense") == 120


async def test_text_turns_use_the_text_model():
    llm, calls, _ = _client()
    await _chat(llm, [{"role": "user", "content": "hello"}])
    assert _chats(calls) == ["qwen3.5-text:4b"] and _unloads(calls) == []


async def test_an_image_switches_to_vision_and_it_sticks_until_keep_alive():
    llm, calls, clock = _client()
    await _chat(llm, [{"role": "user", "content": "hello"}])
    await _chat(llm, [{"role": "user", "content": "look", "images": ["b64"]}])
    assert _chats(calls)[-1] == "qwen3.5:4b"
    assert _unloads(calls) == ["qwen3.5-text:4b"]  # never both on the GPU
    clock.t += 60
    await _chat(llm, [{"role": "user", "content": "and the second line?"}])
    assert _chats(calls)[-1] == "qwen3.5:4b"  # follow-up: no reload
    clock.t += 121
    await _chat(llm, [{"role": "user", "content": "thanks"}])
    assert _chats(calls)[-1] == "qwen3.5-text:4b"
    assert _unloads(calls) == ["qwen3.5-text:4b", "qwen3.5:4b"]


async def test_unload_drops_both_and_resets():
    llm, calls, _ = _client()
    await _chat(llm, [{"role": "user", "content": "look", "images": ["b64"]}])
    await llm.unload()
    assert set(_unloads(calls)[-2:]) == {"qwen3.5-text:4b", "qwen3.5:4b"}
    assert llm.model == "qwen3.5-text:4b"


async def test_one_model_config_behaves_as_before():
    llm, calls, _ = _client({"url": "http://ollama", "model": "qwen3.5:4b"})
    await _chat(llm, [{"role": "user", "content": "look", "images": ["b64"]}])
    assert _chats(calls) == ["qwen3.5:4b"] and _unloads(calls) == [] and llm.models == ["qwen3.5:4b"]


async def test_missing_text_model_falls_back_to_vision():
    llm, calls, _ = _client()
    llm.use_vision_for_text()
    await _chat(llm, [{"role": "user", "content": "hello"}])
    assert _chats(calls) == ["qwen3.5:4b"] and llm.models == ["qwen3.5:4b"]
