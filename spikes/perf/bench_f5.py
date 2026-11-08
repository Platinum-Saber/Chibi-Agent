"""F5 load and synthesis benchmark through the voice package's own `Tts` (dev source).
  <voice venv python> bench_f5.py <label> <config.toml> <out_dir>
Run it with the deployed voice venv (it has the f5 extra); the dev `voice/` source is put first
on sys.path, so edits to tts.py / env.py are what's measured. Prints JSON and writes
<out_dir>/<label>.json plus the rendered lines (<label>_<n>.wav, fixed seed) for listening.
The renders are her cloned voice: keep out_dir outside git (ChibiAgent\\voice\\bench)."""
import ctypes
import ctypes.wintypes as w
import json
import os
import random
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "voice"))
sys.path.insert(1, str(HERE.parents[1] / "shared"))

label, cfg_path, out_dir = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
out_dir.mkdir(parents=True, exist_ok=True)
LINES = ["Answer. The report is ready.",
         "Notice. You have three meetings today, and the first one starts at ten thirty.",
         "Understood, Saber. I will remind you before the deadline, so there is no need to worry about it."]


class PMC(ctypes.Structure):
    _fields_ = [("cb", w.DWORD), ("PageFaultCount", w.DWORD)] + [(f"f{i}", ctypes.c_size_t) for i in range(9)]


def private_mb() -> float:
    c = PMC(); c.cb = ctypes.sizeof(c)
    k = ctypes.windll.kernel32
    k.GetCurrentProcess.restype = w.HANDLE
    k.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD]
    k.K32GetProcessMemoryInfo(k.GetCurrentProcess(), ctypes.byref(c), c.cb)
    return round(c.f8 / 2**20)  # PrivateUsage


R = {"label": label, "stages": {}}


def stage(name: str) -> None:
    R["stages"][name] = private_mb()
    print(f"{name:28} private {R['stages'][name]:6} MB", flush=True)


stage("start")
import chibi_voice  # noqa: E402  (sets OPENBLAS_NUM_THREADS)
from chibi_voice.env import configure  # noqa: E402

vcfg = tomllib.loads(cfg_path.read_text(encoding="utf-8")).get("voice", {})
configure(vcfg)
from chibi_voice.tts import Tts  # noqa: E402

tts = Tts(vcfg)
tts.tune("f5", "", tts.speed, tts.nfe)
stage("before load")
import torch  # noqa: E402

# Experiments: BENCH_CUDNN=0 turns cuDNN off, BENCH_CUDNN=bench turns on its autotuner.
R["cudnn"] = os.environ.get("BENCH_CUDNN", "0")  # Tts.load turns it off; "1" undoes that below
if R["cudnn"] != "0":
    import chibi_voice.tts as _t
    _t.F5_CUDNN = True
torch.backends.cudnn.benchmark = R["cudnn"] == "bench"
t0 = time.perf_counter()
tts.load()
R["load_s"] = round(time.perf_counter() - t0, 1)
stage("F5 loaded")
R["vram_peak_mb"] = round(torch.cuda.max_memory_reserved() / 2**20)
R["vram_reserved_mb"] = round(torch.cuda.memory_reserved() / 2**20)
R["heavy_modules"] = sorted({n.split(".")[0] for n in sys.modules} & {
    "wandb", "accelerate", "datasets", "pandas", "matplotlib", "sklearn", "hydra", "transformers"})

import soundfile as sf  # noqa: E402

R["lines"] = []
for i, line in enumerate(LINES):
    random.seed(1234)  # F5 draws its seed from `random` when none is given
    t = time.perf_counter()
    wav, sr = tts.synth(line)
    s = time.perf_counter() - t
    dur = len(wav) / sr
    sf.write(out_dir / f"{label}_{i}.wav", wav, sr)
    R["lines"].append({"audio_s": round(dur, 2), "synth_s": round(s, 2), "rtf": round(s / dur, 3)})
stage("after 3 lines")
R["vram_peak_mb_after_synth"] = round(torch.cuda.max_memory_reserved() / 2**20)
print(json.dumps(R, indent=1))
(out_dir / f"{label}.json").write_text(json.dumps(R, indent=1))
