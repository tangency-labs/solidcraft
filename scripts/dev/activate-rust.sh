#!/bin/sh
# pixi activation (Unix): put rustup's shims first, so `cargo` is the shim that reads
# rust-toolchain.toml. Without this, a Homebrew, Nix or distro Rust earlier in PATH builds with a
# different compiler (pixi.toml, "Rust itself is rustup's").
#
# pixi captures the PATH exported here and reports the message only on activation.

rustup_bin="${CARGO_HOME:-$HOME/.cargo}/bin"

# Prepend unless it is already the first entry: a shell may have it further down, behind a
# Homebrew or distro Rust, which is exactly the case this fixes.
case "$PATH" in
    "$rustup_bin:"* | "$rustup_bin") ;;
    *) PATH="$rustup_bin:$PATH" ;;
esac
export PATH

if [ ! -x "$rustup_bin/rustup" ]; then
    echo "pixi: no rustup in $rustup_bin; install it from https://rustup.rs, then run 'pixi run setup'" >&2
fi
