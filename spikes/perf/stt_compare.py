"""Speech-to-text on the Kokoro-rendered test set (raphael-voice.exe make-stt-set), and the scoring all
engines share. Two uses:
  <voice venv python> stt_compare.py py <config.toml> <set dir> <out.json>   faster-whisper as stt.py runs it
  python stt_compare.py score <set dir> <result.json>...                     WER per engine, side by side
A result file is {"engine", "load_s", "private_mb", "clips": [{"file", "text", "ms"}]}."""
import ctypes
import ctypes.wintypes as w
import json
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent

_NUM = {"0": "zero", "1": "one", "2": "two", "3": "three", "4": "four", "5": "five", "6": "six", "7": "seven",
        "8": "eight", "9": "nine", "10": "ten", "30": "thirty"}


_SPELL = {"favourite": "favorite", "colour": "color"}  # US/UK spelling is not an error


def words(s: str) -> list[str]:
    """Lower case, no punctuation, digits as words, 3:30 as three thirty: formatting is not an error."""
    s = s.lower().replace(":", " ").replace("-", " ")
    s = re.sub(r"[^a-z0-9' ]", " ", s)
    return [_SPELL.get(t, _NUM.get(t, t)) for t in s.split()]


def wer(ref: str, hyp: str) -> tuple[int, int]:
    r, h = words(ref), words(hyp)
    d = list(range(len(h) + 1))
    for i in range(1, len(r) + 1):
        prev, d[0] = d[0], i
        for j in range(1, len(h) + 1):
            cur = min(d[j] + 1, d[j - 1] + 1, prev + (r[i - 1] != h[j - 1]))
            prev, d[j] = d[j], cur
    return d[len(h)], len(r)


def private_mb() -> float:
    class PMC(ctypes.Structure):
        _fields_ = [("cb", w.DWORD), ("PageFaultCount", w.DWORD)] + [(f"f{i}", ctypes.c_size_t) for i in range(9)]
    c = PMC(); c.cb = ctypes.sizeof(c)
    k = ctypes.windll.kernel32
    k.GetCurrentProcess.restype = w.HANDLE
    k.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, ctypes.c_void_p, w.DWORD]
    k.K32GetProcessMemoryInfo(k.GetCurrentProcess(), ctypes.byref(c), c.cb)
    return round(c.f8 / 2**20)


def run_py(cfg: Path, set_dir: Path, out: Path) -> None:
    import tomllib
    sys.path[:0] = [str(HERE.parents[1] / "voice"), str(HERE.parents[1] / "shared")]
    import chibi_voice  # noqa: F401  (OPENBLAS_NUM_THREADS)
    import soundfile as sf
    from chibi_voice.env import configure
    vcfg = tomllib.loads(cfg.read_text(encoding="utf-8"))["voice"]
    configure(vcfg)
    from chibi_voice.stt import Stt
    stt = Stt(vcfg.get("stt_model", "small.en"))
    before = private_mb()
    t0 = time.perf_counter()
    stt.load("cuda")
    load_s = time.perf_counter() - t0
    clips = []
    for c in json.loads((set_dir / "set.json").read_text(encoding="utf-8")):
        audio, _ = sf.read(set_dir / c["file"], dtype="float32")
        t = time.perf_counter()
        text = stt.transcribe(audio)
        clips.append({"file": c["file"], "text": text, "ms": round((time.perf_counter() - t) * 1000, 1)})
    out.write_text(json.dumps({"engine": f"faster-whisper ({stt.device})", "load_s": round(load_s, 2),
                               "private_mb": {"before": before, "loaded_and_used": private_mb()}, "clips": clips}, indent=1),
                   encoding="utf-8")


def score(set_dir: Path, results: list[Path]) -> None:
    ref = {c["file"]: c["text"] for c in json.loads((set_dir / "set.json").read_text(encoding="utf-8"))}
    for p in results:
        r = json.loads(p.read_text(encoding="utf-8"))
        errs = toks = 0
        wrong = []
        ms = sorted(c["ms"] for c in r["clips"])
        for c in r["clips"]:
            e, n = wer(ref[c["file"]], c["text"])
            errs, toks = errs + e, toks + n
            if e:
                wrong.append(f'{c["file"]}: {c["text"]!r}')
        print(f'{r["engine"]}: WER {100 * errs / toks:.1f}% ({errs}/{toks} words), clips with errors {len(wrong)}/{len(r["clips"])}, '
              f'load {r["load_s"]} s, ms median {ms[len(ms) // 2]} / max {ms[-1]}, memory {r.get("private_mb")}')
        for line in wrong[:8]:
            print("   ", line)


if __name__ == "__main__":
    if sys.argv[1] == "py":
        run_py(Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]))
    else:
        score(Path(sys.argv[2]), [Path(p) for p in sys.argv[3:]])
