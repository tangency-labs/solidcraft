# Machine budget and code style

Moved from AGENTS.md (§2, §3) unchanged; AGENTS.md points here.

## Machine budget

8 cores / 16 threads shared by every agent.

```sh
export CARGO_BUILD_JOBS=2 RUSTC_WRAPPER=sccache      # sccache is installed in ~/.cargo/bin
nice -n 10 cargo test -p solidcore                     # every cargo command under nice
```

- Before claiming a unit, check load: `cut -d' ' -f1 /proc/loadavg`. If > 24, do not
  claim; finish or wait.
- After merging, delete your worktree's `bin/` (each worktree has its own cargo target).
- Unset `RUSTC_WRAPPER` if sccache is missing; the repo never requires it.

## Code style

**Numerics: ported code keeps upstream's, new code chooses for correctness.** Code that is
ported and unchanged keeps upstream numerics: same formulas, same operation order, same
iteration order, same branch structure for tolerance tests and degenerate cases. Do not
"simplify" `a*b + c` into `mul_add`, reorder sums, swap in `hypot`/`midpoint`, or replace
loops with library calls that change rounding there: the goldens record those bits, and
upstream's results came from matching order with no contraction. Code that fixes or replaces a
construction uses the numerics its correctness needs (exact predicates, interval enclosures,
certified rounding bounds) and says so in its doc comment. Everything else is Rust-first:

- **Data model.** Topology lives in `topology::Brep` arenas addressed by typed ids
  (`FaceId`, `EdgeId`, `VertexId`, `LoopId`, `ShellId`, `BrepId`); no pointers, `Rc`,
  or `RefCell` graphs. Geometry is concrete `enum`s (`Curve`, `Surface`) over structs,
  not trait objects. Points/vectors are `math::Vec3` (`Point3` is an alias, as upstream).
- **Kernel.** Tolerances, the random seed and caches are fields of `kernel::Kernel` (upstream
  `SmContext`). Take `&Kernel` (or `&mut Kernel` when using caches); a call that draws random
  numbers makes its own generator (`Kernel::seeded_rng`). It must stay `Send`.
- **APIs.** Return values, not out-params (tuples or small structs for multiple
  outputs). Fallible fns return `solidcore::Result<T>`; build `SolidError` with the
  `operation` path (e.g. `"nurbs::knots::insert"`) and entity id. Many optional
  arguments become an options struct with `Default`. Upstream `SmStatus` codes with no
  matching variant map to `SolidError::Upstream { code, .. }`.
- **Names.** Drop `NL_`/`Sm`/`SM_`/`smgu_`/Hungarian prefixes; snake_case fns,
  CamelCase types (`SmBSplineCurve` -> `BSplineCurve`, `NL_KnotInsert` -> `knot_insert`).
- **Organisation.** Place code in the crate that owns its layer (`docs/layers.md`, `layers.toml`):
  for example, `crates/solidcore-blend/src/blend/` for blend constructions,
  `crates/solidcore-nurbs/src/` for B-spline maths, `crates/solidcore-failure/src/` for failure
  data, or `crates/solidcore-kernel/src/` for modules not yet cut into a crate. Never put
  implementation code in the `solidcore` facade (`crates/solidcore/src/lib.rs` holds re-exports
  only). Use Rust's non-`mod.rs` layout (`<parent>.rs` with `<parent>/<child>.rs`), keep `mod`
  lines sorted, one per line, in their existing group so parallel merges conflict cleanly, and
  re-export stable public paths from `<parent>.rs`. Small unit tests stay inline in
  `#[cfg(test)] mod tests`; see below for splitting larger implementation and test modules.
- **Docs.** Every public item has a doc comment (`missing_docs` warns; CI uses
  `-D warnings`). Lints are in root `Cargo.toml` `[workspace.lints]`; do not add
  `#[allow]` for denied lints in library code.

### Splitting implementation and test modules

**Splitting an implementation within its layer.** Keep the split inside the crate that already
owns the layer so no new workspace crate or `layers.toml` dependency edge is added:

