"""Start Raphael: runs the agent, which starts Ollama, the overlay and the voice process.

    python chibi.py              # the Python agent
    python chibi.py --agent-rs   # the Rust agent experiment (cargo build --release in agent-rs/)

Each package has its own venv (`uv sync` in agent/, overlay/ and voice/).
"""
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).parent
AGENT = ROOT / "agent"
PY = AGENT / ".venv" / "Scripts" / "python.exe"
RUST = ROOT / "agent-rs" / "target" / "release" / "raphael-agent.exe"

if "--agent-rs" in sys.argv:
    if not RUST.exists():
        sys.exit(f"No Rust agent. Run:  cd {ROOT / 'agent-rs'} && cargo build --release")
    argv, cwd = [str(RUST), "--root", str(ROOT)], ROOT
else:
    if not PY.exists():
        sys.exit(f"No agent venv. Run:  cd {AGENT} && uv sync")
    argv, cwd = [str(PY), "-m", "chibi_agent"], AGENT
try:
    sys.exit(subprocess.call(argv, cwd=cwd))
except KeyboardInterrupt:
    pass
