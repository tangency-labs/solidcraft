---
name: solidcraft-crash-safety
description: "Use when writing or reviewing non-test Rust in SolidCraft, handling design files, command parameters or control-channel input, calling the kernel, or investigating a crash report. A crash loses someone's work, so this outranks feature work."
---

# Never crash

People trust SolidCraft with their designs. This outranks feature work.

## In non-test code
- No `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!` or `unimplemented!`. Every crate in `crates/` has the `#![deny(clippy::unwrap_used, ...)]` line for these six in `src/lib.rs`; copy it into a new crate. `cargo xtask layers` checks the line and `cargo xtask ci` runs clippy with `-D warnings`.
- No `unsafe` (`unsafe_code = "forbid"`). The exceptions have no safe API; the module or its crate's Cargo.toml says why, and the crate denies `unsafe_code` instead:
  - macOS: `crates/threedx-client/src/macos.rs`, `crates/bookmarks/src/macos.rs`, `apps/solidcraft-quicklook`, and in `apps/solidcraft/src` `open_documents.rs` (two functions), `native_crash_macos.rs`, `native_titlebar_macos.rs`
  - Windows, in `apps/solidcraft/src`: `native_crash.rs`, `native_frame.rs`, `cli_close.rs`, `cli_console.rs`, `local_zone.rs`, `space_mouse/windows_hid.rs`
  - tests only: `crates/engine-app/src/lib.rs` (`test-support` runs `install` when a test binary loads)
- Errors are `Result<T, E>` through the crate's error type and `?`. An unfinished feature returns an error ("not supported yet: ..."); it never panics.
- Input-derived numbers are hostile (command parameters, design files, control-channel input): `get()` not `[i]`, finite checks, caps on sizes and loop counts.
- Kernel calls run under `solidcraft_kernel::guard` (`crates/kernel`), which turns a panic into an internal error. Only `crates/kernel` uses `solidcore` beyond `solidcore-record`.
- Last resort: `Session::execute` runs every command under `catch_unwind`; an escaped panic restores the design and reports `EngineError::Internal`. Do not rely on it.
- Files are written with `crates/io/src/safe_write.rs` (temporary file, flush, one rename), so a crash leaves the old file or the new one.

## Proving a crash fix
- Every crash fix lands with a regression test. `hostile_params_never_panic` in `crates/engine/src/tests.rs` runs every command with junk parameters; a new command gets this for free.
- A crash report's `design.sc` and `replay.json` are the test's starting point. Put the test in the area's existing test file (see `.agents/skills/solidcraft-tests/SKILL.md`).

## When someone says the app crashed
The desktop app writes every panic and every unclean exit to a local crash folder, with the design and the commands that reproduce it (`solidcraft_engine::crash`, `docs/crash-reports.md`). Look there first:
- `solidcraft-cli crashes`, `solidcraft-cli crashes show <id>`, `solidcraft-cli crashes replay <id>`
- the `diagnostics.crash_reports` command, or the MCP `crash_reports` tool

Crashes and data loss are taken first, including in kernel code, which lives in `solidcore/` (CONTRIBUTING.md, "Kernel work goes in solidcore/").
