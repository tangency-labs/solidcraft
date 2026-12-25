Title: STEP import: every check value in the file is listed as matching, differing or not checked

## Change

A STEP file can state the volume, surface area and centre each part had in the program that wrote it. A reader can compare these check values with what it built, and so notice a missing face or a part of the wrong size. SolidCraft compares them already, but it only spoke up when a value differed. A value it couldn't read looked like a passed check, and an assembly's child count only gave `property assembly validation property has no text value; skipped`.

Now every stated value ends as `matches`, `differs` or `not_checked`:

- `file.insert_step` (also with `split_to_files`) and `doc.open` return `checks` for a STEP file: a count for each status, and one row per value with the part's path, the stated and the measured value, the deviation, the limit and, for `not_checked`, the reason.
- A value is `not_checked`, never passed, when its unit or number can't be read, when the file doesn't say which part it belongs to, when not all bodies of the part came in, or when a body is open or a mesh.
- Values of whole assemblies, single placements and single solids or faces, and other kinds of value (child count, bounding box, drawn annotations, …), are listed as not supported yet. They share one warning, which replaces the `has no text value; skipped` lines.
- Parts and assemblies the file states no such value for are counted in `not_stated`.
- Values that differ and values that weren't checked are also warnings, so `solidcraft-cli --fail-on-import-warnings` stops on both. The geometry comes in either way. The window's import summary counts both.

The limit stays at 0.1 %. Nothing is written to files, and the design format doesn't change. A match doesn't prove that two shapes are the same, and the documentation says so.

A length unit with a prefix STEP doesn't define (`.MILI.`) no longer counts as a known size for a check value. The same rule now holds for a material's density, which shares the code: it is left out instead of guessed.

