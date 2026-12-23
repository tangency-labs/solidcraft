# Conformance and implementation order

**What counts as implemented** • A feature needs an executable test against the native evaluator and an edit or replay test wherever applicable. The [lab](../../tools/solidscript/README.md) tests source syntax and patching only. The native test `rail_fixture_uses_real_hole_axes_and_outer_walls` compares the rebuilt bores, edge land, volume and pass or fail result against the analytical expectations below.

## Fixture R • rail

Start with [rail.solid](examples/rail.solid). Each case starts from the same source and changes only the listed parameter values. See [rail-cases.json](examples/rail-cases.json) for machine-readable results. Coordinates are millimeters relative to the center of the stock. Number stations from zero, left to right. There is one solid. Diameter is 6 mm and every bore is through. Each variant with n holes has exact volume `120 × 36 × 8 − n × π × 3² × 8` mm³. Independently measure the cylindrical wall axes and outer stock, as the volume cannot identify a displaced pattern.

| Case | Inputs | Hole center X values in mm | Minimum material at edge | Requirement |
|---|---|---|---:|---|
| R0 | Defaults | −48, −24, 0, 24, 48 | 9 mm | Pass |
| R1 | bias 4 mm | −44, −20, 4, 28, 52 | 5 mm | Fail |
| R2 | bias 2 mm | −46, −22, 2, 26, 50 | 7 mm | Pass at exact equality |
| R3 | bias −4 mm | −52, −28, −4, 20, 44 | 5 mm | Fail at left |
| R4 | pitch 20 mm | −40, −20, 0, 20, 40 | 15 mm | Pass, top and bottom also limit the gap |
| R5 | qty 4 | −36, −12, 12, 36 | 15 mm | Pass |
| R6 | qty 1 | 0 | 15 mm | Pass |
| R7 | pitch 28 mm | −56, −28, 0, 28, 56 | 1 mm | Fail, constructible |

Require the original volume within a declared absolute tolerance of 0.00001 mm³ and locations within 0.000001 mm for this analytic fixture. Measurement tolerances in the test harness do not relax the engineering constraint. An enclosure overlapping the 7 mm threshold without an exact comparison must return indeterminate. Check all Y positions are zero, all diameters and the axial span [0, 8]. Vary the stock length separately and ensure the center rule survives. Refuse a quantity of 2.5, a nonpositive diameter, overlapping holes, or an out-of-stock center in this restricted profile.

## Current native fixture

Use [plate.solid](examples/plate.solid) for the first executable round trip. The original volume is 120 × 36 × 8 = 34,560 mm³. A parameter edit from 8 to 10 mm and a separate 2 mm offset each produce 43,200 mm³. Only the latter carries a second feature. Collapse that result to a single native base. Another 2 mm push should yield 51,840 mm³ in both history-free and tracked modes, with one and two features respectively. A reverse edit to the original gauge must preserve the original unit and all unrelated bytes. The [native tool](../../tools/solidscript-native/README.md) documents supported inputs. The rail exercises a second native profile with two native features per authored hole row.

## Executable milestones

| Milestone | Required work | Proof before broadening |
|---|---|---|
| S0 • parser | Standalone Rust library, CLI syntax report and literal patch preview | Run lab tests on LF, CRLF, UTF-8 comments, malformed and bounded input. Parse the rail and conveyor. Patch, reparse and restore byte for byte. Reject ambiguous edits and report each reserved definition. |
| S1 • native design | Type the parsed expressions, bind names and units, lower the rail to editable native features | Headless cold build of R0 through R7. Check exact references and measured positions. Reopen without cached bodies. No source write on build. |
| S2 • feedback | Add requirements, diagnostics, revision receipts and file-based CLI | R1 exits 1 and R2 exits 0 with exact evidence. A deliberately unavailable measurement exits 2. An unknown feature is a build error. |
| S3 • two-way editing | Bind history selection to source, add parameter, center and pitch controls, support undo and external files | Change bias in the UI, edit pitch externally, cancel another preview, detect a stale save and preserve both revisions. Reopen and compare. |
| S4 • extensibility | Typed construction and measurement catalog, then custom operations | Run the [kernel proposal tests](kernel.md), including ambiguity, cancellation, budget and stale handle cases. |
| S5 • product parity | Add sketch, assembly, surface, field, drawing, manufacturing, study and host-action profiles against the [coverage plan](coverage.md) | Each new catalog entry has a disposition, typed schema, native test, refusal test and edit or effect test. All unresolved entries are visible. |
| S6 • persistence | Versioned package, migrations, compatibility, recovery and a comparison corpus | Cold replay, parameter perturbation, stable references and lossless downgrade where supported. No destructive rewrite on failed conversion. |

## Regression families

- **Text.** Keep comments, names, mixed unit spellings, blank lines and unrelated byte ranges. Updating a quantity changes only its numeric token. Recognize a decimal and exponent. Reject unknown versions, suffixes, duplicated declarations or arguments, overlong input, deep nesting and untrusted expansion.
- **References.** Rename by qualified name, reorder independent declarations, split a face, suppress and restore a patterned instance, reduce a count below a referenced station and change component configuration. Resolve by identity or refuse. Check downstream references in the last valid document after every refusal.
- **Editing.** Compare three equal-position constructions with different controls. An explicit point edit replaces one coordinate. A translation control moves the entire pattern. A pitch control holds its center. A generated sample with no inverse declines the edit. A shared dimension must disclose affected consumers. Attempt a same-file stale write and conflicting imported revisions.
- **Engineering.** Use exact boundary, violated, strict equality, straddling interval, missing material, stale solver result, omitted body, sampled motion and verified motion cases. Repeat on mixed representations. Report the verified range and witness.
- **Resource handling.** Reject an import cycle or a path outside the project grant. Interrupt an evaluation, exhaust a declared budget and reopen with a corrupted cache. Confirm no surviving scratch reference or output side effect.
- **Equivalence.** Run the same source on desktop, CLI and supported web backends. Compare definitions, named selections, dimensions, topology, physical readings, warnings, requirement coverage and cold replay. Record any capability differences.

## Run the current acceptance tests

```sh
cargo test --locked --manifest-path tools/solidscript/Cargo.toml
cargo test --locked -j 1 --manifest-path tools/solidscript-native/Cargo.toml
```

The native tests rebuild R0 through R7, including the failing requirements, and check the cylinders again after a cold container read. They also change pitch, count, bias, thickness and diameter in a live native session. The 7 mm boundary passes. An additional 0.0000001 mm shift fails. Geometry comparisons in the tests allow the fixture tolerances above. Requirement evaluation uses the unrounded kernel result with no added tolerance.

Use the [agent guide](SKILL.md) for a reproducible file edit and the [native commands](../../tools/solidscript-native/README.md) for an example rejection with a source location. In the JSON output the left operand of `edge_land` identifies which station and side constrained the row. Kernel recovery can return 7.000000000000009 mm for the nominal 7 mm limit. The prototype uses floating-point comparisons. This fixture does not establish interval certification for an arbitrary threshold.

## Next implementation assignment

Extend S2 with verified bounds and an indeterminate result. Keep the current scalar receipt distinguishable from any certified result. Exercise S3 through the desktop application, starting with selection of the seed or pattern, editing a supported parameter and detecting a conflicting external edit. A manual pull currently supports a saved native rename and public numeric edits. A desktop watcher and coordinated undo remain open. Keep the editable pattern and its identities intact. Test cancellation and a stale source before broadening support.
