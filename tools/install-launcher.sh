#!/bin/sh
# Install zeroagent as a gh0st grid app.
#
# gh0st scans /usr/share/APPLaunch/applications (stock) and
# /usr/share/gh0st/applications (ours).  Entries under "ours" are the only ones
# where X-Gh0st-Sandbox=false is honoured, so the desktop file goes there: the
# client needs /dev/fb0, the i2c keypad and the SSH tunnel.
#
# Run as the device user (the script uses sudo for the two system files), or
# with sudo from that user.  It renders the desktop file with the real install
# path, installs the icon under GH0ST_ICON_ROOT (default
# /usr/share/APPLaunch), and sets the app_desktop_<file>_<fnv1a32> enablement
# key in ~/.config/cardputerzero/config.json.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
DESKTOP=zeroagent.desktop
APPS_DIR=/usr/share/gh0st/applications
ICON_NAME=zeroagent.png
ICON_ROOT=${GH0ST_ICON_ROOT:-/usr/share/APPLaunch}
ICON_PATH=$ICON_ROOT/share/images/$ICON_NAME
ICON_VALUE=$ICON_PATH

# ── who owns the app and the config ────────────────────────────────────────
if [ "$(id -u)" -eq 0 ]; then
    TARGET_USER=${SUDO_USER:-${ZEROAGENT_USER:-}}
    case "$TARGET_USER" in
        ""|root)
            echo "Run this as the device user, or with sudo from that user." >&2
            echo "(root has no ~/bin/zeroagent; set ZEROAGENT_USER=<user> to override.)" >&2
            exit 1
            ;;
    esac
    SUDO=
else
    TARGET_USER=$(id -un)
    SUDO=sudo
fi

TARGET_HOME=$(getent passwd "$TARGET_USER" | cut -d: -f6)
[ -n "$TARGET_HOME" ] || {
    echo "cannot resolve the home directory of $TARGET_USER" >&2
    exit 1
}
APP=${ZEROAGENT_APP:-$TARGET_HOME/bin/zeroagent}

[ -x "$APP" ] || {
    echo "zeroagent is not executable at $APP" >&2
    echo "Install it first (README, Install), or set ZEROAGENT_APP=/path/to/zeroagent." >&2
    exit 1
}

# The app is installed as ~/bin/zeroagent.py behind the tiny Exec launcher, so
# CPython can load its .pyc instead of recompiling the source on every launch.
# The launcher imports zeroagent.py; without it the desktop Exec would crash on
# tap, so refuse rather than install a broken tile.
if [ ! -f "${APP}.py" ]; then
    echo "error: ${APP}.py not found; install the app as a module (README, Install)." >&2
    echo "       $APP is the launcher and imports zeroagent.py; the tile would crash on tap." >&2
    exit 1
fi
python3 -m py_compile "${APP}.py"
if [ "$(id -u)" -eq 0 ]; then
    chown -R "$TARGET_USER" "$(dirname "$APP")/__pycache__" 2>/dev/null || true
fi

# ── enablement key: app_desktop_<filename with . -> _>_<fnv1a32(filename)> ──
KEY=$(python3 - "$DESKTOP" <<'PY'
import sys

name = sys.argv[1]
h = 2166136261
for b in name.encode():
    h ^= b
    h = (h * 16777619) & 0xffffffff
print("app_desktop_%s_%08x" % (name.replace(".", "_"), h))
PY
)

# ── render the desktop file with the real install path ────────────────────
TMP=$(mktemp)
trap 'rm -f "$TMP"' EXIT
APP_SED=$(printf '%s' "$APP" | sed 's/[\\&|]/\\&/g')
ICON_SED=$(printf '%s' "$ICON_PATH" | sed 's/[\\&|]/\\&/g')
sed -e "s|@APP@|$APP_SED|g" -e "s|@ICON@|$ICON_SED|g" \
    "$ROOT/packaging/$DESKTOP.in" > "$TMP"

# ── install the entry and the icon ────────────────────────────────────────
if [ -n "$SUDO" ]; then
    sudo install -d -m 755 "$APPS_DIR"
    sudo install -m 644 "$TMP" "$APPS_DIR/$DESKTOP"
    sudo install -d -m 755 "$ICON_ROOT/share/images"
    sudo install -m 644 "$ROOT/packaging/$ICON_NAME" "$ICON_PATH"
else
    install -d -m 755 "$APPS_DIR"
    install -m 644 "$TMP" "$APPS_DIR/$DESKTOP"
    install -d -m 755 "$ICON_ROOT/share/images"
    install -m 644 "$ROOT/packaging/$ICON_NAME" "$ICON_PATH"
fi

# ── enable it in the shell's config ───────────────────────────────────────
CONFIG_DIR=$TARGET_HOME/.config/cardputerzero
CONFIG=$CONFIG_DIR/config.json
if [ "$(id -u)" -eq 0 ]; then
    install -d -m 755 -o "$TARGET_USER" -g "$(id -gn "$TARGET_USER")" "$CONFIG_DIR"
else
    mkdir -p "$CONFIG_DIR"
fi

python3 - "$CONFIG" "$KEY" "$TARGET_USER" <<'PY'
import json
import os
import pwd
import sys
import tempfile

path, key, user = sys.argv[1], sys.argv[2], sys.argv[3]
try:
    with open(path) as f:
        data = json.load(f)
except FileNotFoundError:
    data = {}
except json.JSONDecodeError as e:
    sys.exit("config %s is not valid JSON: %s" % (path, e))
if not isinstance(data, dict):
    sys.exit("config %s is not a JSON object" % path)

data[key] = 1
try:
    mode = os.stat(path).st_mode & 0o777
except FileNotFoundError:
    mode = 0o644

fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path),
                           prefix=".config.", suffix=".tmp")
try:
    with os.fdopen(fd, "w") as f:
        json.dump(data, f, indent=2)
        f.write("\n")
    os.chmod(tmp, mode)
    os.replace(tmp, path)
except Exception:
    try:
        os.unlink(tmp)
    except OSError:
        pass
    raise

if os.geteuid() == 0:
    pw = pwd.getpwnam(user)
    os.chown(path, pw.pw_uid, pw.pw_gid)
print("set %s=1 in %s" % (key, path))
PY

if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$APPS_DIR/$DESKTOP"
fi

echo ""
echo "installed: $APPS_DIR/$DESKTOP"
echo "installed: $ICON_PATH"
echo "icon key:  Icon=$ICON_VALUE (root: $ICON_ROOT)"
echo "enabled:   $KEY"
echo ""
echo "Restart the shell in $TARGET_USER's session, or reboot, to pick up the"
echo "grid entry:"
echo "  systemctl --user restart APPLaunch.service"
