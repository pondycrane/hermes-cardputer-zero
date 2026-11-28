#!/bin/sh
# Install the versioned git hooks for hermes-cardputer-zero.
#
# Points core.hooksPath at .githooks so the hooks are tracked in the repo
# (a plain .git/hooks/pre-commit is invisible to everyone else and dies with
# the clone).  Also verifies gitleaks is present, because the pre-commit gate
# fails closed without it.
set -eu

ROOT=$(git rev-parse --show-toplevel)
cd "$ROOT"

git config core.hooksPath .githooks
echo "core.hooksPath = $(git config core.hooksPath)"

chmod +x .githooks/* 2>/dev/null || true

# ── gitleaks ───────────────────────────────────────────────────────────────
if command -v gitleaks >/dev/null 2>&1; then
    BIN=$(command -v gitleaks)
elif [ -x "${XDG_DATA_HOME:-$HOME/.local/share}/lmao/bin/gitleaks" ]; then
    BIN="${XDG_DATA_HOME:-$HOME/.local/share}/lmao/bin/gitleaks"
elif [ -x "$HOME/.local/bin/gitleaks" ]; then
    BIN="$HOME/.local/bin/gitleaks"
else
    echo "gitleaks not found; fetching the latest release into ~/.local/bin" >&2
    mkdir -p "$HOME/.local/bin"
    ARCH=$(uname -m)
    case "$ARCH" in
        aarch64|arm64) GA=arm64 ;;
        x86_64|amd64)  GA=x64 ;;
        *) echo "unsupported arch: $ARCH — install gitleaks manually" >&2; exit 1 ;;
    esac
    URL=$(curl -fsSL https://api.github.com/repos/gitleaks/gitleaks/releases/latest \
          | grep -o "https://[^\"]*linux-${GA}\.tar\.gz" | head -n 1)
    [ -n "$URL" ] || { echo "could not resolve a gitleaks release URL" >&2; exit 1; }
    TMP=$(mktemp -d)
    curl -fsSL "$URL" -o "$TMP/gitleaks.tar.gz"
    tar -xzf "$TMP/gitleaks.tar.gz" -C "$TMP" gitleaks
    install -m 755 "$TMP/gitleaks" "$HOME/.local/bin/gitleaks"
    rm -rf "$TMP"
    BIN="$HOME/.local/bin/gitleaks"
fi

echo "gitleaks: $BIN ($("$BIN" version 2>/dev/null | head -n 1))"

# ── smoke test ─────────────────────────────────────────────────────────────
# Prove the gate actually refuses a credential rather than trusting the config.
TMPD=$(mktemp -d)
trap 'rm -rf "$TMPD"' EXIT
printf 'api_key = "sk-live-4f8a9b2c7d1e6f3a5b8c9d0e1f2a3b4c"\n' > "$TMPD/leak.txt"
if "$BIN" dir --no-banner --redact "$TMPD" >/dev/null 2>&1; then
    echo "SELF-TEST FAILED: gitleaks did not flag an obvious fake credential." >&2
    echo "Do not commit until this passes." >&2
    exit 1
fi
echo "self-test: gitleaks flags a fake credential — gate is live"

echo ""
echo "Hooks installed.  Verify with:  tools/install-hooks.sh"
echo "Scan full history:  gitleaks git --redact --no-banner ."
