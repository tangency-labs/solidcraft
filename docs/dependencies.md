# Dependencies

Every crate we depend on compiles and runs on developer machines and CI runners, including
build-only and test-only crates. These rules keep the dependency tree current without letting a
compromised release reach us. `deny.toml` (and `solidcore/deny.toml`) enforce what can be
checked mechanically; the rest is for whoever writes or reviews a dependency change.

## Versions

- **Take a version only once it has been on crates.io for at least 14 days.** Most malicious
  releases are found and yanked within days. Check the publish date on the crate's crates.io
  versions page, or in `https://crates.io/api/v1/crates/<name>/versions`.
- **Security fixes are the exception.** A RUSTSEC fix, or an upstream security release on a line
  we already use (a wasmtime LTS patch, rustls, ring, tokio), goes in at once, after someone has
  read the diff between the locked and the new version.
- **cadmpeg is exempt from the 14 days** when its usual publisher made the release. Someone still
  reads the diff between the locked and the new version.
- **scx's crates that tangency-labs owns are exempt from the 14 days** (`scx-cadir-model` is the first).
  They come from tangency-labs/scx. Someone still reads the diff between the locked and the new version.
- If the newest compatible version is too new, take the newest one that is old enough.

## Lockfile updates

- **One lockfile pull request per batch**, not one per crate: `cargo update -p <crate>` for each
  crate in the batch, in the root workspace, in `solidcore/`, and in the plugin-example locks under
  `docs/book/plugin-examples/` when they share the crate.
- The pull request lists every crate as `old -> new` with its publish date, and says whether any
  package or source is new and whether any build script or proc-macro changed.
- A major-version bump is its own pull request, one crate family at a time.

## Build scripts and proc-macros

A `build.rs` or a proc-macro runs arbitrary code at compile time, so it gets a review before it
comes in:

- `deny.toml`'s `[bans.build] allow-build-scripts` lists every crate allowed a build script. A
  dependency change that brings in a new crate with a `build.rs` fails the Dependency advisories
  check until someone has read that build script and added the crate to the list. Look for network
  access, spawned processes, and files written outside `OUT_DIR`.
- When a lockfile update changes the version of a crate that has a build script or is a
  proc-macro, read the build script or macro diff between the two versions.
- A new proc-macro crate is called out in the pull request body and its source read; cargo-deny
  has no allow-list for proc-macros.

## Manifests

- Prefer `workspace = true`: declare the version once in the root `[workspace.dependencies]` (or
  `solidcore/Cargo.toml`'s) and inherit it in each crate, so two crates can't drift to different
  requirements for the same dependency.
- Only crates.io is allowed as a source; git dependencies and other registries are denied. The one
  exception is wgpu's git repository, which `deny.toml` allows at a fixed revision.

## What CI checks

The Dependency advisories job runs `cargo deny check advisories bans sources` nightly and on every
pull request or merge group that changes `Cargo.lock`, a `Cargo.toml` or `deny.toml`. It fails on:

- a known vulnerability or unsound API anywhere in the graph (`unsound = "all"`);
- a yanked crate (`yanked = "deny"`);
- a crate with a build script that is not on the allow-list;
- a git dependency other than wgpu's, or an unknown registry.

Unmaintained notices are reported but don't fail. The graph is checked with every feature turned
on, so a crate behind a feature flag is covered too.

Any advisory we ignore in `deny.toml` carries its reason and the condition for removing it.
