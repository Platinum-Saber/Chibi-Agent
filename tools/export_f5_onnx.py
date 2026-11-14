"""One-time export of F5-TTS (F5TTS_v1_Base + Vocos) to ONNX for the Rust voice (voice-rs).
Python only because F5's sole definition is PyTorch code; nothing here runs at her runtime.

  <voice venv python> tools/export_f5_onnx.py <config.toml> <out_dir> [--fp16] [--fixtures-only]

Run it with the voice venv that has the `f5` extra (Deployments\\Raphael\\voice\\.venv). Writes into out_dir:
  f5_text.onnx   text ids [1, n] (-1 = padding, already n = frames long) -> cond, uncond text embeddings [1, n, 512]
  f5_step.onnx   x, cond mel [1, n, 100], both text embeddings, t [1], cfg [1] -> CFG-combined velocity [1, n, 100]
  vocos.onnx     mel [1, 100, T] -> spectrum real, imag [1, 513, T] (the inverse STFT is done in Rust)
  vocab.txt, f5_meta.json, and fixtures/ (.npy + texts.json) for the Rust parity tests.
Everything but the networks (reference prep, mel, text ids, the Euler loop, the inverse STFT) is done in
Rust and checked against the fixtures. The fixtures hold her voice: out_dir stays outside git.

Self-checks, all printed: the replica of CFM.sample's loop equals CFM.sample for the same seed; the ONNX graphs,
run by onnxruntime at lengths other than the export example, match PyTorch."""
from __future__ import annotations

import argparse
import json
import sys
import time
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(REPO / "voice"), str(REPO / "shared")]
import chibi_voice  # noqa: E402,F401  (OPENBLAS_NUM_THREADS)
import numpy as np  # noqa: E402

ap = argparse.ArgumentParser()
ap.add_argument("config")
ap.add_argument("out")
ap.add_argument("--fp16", action="store_true", help="export f5_text/f5_step in fp16 (on CUDA); Vocos stays fp32")
ap.add_argument("--fixtures-only", action="store_true")
ap.add_argument("--seed", type=int, default=1234)
args = ap.parse_args()
OUT = Path(args.out)
FIX = OUT / "fixtures"
FIX.mkdir(parents=True, exist_ok=True)

vcfg = tomllib.loads(Path(args.config).read_text(encoding="utf-8")).get("voice", {})
from chibi_voice.env import configure, import_f5_api, patch_torchaudio  # noqa: E402

configure(vcfg)
import torch  # noqa: E402
import torch.nn as nn  # noqa: E402

patch_torchaudio()
F5TTS = import_f5_api()
from f5_tts.infer.utils_infer import hop_length, preprocess_ref_audio_text, target_rms, target_sample_rate  # noqa: E402
from f5_tts.model.utils import convert_char_to_pinyin, list_str_to_idx  # noqa: E402

from chibi_voice.tts import MODEL, F5Engine, calm, speakable  # noqa: E402

DEV = "cuda" if args.fp16 else "cpu"
DT = torch.float16 if args.fp16 else torch.float32
NFE, CFG, SWAY = int(vcfg.get("nfe", 8)), 2.0, -1.0
SPEED = float(vcfg.get("speed", 0.90))
REF, REF_TXT = vcfg["reference"], Path(vcfg["reference_text"]).read_text(encoding="utf-8").strip()
LINES = ["Answer. The report is ready.",
         "Notice. You have three meetings today, and the first one starts at ten thirty.",
         "Understood, Saber. I will remind you before the deadline, so there is no need to worry about it.",
         "Hello."]  # under 10 bytes: F5's 0.3x speed rule

t0 = time.perf_counter()
f5 = F5TTS(model=MODEL, device=DEV)
cfm = f5.ema_model.eval()
tr = cfm.transformer
voc = f5.vocoder.eval().float()
tr.to(DT)
print(f"loaded {MODEL} on {DEV} ({DT}) in {time.perf_counter() - t0:.1f}s", flush=True)


class TextEnc(nn.Module):
    """DiT's text encoder (cached per sentence in F5): TextEmbedding.forward with seq_len = n, the cond pass
    and the drop_text pass (same padding mask, all tokens 0). No int() of shapes, so n stays dynamic."""

    def __init__(self, te):
        super().__init__()
        self.te = te

    def forward(self, ids):
        text = ids + 1
        mask = (text == 0).unsqueeze(-1)
        freqs = self.te.freqs_cis[: ids.shape[1], :]

        def enc(t):
            e = self.te.text_embed(t) + freqs
            e = e.masked_fill(mask, 0.0)
            for b in self.te.text_blocks:
                e = b(e).masked_fill(mask, 0.0)
            return e

        return enc(text).float(), enc(torch.zeros_like(text)).float()


