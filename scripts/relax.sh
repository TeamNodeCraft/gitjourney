#!/bin/sh
# Runs relax (the developer JIT for Rust code, vendored as the submodule vendor/relax) on this
# project's native crates, building relax the first time. relax is for the edit-run loop only:
# the site itself is built by cargo (build.sh).
#
#   scripts/relax.sh run gitjourney-core          the processing harness; edits patch in live
#   scripts/relax.sh test --live gitjourney-core  tests re-run on save
#   scripts/relax.sh run gitjourney-history       the history helper (the playback's local git)
#
# A gitjourney-* package is run from its own folder, as relax wants.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
relax="$root/vendor/relax"
bin="$relax/target/release/relax"

if [ ! -f "$relax/Cargo.toml" ]; then
  git -C "$root" submodule update --init --depth 1 vendor/relax
fi
# (a nightly toolchain installed without rustup, as on this project's dev machine; else PATH's)
TOOLCHAIN="${TOOLCHAIN:-$HOME/.rustup/toolchains/nightly-2026-09-30-aarch64-apple-darwin}"
[ -d "$TOOLCHAIN/bin" ] && export PATH="$TOOLCHAIN/bin:$PATH"
if [ ! -x "$bin" ]; then
  echo "building relax from vendor/relax (once, about a minute)..." >&2
  cargo build --release --manifest-path "$relax/Cargo.toml" -p relax-runner --bin relax >&2
fi

# run from the package's folder: the last gitjourney-* argument names it
pkg=""
for a in "$@"; do
  case "$a" in gitjourney-*) pkg="$a" ;; esac
done
if [ -n "$pkg" ] && [ -d "$root/${pkg#gitjourney-}" ]; then
  cd "$root/${pkg#gitjourney-}"
fi
exec "$bin" "$@"
