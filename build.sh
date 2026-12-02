#!/bin/sh
# Builds gitJourney's wasm with cargo (nightly, building std from rust-src: no wasm32 std is
# installed) and puts it in www/:
#   www/web/              the page itself (the tracker: www/tracker.js only loads it), and
#   www/viz/              the playback's wgpu renderer,
#   www/voice/            gitFighter's announcer (Kokoro in Rust, its vocoder on the GPU), each with
#                         the JS glue wasm-bindgen writes
#                         (needs `cargo install wasm-bindgen-cli --version 0.2.100`, the version
#                         viz/Cargo.toml pins)
set -eu
cd "$(dirname "$0")"
# (a nightly toolchain installed without rustup, as on this project's dev machine; elsewhere, as in
# the Pages workflow, PATH's nightly)
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
[ -d "$TOOLCHAIN/bin" ] && export PATH="$TOOLCHAIN/bin:$PATH"
export PATH="$HOME/.cargo/bin:$PATH"
# (wasm SIMD, 128-bit: the voice's network and the rest vectorised, 2-3x the speed; every browser
# with WebGPU has it, and every one since 2023)
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+simd128"
cargo build --release -p gitjourney-web -p gitjourney-viz -p gitjourney-voice --target wasm32-unknown-unknown \
  -Z build-std=std,panic_abort
wasm-bindgen --target web --no-typescript --out-dir www/web \
  target/wasm32-unknown-unknown/release/gitjourney_web.wasm
wasm-bindgen --target web --no-typescript --out-dir www/viz \
  target/wasm32-unknown-unknown/release/gitjourney_viz.wasm
wasm-bindgen --target web --no-typescript --out-dir www/voice \
  target/wasm32-unknown-unknown/release/gitjourney_voice.wasm
ls -l www/web/ www/viz/ www/voice/
gzip -9 -c www/viz/gitjourney_viz_bg.wasm | wc -c | awk '{printf "viz wasm gzipped: %.0f KB\n", $1/1024}'
gzip -9 -c www/voice/gitjourney_voice_bg.wasm | wc -c | awk '{printf "voice wasm gzipped: %.0f KB\n", $1/1024}'
