#!/bin/sh
# Builds an exe that is fit to share: without personal/ and without names of folders on this PC.
# Usage: sh release.sh [target], for example: sh release.sh aarch64-pc-windows-msvc
set -e
cd "$(dirname "$0")"
here=$(pwd -W 2>/dev/null || pwd)
win=$(printf %s "$here" | tr / '\\')
cargo=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}")
export TRIAGE_PUBLIC=1 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}/public"
# Settings in this variable replace the ones in .cargo/config.toml, so the C runtime is named again.
sep=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+crt-static${sep}--remap-path-prefix=$win=.${sep}--remap-path-prefix=$here=.${sep}--remap-path-prefix=$cargo=cargo${sep}--remap-path-prefix=$(cygpath -w "$CARGO_TARGET_DIR")=target"
cargo build --locked --release ${1:+--target "$1"}
exe="$CARGO_TARGET_DIR/${1:+$1/}release/triage.exe"
if grep -aqi -e "users.$(basename "$HOME")" "$exe"; then
  echo "$exe still contains the name of your home folder" >&2
  exit 1
fi
if grep -aqi vcruntime140 "$exe"; then
  echo "$exe needs the Visual C++ runtime, which a fresh Windows does not have" >&2
  exit 1
fi
echo "$exe"
