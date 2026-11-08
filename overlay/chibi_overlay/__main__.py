import faulthandler

# A native crash (Qt, live2d, GL: access violations seen 2026-10-31, 11-07, 11-08) prints every
# thread's Python stack to stderr, which the agent sends to overlay.log.
faulthandler.enable(all_threads=True)

from .main import main  # noqa: E402

main()
