"""Ollama chat client: streaming, tools, images. Settings come from config [ollama].

`num_ctx` stays fixed (8192): changing it per request reloads the model (28 s
in spike 3). `think` is off: qwen3.5 thinks by default and that costs latency.
"""
from __future__ import annotations

import json
import logging
import re
import time
from collections.abc import AsyncIterator
from dataclasses import dataclass, field

import httpx

log = logging.getLogger(__name__)


@dataclass
class Chunk:
    text: str = ""
    tool_calls: list[dict] = field(default_factory=list)
    done: bool = False
    stats: dict = field(default_factory=dict)


def seconds(keep_alive: str | int | float) -> float:
    """Ollama's keep_alive ("120s", "5m", "1h", 300) in seconds."""
    if isinstance(keep_alive, (int, float)):
        return float(keep_alive)
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*([smh]?)\s*", str(keep_alive))
    if not m:
        return 120.0
    return float(m.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600}[m.group(2)]


class Ollama:
    """`text_model` answers everyday turns; `vision_model` (the same weights with the vision
    projector) loads only for a turn that carries an image, then stays the model until its
    keep-alive runs out, so a screen question and its follow-ups don't reload twice. The two
    never share the GPU: switching unloads the other (2026-11-08: text 3.1 GB VRAM and 5.4 s to
    load, vision 4.0 GB and ~7 s)."""

    def __init__(self, cfg: dict, clock=time.monotonic):
        self.url = cfg["url"]
        self.text_model = cfg["model"]
        self.vision_model = cfg.get("vision_model") or self.text_model
        self.num_ctx = cfg.get("num_ctx", 8192)
        self.keep_alive = cfg.get("keep_alive", "120s")
        self.options = {"num_ctx": self.num_ctx}
        if "temperature" in cfg:
            self.options["temperature"] = cfg["temperature"]
        self._client = httpx.AsyncClient(timeout=httpx.Timeout(300, connect=5))
        self._clock = clock
        self._vision_until = float("-inf")
        self._on_vision = False  # the last request went to the vision model

    @property
    def model(self) -> str:
        """The chat model in use now."""
        return self.vision_model if self._clock() < self._vision_until else self.text_model

    @property
    def models(self) -> list[str]:
        return list(dict.fromkeys([self.text_model, self.vision_model]))

    def use_vision_for_text(self) -> None:
        """The text model is missing: the vision model answers everything (the old setup)."""
        self.text_model = self.vision_model

    async def _pick(self, messages: list[dict]) -> str:
        """The model for this request, unloading the other one when it switches."""
        if self.vision_model != self.text_model and any(m.get("images") for m in messages):
            self._vision_until = self._clock() + seconds(self.keep_alive)
        model = self.model
        vision = model == self.vision_model and self.vision_model != self.text_model
        if vision != self._on_vision:
            other = self.text_model if vision else self.vision_model
            log.info("chat model: %s (unloading %s)", model, other)
            await self._unload_model(other)
            self._on_vision = vision
        if vision:
            self._vision_until = self._clock() + seconds(self.keep_alive)
        return model

    async def chat(self, messages: list[dict], tools: list[dict] | None = None,
                   think: bool = False) -> AsyncIterator[Chunk]:
        body = {"model": await self._pick(messages), "messages": messages, "stream": True, "think": think,
                "keep_alive": self.keep_alive, "options": self.options}
        if tools:
            body["tools"] = tools
        async with self._client.stream("POST", f"{self.url}/api/chat", json=body) as r:
            if r.status_code != 200:
                detail = (await r.aread()).decode(errors="replace")
                raise RuntimeError(f"Ollama {r.status_code}: {detail}")  # surface Ollama's own message
            async for line in r.aiter_lines():
                if not line:
                    continue
                msg = json.loads(line)
                m = msg.get("message", {})
                yield Chunk(text=m.get("content", ""), tool_calls=m.get("tool_calls") or [],
                            done=msg.get("done", False),
                            stats={k: msg[k] for k in ("eval_count", "eval_duration",
                                                        "prompt_eval_count") if k in msg})

    async def complete_json(self, prompt: str, schema: dict) -> dict:
        """One non-streamed answer constrained to `schema` (background jobs, e.g. memory)."""
        r = await self._client.post(f"{self.url}/api/chat", json={
            "model": await self._pick([]), "stream": False, "think": False, "keep_alive": self.keep_alive,
            "format": schema, "options": {**self.options, "temperature": 0.2},
            "messages": [{"role": "user", "content": prompt}]})
        if r.status_code != 200:
            raise RuntimeError(f"Ollama {r.status_code}: {r.text}")
        return json.loads(r.json()["message"]["content"])

    async def warm(self) -> None:
        """Load the model now, so the first question doesn't pay the cold load."""
        try:
            r = await self._client.post(f"{self.url}/api/generate", json={
                "model": self.model, "keep_alive": self.keep_alive, "options": {"num_ctx": self.num_ctx}})
            if r.status_code == 200:
                log.info("%s loaded", self.model)
            else:
                log.warning("could not warm %s: Ollama %s %s", self.model, r.status_code, r.text[:200])
        except httpx.HTTPError as e:
            log.warning("could not warm %s: %s", self.model, e)

    async def missing_models(self, wanted: list[str]) -> list[str]:
        """Which of `wanted` this Ollama server can't see (e.g. the Ollama app's own
        server, started without OLLAMA_MODELS, answering on our port)."""
        r = await self._client.get(f"{self.url}/api/tags")
        r.raise_for_status()
        have = {m["name"] for m in r.json().get("models", [])}
        have |= {n.removesuffix(":latest") for n in have}
        return [w for w in wanted if w not in have and w.removesuffix(":latest") not in have]

    async def loaded(self) -> list[dict]:
        """What Ollama has in memory now (/api/ps: name, size, size_vram, expires_at)."""
        r = await self._client.get(f"{self.url}/api/ps", timeout=5)
        r.raise_for_status()
        return r.json().get("models", [])

    async def unload(self) -> None:
        """Both chat models (whichever is loaded); the next turn starts on the text model."""
        for m in self.models:
            await self._unload_model(m)
        self._vision_until = float("-inf")
        self._on_vision = False

    async def _unload_model(self, model: str) -> None:
        try:
            await self._client.post(f"{self.url}/api/generate", json={"model": model, "keep_alive": 0})
        except httpx.HTTPError as e:
            log.warning("could not unload %s: %s", model, e)

    async def unload_embed(self, model: str) -> None:
        """An embedding model can't go through /api/generate; an empty /api/embed can."""
        await self._client.post(f"{self.url}/api/embed", json={"model": model, "input": [], "keep_alive": 0})

    async def close(self) -> None:
        await self._client.aclose()