class Step(nn.Module):
    """One velocity evaluation with classifier-free guidance, as CFM.sample's fn(t, x) with cfg_infer."""

    def __init__(self, tr):
        super().__init__()
        self.tr = tr

    def forward(self, x, cond, text_c, text_u, t, cfg):
        tr = self.tr
        x, cond, text_c, text_u, t, cfg = (v.to(DT) for v in (x, cond, text_c, text_u, t, cfg))
        te = tr.time_embed(t)
        xc = tr.input_embed(x, cond, text_c)
        xu = tr.input_embed(x, cond, text_u, drop_audio_cond=True)
        h, tt = torch.cat((xc, xu), 0), torch.cat((te, te), 0)
        rope = tr.rotary_embed.forward_from_seq_len(x.shape[1])
        for blk in tr.transformer_blocks:
            h = blk(h, tt, mask=None, rope=rope)
        out = tr.proj_out(tr.norm_out(h, tt))
        p, p0 = torch.chunk(out, 2, 0)
        return (p + (p - p0) * cfg).float()


class VocosSpec(nn.Module):
    """Vocos backbone + ISTFTHead up to the complex spectrum (heads.py ISTFTHead.forward without istft)."""

    def __init__(self, voc):
        super().__init__()
        self.voc = voc

    def forward(self, mel):
        x = self.voc.head.out(self.voc.backbone(mel)).transpose(1, 2)
        mag, p = x.chunk(2, dim=1)
        mag = torch.clip(torch.exp(mag), max=1e2)
        return mag * torch.cos(p), mag * torch.sin(p)


text_enc, step, vspec = TextEnc(tr.text_embed).eval(), Step(tr).eval(), VocosSpec(voc).eval()


def schedule(n: int) -> torch.Tensor:
    t = torch.linspace(0, 1, n + 1, dtype=torch.float32)  # get_epss_timesteps has no preset for 8
    return t + SWAY * (torch.cos(torch.pi / 2 * t) - 1 + t)


# --- reference, as F5 prepares it ------------------------------------------------------------------
ref_wav, ref_text = preprocess_ref_audio_text(REF, REF_TXT, show_info=lambda *a, **k: None)
import torchaudio  # noqa: E402  (patched: soundfile)

audio, sr = torchaudio.load(ref_wav)
if audio.shape[0] > 1:
    audio = audio.mean(0, keepdim=True)
np.save(FIX / "ref_processed.npy", audio[0].numpy())  # after pydub's clip/trim, at the file's rate
rms = float(torch.sqrt(torch.mean(torch.square(audio))))
if rms < target_rms:
    audio = audio * target_rms / rms
if sr != target_sample_rate:
    audio = torchaudio.transforms.Resample(sr, target_sample_rate)(audio)
np.save(FIX / "ref_24k.npy", audio[0].numpy())
with torch.no_grad():
    cond_mel = cfm.mel_spec(audio.to(DEV)).permute(0, 2, 1)  # [1, frames, 100], fp32
np.save(FIX / "ref_mel.npy", cond_mel[0].float().cpu().numpy())
ref_len = audio.shape[-1] // hop_length  # utils_infer: duration and the trim before Vocos
cond_frames = cond_mel.shape[1]  # CFM.sample: the reference mask (centred STFT: len // hop + 1)
if len(ref_text[-1].encode("utf-8")) == 1:
    ref_text = ref_text + " "
engine = F5Engine(REF, REF_TXT, SPEED, NFE)  # only its _fix_duration (no model)


def prepare(line: str):
    text = calm(speakable(line))
    fix = engine._fix_duration(text)
    local_speed = 0.3 if len(text.encode("utf-8")) < 10 else SPEED
    chars = convert_char_to_pinyin([ref_text + text])[0]
    ids = list_str_to_idx([chars], cfm.vocab_char_map)
    if fix is not None:
        duration = int(fix * target_sample_rate / hop_length)
    else:
        duration = ref_len + int(ref_len / len(ref_text.encode("utf-8")) * len(text.encode("utf-8")) / local_speed)
    duration = max(duration, max(ids.shape[1], cond_frames) + 1)
    return text, chars, ids, duration, fix


