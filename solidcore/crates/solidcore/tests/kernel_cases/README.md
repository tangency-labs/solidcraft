<!-- SPDX-License-Identifier: Apache-2.0 -->

# Kernel rig corpus

This folder holds the kernel's operation-level cases as data, one entry each, by area: every case of SolidCraft's kernel rig (`tests/kernel-cases/` there, which takes no new cases), and every kernel case added since. An entry holds the operation that made the case's result, its operand bodies as B-rep records (`solidcore-record`), its parameters, the fix set and the expected values. It's the input of solidcore's operation-level gate (#2394). The gate checks whole fillets, shells, booleans, sweeps and threads against exact or closed-form values.

The runner that replays the entries is `crates/solidcore-ops/tests/kernel_cases.rs` (see [Running](#running)). The operations are SolidCraft's compositions of kernel calls (picks, per-edge fillet sessions, setbacks, the overflow retry, the stitch, error mapping), and their one home is `solidcore-ops` (`docs/layers.md`). `crates/solidcore-record/tests/kernel_cases_corpus.rs` checks the corpus itself:
- every record reads as the record and passes its structural validation;
- every operation's operands are given records or earlier outputs;
- recorded volumes of passing cases without known-failure markers agree with independent
  analytic expectations, as described below;
- every case the manifest names has its file, and is one the kernel alone does not account for;
- no two nonempty traces contain exactly the same calls, operand import options and decoded
  operand records. Descriptions, expected values and gzip filenames do not make a replay
  distinct. Numbers are compared exactly, without a tolerance. Empty traces remain records
  of unsupported application operations and are not kernel replay inputs.

## Where it comes from

SolidCraft's cases were exported. In a SolidCraft checkout at the commit `manifest.json` names (`solidcraft`), pinned to the solidcore rev it names (`solidcore`), run:

```sh
cargo xtask kernel-cases --cli target/release/solidcraft-cli --export DIR
cargo xtask kernel-cases --ladder --cli target/release/solidcraft-cli --export DIR
```

Each case runs as the rig runs it, with the kernel's operations traced at the boundary between SolidCraft and the kernel (SolidCraft's `crates/smlib`, `trace.rs`). The trace records:
- each body made from a record, with that record;
- each operation, with its operands, its parameters and its outputs or error;
- each body written back as a record.

## Layout

- `<area>/<case>.json`: one entry. A ladder case's area is `ladder/<tier>`.
- `<area>/<case>.bodies.json.gz`: the entry's operand records, `{"b<n>": record}`, gzip.
- `<area>/<case>.jpg`: the case's render, where it has one: the site's case gallery shows it.
- `manifest.json`: the SolidCraft and solidcore commits the cases were exported at, and every case that isn't expressible, with its reasons.
- `../kernel_cases_known_failing/<area>/<case>.json`: the kernel cases that fail today, the one list, one file per case (named by the case, so pull requests that list or unlist different cases never touch the same file): `issue`, `reason` and, optionally, `fails`. Seeded from the entries' `rig.known_failing`; an entry whose `issue` is `to file` has none yet. To list a case, add its file; to unlist it, delete the file. A file whose case the corpus does not have fails the rig.

## An entry

| Field | Meaning |
|---|---|
| `case`, `area`, `sources`, `what` | The case, as SolidCraft's rig names it. |
| `calls` | The operations in execution order: `op`, `inputs` (bodies `b<n>`), `params`, and `outputs` or `error`. Keep discarded tool construction and handled attempts too, even when their outputs do not reach the final bodies. |
| `refused_as` | Optional string on a call with `error`: a part of the error's text the replay must give. Without it any error matches the traced refusal; with it a different failure (a blend that fails inside instead of being refused) does not. This holds for a handled refusal (`continued`) too: a different error fails the case before replay goes on to the later calls. |
| `continued` | Optional boolean on a call with `error`. `true` means the application handled this refusal: replay must observe a refusal, continue to any later calls, and grade the final result. A handled refusal can be the last call when the application keeps an earlier body. Omitted or `false` keeps the terminal-refusal behavior. A marker after a terminal refusal is invalid. |
| `bodies` | The operand bodies given as records: `trusted` and `keeping_splines` say how SolidCraft read each record into the kernel. |
| `params` | The operation's arguments as SolidCraft passed them. A pick by points is `{kind, points, tolerance, picked}`: each point's pick is `{index, at}`, the entity's index in the body's list of its kind and where it is (an edge's ends, a vertex's point), or `{miss}`. |
| `result` | The bodies the case ends with: `made` by an operation, or an `operand` carried through unchanged. |
| `outcome` | `ran`, and for a stopped run the engine's error and the failing operation's `kernel_error`; `raw_counts`, the records' own face, edge and vertex counts. |
| `expected` | Exported `expected.json` values, or independently derived solidcore expectations. Optional `seams` are graded as described below, even when counts and volume come from `rig`. |
| `rig` | SolidCraft's result at the pin: `status`, `error`, `refused_with`, `measured` (body count, merged face, edge and vertex counts, volume, area) and `known_failing`, the case's line in its area's known-failing list. |
| `golden` | A ladder case's golden status and counts (never its time). |
| `gallery_note` | Optional: what the case gallery (the site's `cases.html`) says beyond `what` and the case's status, such as why it passes, how its round ends or what its failure means. Nothing reads it but the site. |
| `operation_expressible` | The kernel alone accounts for the result: the last traced operation failed, or every final body is an operation's output or an operand. |
| `expressible` | That, and every value graded is the kernel's. |
| `why_not` | Why the operation isn't the kernel's alone. |
| `ungraded` | What SolidCraft grades that the kernel doesn't measure: `continuity`, `watertight`, `files`, `results`, `construction`, `flat_pattern`, counts that SolidCraft's merging across analytic surfaces changes, and a refusal graded on SolidCraft's wording of the kernel's error. |
| `traced_ops` | Every operation the case's commands made, for reference. |

### Analytic volume expectations

When `expected.source` is `"analytic"`, `rig.status` is `"pass"`, and
`rig.known_failing` is null or absent, the corpus checker compares
`rig.measured.volume_mm3` with `expected.volume_mm3`, if both are present.
Other statuses and non-null known-failure markers skip this comparison.
Known-failing entries intentionally preserve SolidCraft's incorrect output.
A scalar uses `expected.tolerance.abs_mm` as an absolute volume difference when given.
Otherwise, the allowed difference is `expected.tolerance.rel * abs(expected.volume_mm3)`,
with a default relative tolerance of `1e-3`, matching the replay runner.
A two-number interval includes both endpoints and is not widened by the tolerance.
Entries without a recorded volume, including hand-written cases, skip this comparison.
Re-exporting a passing case without a known-failure marker must not hide a disagreement
with its independent expected volume.

For a hand-written case whose expected result is relative to an unchanged operand, `expected`
may name that body with `volume_increase_over` and give `volume_increase_upper_mm3`. The runner
measures the unchanged body and requires the result volume to be strictly greater and no more
than that upper bound above it. Derive the bound independently from the operation's geometry;
the measured operand is only the baseline, not an expected output value.

### Seam expectations

`expected.seams` is a nonempty array of geometric edge expectations. Each names a result
`body` (zero-based, default `0`), two `ends` (either orientation), `normal_dot`,
`position_abs_mm`, `normal_dot_abs`, `max_edge_tolerance_mm`, and `max_gap_mm`.
Exactly one edge must match each endpoint pair, and no edge may be consumed twice.
It must have two uses, the expected outward-normal dot, and a finite stored record
intersection tolerance below its independent cap. Every edge/face sample's distance
plus rounding bound must also fit `max_gap_mm`, independent of the stored tolerance.
These are sampled regression checks, not whole-edge certificates. Derive coordinates,
angles and caps from the construction, and explain the tolerance convention in the case.

## Adding a case

New kernel cases come here. A case about a command, the UI or a product rule stays in SolidCraft as a test there.

1. **The entry**, `<area>/<case>.json` in an existing area (a new area is a new folder): `case` (`<source number>-<short-name>`, the issue or pull request it comes from), `area`, `sources`, `what`, `calls`, `bodies`, `records`, `params`, `result`, `expected`, `operation_expressible`, `expressible` and, where they apply, `why_not` and `ungraded`, as [An entry](#an-entry) gives them. `rig`, `golden`, `outcome` and `traced_ops` come with an export and are left out of a hand-written entry.
2. **The operand records**, `<case>.bodies.json.gz` beside it (gzip, no timestamp): `{"b<n>": record}`, one solidcore B-rep record per body `bodies` names. Keep them small: the bodies the operation takes, not a whole design.
3. **The expected values** in `expected` (SolidCraft's `expected.json` format) are closed-form or exact: a volume, an area, a distance or a count derived by hand or from analysis, with the derivation in `what`. Never a kernel's output, solidcore's included, and never a value taken from commercial CAD.
4. **The manifest:** for a case the kernel alone does not account for, add it to `not_expressible` in `manifest.json` with the reason. Nothing else: the manifest keeps no per-area totals (the corpus test counts the case files).

To export a case from SolidCraft instead of writing it: draft it there as `tests/kernel-cases/<area>/<id>/recipe.json` and `expected.json`, run `cargo xtask kernel-cases --area <area> --cli target/release/solidcraft-cli --export DIR`, copy `DIR/<area>/<id>.json` and its `.bodies.json.gz` here, and delete the draft there.

`cargo test -p solidcore-record --test kernel_cases_corpus` runs the corpus checks listed at the top.

## Running

```sh
cargo test --release -p solidcore-ops --test kernel_cases -- --ignored --nocapture
```

replays every entry through `solidcore-ops`' public operations, with SolidCraft's fixes (every flag on, as SolidCraft's `fixes()`; built in tests by `tests/support/solidcraft_fixes.rs`), and grades it against its `rig` values (a hand-written entry, against `expected`): the bodies' count, their face, edge and vertex counts against the records' (`outcome.raw_counts`; the rig's merge faces across analytic surfaces) exactly, the volume within `expected.tolerance` (the rig's relative 1e-3 where none is given) and inside `expected.volume_mm3` where that is an interval, and every refusal where the rig's trace has one. It prints, per area, pass, fail, unsupported (not the kernel's alone, rated unsupported by the rig, or not carried by the conversion yet), unported (an operation `solidcore-ops` doesn't have yet, named) and known-failing, and fails on a case that fails, a listed case whose result moves from the rig's (fixed, or failing differently: shrink the list), or a hang. The test is `#[ignore]`d, so the workspace run skips it; run it with `--ignored`. Environment: `KERNEL_CASES_AREA` (comma-separated areas, `ladder` taking every tier: the CI shards), `KERNEL_CASES_CASE` (a substring of the case's path), `KERNEL_CASES_TIMEOUT_S` (180 by default), `KERNEL_CASES_REPORT` (a file for the table) and `KERNEL_CASES_REPORT_ONLY` (report without failing).

## The reference set

The reference set is the kernel's cases whose right answer is known without running a kernel: volume, area, face, edge and vertex counts and validity, each from a closed form or an independent cross-check, with a tolerance. Every case runs at once on every thread, and the whole set must finish in under 60 s. CI runs it on every pull request that touches `solidcore/` (`ci.yml`, SolidCore checks (kernel rig), step "Reference set"). It is the gate for "is the kernel right", where the nightly results check (`crates/goldens`) only asks "did anything move".

```sh
cargo test --profile goldens -p solidcore-ops --test kernel_cases -- --ignored --exact reference_set::reference_set --nocapture
```

It has two kinds of case:
- **Its own cases**, `../reference_set/<family>/<case>.json`: primitives, revolves (Pappus), sweeps (Pappus), booleans, fillets, shells and threads, each made from nothing by its calls.
- **Corpus cases**, listed in `../reference_set/from_rig.txt` (`<area>/<case>`, one per line): entries here whose `expected.source` is `analytic`, whose result is the kernel's alone (`expressible`), that end in a body, and that run in under 2 s. They are graded against `expected`, never against `rig` (the rig's values are a kernel's output).

The runner, `crates/solidcore-ops/tests/reference_set/mod.rs`, measures how far each case is from each target. A met target is at distance 0.
- `built`: 1 when the case refused or failed before its result.
- `body_count`, `faces`, `edges`, `vertices`, `shells`: how far the count lies outside the expected count or `[min, max]` range. Counts are the record's (`to_record`).
- `volume`, `area`: the relative error, or 0 when within `expected.tolerance.rel` (default 1e-3). A range is not widened by the tolerance.
- `valid`: 1 unless every body passes the kernel's full check (`CheckLevel::All`) and, unless `expected.valid` is `false`, is one closed solid facing out (`check_solid`).
- `euler`: when the case gives `genus`, how far `V - E + F - R` is from `2 (S - G)`. `R` is the loops past each face's first; `S` is the shells.

A case passes when every distance is 0.

### Known failing: distance, not just failure

`../reference_set_known_failing/<id>.json` lists each case that misses a target today: `{"why": ..., "distance": {target: value}}`. The `<id>` is `<family>/<case>` for the set's own cases and `rig/<area>/<case>` for corpus cases. The test fails when:
- a case that is not listed misses a target (a regression);
- a listed case is further from any target than its file says: a count larger, a relative error more than 0.1% larger, a case that built now refused;
- a listed case is closer to a target than its file says (a count smaller, a relative error at least 10% smaller, a refusal that now builds), or passes. This is progress: record it in the same pull request. `REFERENCE_SET_RECORD=1` rewrites the files from the run, deleting those of cases that pass and keeping each `why`;
- a file names a case the set does not have;
- the set takes 60 s or more, wall clock.

`REFERENCE_SET_CASE=<substring>` runs only the cases whose id contains it, with no time limit and no list checks. `REFERENCE_SET_JOBS` sets the threads (default: all of them). `REFERENCE_SET_REPORT` writes the table to a file. The report gives pass, known failing and failing per family, the slowest cases, and every missing case's distances.

### Adding a case to the reference set

1. **Derive the answer first, by hand.** Write down the closed form for the volume and the area: Pappus for revolves and sweeps along lines and arcs, the Steiner formula for rounded boxes, `V = theta rbar A` for screw sweeps, inclusion and exclusion for booleans. Write down the counts from the construction. A closed curve is one edge with one vertex, a face across a closed surface's seam carries one seam edge, a pole is a vertex, and a plane has no seam (`docs/validity-and-tolerances.md` §6). Where a count has two legitimate layouts, give the range and name both. Check the counts with Euler-Poincaré and give `genus`. Where no closed form exists, give an independent cross-check, such as a quadrature of the exact integrand (the threads' flank areas). **Never take a value from a kernel's output, solidcore's included**, and never from commercial CAD.
2. **Write the case**, `../reference_set/<family>/<case>.json`:
   ```json
   {
    "case": "box-one-edge-r4",
    "family": "fillets",
    "what": "one 40 long top edge of a 40 x 30 x 20 box rounded, radius 4",
    "derivation": ["V = 24000 - (1 - pi/4) r^2 L = ...", "A = ...", "F = 7, E = 15, V = 10"],
    "cross_check": "Euler-Poincare: V - E + F - R = 10 - 15 + 7 - 0 = 2 = 2 (S - G) = 2 (1 - 0)",
    "calls": [{"op": "make_box", "inputs": [], "params": {"origin": [0, 0, 0], "size": [40, 30, 20]}, "outputs": ["a"]},
              {"op": "blend_dropping", "inputs": ["a"], "params": {"kind": "round", "sizes": [4.0], "turn": "mitre", "edges": {"through": [[20, 0, 20]]}}, "outputs": ["b"]}],
    "result": [{"made": "b"}],
    "expected": {"source": "analytic", "body_count": 1, "volume_mm3": 23862.6548, "area_mm2": 5124.4602,
                 "faces": 7, "edges": 15, "vertices": 10, "genus": 0, "tolerance": {"rel": 1e-4}}
   }
   ```
   The calls are the corpus's (`calls` in [An entry](#an-entry)), plus the primitives `make_box`, `make_cylinder`, `make_cone`, `make_torus` and `make_sphere`. A case has no operand records: every body is made by a call. Picks are geometric, never record indices. An edge is picked by a point inside it (`{"through": [p, …]}`, the one edge within 1e-6 mm), a face by a point inside it (`{"at": [p, …]}`). `derivation` is required, and at least three of volume, area and the counts are graded.
3. **Choose the tolerance before you run it.** Use relative 1e-6 for bodies of exact planes, cylinders, cones, spheres and tori, and 1e-4 for fitted surfaces (blends, swept walls, threads). Never choose it to fit a result.
4. **Run it**, with `REFERENCE_SET_CASE=<case>`. If it misses a target, first look for a mistake in the derivation, the construction or the convention, without reading the kernel's numbers. Then list it as known failing (`REFERENCE_SET_RECORD=1`, and write its `why`) and file the kernel issue. Never change an expected value to the kernel's.
5. **Keep it fast.** Each case runs in under 2 s on the CI runner (the report lists every case of 1 s or more). A slower case stays in the rig, not here: the whole set has 60 s, and is meant to take seconds.

A corpus case joins by its line in `from_rig.txt`. Its `expected` must already be worked out by hand (`source: analytic`).

## Updating

Re-export SolidCraft's cases at the new pin and replace their entries in one pull request, keeping the cases added here. The SolidCraft and solidcore commits are in `manifest.json`.

The five entries refreshed for #2722 carry `export_provenance` with their source,
exporter patch and fix configuration; the manifest pins describe the remaining
original exports. See [the duplicate audit](duplicate-audit.md) for reproduction
steps and the evidence for each removed entry.