_BOUNDARY = re.compile(r"(?<=[.?!])\s+|\n+")


class _SentenceSplitterPy:
    """Feeds streamed text, emits whole sentences as soon as they end.

    A run-on longer than `max_chars` is cut at its last comma or space so TTS
    can start without waiting for a full stop.
    """

    def __init__(self, max_chars: int = 160):
        self.buf = ""
        self.max_chars = max_chars

    def feed(self, text: str) -> list[str]:
        self.buf += text
        out = []
        while True:
            m = _BOUNDARY.search(self.buf)
            if m:
                s, self.buf = self.buf[:m.start()].strip(), self.buf[m.end():]
                if s:
                    out.append(s)
                continue
            if len(self.buf) > self.max_chars:
                cut = max(self.buf.rfind(", ", 0, self.max_chars), self.buf.rfind(" ", 0, self.max_chars))
                if cut > 0:
                    out.append(self.buf[:cut + 1].strip())
                    self.buf = self.buf[cut + 1:].lstrip()
                    continue
            return out

    def flush(self) -> list[str]:
        s, self.buf = self.buf.strip(), ""
        return [s] if s else []


try:  # the same splitter in Rust (native/src/text.rs); the Python one above is the fallback
    from chibi_native import SentenceSplitter
except ImportError:
    SentenceSplitter = _SentenceSplitterPy
