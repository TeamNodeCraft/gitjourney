<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="www/brand/gitjourney-dark.svg">
    <img src="www/brand/gitjourney.svg" alt="gitJourney" width="420">
  </picture>
</h1>

<p align="center"><a href="https://teamnodecraft.github.io/gitjourney/"><b>Open gitJourney →</b></a></p>

A GitHub project's story, in the browser: enter a public repository and see its timeline,
leaderboard and day-to-day rhythm, and watch its history grow in a GPU-drawn playback. The
processing is Rust compiled to WebAssembly and runs in the visitor's tab. The site is static
(GitHub Pages).

## What it shows

- **History playback** (top): an animation of the whole history (default branch), inspired by
  Gource: directories as a tree, files as dots coloured by extension, and contributors beaming to
  the files they touch. Simulated in `core/src/journeyview.rs` (plain Rust, tested) and drawn by
  `viz/` with wgpu on WebGPU, or WebGL2 where the browser has no WebGPU. Each frame is one
  instanced draw: thousands of files cost under a millisecond. The renderer (about 600 KB
  gzipped) loads only when someone opens the playback.
  - **Views:** 2D; 3D (the tree grows in depth; drag to turn, pinch to zoom); 4D (the 2D tree with
    its recent past trailing into the distance, by feedback rendering on the GPU).
  - **Timeline:** scrub anywhere; a range bar zooms the strip; play at the end replays from the
    start. **Live** follows the repository in real time, new commits playing in as they arrive.
  - **Commit log:** each commit (author, message, date and time) as the playhead passes it, in a
    resizable panel; scrolling it rewinds the playback.
  - **Record:** a video (MP4 or WebM) of the picture with the date, names and commit log as shown,
    the gitJourney logo in the corner.
- **Project timeline:** commits per day (7-day average) wherever GitHub's daily data covers the
  view (the last 12 months), else per week (4-week average); lines added and removed, releases,
  and the top authors' weekly lanes. Drag across it to zoom, double-click to zoom out.
- **Leaderboard** by week, month or all time; click an author for their detail, or list a
  period's commits. **Export** it as a plain-text activity report (issues, triage, merges and
  commits, with top 10s), CSV, an image, or a retro arcade card.
