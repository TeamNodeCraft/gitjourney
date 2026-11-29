#!/bin/sh
# Builds gitStory's wasm with cargo (nightly, building std from rust-src: no wasm32 std is
# installed) and puts it in www/:
#   www/gitstory_web.wasm   the tracker's processing (plain exports, no JS glue)
#   www/viz/              the playback's wgpu renderer, with the JS glue wasm-bindgen writes
#                         (needs `cargo install wasm-bindgen-cli --version 0.2.100`, the version
#                         viz/Cargo.toml pins)
set -eu
cd "$(dirname "$0")"
# (a nightly toolchain installed without rustup, as on this project's dev machine; elsewhere, as in
# the Pages workflow, PATH's nightly)
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
[ -d "$TOOLCHAIN/bin" ] && export PATH="$TOOLCHAIN/bin:$PATH"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release -p gitstory-web -p gitstory-viz --target wasm32-unknown-unknown \
  -Z build-std=std,panic_abort
cp target/wasm32-unknown-unknown/release/gitstory_web.wasm www/
wasm-bindgen --target web --no-typescript --out-dir www/viz \
  target/wasm32-unknown-unknown/release/gitstory_viz.wasm
ls -l www/gitstory_web.wasm www/viz/
gzip -9 -c www/viz/gitstory_viz_bg.wasm | wc -c | awk '{printf "viz wasm gzipped: %.0f KB\n", $1/1024}'
