#!/usr/bin/env bash
# Build the web app's site in dist/web: the build without threads (Trunk, the workspace's Rust) and
# the build with threads (wasm atomics, on the pinned nightly below, into dist/web-threads), put
# together by `cargo xtask web-threads` (the page starts the one with threads where it is
# cross-origin isolated: apps/solidcraft-web/src/threads.rs).
#
# Usage: packaging/web/build.sh [--no-threads]
#
# Needs: trunk, rustup and the wasm32-unknown-unknown target. The nightly is installed here with
# rust-src (`-Z build-std` rebuilds std with atomics); only this build uses it, every other build
# stays on rust-toolchain.toml's release.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# The nightly the build with threads uses. Change it on purpose, with a build of the site.
THREADS_TOOLCHAIN=nightly-2026-12-01
# wasm atomics, and a shared memory the page gives its workers: imported, with the thread-local
# storage exports wasm-bindgen starts each worker with, and room to grow to wasm32's 4 GiB (a
# shared memory needs a maximum; the browser reserves it, and a start that fails falls back to the
# build without). `cargo xtask web-threads` refuses a build whose memory is not shared.
THREADS_RUSTFLAGS="-C target-feature=+atomics,+bulk-memory,+mutable-globals"
THREADS_RUSTFLAGS+=" -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--max-memory=4294967296"
THREADS_RUSTFLAGS+=" -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size"
THREADS_RUSTFLAGS+=" -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base"

command -v trunk >/dev/null || { echo "error: trunk not found (cargo install trunk --locked)" >&2; exit 1; }
(cd "$ROOT/apps/solidcraft-web" && trunk build --release)
[ "${1:-}" = "--no-threads" ] && exit 0

rustup toolchain install "$THREADS_TOOLCHAIN" --profile minimal --component rust-src --target wasm32-unknown-unknown
(
  cd "$ROOT/apps/solidcraft-web"
  RUSTUP_TOOLCHAIN="$THREADS_TOOLCHAIN" CARGO_UNSTABLE_BUILD_STD=panic_abort,std \
    CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="$THREADS_RUSTFLAGS" \
    trunk --config Trunk.threads.toml build --release
)
(cd "$ROOT" && cargo xtask web-threads --site dist/web --threads dist/web-threads)
