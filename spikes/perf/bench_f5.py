"""F5 load and synthesis benchmark through the voice package's own `Tts` and its F5 worker
process (dev source); BENCH_INPROC=1 runs F5Engine in this process instead, as before 2026-11-14.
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


def private_mb(pid: int | None = None) -> float:
    """PrivateUsage of this process, or of `pid` (the F5 worker)."""
    c = PMC(); c.cb = ctypes.sizeof(c)
    k = ctypes.windll.kernel32
    k.GetCurrentProcess.restype = k.OpenProcess.restype = w.HANDLE
    k.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD]
    h = k.GetCurrentProcess() if pid is None else k.OpenProcess(0x1000 | 0x0010, False, pid)
    k.K32GetProcessMemoryInfo(h, ctypes.byref(c), c.cb)
    if pid is not None:
        k.CloseHandle(h)
    return round(c.f8 / 2**20)


INPROC = os.environ.get("BENCH_INPROC") == "1"  # F5 in this process, as before 2026-11-14
R = {"label": label, "mode": "inproc" if INPROC else "worker", "stages": {}}
worker_pid = None


def tree_private_mb(pid: int) -> float:
    """`pid` and its children: a venv's python.exe is a launcher that runs the real one as a child."""
    import subprocess
    ps = (f"$p = @({pid}) + @(Get-CimInstance Win32_Process -Filter 'ParentProcessId={pid}' | % ProcessId);"
          "($p | % { (Get-Process -Id $_ -ErrorAction SilentlyContinue).PrivateMemorySize64 } | Measure-Object -Sum).Sum")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True).stdout
    return round(int(out.strip() or 0) / 2**20)


def stage(name: str) -> None:
    R["stages"][name] = {"parent": private_mb()}
    if worker_pid:
        R["stages"][name]["worker"] = tree_private_mb(worker_pid)
    print(f"{name:28} private {R['stages'][name]} MB", flush=True)


stage("start")
import chibi_voice  # noqa: E402  (sets OPENBLAS_NUM_THREADS)
from chibi_voice.env import configure  # noqa: E402

vcfg = tomllib.loads(cfg_path.read_text(encoding="utf-8")).get("voice", {})
configure(vcfg)
from chibi_voice.tts import F5Engine, Tts, calm, speakable  # noqa: E402

tts = Tts(vcfg)
tts.tune("f5", "", tts.speed, tts.nfe)
stage("before load")
t0 = time.perf_counter()
if INPROC:
    eng = F5Engine(*tts._f5_args())
    eng.load()
    synth = lambda text: eng.synth(calm(speakable(text)))  # noqa: E731
else:
    tts.load()
    worker_pid = tts.model.pid
    synth = tts.synth
R["load_s"] = round(time.perf_counter() - t0, 1)
stage("F5 loaded")
if INPROC:
    import torch  # noqa: E402
    R["vram_reserved_mb"] = round(torch.cuda.memory_reserved() / 2**20)
else:
    R |= tts.model.call("stats")
R["torch_in_parent"] = "torch" in sys.modules

import soundfile as sf  # noqa: E402

R["lines"] = []
for i, line in enumerate(LINES):
    random.seed(1234)  # F5 draws its seed from `random` when none is given (worker: its own)
    t = time.perf_counter()
    wav, sr = synth(line)
    s = time.perf_counter() - t
    dur = len(wav) / sr
    sf.write(out_dir / f"{label}_{i}.wav", wav, sr)
    R["lines"].append({"audio_s": round(dur, 2), "synth_s": round(s, 3), "rtf": round(s / dur, 3)})
stage("after 3 lines")
if INPROC:  # the old unload_f5: the model goes, torch and CUDA stay in the process
    import gc
    eng.model = None
    gc.collect()
    torch.cuda.empty_cache()
    stage("F5 unloaded (old way)")
else:
    R["vram_peak_mb_after_synth"] = tts.model.call("stats").get("vram_peak_mb")
    # the worker's own time per line vs the round trip: the pipe's cost
    t = time.perf_counter(); value, data = tts.model.request("synth", calm(speakable(LINES[0]))); inner = value["secs"]
    R["pipe_overhead_ms"] = round((time.perf_counter() - t - inner) * 1000, 2)
    t = time.perf_counter()
    tts.unload_f5()
    R["unload_s"] = round(time.perf_counter() - t, 2)
    worker_pid = None
    stage("F5 unloaded (worker ended)")
print(json.dumps(R, indent=1))
(out_dir / f"{label}.json").write_text(json.dumps(R, indent=1))
