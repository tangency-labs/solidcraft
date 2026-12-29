---
name: solidcraft-tests
description: "Use when writing, placing or running tests in SolidCraft: a regression test for a bug, an engine test for a command, a UI scenario, a reference (oracle) test, goldens, or when CI fails a test you did not touch."
---

# Where tests go and how to run them

The long form is `docs/book/src/dev/testing.md`.

## Placement
- Put a regression test in its area's existing test file (booleans, blends, shell, STEP, naming, ...), never a per-bug file (#3226). In `autotests = false` crates, register focused files via `#[path]` in `<crate>/tests/integration.rs` (`crates/engine`, `crates/ui-egui`, `apps/solidcraft-cli`) or `tests/<area>/main.rs` (`solidcore`, `solidcore-ops`), unless process isolation or a runner needs `[[test]]` (`solidcore/docs/agent-style.md`).
- Engine tests sit next to the code or in `*_tests.rs` files, measured against a value you can derive.
- UI scenarios are JSON in `crates/ui-egui/tests/scenarios/*.json`. Put `{"pending": "why"}` in a scenario that records a bug before it is fixed, and remove it in the fixing PR.
- Reference tests live in `tests/oracle/<case>/recipe.json` with `expected.json`, run by `cargo xtask oracle`, expected values in closed form (`tools/oracle-analytic/`) or from FreeCAD run separately (`tools/freecad-oracle/`). Known failures name `"known_failure": "#123"`. Never change expected values to match SolidCraft or take them from commercial CAD.
- Crash fixes: a regression test from the report's `design.sc` and `replay.json` (`.agents/skills/solidcraft-crash-safety/SKILL.md`).

## Unit test or rig case
- Unit tests check logic: chain picks, name resolution, history labels, refusal wording, hostile input, parsing and saving.
- The rig asserts geometry (exact volumes, shapes, seams, refusals) with a hand-derived answer. A test doing both keeps only its logic. `tests/kernel-cases/` only shrinks: kernel cases go to solidcore (CONTRIBUTING.md "Tests"); command, UI and product-rule cases stay here.

## A failing test needs its fix
A failing test cannot merge without its fix (it turns `main` red): include it, or list the test and cause in `tests/KNOWN_FAILING_TESTS` (`cargo xtask known-failing`); the fix drops the line.

## Running
- `cargo xtask test` builds with `--profile ci` and runs every test binary at once; args after `--` filter each binary (`cargo xtask test -- shell`). Note debug-only failures in the PR.
- `SOLIDCRAFT_TEST_JOBS=N` bounds concurrent commands. `cargo xtask fast` before a commit (kernel: `--units <id,...>`); CI runs `cargo xtask ci`.
- Tests run in their own processes: no shared state, no wall-clock timing.

## Goldens, matrices and skipped tests
- The kernel's reference is the ladder (`tests/kernel-cases/ladder/`, `cargo xtask kernel-cases --ladder`, `docs/kernel-ladder.md`).
- `ci` runs `kernel-rig.yml` (areas by `PATHS` against `KNOWN_FAILING`, the ladder against its golden). In the same PR a fix drops its line, a kernel update's new failure adds one, a changed ladder result is re-recorded (`--record "why"`), a new command gets an `EXEMPT` line (`tests/kernel-cases/README.md`).
- Maintainers' PRs run native, GPU and reference tests on affected packages; others wait for `approved-for-ci`. `release-gate.yml` runs all before develop replaces main.
- The action matrix is a ratchet: bless a newly passing action (`cargo xtask action-matrix --bless`, `docs/action-matrix.md`).
- PRs skip a few heavy tests, run in the merge queue, nightly and on `main`. Check them after merging (`.config/nextest.toml`).
- Mutation testing: `docs/mutation-testing.md`.
