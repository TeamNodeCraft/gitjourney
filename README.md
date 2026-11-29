# webapp

A static web page whose processing is Rust compiled to WebAssembly. Everything runs in the
browser tab, and nothing is uploaded. The example filters an image's pixels.

```
core/   the processing: plain Rust, no web deps. Develop it here, under relax.
web/    thin wasm layer: extern "C" alloc / dealloc / process over core (no wasm-bindgen)
www/    index.html + app.js (loads webapp_web.wasm and calls its exports)
```

## Develop the processing with relax

From `core/` (relax is the binary built in `../relax-base`, the `main` checkout):

```sh
../../relax-base/target/release/relax run webapp-core          # native harness (src/main.rs), edits patch in live
../../relax-base/target/release/relax test --live webapp-core  # tests re-run on save
```

`PASSES=100` keeps the harness running longer, so you can edit `core/src/lib.rs` while it runs.

## Build and view the page

```sh
./build.sh   # cargo, wasm32-unknown-unknown, -Z build-std (nightly + rust-src)
./serve.sh   # http://localhost:8020
```

The shipped wasm is built by cargo/rustc, not relax: relax is for the edit-run loop.

## Adding a function

1. Write it in `core/src/lib.rs`, with tests, and iterate under relax.
2. Export it in `web/src/lib.rs` as `#[no_mangle] pub extern "C" fn`, taking numbers and pointers
   into linear memory (`alloc` a buffer, copy bytes in, call, copy out, `dealloc`).
3. Call it from `www/app.js` through `wasm.<name>`.
