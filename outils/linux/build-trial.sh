#!/usr/bin/env sh
# Builds a trial of the current checkout and installs it, one build at a time:
# the previous build output goes first, so a trial never leaves a pile of
# target dirs and old copies behind (#248).
#
# Usage: sh outils/linux/build-trial.sh [target dir]
#   target dir: the ONE target dir reused by every trial (default
#   ../target-essai, beside the checkout). It is emptied of its test build
#   (debug/) before building; the release build is reused.
# Kept: the installed binaries, their *.v* fallback copies and this one
# target dir. Removed: every other essai-* copy.
set -eu

ROOT=$(git rev-parse --show-toplevel)
TARGET=${1:-$ROOT/../target-essai}
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/veldra-mesh"
SHA=$(git -C "$ROOT" rev-parse --short HEAD)
OUT="$DATA/essai-$SHA"

# 1. The previous build goes first.
mkdir -p "$DATA"
for d in "$DATA"/essai-*; do
    [ -d "$d" ] || continue
    [ "$d" = "$OUT" ] && continue
    rm -rf "$d" && echo "Removed old trial copy: $d"
done
rm -rf "$TARGET/debug" "$TARGET/release/incremental"

# 2. Build.
cd "$ROOT"
CARGO_TARGET_DIR=$TARGET VELDRA_SOURCE_COMMIT=$SHA \
    nice -n 15 cargo build --release -p veldrad -p veldra

# 3. Install (the service is stopped first: a running binary can't be replaced).
mkdir -p "$OUT"
cp "$TARGET/release/veldrad" "$TARGET/release/veldra" "$OUT/"
systemctl --user stop veldrad 2>/dev/null || true
sh "$ROOT/outils/linux/installer.sh" "$OUT"
systemctl --user restart veldrad 2>/dev/null || true
echo "Trial $SHA installed; build output kept only in $TARGET."
du -sh "$TARGET" "$DATA" 2>/dev/null || true
