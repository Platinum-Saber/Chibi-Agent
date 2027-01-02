#!/usr/bin/env bash
# Raphael's Ollama on a home server (Linux with systemd, as the login user, no sudo).
# Raphael Studio's Server tab shows these two lines with your server filled in; docs/home-server.md is the guide.
#   scp packaging\homeserver\setup.sh you@homeserver:raphael-setup.sh
#   ssh you@homeserver "bash raphael-setup.sh"
# Run it again after a change: it only does what's missing.
#
# - installs Ollama $OLLAMA_VERSION into ~/ollama (checked against the release's sha256sum.txt)
# - runs it as the user unit raphael-ollama.service on 127.0.0.1:11435 only (Ollama has no
#   authentication; the agent reaches it through its own SSH tunnel)
# - keeps it running without a login (linger)
# - downloads her models: qwen3.5:4b (made into qwen3.5-text:4b, without its vision part) and nomic-embed-text
# VISION=1 keeps qwen3.5:4b too, for reading the screen there (8 GB or more on the card).
set -euo pipefail

OLLAMA_VERSION="${OLLAMA_VERSION:-0.40.10}"
PORT="${PORT:-11435}"
OLLAMA_DIR="$HOME/ollama"
MODELS_DIR="$HOME/ollama-models"
UNIT_DIR="$HOME/.config/systemd/user"
UNIT="raphael-ollama.service"
VISION="${VISION:-0}"
case "$(uname -m)" in
    x86_64) ARCH=amd64 ;;
    aarch64|arm64) ARCH=arm64 ;;
    *) echo "Ollama has no build for $(uname -m)" >&2; exit 1 ;;
esac
for c in curl tar zstd systemctl; do
    command -v "$c" >/dev/null || { echo "$c is missing: install it first (Ubuntu: sudo apt install $c)" >&2; exit 1; }
done

say() { printf '== %s\n' "$*"; }

# 1. Ollama binary
have=""
[ -x "$OLLAMA_DIR/bin/ollama" ] && have="$("$OLLAMA_DIR/bin/ollama" --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | tail -1 || true)"
if [ "$have" != "$OLLAMA_VERSION" ]; then
    say "installing Ollama $OLLAMA_VERSION (have: ${have:-none})"
    tmp="$(mktemp -d)"
    base="https://github.com/ollama/ollama/releases/download/v$OLLAMA_VERSION"
    curl -fsSL -o "$tmp/ollama-linux-$ARCH.tar.zst" "$base/ollama-linux-$ARCH.tar.zst"
    curl -fsSL -o "$tmp/sha256sum.txt" "$base/sha256sum.txt"
    (cd "$tmp" && grep -E "(\./)?ollama-linux-$ARCH\.tar\.zst\$" sha256sum.txt | sed 's# \./# #' | sha256sum -c -)
    rm -rf "$OLLAMA_DIR.new" && mkdir -p "$OLLAMA_DIR.new"
    tar --zstd -xf "$tmp/ollama-linux-$ARCH.tar.zst" -C "$OLLAMA_DIR.new"
    rm -rf "$OLLAMA_DIR" && mv "$OLLAMA_DIR.new" "$OLLAMA_DIR"
    rm -rf "$tmp"
else
    say "Ollama $have already installed"
fi

# 2. the unit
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

# 3. linger: the user's units run from boot, without a login
if [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" != "yes" ]; then
    if loginctl enable-linger "$USER" 2>/dev/null; then say "linger enabled"
    else say "LINGER NOT ENABLED: run once:  sudo loginctl enable-linger $USER"; fi
else
    say "linger already on"
fi

# 4. models
export OLLAMA_HOST="127.0.0.1:$PORT"
O="$OLLAMA_DIR/bin/ollama"
for _ in $(seq 1 30); do curl -sf "http://127.0.0.1:$PORT/api/version" >/dev/null && break; sleep 1; done
has() { "$O" show "$1" >/dev/null 2>&1; }
pull() { has "$1" || { say "downloading $1"; "$O" pull "$1" >/dev/null; }; }   # progress bars: errors still reach stderr
had_full=0; has qwen3.5:4b && had_full=1
if ! has qwen3.5-text:4b; then
    # the same model without its vision part (its second FROM), as packaging/setup.ps1 makes it on the PC
    pull qwen3.5:4b
    "$O" show --modelfile qwen3.5:4b | awk '/^FROM / { if (!seen++) print; next } /^(TEMPLATE|RENDERER|PARSER|PARAMETER) /' > "$HOME/.raphael-text.Modelfile"
    say "making qwen3.5-text:4b"
    "$O" create qwen3.5-text:4b -f "$HOME/.raphael-text.Modelfile" >/dev/null
fi
pull nomic-embed-text
if [ "$VISION" = 1 ]; then pull qwen3.5:4b
elif [ "$had_full" = 0 ] && has qwen3.5:4b; then "$O" rm qwen3.5:4b >/dev/null; fi   # only if this run downloaded it
say "models:"; "$O" list
say "ready: press Test connection in Raphael Studio's Server tab"
