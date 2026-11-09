"""Start Raphael: runs the agent, which starts Ollama, the overlay and the voice process.

    python chibi.py              # the agent config.toml names ([processes] agent, "rust" by default)
    python chibi.py --agent-rs   # the Rust agent (cargo build --release in agent-rs/)
    python chibi.py --agent-py   # the Python agent

Each package has its own venv (`uv sync` in agent/, overlay/ and voice/).
"""
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).parent
AGENT = ROOT / "agent"
PY = AGENT / ".venv" / "Scripts" / "python.exe"
RUST = ROOT / "agent-rs" / "target" / "release" / "raphael-agent.exe"


def configured() -> str:
    import os
    import tomllib
    kind = "rust"
    for f in (ROOT / "config.toml", Path(os.environ.get("APPDATA", "")) / "ChibiAgent" / "config.toml"):
        try:
            kind = tomllib.loads(f.read_text(encoding="utf-8")).get("processes", {}).get("agent", kind)
        except (OSError, ValueError):
            pass
    return kind


rust = "--agent-rs" in sys.argv or ("--agent-py" not in sys.argv and configured() == "rust" and RUST.exists())
if rust:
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
