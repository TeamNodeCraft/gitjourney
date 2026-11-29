# webapp

Static web pages whose processing is Rust compiled to WebAssembly, run in the browser tab.

- `www/index.html`: **GitHub tracker.** Enter a public repo, and the page fetches its stats from the
  GitHub API (3 requests, no sign-in), builds the timeline in wasm (`core/src/timeline.rs`) and
  draws it: commits per day (with a 7-day average) wherever GitHub's daily data covers the view,
  the last 12 months, else per week (4-week average); lines added and removed, releases, and the
  top authors' activity lanes (weekly). Drag across the chart to zoom in (double-click or Reset to
  zoom out); a click picks the week for the leaderboard. Underneath, a leaderboard ranks authors by commits for a week, a
  month or all time (ranked in wasm: `timeline::leaderboard`). Click the timeline to pick a week.
  Click an author for their detail (all-time weekly sparkline, streaks, best week, lines per
  commit: `timeline::author`), and list the actual commits of the period (1 request, on demand).
  Below: the last 12 months by day (streaks: `activity::days`) and a weekday × hour heatmap
  (`activity::punch`), plus a language breakdown on the repo card. These detail panels load after
  the main view, so a slow GitHub stats endpoint never holds the page up.
- **History playback** (top of the tracker): a Gource-style animation of the latest commits, with
  directories as a radial tree, files as dots coloured by extension, and authors beaming to the
  files they touch. It is simulated in `core/src/gource.rs` (plain Rust, tested, runs under relax)
  and drawn by `viz/` with wgpu, on WebGPU or else WebGL2. Each frame is one instanced draw call:
  3,000 files take about 0.1 ms of CPU a frame. The renderer (577 KB gzipped) loads only when
  someone opens the playback. It covers the repository's whole history (default branch), all
  loaded lazily. The commit list: GitHub's first page says how many pages there are and the oldest
  page comes next, so 2 requests give the whole range; later pages (pinned to the head commit) are
  listed only as needed, 100 commits a request. The density bars come from the tracker's weekly
  stats. Which files a commit touched costs 1 request per commit, loaded as one run from the
  oldest commit:
  - **playing:** just ahead of the playhead (about 6 s of playback, at most 60 commits); the auto
    speed plays about 10 commits a second;
  - **moving the playhead** (click, drag, keys) past what has loaded: up to that point, with the
    picture playing on toward it as fast as the commits arrive, then stopping there (or playing
    on, if it was playing). "Cancel loading" stops where it got to;
  - **paused:** nothing.
  Each commit's files are kept on the device (IndexedDB, by repo and sha: commits never change),
  so going back and forth, or coming back later, costs no requests.
- `www/filter.html`: image filter demo. Nothing is uploaded.

### How long it takes

Measured on bevyengine/bevy (500 authors × 369 weeks = 184,500 contributor-weeks), Chrome on an M-series Mac:

| step | time |
| --- | --- |
| fetch (GitHub API) | main view: 3 requests, 3.5 s cold; detail panels: 3 more, loaded after it; 10-16 ms from the tab's cache (10 min). A repo GitHub hasn't computed stats for answers 202 first: 10-25 s of retries |
| pack JSON → u32s (JS) | 6-10 ms |
| timeline (wasm) | 0.2-0.7 ms |
| draw (canvas) | ~1 ms |

**Token (optional, per visitor).** A visitor can add their own GitHub token under the address
field: GitHub then allows 5,000 requests an hour instead of 60. The page checks it with
`/rate_limit`, sends it only to api.github.com, and keeps it in sessionStorage (or localStorage
when they tick "Remember"). Never put a token in the page itself: it is public, and GitHub
revokes tokens it finds exposed. The page's Content-Security-Policy only allows connections to
api.github.com and images from avatars.githubusercontent.com.

The network is the only slow part. Unauthenticated, the API allows 60 requests an hour: a repo
takes 6 (more while GitHub computes stats), so about 8-10 repos an hour.

```
core/   the processing and the playback simulation: plain Rust, no deps. Develop it under relax.
web/    thin wasm layer: extern "C" exports over core (no wasm-bindgen)
viz/    the playback renderer: wgpu + wasm-bindgen over core::gource
www/    index.html + tracker.js + playback.js, filter.html + filter.js
```

`build.sh` also needs the wasm-bindgen CLI at the version `viz/Cargo.toml` pins:
`cargo install wasm-bindgen-cli --version 0.2.100 --locked`.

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
3. Call it from the page's JS through `wasm.<name>`.