- **Lines of code by language** (Rust, C, C++, headers, JS, Python, …) on the overview: counted
  in the latest commit by the history helper (non-blank lines), or, without it, estimated from
  GitHub's bytes per language (marked ≈). The timeline adds a **lines-of-code band**: the running
  total of lines added minus removed, week by week (from GitHub's stats, so its top authors).
- **Lines added and removed per commit**, on request, two ways (GitHub's own stats give lines by
  week for its top authors only, and none at all for repositories with 10,000+ commits):
  - **Count with GitHub (GraphQL):** each commit's additions/deletions, 100 commits a request,
    several date ranges at once. Fast; needs the visitor's token (about 1 request per 100 commits).
  - **Load repo locally (full clone):** no tokens. The history helper downloads the whole
    repository, runs `git log --numstat`, keeps only the counts and deletes the download
    (makepad/relax: 560 MB downloaded, 15 s counting, 382 KB kept).
  The counts fill the churn bars and the lines-of-code band for all authors, and show in the
  playback strip's tooltips. They are kept (in the browser, or by the helper) for next time.
- **Last 12 months by day** (streaks) and **when commits happen** (weekday × hour).

## Where the data comes from

- **The GitHub API**, from the visitor's browser: 6 requests for the main view and panels.
  Without sign-in GitHub allows 60 requests an hour; a visitor can add their own token (under the
  address field) for 5,000. The token is checked with `/rate_limit`, sent only to
  api.github.com, and kept in the tab (or the device, if they tick Remember). Never put a token
  in the site itself: it is public. The page's Content-Security-Policy allows connections only to
  api.github.com and the local history helper.
- **The playback's history.** A browser can't clone from github.com (its git endpoint sends no
  CORS header, and codeload's archives allow only GitHub's own origin), but the API's compare
  can answer as `git format-patch`: every commit in the range with the files it touched. So:
  - **With the history helper** (`history/`, below) running, the page gets the whole history from
    git in one response and uses no API requests for it. makepad/relax (6,598 commits): 5.6 s the
    first time (a history-only clone, 7.6 MB), then 175 ms; 1.8 s to the first frame.
  - **Without it**, the page loads in chunks through the API, oldest first, a little ahead of the
    playhead: one listing page marks the end of the next 200–300 commits, and one compare (as a
    patch) gives all their files; the page reads the file headers and skips the code. About 2
    requests per chunk instead of 1 per commit: makepad/relax's 6,607 commits in ~70 requests
    rather than ~6,700, the same picture as local git at the end. The cost is download size (the
    patch carries the code: ~4.7 MB per 300 of relax's commits, uncompressed) and a few seconds
    per chunk. A compare GitHub can't make in time (422) is asked again with fewer pages; the
    oldest commit, and any a chunk doesn't cover, are asked one by one; merges have no files of
    their own, as in git log. Each commit's files are kept in IndexedDB (live mode and any
    one-by-one asks use them), but a new visit asks for the patches again: their boundaries move
    as commits arrive.

## The history helper

A small server (standard library only) that keeps a history-only clone (`--filter=blob:none`:
commits and trees, no file contents) per repository and answers
`GET http://127.0.0.1:8787/history?repo=owner/name` with `git log --name-status` for the
default branch, and `GET /loc?repo=owner/name` with lines of code by language in the latest
commit (counted from a depth-1 snapshot clone, cached per commit; `core/src/loc.rs`). It listens
on 127.0.0.1 only and clones public repositories only. Clones live in
`~/.cache/gitjourney-history` (`HISTORY_CACHE` to change it).

```sh
scripts/relax.sh run gitjourney-history     # under relax
cargo run --release -p gitjourney-history   # or plain cargo
```

The page finds it by itself, served locally or from GitHub Pages. (From the https Pages site,
Chrome and Firefox let the page call `http://127.0.0.1`; Safari may block it as mixed content,
and the page then falls back to the API.)

## Layout

```
core/     the processing and the playback simulation: plain Rust, no dependencies
web/      the tracker's wasm: extern "C" exports over core (no wasm-bindgen)
viz/      the playback's renderer: wgpu + wasm-bindgen over core::journeyview
history/  the history helper (native)
www/      the site: index.html, tracker.js, playback.js, brand/ (the wordmark, light and dark)
brand-source/   the traced wordmark; scripts/wordmark.py cleans its Journey into www/brand/ and
                sets git in Baloo 2 ExtraBold (OFL; pass the font with --font)
scripts/icon.py   cuts the cursive J out of the wordmark: the icon (www/brand/icon*.svg, icon-180.png)
vendor/relax   relax, the developer JIT, as a git submodule (development only)
scripts/relax.sh   builds relax from the submodule once and runs it on a gitjourney-* package
.github/workflows/pages.yml   builds the site and publishes it to GitHub Pages
```

## Build and view

```sh
./build.sh   # cargo nightly + rust-src (-Z build-std for wasm32), then wasm-bindgen
./serve.sh   # http://localhost:8020
```

`build.sh` needs the wasm-bindgen CLI at the version `viz/Cargo.toml` pins:
`cargo install wasm-bindgen-cli --version 0.2.100 --locked`. The Pages workflow does the same on
every push to `main` (enable Pages with "GitHub Actions" as the source).

## Develop with relax

relax runs the native crates straight from source, patching edits into the running program. It
is a submodule (`git clone --recurse-submodules`, or `git submodule update --init`), built the
first time `scripts/relax.sh` runs:

```sh
scripts/relax.sh run gitjourney-core          # the harness (core/src/main.rs): timeline + playback timings
scripts/relax.sh test --live gitjourney-core  # tests re-run on save
scripts/relax.sh run gitjourney-history       # the history helper
```

`PASSES=100` keeps the harness running, so you can edit `core/src/*.rs` while it runs. The site
itself is built by cargo, not relax: relax is for the edit-run loop.

## Adding a function

1. Write it in `core/src/`, with tests, and iterate under relax.
2. Export it in `web/src/lib.rs` as `#[no_mangle] pub extern "C" fn`, taking numbers and pointers
   into linear memory (`alloc_u32` a buffer, copy in, call, read the result, `dealloc_u32`).
3. Call it from `www/tracker.js` through `wasm.<name>`.

## Licence

The source code is MIT licensed (`LICENSE`), © 2026 Alex Mitchell. The gitJourney name and logo
(`www/brand/`, `brand-source/`) are not covered by that licence. The wordmark's "git" is set in
Baloo 2 (SIL Open Font License). Whatever a visitor exports from the site is theirs to use; the
repositories it shows belong to their owners, under their own licences.

## Credit

The history playback is inspired by [Gource](https://gource.io/), Andrew Caudwell's visualisation of
a project's history. gitJourney's playback is its own code (Rust, wgpu), extending the idea with a
3D view, a 4D view (the past trailing into the distance), live following, a commit log and video
recording.
