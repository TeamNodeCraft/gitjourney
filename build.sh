#!/bin/sh
# Builds the page's wasm with cargo (nightly, building std from rust-src: no wasm32 std is
# installed) and puts it in www/:
#   www/webapp_web.wasm   the tracker's processing (plain exports, no JS glue)
#   www/viz/              the playback's wgpu renderer, with the JS glue wasm-bindgen writes
#                         (needs `cargo install wasm-bindgen-cli --version 0.2.100`, the version
#                         viz/Cargo.toml pins)
set -eu
cd "$(dirname "$0")"
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
export PATH="$TOOLCHAIN/bin:$HOME/.cargo/bin:$PATH"
cargo build --release -p webapp-web -p webapp-viz --target wasm32-unknown-unknown \
  -Z build-std=std,panic_abort
cp target/wasm32-unknown-unknown/release/webapp_web.wasm www/
wasm-bindgen --target web --no-typescript --out-dir www/viz \
  target/wasm32-unknown-unknown/release/webapp_viz.wasm
ls -l www/webapp_web.wasm www/viz/
gzip -9 -c www/viz/webapp_viz_bg.wasm | wc -c | awk '{printf "viz wasm gzipped: %.0f KB\n", $1/1024}'