- Create `<parent>/<child>.rs` beside `<parent>.rs` (no `mod.rs`), declare `mod <child>;` (or
  `pub(crate) mod` / `pub mod`) in sorted order inside `<parent>.rs`, and re-export existing
  public items (`pub use child::...;`) from `<parent>.rs` so callers' `solidcore::<module>::...`
  paths do not change. Real examples: `crates/solidcore-failure/src/lib.rs` (`mod code;`,
  `mod fit;`, `mod kind;`, `mod remedy;`, `mod response;` with `pub use` re-exports),
  `crates/solidcore-blend/src/blend/blend_corner.rs` with `blend_corner/*.rs`, and
  `crates/cad-values/src/brep.rs` with `brep/*.rs`.
- Never place code in `crates/solidcore/src/`: `cargo xtask layers` rejects any item there other
  than attributes, `pub use`, and `pub mod NAME { ... }` blocks containing only those.
- Inside the uncut crate (`crates/solidcore-kernel/src/`), `cargo xtask layers` assigns each file
  to a planned crate by longest prefix in `layers.toml` `[modules]`. When `<parent>` matches a
  prefix in `[modules]`, `<parent>/<child>.rs` inherits that planned crate automatically unless a
  more specific prefix overrides it; modules with no matching `[modules]` prefix (such as
  `blend::round_room`) are skipped by the scanner, so check `layers.toml` `[modules]` before
  relying on that check. Where a module is covered, `scripts/ci/layer-violations.tsv` keys
  grandfathered upward references by exact file path: moving an existing upward reference into a
  new file creates a new `(file, to)` pair that `cargo xtask layers` rejects (and `--update`
  refuses). Put only layer-clean code (references within the same planned crate or to strictly
  lower layers) in new submodules, or eliminate the upward reference before moving it.
- Only add a new workspace crate when executing a planned cut from `layers.toml` `[planned]`
  (after all rows pointing into it are gone from `scripts/ci/layer-violations.tsv`) or after
  agreeing on the new layer entry in `layers.toml`.

**Unit test modules in `src/`.** Keep small unit tests inline in `#[cfg(test)] mod tests`. When
tests grow large or need a dedicated helper file, split them into a test-only module inside the
same crate:

- Sibling directory test file: `#[cfg(test)] mod tests;` in `<parent>.rs` pointing to
  `<parent>/tests.rs` (for example, `crates/cad-values/src/brep.rs` and `brep/tests.rs`).
- Sibling `*_tests.rs` file: `#[cfg(test)] #[path = "<name>_tests.rs"] mod tests;` (for example,
  `crates/cad-values/src/profile/line_family.rs` and `line_family_tests.rs`,
  `crates/solidcore-blend/src/blend/fit_search.rs` and `fit_search_tests.rs`, or
  `crates/solidcore-kernel/src/blend/round_room.rs` and `round_room_tests.rs`).
- Crate-level test module in a higher-layer crate when testing lower-layer code with higher-layer
  fixtures: `#[cfg(test)] mod kernel_tests;` in `crates/solidcore-blend/src/lib.rs` (a lower
  crate cannot dev-depend on a higher layer).
- In `crates/solidcore-kernel/src/`, `cargo xtask layers` (`crates/xtask/src/layers/scan.rs`)
  skips out-of-line `#[cfg(test)] mod <name>;` / `#[cfg(all(test, ...))] mod <name>;` declarations
  only when the file sits at the module's default path under `src/` (matching the declared
  `<parent>::<name>` path, not redirected to a sibling directory by `#[path]`), and any file whose
  module name is `tests`, ends with `_tests`, or starts with `test_`. Naming split unit-test files
  `tests.rs` or `<name>_tests.rs` guarantees the scanner excludes them even when redirected by
  `#[path]`.
- An inline `#[cfg(test)]` block ends the scan of its file: `cargo xtask layers` ignores every
  reference after the first `{`-delimited `#[cfg(test)]` (or `#[cfg(all(test, ...))]`) block, not
  only the references inside it. Put inline test modules last in a file so production code is never
  skipped.

**Integration test modules vs. Cargo `[[test]]` targets in `tests/`.** Distinguish a new test
source file from a new Cargo test target:

- `crates/solidcore/Cargo.toml` and `crates/solidcore-ops/Cargo.toml` set `autotests = false` so
  the kernel links once per area binary instead of once per test file. `solidcore` has six area
  binaries (`blend`, `booleans`, `geometry`, `offset`, `sweep`, `topology` at
  `tests/<area>/main.rs`) plus `panic_fuzz`. `solidcore-ops` has one shared `ops` binary
  (`tests/ops/main.rs`), `kernel_cases`, and process-isolated `[[test]]` targets.
