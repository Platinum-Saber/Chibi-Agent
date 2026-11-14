"""Her voice: F5-TTS cloned from a reference clip (default voice_f, NFE 8, speed 0.90), or one
of Kokoro's preset voices (kokoro-onnx on the CPU, chosen in the Customize window). One
sentence per call. F5 runs in its own worker process (f5_worker.py)."""
from __future__ import annotations

import contextlib
import gc
import importlib.util
import io
import logging
import re
import threading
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


class F5Engine:
    """F5 itself, with torch. It runs in the F5 worker process (f5_worker.py), never in the voice
    process; the text it gets is already speakable and calm."""

    def __init__(self, ref: str, ref_text: str, speed: float, nfe: int):
        self.ref, self.ref_text, self.speed, self.nfe = ref, ref_text, speed, nfe
        self.model = None

    def load(self) -> None:
        if self.model is not None:
            return
        import torch

        from .env import import_f5_api, patch_torchaudio
        patch_torchaudio()
        F5TTS = import_f5_api()

        # cuDNN off for torch (only F5 uses torch): Vocos' convolutions run on torch's own
        # kernels, ~33% faster per sentence on the 4060 Laptop (1.24-1.43 s -> 0.81-0.96 s) and
        # ~125 MB less RAM (spikes/perf/bench_f5.py, 2026-11-08). cuDNN's autotuner didn't help.
        torch.backends.cudnn.enabled = F5_CUDNN
        t0 = time.perf_counter()
        self.model = F5TTS(model=MODEL, device="cuda" if torch.cuda.is_available() else "cpu")
        # The first call also computes and caches the reference conditioning.
        self.synth("Warming up.")
        log.info("%s loaded in %.1fs", MODEL, time.perf_counter() - t0)

    def synth(self, text: str) -> tuple[np.ndarray, int]:
        # F5 print()s the reference and the text on every call; keep that out of the log.
        with contextlib.redirect_stdout(io.StringIO()):
            fix = self._fix_duration(text)
            wav, sr, _ = self.model.infer(self.ref, self.ref_text, text, nfe_step=self.nfe,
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


def onnx_worker_cmd(vcfg: dict) -> list[str] | None:
    """The command for the Rust F5 worker, or None (with a log line) when a piece is missing.
    [voice] f5_onnx_dir: the graphs from tools/export_f5_onnx.py; f5_onnx_ep: trt16ln (TensorRT fp16,
    layer norms fp32: chosen 2026-11-14), trt16, cuda or cpu; f5_worker_exe, onnxruntime_dll,
    tensorrt_dir: found beside the app when unset. CUDA DLLs: the venv's torch/NVIDIA wheels."""
    from .env import cuda_dll_dirs
    root = Path(__file__).resolve().parents[2]
    exe = next((Path(p) for p in [vcfg.get("f5_worker_exe") or "", root / "bin" / "raphael-voice.exe",
                                  root / "voice-rs" / "target" / "release" / "raphael-voice.exe"] if p and Path(p).is_file()), None)
    graphs = Path(vcfg.get("f5_onnx_dir") or "")
    dll = Path(vcfg.get("onnxruntime_dll") or root / "bin" / "onnxruntime.dll")
    trt = vcfg.get("tensorrt_dir") or ""
    for what, path in (("raphael-voice.exe", exe), ("f5_onnx_dir", graphs if (graphs / "f5_step.onnx").is_file() else None),
                       ("onnxruntime_dll", dll if dll.is_file() else None)):
        if path is None:
            log.warning("[voice] f5_engine = onnx but %s is missing: F5 runs on PyTorch", what)
            return None
    dirs = [str(d) for d in cuda_dll_dirs()] + ([trt] if trt else [])
    return [str(exe), "--f5-worker", "--dir", str(graphs), "--ep", vcfg.get("f5_onnx_ep", "trt16ln"),
            "--ort", str(dll), "--cuda-dirs", ";".join(dirs)]


class Tts:
    """The voice process's TTS. Kokoro runs here; F5 runs in a worker process (`self.model` is
    its handle while loaded), so unloading F5 ends that process and returns torch's memory.

    Threads: synth/unload/tune run on the voice's tts thread. An F5 `load` may run on another
    thread (the load takes ~20 s and Kokoro can speak meanwhile): the handle is published only
    when the load finishes, and an unload during the load cancels it."""

    def __init__(self, vcfg: dict, worker_factory=None):
        # config [voice] f5 = false: Kokoro speaks, F5 never loads. F5 also needs the voice
        # package's `f5` extra (torch, f5-tts; not shipped) and a reference clip with its transcript.
        self.f5_on = bool(vcfg.get("f5", True))
        ref, ref_txt = vcfg.get("reference") or "", vcfg.get("reference_text") or ""
        # [voice] f5_engine: "torch" (python -m chibi_voice.f5_worker) or "onnx" (raphael-voice.exe
        # --f5-worker: ONNX Runtime with TensorRT, voice-rs). Without its exe or graphs, torch.
        onnx_cmd = onnx_worker_cmd(vcfg) if self.f5_on and vcfg.get("f5_engine", "torch") == "onnx" else None
        self.f5_engine = "onnx" if onnx_cmd else "torch"
        self.f5_ep = vcfg.get("f5_onnx_ep", "trt16ln")
        if self.f5_on and self.f5_engine == "torch" and importlib.util.find_spec("f5_tts") is None:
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
        if worker_factory is None:
            from .f5_worker import F5Worker
            worker_factory = (lambda: F5Worker(onnx_cmd)) if onnx_cmd else F5Worker
        self._worker_factory = worker_factory
        self.model = None      # the F5 worker, once loaded
        self._pending = None   # an F5 worker still loading
        self._lock = threading.Lock()
        self.kokoro = None     # kokoro_onnx.Kokoro
        self.last_used = time.monotonic()  # last F5 load or sentence (the voice's idle rule)
        self.crashed = False   # the F5 worker ended on its own

    def _f5_args(self) -> tuple:
        return self.ref, self.ref_text, self.speed, self.nfe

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
        if engine == "f5" and self.model is not None:  # a loaded worker takes the new voice now
            try:
                self.model.call("set", *self._f5_args())
            except Exception:
                log.warning("f5 worker did not take the new voice; ending it", exc_info=True)
                self.unload_f5()

    def voice_key(self) -> str:
        """Identifies the voice for the clip cache (changing it re-renders the fixed lines)."""
        from .clips import voice_id
        if self.engine == "kokoro":
            return f"{KOKORO}:{self.kvoice}:{self.speed:g}"
        engine = f"{MODEL}+{RENDER}" + ("+onnx-" + self.f5_ep if self.f5_engine == "onnx" else "")  # torch keeps its old key
        return voice_id(Path(self.ref), self.ref_text, self.speed, self.nfe, engine)

    @property
    def loaded(self) -> bool:
        return (self.kokoro if self.engine == "kokoro" else self.model) is not None

    @property
    def loading(self) -> bool:
        """An F5 worker is starting (on the load thread)."""
        return self._pending is not None

    def load(self) -> None:
        if self.engine == "kokoro":
            self._load_kokoro()
            return
        if self.model is not None or self._pending is not None:  # loaded, or loading (it takes
            return                                                # the newest voice when done)
        t0 = time.perf_counter()
        w = self._worker_factory()
        with self._lock:
            self._pending = w
        sent = self._f5_args()
        try:
            w.start()
            w.call("set", *sent)
            w.call("load")
            if self._f5_args() != sent:  # a voice switch arrived while it loaded
                w.call("set", *self._f5_args())
        except Exception:
            w.close()
            with self._lock:
                cancelled = self._pending is not w
                if not cancelled:
                    self._pending = None
            if cancelled:
                raise TtsUnloaded("F5 load cancelled") from None
            raise
        with self._lock:
            ok = self._pending is w
            if ok:
                self._pending, self.model = None, w
        if not ok:  # unloaded (gaming mode) while it loaded
            w.close()
            raise TtsUnloaded("F5 load cancelled")
        self.last_used = time.monotonic()
        self.crashed = False
        if self.kokoro is not None:  # back to her own voice: drop Kokoro's ~0.3 GB
            self.kokoro = None
            gc.collect()
        log.info("tts %s loaded in %.1fs (worker pid %s)", MODEL, time.perf_counter() - t0, w.pid)

    def _new_kokoro(self):
        if self.kokoro_dir is None:
            raise FileNotFoundError("config [voice] kokoro_dir is not set")
        from kokoro_onnx import Kokoro

        t0 = time.perf_counter()
        k = Kokoro(str(self.kokoro_dir / f"{KOKORO}.onnx"), str(self.kokoro_dir / "voices-v1.0.bin"))
        log.info("tts %s loaded in %.1fs", KOKORO, time.perf_counter() - t0)
        return k

    def _load_kokoro(self) -> None:
        """Kokoro runs on the CPU (onnxruntime): F5's GPU memory is given back while it speaks."""
        if self.model is not None or self._pending is not None:
            self.unload_f5()
        if self.kokoro is None:
            self.kokoro = self._new_kokoro()

    def voices(self) -> list[str]:
        """Kokoro's voice ids (needs it loaded)."""
        return sorted(self.kokoro.get_voices()) if self.kokoro is not None else []

    def can_fallback(self) -> bool:
        """Kokoro can speak while F5 (re)loads."""
        return (self.engine == "f5" and self.kokoro_dir is not None
                and (self.kokoro_dir / f"{KOKORO}.onnx").exists()
                and importlib.util.find_spec("kokoro_onnx") is not None)

    def synth_fallback(self, text: str) -> tuple[np.ndarray, int]:
        """One sentence in Kokoro while F5 is away; Kokoro goes again once F5 is back."""
        k = self.kokoro
        if k is None:
            k = self.kokoro = self._new_kokoro()
        samples, sr = k.create(calm(speakable(text)), voice=self.kvoice, speed=1.0, lang="en-us")
        return np.asarray(samples, dtype=np.float32), int(sr)

    def unload_f5(self) -> None:
        with self._lock:
            pending, self._pending = self._pending, None
            model, self.model = self.model, None
        if pending is not None:
            pending.kill()
            log.info("tts %s load cancelled", MODEL)
        if model is None:
            return
        model.close()
        log.info("tts %s unloaded (worker ended)", MODEL)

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
        from .f5_worker import WorkerGone
        try:
            value, data = model.request("synth", calm(speakable(text)))
            sr = value["sr"]
        except WorkerGone as e:
            log.error("%s", e)
            with self._lock:
                if self.model is model:
                    self.model = None
            model.close()
            self.crashed = True
            raise TtsUnloaded("the F5 worker ended") from e
        self.last_used = time.monotonic()
        return np.frombuffer(data, dtype="<f4").astype(np.float32), int(sr)
