"""Her voice: F5-TTS cloned from a reference clip (default voice_f, NFE 8, speed 0.90), or one
of Kokoro's preset voices (kokoro-onnx on the CPU, chosen in the Customize window). One
sentence per call."""
from __future__ import annotations

import contextlib
import gc
import importlib.util
import io
import logging
import re
import time
from pathlib import Path

import numpy as np

log = logging.getLogger(__name__)

MODEL = "F5TTS_v1_Base"
RENDER = "tail1"  # how lines are rendered (short-line room below); part of the clip cache key
F5_CUDNN = False  # torch's cuDNN for F5 (see Tts.load)

# F5 sizes a line by its bytes against the reference's (s/byte), with no slack, so short lines
# ("Let's dance.", "Hello, Saber.") lost their last sound (Saber, 2026-10-26). Lines under
# SHORT_S get TAIL_S more room; the silence that leaves is trimmed (keeping TAIL_KEEP_S).
SHORT_S = 2.5
TAIL_S = 0.5  # 0.35 still clipped the "s" of "Let's dance." a little
TAIL_KEEP_S = 0.12


def trim_tail(wav: np.ndarray, sr: int, floor_db: float = -45.0) -> np.ndarray:
    """Drop trailing silence below `floor_db` (re the peak), keeping TAIL_KEEP_S of it."""
    hop = max(1, int(sr * 0.01))
    if len(wav) < hop:
        return wav
    frames = np.sqrt(np.mean(wav[: len(wav) // hop * hop].reshape(-1, hop) ** 2, axis=1))
    loud = np.flatnonzero(frames > np.abs(wav).max() * 10 ** (floor_db / 20))
    if not len(loud):
        return wav
    return wav[: min(len(wav), (loud[-1] + 1) * hop + int(sr * TAIL_KEEP_S))]


_CALM = [(re.compile(r"[!?]*!+[!?]*"), lambda m: "?" if "?" in m.group() else "."),
         (re.compile(r"\.{2,}|…"), lambda m: "."), (re.compile(r"\s+"), lambda m: " ")]


def calm(text: str) -> str:
    """Raphael speaks evenly: F5 reads '!' as excitement (pitch jumps, a smeared ending
    in the voice audition), so exclamations become full stops before synthesis."""
    for pat, rep in _CALM:
        text = pat.sub(rep, text)
    return text.strip()


def _clock(m: re.Match) -> str:
    h, mm = m.group(1), m.group(2)
    return f"{h} o'clock" if mm == "00" else f"{h} oh {mm[1]}" if mm[0] == "0" else f"{h} {mm}"


def _money(m: re.Match) -> str:
    whole, cents = m.group(1), int(m.group(2))
    s = f"{whole} dollar{'' if whole == '1' else 's'}"
    return f"{s} {cents} cent{'' if cents == 1 else 's'}" if cents else s


def _point(m: re.Match) -> str:
    return m.group(1) + "".join(" point " + " ".join(part) for part in m.group(2).split(".")[1:])


_ONES = ("zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen "
         "fifteen sixteen seventeen eighteen nineteen").split()
_TENS = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()
_SCALES = ((10**12, "trillion"), (10**9, "billion"), (10**6, "million"), (1000, "thousand"))


def words(n: int) -> str:
    """186 -> 'one hundred eighty six'. No hyphens: F5 reads 'forty-nine' as 'forty, nine'."""
    if n < 20:
        return _ONES[n]
    if n < 100:
        return _TENS[n // 10] + (" " + _ONES[n % 10] if n % 10 else "")
    if n < 1000:
        return _ONES[n // 100] + " hundred" + (" " + words(n % 100) if n % 100 else "")
    for size, name in _SCALES:
        if n >= size:
            return words(n // size) + " " + name + (" " + words(n % size) if n % size else "")
    return str(n)


def _year(n: int) -> str:
    """1947 -> 'nineteen forty seven', 2026 -> 'twenty twenty six', 2005 -> 'two thousand five'."""
    hi, lo = divmod(n, 100)
    if lo == 0:
        return words(n) if n % 1000 == 0 else words(hi) + " hundred"
    if hi % 10 == 0 and lo < 10:
        return words(n)
    return words(hi) + " " + (words(lo) if lo >= 10 else "oh " + words(lo))


_ORD = {"one": "first", "two": "second", "three": "third", "five": "fifth", "eight": "eighth",
        "nine": "ninth", "twelve": "twelfth"}


def _ordinal(m: re.Match) -> str:
    w = words(int(m.group(1)))
    head, _, last = w.rpartition(" ")
    last = _ORD.get(last) or (last[:-1] + "ieth" if last.endswith("y") else last + "th")
    return (head + " " if head else "") + last


def _number(m: re.Match) -> str:
    digits = m.group(0).replace(",", "")
    n = int(digits)
    if len(digits) > 1 and digits[0] == "0":  # '06 Nov', '007': as written, digit by digit past the zeros
        return words(n) if len(digits) <= 2 else " ".join(_ONES[int(d)] for d in digits)
    if "," not in m.group(0) and 1100 <= n <= 2099 and len(digits) == 4:
        return _year(n)
    return words(n)


_MONTHS = {"jan": "January", "feb": "February", "mar": "March", "apr": "April", "jun": "June", "jul": "July",
           "aug": "August", "sep": "September", "sept": "September", "oct": "October", "nov": "November",
           "dec": "December"}
_CURRENCY = {"USD": "US dollars", "EUR": "euros", "GBP": "pounds", "LKR": "rupees", "INR": "rupees",
             "JPY": "yen", "AUD": "Australian dollars", "CAD": "Canadian dollars", "CNY": "yuan"}

_ONE = {"US dollars": "US dollar", "euros": "euro", "pounds": "pound", "rupees": "rupee",
        "Australian dollars": "Australian dollar", "Canadian dollars": "Canadian dollar"}


def _currency(m: re.Match) -> str:
    name = _CURRENCY[m[2]]
    return f"{m[1]} {_ONE.get(name, name) if m[1] == '1' else name}"


# Units after a number, as said (F5 spells 'km/h' and 'GB' letter by letter, or guesses).
_UNITS = {"km/h": "kilometres per hour", "kmh": "kilometres per hour", "kph": "kilometres per hour",
          "mph": "miles per hour", "KB/s": "kilobytes per second", "MB/s": "megabytes per second",
          "GB/s": "gigabytes per second", "kbps": "kilobits per second", "Mbps": "megabits per second",
          "Gbps": "gigabits per second", "°C": "degrees Celsius", "°F": "degrees Fahrenheit", "°": "degrees",
          "GHz": "gigahertz", "MHz": "megahertz", "TB": "terabytes", "GB": "gigabytes", "GiB": "gigabytes",
          "MB": "megabytes", "MiB": "megabytes", "KB": "kilobytes", "kB": "kilobytes", "km": "kilometres",
          "cm": "centimetres", "mm": "millimetres", "kg": "kilograms", "ms": "milliseconds",
          "am": "A M", "AM": "A M", "pm": "P M", "PM": "P M"}
_UNIT_ONE = {"degrees": "degree", "kilometres": "kilometre", "miles": "mile", "kilobytes": "kilobyte",
             "megabytes": "megabyte", "gigabytes": "gigabyte", "terabytes": "terabyte", "kilobits": "kilobit",
             "megabits": "megabit", "gigabits": "gigabit", "centimetres": "centimetre", "millimetres": "millimetre",
             "kilograms": "kilogram", "milliseconds": "millisecond"}


def _unit(m: re.Match) -> str:
    said = _UNITS[m[2]]
    if m[1] == "1" and not m.string[: m.start()].endswith("point "):
        first, _, rest = said.partition(" ")
        said = " ".join(p for p in (_UNIT_ONE.get(first, first), rest) if p)
    return f"{m[1]} {said}"


_SPEAK = [(re.compile(r"\$(\d[\d,]*)\.(\d\d)\b"), _money),           # $4.99 -> 4 dollars 99 cents
          (re.compile(r"\b(\d{1,2}):(\d\d)\b"), _clock),               # 10:30 -> 10 30, 9:05 -> 9 oh 5
          (re.compile(r"(\d[\d,]*)((?:\.\d+)+)"), _point),             # 3.14 -> 3 point 1 4, 2.1.3 too
          (re.compile(r"(\d+)\s*(" + "|".join(sorted(map(re.escape, _UNITS), key=len, reverse=True))
                      + r")(?![A-Za-z/\d])"), _unit),                    # 4 km/h -> 4 kilometres per hour
          # quotes around words: F5 read 'assets' oddly; apostrophes inside words (you've) stay
          (re.compile(r"(?<!\w)['‘’\"“”]|['‘’\"“”](?!\w)"), ""),
          (re.compile(r"(\d)\s*-\s*(?=\d)"), r"\1 to "),               # 21-29 -> 21 to 29
          (re.compile(r"(?<![\w.])-(?=\d)"), "minus "),                # -5 degrees
          (re.compile(r"(?<![\w.])\+(?=\d)"), "plus "),                # +2.77%
          (re.compile(r"\s*%"), " percent"),
          (re.compile(r"\b(\d+) ?(" + "|".join(_CURRENCY) + r")\b"), _currency),
          (re.compile(r"\s+=\s+"), " equals "),                          # 1 USD = 332.5 LKR
          (re.compile(r"\b(\d{1,2}) (" + "|".join(_MONTHS) + r")\b", re.I),
           lambda m: f"{m[1]} {_MONTHS[m[2].lower()]}"),               # 06 Nov -> 6 November
          (re.compile(r"(?<=[A-Za-z])(?=\d)"), " "),                   # qwen3 -> qwen 3
          (re.compile(r"\b(\d+)(?:st|nd|rd|th)\b"), _ordinal),         # 21st -> twenty-first
          (re.compile(r"\d{1,3}(?:,\d{3})+(?!\d)|\d+"), _number),      # 186 -> one hundred eighty six
          # F5 pauses at a hyphen: 'forty-nine' had a 0.25 s gap in 3 takes of 3, 'forty nine' none
          (re.compile(r"(?<=[A-Za-z])-(?=[A-Za-z])"), " ")]


def speakable(text: str) -> str:
    """Numbers and symbols as they're said, in words. Both engines read the '.' in 3.5 as a full
    stop ("three. five", Kokoro's phonemes show it) and the ':' in 10:30 as a break. And F5 sizes
    each line by its length in bytes: '186.64 USD, 2.77%' is 17 bytes for about 20 syllables, so a
    line full of digits came out fast, crammed and noisy (the Nvidia price, 2026-11-09). In words
    the length matches what is said."""
    for pat, rep in _SPEAK:
        text = pat.sub(rep, text)
    return text


class TtsUnloaded(RuntimeError):
    pass


class _NoProgress:
    """Stands in for the `tqdm` module F5 takes as `progress`, without the progress bars."""

    @staticmethod
    def tqdm(*args, **kwargs):
        from tqdm import tqdm
        return tqdm(*args, **{**kwargs, "disable": True})


KOKORO = "kokoro-v1.0"


def reference_text(wav: Path) -> str:
    """The transcript beside a reference clip: same stem .txt, else the stem without its last
    `_suffix` (ref_06_clean.wav -> ref_06.txt)."""
    for cand in (wav.with_suffix(".txt"), wav.with_name(wav.stem.rsplit("_", 1)[0] + ".txt")):
        if cand.exists():
            return cand.read_text(encoding="utf-8").strip()
    raise FileNotFoundError(f"no transcript .txt beside {wav}")


class Tts:
    def __init__(self, vcfg: dict):
        # config [voice] f5 = false: Kokoro speaks, F5 never loads. F5 also needs the voice
        # package's `f5` extra (torch, f5-tts; not shipped) and a reference clip with its transcript.
        self.f5_on = bool(vcfg.get("f5", True))
        ref, ref_txt = vcfg.get("reference") or "", vcfg.get("reference_text") or ""
        if self.f5_on and importlib.util.find_spec("f5_tts") is None:
            log.warning("[voice] f5 is on but F5-TTS isn't installed (uv sync --extra f5): Kokoro speaks")
            self.f5_on = False
        if self.f5_on and not (ref and ref_txt and Path(ref).exists() and Path(ref_txt).exists()):
            log.warning("[voice] f5 is on but reference / reference_text aren't set or found: Kokoro speaks")
            self.f5_on = False
        self.default_ref = str(Path(ref)) if ref else ""
        self.default_ref_text = Path(ref_txt).read_text(encoding="utf-8").strip() if self.f5_on else ""
        self.ref, self.ref_text = self.default_ref, self.default_ref_text
        self.speed = float(vcfg.get("speed", 0.90))
        self.nfe = int(vcfg.get("nfe", 8))
        self.kokoro_dir = Path(vcfg.get("kokoro_dir", "")) if vcfg.get("kokoro_dir") else None
        self.engine = "f5" if self.f5_on else "kokoro"
        self.kvoice = "bf_emma"
        if not self.f5_on:
            self.speed = 1.0  # config's 0.90 is F5's; it drags in Kokoro
        self.model = None   # F5
        self.kokoro = None  # kokoro_onnx.Kokoro

    def tune(self, engine: str, voice: str, speed: float, nfe: int) -> None:
        """Switch voice; the caller (re)loads afterwards. Unknown files leave the old voice.
        With F5 off in config.toml, an F5 choice (saved or from Customize) becomes Kokoro."""
        if engine == "f5" and not self.f5_on:
            engine, voice, speed = "kokoro", "", max(float(speed), 1.0)
        if engine == "kokoro":
            self.kvoice = voice or self.kvoice
        else:
            if voice and Path(voice).exists():
                self.ref_text = reference_text(Path(voice))
                self.ref = str(Path(voice))
            elif not voice:
                self.ref, self.ref_text = self.default_ref, self.default_ref_text
        self.engine = engine
        self.speed = min(2.0, max(0.5, float(speed)))
        self.nfe = min(64, max(4, int(nfe)))

    def voice_key(self) -> str:
        """Identifies the voice for the clip cache (changing it re-renders the fixed lines)."""
        from .clips import voice_id
        if self.engine == "kokoro":
            return f"{KOKORO}:{self.kvoice}:{self.speed:g}"
        return voice_id(Path(self.ref), self.ref_text, self.speed, self.nfe, f"{MODEL}+{RENDER}")

    @property
    def loaded(self) -> bool:
        return (self.kokoro if self.engine == "kokoro" else self.model) is not None

    def load(self) -> None:
        if self.engine == "kokoro":
            self._load_kokoro()
            return
        if self.kokoro is not None:  # back to her own voice: drop Kokoro's ~0.3 GB
            self.kokoro = None
            gc.collect()
        if self.model is not None:
            return
        import torch

        from .env import import_f5_api, patch_torchaudio
        patch_torchaudio()
        F5TTS = import_f5_api()

        # cuDNN off for torch (only F5 uses torch here; Whisper's CTranslate2 has its own):
        # Vocos' convolutions run on torch's own kernels, ~33% faster per sentence on the 4060
        # Laptop (1.24-1.43 s -> 0.81-0.96 s) and ~125 MB less RAM (spikes/perf/bench_f5.py,
        # 2026-11-08). cuDNN's autotuner (benchmark=True) didn't help.
        torch.backends.cudnn.enabled = F5_CUDNN
        t0 = time.perf_counter()
        self.model = F5TTS(model=MODEL, device="cuda" if torch.cuda.is_available() else "cpu")
        # The first call also computes and caches the reference conditioning.
        self.synth("Warming up.")
        log.info("tts %s loaded in %.1fs", MODEL, time.perf_counter() - t0)

    def _load_kokoro(self) -> None:
        """Kokoro runs on the CPU (onnxruntime): F5's GPU memory is given back while it speaks."""
        if self.model is not None:
            self.unload_f5()
        if self.kokoro is not None:
            return
        if self.kokoro_dir is None:
            raise FileNotFoundError("config [voice] kokoro_dir is not set")
        from kokoro_onnx import Kokoro

        t0 = time.perf_counter()
        self.kokoro = Kokoro(str(self.kokoro_dir / f"{KOKORO}.onnx"), str(self.kokoro_dir / "voices-v1.0.bin"))
        log.info("tts %s loaded in %.1fs", KOKORO, time.perf_counter() - t0)

    def voices(self) -> list[str]:
        """Kokoro's voice ids (needs it loaded)."""
        return sorted(self.kokoro.get_voices()) if self.kokoro is not None else []

    def unload_f5(self) -> None:
        if self.model is None:
            return
        import torch

        self.model = None
        gc.collect()
        torch.cuda.empty_cache()
        log.info("tts %s unloaded", MODEL)

    def unload(self) -> None:
        self.unload_f5()
        if self.kokoro is not None:
            self.kokoro = None
            gc.collect()
            log.info("tts %s unloaded", KOKORO)

    def synth(self, text: str) -> tuple[np.ndarray, int]:
        if self.engine == "kokoro":
            k = self.kokoro
            if k is None:
                raise TtsUnloaded("tts is unloaded")
            samples, sr = k.create(calm(speakable(text)), voice=self.kvoice, speed=self.speed, lang="en-us")
            return np.asarray(samples, dtype=np.float32), int(sr)
        model = self.model
        if model is None:
            raise TtsUnloaded("tts is unloaded")
        text = calm(speakable(text))
        # F5 print()s the reference and the text on every call; keep that out of the log.
        # (Logging holds its own stream, so log lines from other threads still get through.)
        with contextlib.redirect_stdout(io.StringIO()):
            fix = self._fix_duration(text)
            wav, sr, _ = model.infer(self.ref, self.ref_text, text, nfe_step=self.nfe,
                                     speed=self.speed, show_info=lambda *a, **k: None,
                                     progress=_NoProgress, fix_duration=fix)
        wav = np.asarray(wav, dtype=np.float32)
        return (trim_tail(wav, int(sr)) if fix is not None else wav), int(sr)

    def _fix_duration(self, text: str) -> float | None:
        """F5's total length (reference + line) with room for a short line's last sound, or None
        to let F5 size it. Mirrors F5's own estimate (f5_tts infer_batch_process), measured on
        the reference as F5 prepares it (cached by F5)."""
        n = len(text.encode("utf-8"))
        if n < 10:
            return None  # F5 already slows very short lines to 0.3x: they have room
        from f5_tts.infer.utils_infer import preprocess_ref_audio_text
        import soundfile as sf
        ref, ref_text = preprocess_ref_audio_text(self.ref, self.ref_text, show_info=lambda *a, **k: None)
        ref_s = sf.info(ref).duration
        est = ref_s / len(ref_text.encode("utf-8")) * n / self.speed
        return ref_s + est + TAIL_S if est < SHORT_S else None
