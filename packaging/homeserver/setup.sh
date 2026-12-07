#!/usr/bin/env bash
# Raphael's Ollama on the home server (Ubuntu, as the login user, no sudo).
# Idempotent: run it again after a change. From Windows:
#   scp -o HostKeyAlias=192.168.1.10 packaging\homeserver\setup.sh hanzo@169.254.10.1:raphael-setup.sh
#   ssh -o HostKeyAlias=192.168.1.10 hanzo@169.254.10.1 'bash raphael-setup.sh'
#
# - installs Ollama $OLLAMA_VERSION into ~/ollama (checked against the release's sha256sum.txt)
# - runs it as the user unit raphael-ollama.service on 127.0.0.1:11435 only (Ollama has no
#   authentication; the agent reaches it through its own SSH tunnel)
# - keeps it running without a login (linger)
# - stops colibri's home-colibri.service, which holds most of the 4 GB card (its files stay)
# - makes sure the models Raphael routes here exist
set -euo pipefail

OLLAMA_VERSION="${OLLAMA_VERSION:-0.40.10}"
PORT="${PORT:-11435}"
OLLAMA_DIR="$HOME/ollama"
MODELS_DIR="$HOME/ollama-models"
UNIT_DIR="$HOME/.config/systemd/user"
UNIT="raphael-ollama.service"
TEXT_GGUF="${TEXT_GGUF:-$HOME/ollama-dl/qwen3.5-text-4b.gguf}"   # copied from the laptop's blob
VISION="${VISION:-0}"                                            # 1: also pull qwen3.5:4b

say() { printf '== %s\n' "$*"; }

# 1. Ollama binary
have=""
[ -x "$OLLAMA_DIR/bin/ollama" ] && have="$("$OLLAMA_DIR/bin/ollama" --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | tail -1 || true)"
if [ "$have" != "$OLLAMA_VERSION" ]; then
    say "installing Ollama $OLLAMA_VERSION (have: ${have:-none})"
    tmp="$(mktemp -d)"
    base="https://github.com/ollama/ollama/releases/download/v$OLLAMA_VERSION"
    curl -fsSL -o "$tmp/ollama-linux-amd64.tar.zst" "$base/ollama-linux-amd64.tar.zst"
    curl -fsSL -o "$tmp/sha256sum.txt" "$base/sha256sum.txt"
    (cd "$tmp" && grep -E '(\./)?ollama-linux-amd64\.tar\.zst$' sha256sum.txt | sed 's# \./# #' | sha256sum -c -)
    rm -rf "$OLLAMA_DIR.new" && mkdir -p "$OLLAMA_DIR.new"
    tar --zstd -xf "$tmp/ollama-linux-amd64.tar.zst" -C "$OLLAMA_DIR.new"
    rm -rf "$OLLAMA_DIR" && mv "$OLLAMA_DIR.new" "$OLLAMA_DIR"
    rm -rf "$tmp"
else
    say "Ollama $have already installed"
fi

# 2. colibri off (it holds ~2.9 of the 4 GB); its files and unit stay, `systemctl --user enable --now home-colibri` brings it back
if systemctl --user cat home-colibri.service >/dev/null 2>&1; then
    systemctl --user stop home-colibri.service || true
    systemctl --user disable home-colibri.service 2>/dev/null || true   # a unit with no [Install] is "static": stopping is enough
    say "home-colibri.service stopped and disabled"
fi

# 3. the unit
mkdir -p "$UNIT_DIR" "$MODELS_DIR"
cat > "$UNIT_DIR/$UNIT.tmp" <<EOF
[Unit]
Description=Ollama for Raphael (Chibi-Agent), loopback only; the agent tunnels in over SSH
After=network-online.target

[Service]
ExecStart=$OLLAMA_DIR/bin/ollama serve
Environment=OLLAMA_HOST=127.0.0.1:$PORT
Environment=OLLAMA_MODELS=$MODELS_DIR
Environment=OLLAMA_FLASH_ATTENTION=1
Environment=OLLAMA_MAX_LOADED_MODELS=2
Environment=OLLAMA_NUM_PARALLEL=1
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
EOF
if ! cmp -s "$UNIT_DIR/$UNIT.tmp" "$UNIT_DIR/$UNIT" 2>/dev/null; then
    mv "$UNIT_DIR/$UNIT.tmp" "$UNIT_DIR/$UNIT"
    systemctl --user daemon-reload
    systemctl --user restart "$UNIT" 2>/dev/null || true
    say "$UNIT written"
else
    rm "$UNIT_DIR/$UNIT.tmp"
fi
systemctl --user enable --now "$UNIT" >/dev/null 2>&1
say "$UNIT: $(systemctl --user is-active "$UNIT")"

# 4. linger: the user's units run from boot, without a login
if [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" != "yes" ]; then
    if loginctl enable-linger "$USER" 2>/dev/null; then say "linger enabled"
    else say "LINGER NOT ENABLED: run once:  sudo loginctl enable-linger $USER"; fi
else
    say "linger already on"
fi

# 5. models
export OLLAMA_HOST="127.0.0.1:$PORT"
O="$OLLAMA_DIR/bin/ollama"
for _ in $(seq 1 30); do curl -sf "http://127.0.0.1:$PORT/api/version" >/dev/null && break; sleep 1; done
if ! "$O" list | grep -q '^qwen3.5-text:4b '; then
    [ -f "$TEXT_GGUF" ] || { echo "qwen3.5-text:4b is missing and $TEXT_GGUF is not here: copy the laptop's blob first" >&2; exit 1; }
    printf 'FROM %s\nTEMPLATE {{ .Prompt }}\nRENDERER qwen3.5\nPARSER qwen3.5\nPARAMETER presence_penalty 1.5\nPARAMETER temperature 1\nPARAMETER top_k 20\nPARAMETER top_p 0.95\n' "$TEXT_GGUF" > "$HOME/.raphael-text.Modelfile"
    "$O" create qwen3.5-text:4b -f "$HOME/.raphael-text.Modelfile"
fi
"$O" list | grep -q '^nomic-embed-text:latest ' || "$O" pull nomic-embed-text >/dev/null   # progress bars: errors still reach stderr
if [ "$VISION" = 1 ]; then "$O" list | grep -q '^qwen3.5:4b ' || "$O" pull qwen3.5:4b >/dev/null; fi
say "models:"; "$O" list
