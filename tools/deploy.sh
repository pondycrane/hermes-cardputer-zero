#!/bin/sh
# Copy the built TinyHermes .deb to the Zero.
#
# There is no root on the Zero, so this script does not install: it puts the
# artifact in the requester's home and checks it with dpkg-deb. The requester
# performs `dpkg -i` and the launcher tile launch (issue #10 P0).
#
# Nothing here compiles or runs a compiler on the Zero.
#
# Environment:
#   ZERO_HOST  device host, default pondycrane@192.168.50.132
#   ZERO_KEY   SSH key, default ~/.cache/zero_key

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
ZERO_HOST=${ZERO_HOST:-pondycrane@192.168.50.132}
KEY=${ZERO_KEY:-"$HOME/.cache/zero_key"}
DEB=${DEB:-tinyhermes_0.1.0-1_arm64.deb}

ARTIFACT=${1:-"$ROOT/dist/$DEB"}
[ -f "$ARTIFACT" ] || { echo "deploy: no artifact at $ARTIFACT" >&2; exit 1; }

SSH="ssh -i $KEY -o BatchMode=yes -o StrictHostKeyChecking=accept-new"

echo "deploy: scp $ARTIFACT -> $ZERO_HOST:"
scp -i "$KEY" -o StrictHostKeyChecking=accept-new "$ARTIFACT" "$ZERO_HOST:"

echo "deploy: dpkg-deb -I (control fields)"
$SSH "$ZERO_HOST" "dpkg-deb -I $DEB"
echo "deploy: dpkg-deb -c (file layout)"
$SSH "$ZERO_HOST" "dpkg-deb -c $DEB"

echo "deploy: copied and verified — the requester runs: dpkg -i $DEB"
