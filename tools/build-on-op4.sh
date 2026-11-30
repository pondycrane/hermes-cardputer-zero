#!/bin/sh
# Build the TinyHermes .deb on op4 and copy it back.
#
# Bazel runs only here and on op4 — never on the Zero, which has no
# rustc/cargo and must not gain one. The tree is rsynced to op4, the build
# runs there against the remote cache, and the artifact comes back to dist/.
#
# Environment:
#   OP4_HOST   build host, default pondycrane@192.168.50.202
#   ZERO_KEY   SSH key, default ~/.cache/zero_key
#   TARGET     bazel target, default //packaging:tinyhermes_deb

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
OP4_HOST=${OP4_HOST:-pondycrane@192.168.50.202}
KEY=${ZERO_KEY:-"$HOME/.cache/zero_key"}
TARGET=${TARGET:-//packaging:tinyhermes_deb}
DEB=${DEB:-tinyhermes_0.1.0-1_arm64.deb}

echo "build-on-op4: rsync $ROOT -> $OP4_HOST:~/build/tinyhermes"
rsync -a --delete \
    --exclude .git --exclude 'bazel-*' --exclude dist --exclude '__pycache__' \
    -e "ssh -i $KEY -o BatchMode=yes -o StrictHostKeyChecking=accept-new" \
    "$ROOT/" "$OP4_HOST:build/tinyhermes/"

# --config=release carries -Cpanic=abort (see .bazelrc): it is scoped out of
# --config=zero so the rust_test targets stay buildable, and the shipped
# binaries keep the release profile from CardPuterZeroOS's .cargo/config.toml.
echo "build-on-op4: /usr/local/bin/bazelisk build $TARGET --config=remote --config=zero --config=release"
ssh -i "$KEY" -o BatchMode=yes -o StrictHostKeyChecking=accept-new "$OP4_HOST" \
    "cd build/tinyhermes && /usr/local/bin/bazelisk build $TARGET --config=remote --config=zero --config=release"

mkdir -p "$ROOT/dist"
echo "build-on-op4: scp the artifact back"
scp -i "$KEY" -o StrictHostKeyChecking=accept-new \
    "$OP4_HOST:build/tinyhermes/bazel-bin/packaging/$DEB" "$ROOT/dist/$DEB"

echo "build-on-op4: done — $ROOT/dist/$DEB"