- For a small regression test, add a `#[test]` function to the area's existing topic file rather
  than creating a one-off per-bug file.
- When a focused test suite merits its own source file (for example, a cohesive subsystem or
  profiling harness), add `tests/<topic>.rs` and register one sorted two-line entry (`#[path = "../<topic>.rs"]`
  followed by `mod <topic>;` on the next line) in the existing area binary's `tests/<area>/main.rs`
  (or `crates/solidcore-ops/tests/ops/main.rs`). That adds a module inside the existing area
  binary without creating a new Cargo `[[test]]` target or extra link step.
- Add a new `[[test]]` entry in `Cargo.toml` only when process-level isolation or a dedicated
  named runner is required: for example, a process-wide panic hook (`tests/panic_fuzz.rs`),
  process-wide `session::set_fixes` (enforced by `no_module_sets_the_process_fixes` in
  `crates/solidcore-ops/tests/ops/main.rs`), or the `kernel_cases` rig runner.
- Because `autotests = false` ignores unregistered files, `every_test_file_is_built` (in
  `crates/solidcore/tests/topology/main.rs` and `crates/solidcore-ops/tests/ops/main.rs`) fails
  until every `tests/*.rs` file is either mounted in an area `main.rs` or declared as a
  `[[test]]` target in `Cargo.toml`.

**Discovery, focused execution, and full coverage.** Run these from `solidcore/` (note that
libtest filters match substrings rather than anchored module prefixes, so confirm matched names
with `-- --list`, pass `-- --exact` for one full test name, or use `cargo nextest` with
`-E 'test(/^<module>::/)'`):

```sh
# 1. Layer check (all crates, uncut solidcore-kernel ratchet, and facade re-export check):
cargo xtask layers

# 2. Unit test discovery, focused module run, and full crate run (example: solidcore-failure):
cargo test -p solidcore-failure --lib -- --list
cargo test -p solidcore-failure --lib remedy::tests::
cargo test -p solidcore-failure --lib

# 3. Area binary discovery, focused module run, full area run, and registration check:
#    each `#[path]` file prefixes its test names with `<file>::`.
cargo test -p solidcore --test blend -- --list
cargo test -p solidcore --test blend fillet_session::
cargo test -p solidcore --test blend
cargo test -p solidcore --test topology every_test_file_is_built
cargo test -p solidcore-ops --test ops blend::
cargo test -p solidcore-ops --test ops
```

### File header

Every ported file starts with:

```rust
//! One-line summary of what the module does.
//!
//! Upstream: `source/SMLib/src/NL_KnotVec.cpp`, `source/SMLib/inc/NL_KnotVec.h`.
//!
//! | Rust                    | Upstream                         |
//! |-------------------------|----------------------------------|
//! | [`KnotVector`]          | `NL_KNOTVECTOR`                  |
//! | [`KnotVector::insert`]  | `NL_KnotInsert`                  |
//! | `find_span` (private)   | `nl_FindSpan`                    |
//!
//! Deviations: <anything not 1:1, e.g. out-param -> return value, rand() -> Kernel::seeded_rng>.
```

## Figures

Schematics are drawn in VectorCraft, never by hand-writing SVG. Each figure is exported to its
doc's folder as SVG with live text (`outlineText: false`), so its labels stay readable in the
file, its `.vectorcraft` source kept next to it, and embedded with a Markdown image link and a
one-line caption that says what to look at. A figure's alt text says what it shows; when it has
arrows, the alt text states the flow step by step, since the file records no connection between
an arrow and its boxes. Captions name
things, never colours. When several agents share one VectorCraft instance, draw each figure in
one `command_batch` (new document, drawing, save, export), so nothing interleaves.

The palette is the one `docs/generic-blend.md`'s figures use:

| What | Colour |
|---|---|
| the subject (the definition S, the true curve or surface) | accent blue `#1f6fb2`, 3 pt |
| nets, control points, marched points, text | black `#000000` |
| tolerance bands, enclosures | pale blue `#dce9f5` |
| construction (frames, normals, radii, axes) | dashed grey `#999999`, 1.5 pt |
| secondary lines, a proved or start point | dark grey `#555555` |
| surfaces, faces | pale grey `#f0f0f0` |

A white background over the whole artboard; one font, Helvetica (titles 20 pt bold, labels 14
pt, notes 12 pt); every label beside what it names, with a thin leader line when it's farther
away, and no text over a line or other text. Check each figure with a render before exporting.

