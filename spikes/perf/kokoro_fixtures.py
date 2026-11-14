"""Kokoro through the voice package's own path (kokoro-onnx 0.6.1), as the reference for voice-rs:
baseline numbers and parity fixtures. Run with the voice venv:
  <voice venv python> kokoro_fixtures.py <config.toml> <out_dir> [--label x]
Writes <out_dir>/<label>.json (load time, time per line, private MB) and, in <out_dir>/fixtures/,
phonemes.json (phonemizer output and token ids for a corpus of her stock lines) and line<i>.npy
(Kokoro's audio for the test lines with the default voice). No private text."""
import ctypes
import ctypes.wintypes as w
import json
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parents[1] / "voice"), str(HERE.parents[1] / "shared")]
cfg_path, out = Path(sys.argv[1]), Path(sys.argv[2])
label = sys.argv[sys.argv.index("--label") + 1] if "--label" in sys.argv else "kokoro_py"
(out / "fixtures").mkdir(parents=True, exist_ok=True)


class PMC(ctypes.Structure):
    _fields_ = [("cb", w.DWORD), ("PageFaultCount", w.DWORD)] + [(f"f{i}", ctypes.c_size_t) for i in range(9)]


def private_mb() -> float:
    c = PMC(); c.cb = ctypes.sizeof(c)
    k = ctypes.windll.kernel32
    k.GetCurrentProcess.restype = w.HANDLE
    k.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD]
    k.K32GetProcessMemoryInfo(k.GetCurrentProcess(), ctypes.byref(c), c.cb)
    return round(c.f8 / 2**20)


R = {"label": label, "stages": {"start": private_mb()}}
import chibi_voice  # noqa: E402,F401  (OPENBLAS_NUM_THREADS before numpy, as the voice process does)
import numpy as np  # noqa: E402

from chibi_voice.tts import calm, speakable  # noqa: E402

vcfg = tomllib.loads(cfg_path.read_text(encoding="utf-8")).get("voice", {})
kdir = Path(vcfg["kokoro_dir"])
R["stages"]["before load"] = private_mb()
t0 = time.perf_counter()
from kokoro_onnx import Kokoro  # noqa: E402

k = Kokoro(str(kdir / "kokoro-v1.0.onnx"), str(kdir / "voices-v1.0.bin"))
R["load_s"] = round(time.perf_counter() - t0, 2)
R["stages"]["loaded"] = private_mb()
VOICE, SPEED = "bf_emma", 1.0
LINES = ["Answer. The report is ready.",
         "Notice. You have three meetings today, and the first one starts at ten thirty.",
         "Understood, Saber. I will remind you before the deadline, so there is no need to worry about it.",
         "Hello."]
R["lines"] = []
for i, line in enumerate(LINES):
    text = calm(speakable(line))
    t = time.perf_counter()
    audio, sr = k.create(text, voice=VOICE, speed=SPEED, lang="en-us")
    s = time.perf_counter() - t
    np.save(out / "fixtures" / f"line{i}.npy", np.asarray(audio, np.float32))
    R["lines"].append({"text": text, "audio_s": round(len(audio) / sr, 3), "synth_s": round(s, 3)})
R["stages"]["after lines"] = private_mb()

from chibi_voice.clips import ALL_LINES  # noqa: E402

corpus = list(dict.fromkeys([calm(speakable(s)) for s in ALL_LINES + LINES] + [
    "Hello, world. It's ten thirty; the price is four dollars.", "Quoted \"words\" and (brackets) — dash… done?",
    "Lv. 99, 3.14 and 1,000 people.", "e.g. U.S.A. don't won't can't", "café naïve résumé"]))
items = []
for s in corpus:
    ph = k.tokenizer.phonemize(s, "en-us")
    items.append({"text": s, "phonemes": ph, "tokens": k.tokenizer.tokenize(ph, limit=None)})
(out / "fixtures" / "phonemes.json").write_text(json.dumps(items, ensure_ascii=False, indent=0), encoding="utf-8")
(out / "fixtures" / "meta.json").write_text(json.dumps({"voice": VOICE, "speed": SPEED, "lines": LINES}, indent=1), encoding="utf-8")
(out / f"{label}.json").write_text(json.dumps(R, indent=1), encoding="utf-8")
print(json.dumps(R, indent=1))