@torch.no_grad()
def sample_replica(ids, duration, y0):
    """CFM.sample(batch 1, mask None, euler, sway, cfg) written out with the export wrappers."""
    n = duration
    cond = torch.zeros(1, n, 100, dtype=torch.float32, device=DEV)
    cond[:, :cond_frames] = cond_mel.float()
    padded = torch.full((1, n), -1, dtype=torch.long)
    padded[:, : min(n, ids.shape[1])] = ids[:, :n]
    tc, tu = text_enc(padded.to(DEV))
    t = schedule(NFE)
    y = y0.clone().float()
    for k in range(NFE):
        v = step(y, cond, tc, tu, t[k : k + 1].to(DEV), torch.tensor([CFG], device=DEV))
        y = y + (t[k + 1] - t[k]).to(DEV) * v
    out = torch.where(torch.arange(n, device=DEV)[None, :, None] < cond_frames, cond, y)
    return padded, out


@torch.no_grad()
def decode(mel_full):
    gen = mel_full.float()[:, ref_len:, :].permute(0, 2, 1)
    wav = voc.decode(gen)
    if rms < target_rms:
        wav = wav * rms / target_rms
    return gen, wav


# --- fixtures and the replica check ---------------------------------------------------------------
texts = []
lines_meta = []
for i, line in enumerate(LINES):
    text, chars, ids, duration, fix = prepare(line)
    torch.manual_seed(args.seed + i)
    y0 = torch.randn(duration, 100, device=DEV, dtype=DT)[None]
    padded, mel = sample_replica(ids, duration, y0)
    with torch.no_grad():  # F5's own loop, same seed: the replica must match it
        ref_out, _ = cfm.sample(cond=audio.to(DEV), text=[chars], duration=duration, steps=NFE, cfg_strength=CFG,
                                sway_sampling_coef=SWAY, seed=args.seed + i)
    diff = float((ref_out.float() - mel.float()).abs().max())
    gen, wav = decode(mel)
    print(f"line {i}: {duration} frames, replica vs CFM.sample max |diff| {diff:.2e}", flush=True)
    for name, arr in (("ids", padded[0].numpy().astype(np.int64)), ("y0", y0[0].float().cpu().numpy()),
                      ("mel", mel[0].float().cpu().numpy()), ("gen", gen[0].cpu().numpy()), ("wav", wav[0].cpu().numpy())):
        np.save(FIX / f"line{i}_{name}.npy", arr)
    lines_meta.append({"line": line, "text": text, "duration": duration, "fix_duration": fix,
                       "chars": len(chars), "replica_max_diff": diff})

# the text front end, for the Rust port (her stock lines and edge cases; no private text)
from chibi_voice.clips import ALL_LINES  # noqa: E402

corpus = list(dict.fromkeys(ALL_LINES + LINES + [
    "Hello,world. It's 10:30 am; the price is $4.99 (2.77%).", "Answer.The   report  is ready!",
    "“Quoted” and ‘single’ — dash… ellipsis?!", "Lv. 99, km/h, 3.14, 1,000,000 and 2026.", "e.g. U.S.A. don't won't",
    "Temperature: -5°C, +2.77% vs. 21-29 Nov.", "qwen3.5 GPU 8GB RTX 4060", "café naïve résumé"]))
texts = [{"raw": s, "speakable": speakable(s), "calm": calm(speakable(s)),
          "chars": convert_char_to_pinyin([s])[0],
          "ids": [cfm.vocab_char_map.get(c, 0) for c in convert_char_to_pinyin([s])[0]]} for s in corpus]
(FIX / "texts.json").write_text(json.dumps(texts, ensure_ascii=False, indent=0), encoding="utf-8")

vocab = sorted(cfm.vocab_char_map.items(), key=lambda kv: kv[1])
(OUT / "vocab.txt").write_text("".join(c + "\n" for c, _ in vocab), encoding="utf-8")
meta = {"model": MODEL, "vocoder": "charactr/vocos-mel-24khz", "dtype": "fp16" if args.fp16 else "fp32",
        "sample_rate": target_sample_rate, "hop": hop_length, "n_fft": 1024, "n_mels": 100, "nfe": NFE, "cfg": CFG,
        "sway": SWAY, "speed": SPEED, "target_rms": target_rms, "ref_rms": rms, "ref_rate": sr, "ref_len": ref_len, "cond_frames": cond_frames,
        "ref_text": ref_text, "vocab_size": len(vocab), "seed": args.seed, "lines": lines_meta,
        "schedule": schedule(NFE).tolist(), "torch": torch.__version__}

