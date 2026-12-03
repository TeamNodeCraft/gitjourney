#!/bin/sh
# Launches the native gitFighter Character & Rigging Inspector on http://127.0.0.1:8021
# (Excluded from the Wasm build — debug/rigging tool only.)
set -eu
cd "$(dirname "$0")"
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
[ -d "$TOOLCHAIN/bin" ] && export PATH="$TOOLCHAIN/bin:$PATH"
export PATH="$HOME/.cargo/bin:$PATH"
exec cargo run --release -p gitjourney-inspector -- "$@"