This is the first of the four small PRs in the concept: [check values in STEP files](https://github.com/tangency-labs/solidcraft/issues/36633). Writing the values, the child count and the centre per placement follow in later PRs.

Part of #36633.

Changes a default: no

Test change: the old lines expected silence for a value that isn't compared, which is the gap this closes. In the STEP import's tests, an assembly's total volume and the values of a hidden part now expect "not checked" instead of no warning. In `solidcore-step`, the reader now returns rows, so its tests expect the same figures and deviations as rows; the warnings' words are tested where they are made now, in the STEP import. The document's tests only fill the new field of `ImportReport` through its default.

## Validation

All on commit `6258eafe37`, on Linux, with the `ci` profile.

Hand-calculated parts:

| Part | Stated | Measured | Result |
|---|---|---|---|
| Plate 40 × 30 × 12 mm with two 6 mm bores: 14400 − 216π = 13721.4160 mm³ | 13721.415987 mm³ | 13721.415987 mm³ | `matches` |
| The same plate, stated 2 % too large | 13995.844307 mm³ | 13721.415987 mm³ | `differs`, 1.961 % |
| The same plate, volume without a unit | not readable | not compared | `not_checked`, `unit_not_read` |
| Post 4 × 30 × 4 mm in an assembly | 480 mm³ | 480 mm³ | `matches`, path `Frame` / `Post` |

The tests also cover a 10 × 20 × 30 block stated in mm, cm and inches, meshes, hidden parts, assembly totals, single placements and faces, and more values than the reader takes.

Tests:

- `solidcore-step`: 455 passed, 2 ignored.
- `solidcraft-kernel-solidcore`, `step_in`: 340 passed, 6 ignored.
- `solidcraft-doc`, `import_defects` and the import tests of `eval_cost_tests`: 13 passed.
- `solidcraft-engine`, tests for schemas, file commands and imports: 1729 passed, 1 failed, 5 ignored when run in one process. The failure is `a_join_right_after_the_first_open_of_a_step_file_works_on_the_part_its_check_healed`. Two other tests hold every import check open for the whole process, and it only fails next to them. In a process of its own, as CI runs each test, it passed 5 of 5 times.
- `solidcraft-ui-egui`, tests for the import summary, the timeline, imports and message catalogs: 395 passed.

`cargo fmt --all --check` passes in both workspaces. Clippy with `-D warnings` is clean for `solidcore-step`, `kernel-api`, `kernel-solidcore`, `kernel`, `doc`, `engine` and `ui-egui`, tests included. `cargo xtask lists`, `skills`, `layers`, `app-geometry`, `mesh-decisions`, `ui-text-ids`, `ui-containers`, `maths-copies`, `raw-files`, `package-includes` and `i18n --check` pass. `cargo check --target wasm32-unknown-unknown --profile ci -p solidcraft-web` passes.

**Published test files.** `file.insert_step` read all 33 NIST PMI test files. 14 of them state values for a part:

| Value | Matches | Differs |
|---|---|---|
| Volume | 14 | 0 |
| Centre | 14 | 0 |
| Surface area | 7 | 2 |
| Outer surface area | 5 | 0 |

The largest deviation of a match is 0.0004 %. The two that differ:

| File | Stated | Measured | Off |
|---|---|---|---|
| `nist_ctc_02_asme1_rc.stp` | 2486265.12 mm² | 2481839.59 mm² | 0.178 % |
| `nist_ctc_05_asme1_rd.stp` | 862855.82 mm² | 861242.91 mm² | 0.187 % |

These two files also state loose surfaces of 4417.49 mm² and 1612.90 mm², which is about the difference. The practice paper says that some programs count loose surfaces into the surface area and others don't. The comparison and its limit are unchanged here.

The 33 files state 3195 more values that are `not_checked`. 3032 of them belong to drawn annotations.

**Broken input.** Eleven damaged copies of the plate's file (a unit defined by itself, an exponent of 1e300, a value of 1e999, text instead of a number, missing entries, a property without a part, …) were all read without a crash, and none came out as `matches`.

## Screenshots of the behavior (when observable)

The replies of `file.insert_step` for the five files from the issue. "Before" is the issue's table, measured there with 0.71.0.

| File states | Before | Now: `checks` | Now: `warnings` |
|---|---|---|---|
| The right volume | `[]` | `matches: 1` | `[]` |
| A volume 2 % too large | `the file states its volume as 13995.844300 mm³; it imported as 13721.415987 mm³ (1.961% off)` | `differs: 1` | `part 'plate': the file states its volume as 13995.844307 mm³; it imported as 13721.415987 mm³ (1.961% off)` |
| The right volume without a unit | `[]` | `not_checked: 1` | `part 'plate': its volume the file states was not checked: its unit could not be read` |
| Assembly of two parts, child count 2 | `property assembly validation property has no text value; skipped` | `not_checked: 1, not_stated: 2` | `1 value the file states was not checked, as this is not supported yet: number of children` |
| The same assembly, child count 3 | the same message | `not_checked: 1, not_stated: 2` | the same message |

`checks` for the volume that is 2 % too large:

```json
{
  "matches": 0,
  "differs": 1,
  "not_checked": 0,
  "not_stated": 0,
  "rows": [
    {
      "scope": "part",
      "path": ["plate"],
      "quantity": "volume",
      "stated": 13995.844307,
      "measured": 13721.415986824602,
      "deviation": 274.42832017539695,
      "limit": 13.995844307,
      "status": "differs"
    }
  ]
}
```

and for the volume without a unit:

```json
{
  "matches": 0,
  "differs": 0,
  "not_checked": 1,
  "not_stated": 0,
  "rows": [
    { "scope": "part", "path": ["plate"], "quantity": "volume", "status": "not_checked", "reason": "unit_not_read" }
  ]
}
```

`solidcraft-cli run --in <file> --fail-on-import-warnings` exits 0 for the right volume, and 1 for the wrong one, the one without a unit and the child count.

## Integration status

Built on `main` at `47d91ba1d8`.

[#40678](https://github.com/tangency-labs/solidcraft/pull/40678) adds `not_used` to the same replies. Both change neighbouring lines in six files, and both sides are kept when merging. The two don't report the same thing twice: #40678 counts property records as used.
