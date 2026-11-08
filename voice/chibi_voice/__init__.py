import os

# One OpenBLAS thread, set before numpy or scipy load. With the default (one per logical CPU,
# 16 here), each library commits a 32 MB buffer per thread: ~0.5 GB for numpy and another
# ~0.5 GB for scipy (pulled in by f5_tts). Voice only does small audio maths in numpy, and
# torch / CTranslate2 / onnxruntime have their own thread pools (measured 2026-11-08).
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
