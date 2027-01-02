# Test harnesses

`cargo xtask ci` is the check to run before you push. It runs fmt, `xtask assets`,
`xtask licences --check`, `xtask layers`, clippy with `-D warnings`, the tests with the `ci`
profile and the wasm build check. Like a pull request, it leaves the heavy tests and the action
matrix sample to the merge queue (`SOLIDCRAFT_TEST_HEAVY=1` runs them), and it builds each
shared crate on its own only when the change can affect it, without running its tests there
(the workspace's test run runs them; `cargo xtask shared` runs them on their own).

It does not lint or test the kernel's own workspace, `solidcore/`. When you change code there, also
run `cargo xtask fast` (below). A kernel change also needs the comparison with `main`'s results that
solidcore/AGENTS.md §4 asks for, which `cargo xtask fast` does not make.

It numbers each step as it starts and times it as it ends (`ci: [7/17] clippy -D warnings: ok in
3m12s`), counting only the steps this run makes, and a failure names its step.
`--status-file PATH` also keeps one line of JSON about the current step in that file
(`{"step":7,"total":17,"name":"clippy -D warnings","state":"running","seconds":0}`; the state is
`running`, `ok` or `failed`), for a script or an agent that watches a long run.

Clippy builds in a target directory of its own (`target/clippy`), so it and the test build don't
rebuild each other's crates.

`cargo xtask fast` is a narrower check for while you work: it tests only the packages your change
touches, and it doesn't replace `cargo xtask ci` before a push. It compares your branch with
`origin/main` (`--base REF` for another), counting committed, uncommitted and untracked files, and:

- formats the code;
- runs the quick checks of `cargo xtask ci` (assets, lists, skills, layers, ui-containers,
  mesh-decisions, step-records, and `shared`, `licences --check` and `icons` for what the change can affect);
- runs `cargo clippy --workspace --all-targets --profile ci -- -D warnings`, the same build as
  `cargo xtask ci`, so a change that breaks another crate still fails;
- tests only the packages whose files changed, as `scripts/ci/affected.py --owners` maps them,
  with nextest's `local-ci` profile (it inherits `ci`: no heavy tests), from the same test build
  as `cargo xtask ci`,
  and grades the results against `tests/KNOWN_FAILING_TESTS` as CI does;
- when code in `solidcore/` changed, checks its own workspace as solidcore/AGENTS.md §4 asks:
  `cargo clippy --workspace --all-targets -- -D warnings`; the tests of every solidcore crate
  except `goldens` and `solidcore-ops`, which are tested only when the change touches them (a
  break often shows in a crate the change did not touch); and the `solidcore` wasm check;
- for a kernel change, runs the goldens of the units named with `--units` (the ids on your pull
  request's `Units:` line, separated by commas: `cargo xtask fast --units <id,...>`); without
  `--units` it prints a reminder instead. The kernel rig and the publish dry run are left to CI.

`-p PACKAGE` (repeatable) picks the packages to test instead, `--list` only prints what would
run, and arguments after `--` go to the test runner (`cargo xtask fast -- sketch`). Every step
runs even after one fails, and the failures are listed at the end: check each against `main`
before blaming your change. With cargo-nextest installed it runs the tests as pull-request CI
does: without the heavy tests and the action matrix sample. Without it the tests fall back to
`cargo test`, which runs the heavy tests and the doc tests too and takes much longer: install it
first (`cargo install --locked cargo-nextest`, https://nexte.st).

`cargo xtask ci --affected` is a shorter `ci`, and enough before a push. It makes the same checks, but
of the tests it runs only the ones your change is likely to break. As with `ci`, code in `solidcore/`
needs `cargo xtask fast` too. `--affected` runs:

- every test of the modules whose files changed (`src/cmd/sheet.rs` is `cmd::sheet`) and of the test
  programs (`tests/NAME.rs`), or of the whole package when its tests are few or the change does not
  name a module (`lib.rs`, its manifest, the helpers the tests share);
- of the changed packages and all that depend on them, the tests that take CI under 1.5 seconds.

When no code changed, it runs no clippy, tests or web-offline-test. When only `xtask` can be affected,
as by a change to a skill in `.agents/`, it checks and tests that package alone. `--list` prints what
it would run and about how long that takes, and stops.

The times are those of CI's last nightly run on `main`, so the same change runs the same tests on
every machine. The GitHub CLI, `gh`, downloads them (about 2 MB) when there is a newer run, and needs
you to be logged in (`gh auth login`). Without it, or offline, the times downloaded last are used. With
none, it stops at once and says so: `--without-times` then runs every test the change can reach, which
can take several times as long.

It also needs cargo-nextest. `NEXTEST_TEST_THREADS=N` bounds the tests it runs at once; when
`SOLIDCRAFT_TEST_JOBS` is set, which nextest does not follow, it stops and says so. It builds the
workspace's tests as CI does, so it saves test time, not build time.

It can miss a break. On 341 pull requests whose own CI run had failed, it would have shown a failure
in 86 % of them, for less than a quarter of the test time. The merge batch runs the rest.

CI checks the rest. On the pull request it tests the packages and solidcore crates you changed,
compiles what depends on them and runs web-offline-test. A kernel change also runs the engine tests
of its kind of operation (fillets, booleans and so on), and a few files run a test of another package
that depends on them (`NAMED_TESTS` in `scripts/ci/affected.py`), unless the change is only in `solidcore/`.
A run that passed counts for 72 hours from the landing of the `main` it was tested with. The merge
batch adds the tests of what depends on them, the wasm build of the application crates,
the doc tests, the heavy tests and the action matrix sample, so a green pull request run does
not show that those pass.

Two limits of that selection:

- A data file that one package names and another reads with its whole folder starts only the first
  package's tests on the pull request. The merge batch runs both.
- A push to `main` that no batch tested, such as a release, is tested by its own run. If a tested
  batch lands while that run still waits, GitHub cancels it, and the nightly run is the next to test it.

| Harness | Where | What it catches |
|---|---|---|
| Unit and engine tests | next to the code, `*_tests.rs` | measured results: volume, area, topology counts against derived values |
| Hostile input | `hostile_params_never_panic`, `crates/engine/src/tests.rs` | every command × every documented parameter × junk values: errors, never panics |
| Sketch fuzz | `crates/engine/tests/unit/cmd/sketch_fuzz_tests.rs` | random sketches through the solver and profile finder |
| UI scenarios | `crates/ui-egui/tests/scenarios/*.json` | the real app, headless: clicks, keys, drags, assertions |
| Layout tests | `crates/ui-egui/tests/ui_layout.rs`, `window_widths.rs` | panels and dialogs at every window width |
| Design-file corpus | `apps/solidcraft-cli/tests/corpus` | every saved file version still opens and evaluates the same |
| Kill mid-save | `apps/solidcraft-cli/tests/kill_mid_save.rs` | a save killed at any moment leaves a readable file |
| Reference tests | `cargo xtask oracle` → [docs/oracle.md](oracle.md) | parts rebuilt from `tests/oracle/*/recipe.json`, compared with analytic or FreeCAD expected values |

## Dependency advisories

Scheduled and manually dispatched CI runs have a separate **Dependency advisories** job that
checks advisories, bans and sources. A pull request or merge group that changes `Cargo.lock` or
any `Cargo.toml` runs the same job for advisories only, and `ci` requires it then; other pull
requests skip it, so a new advisory does not fail an unrelated change. To run the nightly scan
locally:

```sh
cargo install cargo-deny --version 0.20.2 --locked
cargo deny --locked check --warn unmaintained advisories bans sources
```

The checked-in `deny.toml` rejects vulnerabilities and unknown registries/git sources.
Unmaintained crates, yanked versions and duplicate versions warn; licences remain covered
by `cargo xtask licences --check`. Review advisory failures and update dependencies rather
than adding broad ignores. The first scan prompted an update to quick-xml 0.41.0 for
[RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194) and
[RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195).

Coverage excludes the version matching of local path patches: `egui-wgpu` and `winit` in
`vendor/`, and the vendored kernel in `solidcore/`. Their checked-in
code and patches still need comparison with their permissively licensed upstreams; a green
scan does not establish their security or incorporate an upstream fix automatically.

## UI scenarios

A scenario is a JSON list of steps run against the real app with a headless egui context:

```json
[
  {"start": "sketch.create"},
  {"click": {"plane": "XY"}},
  {"start": "sketch.rectangle.two_point"},
  {"click": {"sketch": [0, 0]}},
  {"click": {"sketch": [40, 30]}},
  {"expect": {"errors": 0}}
]
```

A new file in `crates/ui-egui/tests/scenarios/` is picked up automatically. To record a bug
before it's fixed, add a `{"pending": "why"}` step; its test is then ignored with that reason, and
the fix removes the step.

## CI profile

CI runs the tests with `--profile ci`: light optimisation, line tables, no LTO and debug
assertions off, which builds much faster than `--release`. If a test fails only in a plain
debug build, say so in the PR.

Run `cargo xtask test` to build with this profile and run the test binaries concurrently,
with doc tests alongside. Arguments after `--` go to each test binary, for example
`cargo xtask test -- shell`. To run the test binaries sequentially instead, use
`cargo test --workspace --profile ci`. On a loaded machine set `SOLIDCRAFT_TEST_JOBS=N` to
bound how many test binaries and side commands run at once; each binary then gets
`RUST_TEST_THREADS` and `ACTION_MATRIX_JOBS` of `max(1, cpus / N)` so the binaries in flight
share the machine instead of each defaulting to one worker per CPU. Setting
`RUST_TEST_THREADS` or `ACTION_MATRIX_JOBS` yourself overrides that split, and leaving
`SOLIDCRAFT_TEST_JOBS` unset keeps the original all-at-once behaviour.

## Test-level scheduling for full local CI

With [cargo-nextest](https://nexte.st/docs/installation/pre-built-binaries/) installed,
`cargo xtask ci` builds the workspace tests once, then runs each test in a process of its own
with the `local-ci` nextest profile, which inherits `ci`: the default filter leaves out the heavy
tests, `-E` the action matrix sample, and the longest tests start first. `SOLIDCRAFT_TEST_HEAVY=1`
runs both too (the action matrix then starts first, with its CPU slots reserved). It does not
stop after a test failure and does not retry failures, and grades the results against
`tests/KNOWN_FAILING_TESTS` as CI does. Tests marked `#[ignore]` remain ignored.
It runs a test per CPU; `NEXTEST_TEST_THREADS` overrides that. The action matrix's child workers
default to the smaller of that budget and the host CPU count; `ACTION_MATRIX_JOBS` explicitly
overrides this worker count. On Windows, the `solidcraft-gpu` and app packages, plus UI
offscreen/GPU tests, use a serial group. The Wasm check and doc tests still run alongside, and
the web-offline gate still follows a successful native/Wasm/doc run.

The runner keeps Cargo and binary metadata under `target/xtask-nextest/` and reuses it for the
native run, freeing Cargo to run the side gates. Nextest prints each test's result and duration
as it finishes. Without nextest, or with `SOLIDCRAFT_TEST_RUNNER=libtest`, `cargo xtask ci` runs
each test binary with libtest as `cargo xtask test` does, heavy tests included;
`cargo xtask test` and its Cargo/libtest argument forwarding are unchanged. Unknown runner names
fail explicitly.

## CI sharding and heavy tests

On GitHub, one job builds the tests into a [cargo-nextest](https://nexte.st/) archive and four
jobs run a quarter of the tests each (two halves on a pull request; `--partition slice:N/4`,
settings in `.config/nextest.toml`), the slowest tests first; doc tests run in their own job.
Pull requests skip a few heavy tests (each takes one to twelve minutes); they run on every push to
`main`, nightly, and in `cargo xtask test` (and in `cargo xtask ci` with `SOLIDCRAFT_TEST_HEAVY=1`,
or without nextest):

- `solidcraft-engine`: everything in `tests::robustness`,
  `pattern_suppress_tests::enclosure_arc_extinction_keeps_a_real_sharp_inner_lip_after_resize_and_reopen`,
  `pattern_suppress_tests::enclosure_datums_follow_wall_height_and_board_depth_with_material_proofs`,
  `cmd::plastic::tests::enclosure_snap_fit_follows_resized_front_wall`, the `atomic_commands` contract tests
- `solidcraft-kernel`: `tests::boolean_identity_on_tangent_primitives`,
  `tspline::tests::hostile_tsplines_never_panic`, and the `boolean_props` property tests
  (these run only in the nightly "Property tests" job: their inputs are random, so main skips them too)
- `solidcraft-kernel-solidcore`: `step_export_bytes::step_export_keeps_its_bytes_and_reads_back`
  (about half a minute; in the merge queue so a change of the exported STEP text is seen before it lands,
  and on a pull request that touches STEP code, STEP test files or an `exchange-` entry in
  `result_versions/pending/`, or the kernel's curve and surface evaluation together with a crate this
  job tests)
- `solidcraft-ui-egui` scenarios: `acceptance_sensor_enclosure`
- the tests that take over a minute on a CI runner (#25666):
  - `solidcraft-engine`: `cmd::drawing_revision::tests::hostile_revision_calls_are_refused`,
    `cmd::sketch_modify::tests::pattern_tests::a_pattern_too_large_to_solve_says_why`,
    `cmd::sheet::convert_tests::recognize::a_perforated_channel_read_back_from_step_finds_its_bends_and_holes`
  - `solidcraft-ui-egui`: `file_load_ui_tests::insert_design_reads_the_saved_design_while_the_window_draws`,
    `prefs::tests::smed_is_a_driver_choice_where_it_runs`
  - `solidcraft-kernel`: `tests::fillet_tabbed_plate_outer_loop_and_partial_selection_after_hole`
  - `solidcraft-smlib`: `core::blend_tests::a_curvature_round_takes_each_wedges_equal_area_in_one_call`
  - `solidcraft-feature-shaft-spline`: `tests::hostile::hostile_numbers_through_every_public_function_never_panic_or_hang`

A few more run only nightly and in Run workflow (the release gate runs them too); the merge queue
and pushes to `main` skip them as well (the `ci-merge` profile in `.config/nextest.toml`). They
are the geometry tests that took over about 45 s on a CI runner, the certified-geometry tests
(Certify geometry is off by default) and the whole naming corpus, of which every run checks a
fixed sample (`a_sample_of_the_corpus_names_alike_every_build_and_fails_where_a_reference_is_gone`):

- `solidcraft-cli`: `naming_corpus::corpus_designs_name_alike_every_build_and_fail_where_a_reference_is_gone`
  (a merge batch that changes an example design or this test runs it too, and a pull request that
  adds or changes designs it reads runs it on those designs only)
- `solidcraft-engine`: `tests::blend_fit::a_sliver_rim_along_a_round_on_an_extended_spline_wall_is_certified`,
  `tests::hostile_params_never_panic`,
  `cmd::features_more::tests::a_tapered_text_joins_a_block_on_its_face_or_hanging_over_its_edge`,
  `thread_tests::flat_flank_threads_on_holes_beside_each_other_all_build`,
  `cmd::shaft_spline::tests::hostile_parameters_never_panic_and_absurd_values_are_refused`,
  the two `cmd::surface::tests::a_face_picked_on_a_*spline_wall_survives_a_change_of_the_spline`,
  the four `cmd::features::patterns_tests::*_patterns_repeat_modelled_tapered_holes*`,
  `unit::cmd::thread_engagement::tests::modelled_threads_engage_as_cosmetic_ones_do`,
  `unit::cmd::thread_engagement::tests::a_moved_modelled_screw_takes_its_thread_record_along`,
  `unit::schema::surface_midsurface::tests::the_acceptance_stiffened_panel_pairs_its_drafted_walls_and_reports_its_lofts`,
  `unit::cmd::gears_tests::turning_a_double_helical_gear_into_a_ring_drops_the_flag_but_an_explicit_true_is_refused`
- `solidcraft-doc`: `eval::cost_tests::a_modelled_thread_on_holes_apart_matches_one_thread_per_hole`
- `solidcraft-kernel`: `sweep_rails_tests::a_rail_along_a_dense_polyline_joins_its_runs_in_a_balanced_union`,
  the two `step_in::tests::a_coil_spring_wire_*`, `heal::tests::heal_and_offset_face_handle_more_than_max_points_split_edges`
- `solidcraft-smlib`: `ssi_corpus::solidcore_global_intersect_at_1e_6`
- `solidcraft-ui-egui`: `viewport::grid_tests::the_picture_is_the_same_without_the_grid_pieces_outside_it`
  (96 pictures drawn in software)
- `solidcraft-feature-forms`: `fitting::tests::a_form_fit_budget_error_names_a_tolerance_that_passes`
- `solidcraft-sketch`: `construct_tests::fan_polygons_mirror_without_the_seed`,
  `construct_tests::fan_polygons_keep_every_triangle_on_dimension_edits`

The **action matrix** (`apps/solidcraft-cli/tests/action_matrix.rs`) tries every ordinary action
(sketch, offset plane, press pull, hole, draft, shell, fillet, chamfer, construction geometry, move,
mirror, pattern) on every face, edge, vertex and body of a corpus of designs and compares with a
checked-in baseline: an action that passed there and fails now fails the test. The merge
queue, `main` and the nightly run check a fixed sample; the nightly "Action matrix" jobs run it all,
and each job's summary says how many actions had no entry to be judged by. After a fix, record what passes now with
`cargo xtask action-matrix --bless`. The results and the causes of the failures are in
[the action matrix page](https://github.com/bherbruck/solidcraft/blob/main/docs/action-matrix.md).

To run exactly what a pull request runs: `cargo nextest run --cargo-profile ci --profile ci`;
`--profile ci-merge` for what the merge queue runs, and `--ignore-default-filter` for the full set. A new test that takes over a minute on CI can
join the list (the `default-filter` in `.config/nextest.toml`) if it guards robustness rather
than everyday behaviour; a geometry test that takes over about 45 s can join the nightly list
(both profiles' filters).