# --- export -----------------------------------------------------------------------------------------
if not args.fixtures_only:
    n_ex = 300  # example length; the checks below run other lengths
    ex_ids = torch.full((1, n_ex), -1, dtype=torch.long, device=DEV)
    ex_ids[:, :120] = 5
    with torch.no_grad():
        tc, tu = text_enc(ex_ids)
    ex = dict(x=torch.randn(1, n_ex, 100, device=DEV), cond=torch.randn(1, n_ex, 100, device=DEV))
    sfx = ""
    jobs = [(text_enc, (ex_ids,), f"f5_text{sfx}.onnx", ["ids"], ["text_cond", "text_uncond"],
             {"ids": {1: "n"}, "text_cond": {1: "n"}, "text_uncond": {1: "n"}}),
            (step, (ex["x"], ex["cond"], tc, tu, torch.tensor([0.5], device=DEV), torch.tensor([CFG], device=DEV)),
             f"f5_step{sfx}.onnx", ["x", "cond", "text_cond", "text_uncond", "t", "cfg"], ["v"],
             {"x": {1: "n"}, "cond": {1: "n"}, "text_cond": {1: "n"}, "text_uncond": {1: "n"}, "v": {1: "n"}})]
    if True:  # Vocos stays fp32 in both
        jobs.append((vspec, (torch.randn(1, 100, 200, device=DEV),), "vocos.onnx", ["mel"], ["real", "imag"],
                     {"mel": {2: "T"}, "real": {2: "T"}, "imag": {2: "T"}}))
    for mod, inputs, name, ins, outs, axes in jobs:
        t = time.perf_counter()
        torch.onnx.export(mod, inputs, str(OUT / name), input_names=ins, output_names=outs, dynamic_axes=axes,
                          opset_version=17, do_constant_folding=True, dynamo=False)
        print(f"exported {name} in {time.perf_counter() - t:.1f}s ({(OUT / name).stat().st_size / 2**20:.0f} MB)", flush=True)
    meta["exported"] = [j[2] for j in jobs]

    # --- the ONNX graphs against PyTorch, through the same loop, at the fixture lengths -----------
    # (fp32 only: this onnxruntime is the CPU build; the fp16 graphs are checked by voice-rs on CUDA)
    import onnxruntime as ort

    so = ort.SessionOptions()
    lines_to_check = [] if args.fp16 else lines_meta
    if lines_to_check:
        s_text = ort.InferenceSession(str(OUT / f"f5_text{sfx}.onnx"), so, providers=["CPUExecutionProvider"])
        s_step = ort.InferenceSession(str(OUT / f"f5_step{sfx}.onnx"), so, providers=["CPUExecutionProvider"])
    s_voc = ort.InferenceSession(str(OUT / "vocos.onnx"), so, providers=["CPUExecutionProvider"])
    npdt = np.float32  # the graphs' inputs and outputs are fp32 either way
    checks = []
    for i, lm in enumerate(lines_to_check):
        ids = np.load(FIX / f"line{i}_ids.npy")[None]
        n = ids.shape[1]
        cond = np.zeros((1, n, 100), npdt)
        cond[:, :cond_frames] = np.load(FIX / "ref_mel.npy")
        tc, tu = s_text.run(None, {"ids": ids})
        y = np.load(FIX / f"line{i}_y0.npy")[None].astype(npdt)
        sch = np.asarray(meta["schedule"], np.float32)
        for k in range(NFE):
            v, = s_step.run(None, {"x": y, "cond": cond, "text_cond": tc, "text_uncond": tu,
                                   "t": sch[k : k + 1].astype(npdt), "cfg": np.asarray([CFG], npdt)})
            y = (y + (sch[k + 1] - sch[k]).astype(npdt) * v).astype(npdt)
        y[:, :cond_frames] = cond[:, :cond_frames]
        mel_ref = np.load(FIX / f"line{i}_mel.npy")
        gen = y[0, ref_len:].T[None].astype(np.float32)
        re, im = s_voc.run(None, {"mel": gen})
        with torch.no_grad():
            tre, tim = vspec(torch.from_numpy(gen).to(DEV))
            tre, tim = tre.cpu(), tim.cpu()
        c = {"line": i, "frames": n, "mel_max_diff": float(np.abs(y[0].astype(np.float32) - mel_ref).max()),
             "mel_mean_diff": float(np.abs(y[0].astype(np.float32) - mel_ref).mean()),
             "vocos_spec_max_diff": float(max(np.abs(re - tre.numpy()).max(), np.abs(im - tim.numpy()).max()))}
        checks.append(c)
        print(f"onnx line {i} ({n} frames): mel max {c['mel_max_diff']:.2e} mean {c['mel_mean_diff']:.2e}, "
              f"vocos spectrum max {c['vocos_spec_max_diff']:.2e}", flush=True)
    meta["onnx_checks"] = checks

(OUT / "f5_meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
print("done", OUT)
