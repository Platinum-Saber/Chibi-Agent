"""Raphael's overlay process: her body on the desktop."""
import os

# One OpenBLAS thread, set before numpy loads: the default commits a 32 MB buffer per
# logical CPU, ~0.5 GB private on this 16-thread laptop, for maths that never needs it
# (measured 2026-11-08).
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
