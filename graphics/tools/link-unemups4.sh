#!/bin/sh
# Point graphics/third_party/unemups4 at a local unemups4 checkout (UNEMUPS4, default
# ~/src/unemu-org/unemups4). A symlink, so the licence boundary stays visible (third_party/README.md).
set -eu
HERE=$(cd "$(dirname "$0")/.." && pwd)
SRC=${UNEMUPS4:-$HOME/src/unemu-org/unemups4}
[ -f "$SRC/crates/gpu/Cargo.toml" ] || { echo "no unemups4 at $SRC" >&2; exit 1; }
ln -sfn "$SRC" "$HERE/third_party/unemups4"
echo "third_party/unemups4 -> $SRC"
