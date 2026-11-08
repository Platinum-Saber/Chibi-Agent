"""Regex patterns run by Rust (native/src/text.rs `Pattern`, fancy-regex) when it's installed,
else Python's re. Only the parts of re's API the agent uses: search() → match with group(),
sub(repl, text, count), and truthiness."""
from __future__ import annotations

import re

try:
    from chibi_native import Pattern as _Pattern
except ImportError:
    _Pattern = None


class _Match:
    __slots__ = ("_g",)

    def __init__(self, groups: list[str | None]):
        self._g = groups

    def group(self, i: int = 0) -> str | None:
        return self._g[i]


class _Rust:
    __slots__ = ("_p", "pattern")

    def __init__(self, p, pattern: str):
        self._p, self.pattern = p, pattern

    def search(self, text: str) -> _Match | None:
        g = self._p.search(text)
        return _Match(g) if g is not None else None

    def sub(self, repl: str, text: str, count: int = 0) -> str:
        return self._p.sub(repl, text, count)


def compile(pattern: str, flags: int = 0):  # noqa: A001 (re.compile's name, on purpose)
    """Like re.compile; only re.I is understood by the Rust side (anything else stays on re)."""
    if _Pattern is not None and flags & ~re.I == 0:
        try:
            return _Rust(_Pattern(pattern, bool(flags & re.I)), pattern)
        except ValueError:  # a construct fancy-regex doesn't know: Python's re handles it
            pass
    return re.compile(pattern, flags)
