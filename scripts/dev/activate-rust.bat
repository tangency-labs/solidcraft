@echo off
rem pixi activation (Windows): put rustup's shims first, so `cargo` is the shim that reads
rem rust-toolchain.toml (see pixi.toml, "Rust itself is rustup's").
rem
rem pixi captures the PATH set here and reports the message only on activation.

if defined CARGO_HOME (set "RUSTUP_BIN=%CARGO_HOME%\bin") else (set "RUSTUP_BIN=%USERPROFILE%\.cargo\bin")

if not exist "%RUSTUP_BIN%\rustup.exe" echo pixi: no rustup in %RUSTUP_BIN%; install it from https://rustup.rs, then run "pixi run setup" 1>&2

set "PATH=%RUSTUP_BIN%;%PATH%"
