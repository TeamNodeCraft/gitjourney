#!/bin/sh
# Builds the page's wasm with cargo (nightly, building std from rust-src: no wasm32 std is
# installed) and copies it into www/.
set -eu
cd "$(dirname "$0")"
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
export PATH="$TOOLCHAIN/bin:$PATH"
cargo build --release -p webapp-web --target wasm32-unknown-unknown \
  -Z build-std=std,panic_abort
cp target/wasm32-unknown-unknown/release/webapp_web.wasm www/
ls -l www/webapp_web.wasm
