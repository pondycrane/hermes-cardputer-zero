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
        armv7l)        GA=armv7 ;;
        armv6l)        GA=armv6 ;;
        *) echo "unsupported arch: $ARCH — install gitleaks manually" >&2; exit 1 ;;
    esac
    RELEASE=$(curl -fsSL https://api.github.com/repos/gitleaks/gitleaks/releases/latest)
    TAG=$(printf '%s' "$RELEASE" | grep -o '"tag_name": *"[^"]*"' | head -n 1 | sed 's/.*"\(v[^"]*\)"/\1/')
    [ -n "$TAG" ] || { echo "could not resolve the gitleaks release tag" >&2; exit 1; }
    VER=${TAG#v}
    # Asset names are gitleaks_<ver>_linux_<arch>.tar.gz (underscores, not
    # hyphens); a hyphenated pattern matches nothing on current releases.
    ASSET="gitleaks_${VER}_linux_${GA}.tar.gz"
    BASE="https://github.com/gitleaks/gitleaks/releases/download/${TAG}"
    URL="${BASE}/${ASSET}"
    SUMS="${BASE}/gitleaks_${VER}_checksums.txt"

    TMP=$(mktemp -d)
    trap 'rm -rf "$TMP"' EXIT
    curl -fsSL "$URL" -o "$TMP/$ASSET"
    curl -fsSL "$SUMS" -o "$TMP/checksums.txt"

    # Verify the tarball against the published checksum before running it.
    WANT=$(grep -E "[[:space:]]${ASSET}\$" "$TMP/checksums.txt" | awk '{print $1}' | head -n 1)
    [ -n "$WANT" ] || { echo "no checksum for $ASSET — refusing to install" >&2; exit 1; }
    GOT=$(sha256sum "$TMP/$ASSET" | awk '{print $1}')
    if [ "$WANT" != "$GOT" ]; then
        echo "checksum mismatch for $ASSET" >&2
        echo "  expected $WANT" >&2
        echo "  got      $GOT" >&2
        exit 1
    fi
    echo "checksum ok: $ASSET"

    tar -xzf "$TMP/$ASSET" -C "$TMP" gitleaks
    install -m 755 "$TMP/gitleaks" "$HOME/.local/bin/gitleaks"
    BIN="$HOME/.local/bin/gitleaks"
fi

echo "gitleaks: $BIN ($("$BIN" version 2>/dev/null | head -n 1))"

# ── self-test ──────────────────────────────────────────────────────────────
# Prove the gate actually refuses a credential rather than trusting the config.
# The exit code alone is not enough: a binary that crashes, or lacks the `dir`
# subcommand, also exits non-zero.  Assert a finding with a rule id.
TMPD=$(mktemp -d)
trap 'rm -rf "$TMPD"' EXIT
mkdir -p "$TMPD/probe"
# Assembled from fragments: a literal PEM header in this file would itself be
# flagged by the gate when the installer is committed.
{
    printf '%s%s\n' '-----BEGIN' ' RSA PRIVATE KEY-----'
    printf 'MIIEowIBAAKCAQEAwJ8f0k3nQ2mZx7Vb1yT4pR9sL6cD5eF8gH2jK3mN4oP5qR6sT7uV8\n'
    printf '%s%s\n' '-----END' ' RSA PRIVATE KEY-----'
} > "$TMPD/probe/leak.txt"
if "$BIN" dir "$TMPD/probe" --no-banner --redact \
        --report-format json --report-path "$TMPD/report.json" >/dev/null 2>&1; then
    echo "SELF-TEST FAILED: gitleaks did not flag an obvious fake credential." >&2
    echo "Do not commit until this passes." >&2
    exit 1
fi
if ! grep -q '"RuleID"' "$TMPD/report.json" 2>/dev/null; then
    echo "SELF-TEST FAILED: gitleaks exited non-zero but reported no finding" >&2
    echo "(a crash or missing rule set, not a working scan)." >&2
    exit 1
fi
echo "self-test: gitleaks flagged a fake credential with a rule id — gate is live"

echo ""
echo "Hooks installed.  Verify with:  tools/install-hooks.sh"
echo "Scan full history:  gitleaks git --redact --no-banner ."
echo ""
echo "pre-commit gates the STAGED tree; pre-push gates the COMMITS A PUSH"
echo "WILL SEND — the layer that keeps a secret off GitHub at all."
