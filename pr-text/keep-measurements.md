# Measure: keep a distance or a diameter with the design and measure it again after a change

Branch: `claude/friendly-curie-murhmh`

---

## Change

While designing you check the same few distances again and again: the gap around a pin, the wall next to a screw. Measure gives the number once, and after the next change you pick the same faces again.

A design can now keep a measurement. It remembers what is measured, never the number, and measures again when asked. Part of #39287.

This is the first of three steps: the saved record and four commands. Nothing changes in the window yet. The Keep button, the list and the labels in the view come next.

| Command | Does |
|---|---|
| `measurement.add` | keeps a distance, distance between centers, farthest distance, angle, diameter, radius, length, area or volume of one or two faces, edges or bodies |
| `measurement.list` | measures them all in the design as it is now; no undo step |
| `measurement.edit` | renames one, or picks its faces again |
| `measurement.delete` | takes one out |

How it behaves:

- **The numbers are those of `inspect.measure`.** `exact` says whether the number was read off the exact shape or off the display mesh.
- **Only a measurement that was found has a number.** If a feature is suppressed, behind the history marker or left out by the active configuration, the state is `not_now` and comes back by itself. If the face, the body or the placed component was deleted, it is `lost`. Both say why, and neither ever shows the number from before.
- **Faces and edges are found the way review markups find them**, by the same code: by the lasting name, with the picked point as the second hint. The markup code now also hands out the face it found; its replies are unchanged.
- **A moved component keeps its measurements** and gives the new distance. A component placed twice is two things: each measurement stays with the placement it was picked in, and is lost with it. It never takes the number of the other one.
- **Bodies that change hands keep theirs too**: bodies made into components or moved between them, a part extracted to a file of its own or replaced with a link, and one brought back by Break Link.
- **Editing costs nothing extra.** Nothing is measured until the list is read, and then only what changed or moved since the last time.
- **Limits:** 1,000 measurements a design. Vertices, sketch points, construction geometry and single faces of a mesh body have no lasting name yet and are refused with that reason. A whole mesh body works.

The design format gets one new field, `measurements`, in a file of its own under `crates/doc/src/format/pending/`. A design without kept measurements is written as before.

It also fixes a bug the work ran into: a review markup on a component inside another component was refused with "`occurrence` names no placed component", because the lookup compared the parent component with a placement. Such a markup now works.

`docs/kept-measurements.md` describes the commands, the states and what is saved.

Changes a default: no

## Validation

All on commit `f7c0fd1094`, profile `ci`, with the app crates built without optimisation. No line of an existing test changed.

The table of the issue: a 60 × 40 × 10 mm plate with a ⌀10 hole, a ⌀9.8 pin in it and a stop 0.3 mm beside the plate. Expected values by hand, `(10 - 9.8) / 2` and so on; measured ones from `measurement.list`, each within 1e-9 mm, `exact: true`:

| Measurement | Pin ⌀9.8, expected | measured | Pin ⌀9.6, expected | measured |
|---|---|---|---|---|
| Pin gap | 0.100 | 0.100 | 0.200 | 0.200 |
| Stop gap | 0.300 | 0.300 | 0.300 | 0.300 |
| Pin diameter | 9.800 | 9.800 | 9.600 | 9.600 |

Ten new tests, in `markups_tests.rs` and `component_extract.rs`. They cover:

- the table, saving and opening again, and that the file holds no number and a design without measurements no new field;
- a suppressed pin (`not_now`, no number, then back) and a deleted one (`lost`, no number); undo of an add; reading adds no undo step;
- a renamed body, and another body given a lost one's name;
- two placements of one component, moved with and without a captured position, put into another component, and deleted;
- bodies made into components and taken out again; a part extracted, replaced with a link and brought back by Break Link;
- every kind of value with its `exact`, and records of a newer or a broken file;
- 50 measurements: an edit takes no longer than without them (at most 2.1 ms against at least 8.8 ms). The first list of 50 different pairs took 1.8 s, the next with nothing changed 8 ms, with none measured again;
- a review markup on a component inside another one.

Test runs, by name filter:

| Crate and filter | Passed | Failed |
|---|---|---|
| `solidcraft-engine`: `cmd::markups kept_measurement` | 30 | 0 |
| `solidcraft-engine`: `schema::tests:: script_api::tests recipe crash_share hostile_params_never saved_sections named_selection package_flatten` (with `hostile_params_never_panic`) | 94 | 0 |
| `solidcraft-engine`: `component_ cmd::component:: occurrence` | 1256 | 0 |
| `solidcraft-engine`: `undo_ copy_read` | 211 | 0 |
| `solidcraft-engine`: `measure clearance` | 320 | 0 |
| `solidcraft-doc`: `format measurement rename placement_reuse id_chain ids::` | 297 | 0 |
| `solidcraft-io`: `design markup save round`, without `native_cad` | 297 | 0 |

Also clean: `cargo clippy --all-targets -- -D warnings` for `solidcraft-doc`, `solidcraft-engine` and `solidcraft-ui-egui`; `cargo fmt --check`; `scripts/test-format-pending.sh`; `cargo xtask` `lists`, `layers`, `app-geometry`, `mesh-decisions`, `skills`, `ui-containers`, `maths-copies`, `raw-files`, `ui-text-ids`, `i18n --check` and `kernel-cases --coverage`.

## Screenshots of the behavior (when observable)

There is nothing to see in the window yet, so these are real calls and their replies. Each step is a `solidcraft-cli run` of its own, on the design the first one saved.

The pin and the plate, and what is asked:

```json
{"command": "measurement.add", "params": {"name": "Pin gap", "value": "distance", "items": [
  {"type": "face", "body": "Pin", "at": [24.9, 20, 5]},
  {"type": "face", "body": "Plate", "at": [25, 20, 5]}]}}
```

After `timeline.edit {"feature": "Pin", "set": {"radius": "4.8"}}`, `measurement.list` gives for it:

```json
{"id": 5, "name": "Pin gap", "value": "distance", "state": "ok", "mm": 0.1999999999999971, "exact": true,
 "from": [24.256477000451536, 17.781350964071354, 10.0], "to": [24.43383020880368, 17.688907254240995, 10.0],
 "items": [{"type": "face", "body": "Pin", "name": "F3:side", "state": "ok"},
           {"type": "face", "body": "Plate", "name": "F2:side", "state": "ok"}]}
```

After `timeline.suppress` of the pin, with no number:

```json
{"id": 5, "name": "Pin gap", "value": "distance", "state": "not_now",
 "why": "the body `Pin` this face was on is made by `Pin`, which is suppressed",
 "items": [{"type": "face", "body": "Pin", "name": "F3:side", "state": "not_now"},
           {"type": "face", "body": "Plate", "name": "F2:side", "state": "ok"}]}
```

The three measurements through each change:

| Change | Pin gap | Stop gap | Pin diameter |
|---|---|---|---|
| as saved | 0.100 | 0.300 | 9.800 |
| pin ⌀9.6 | 0.200 | 0.300 | 9.600 |
| pin suppressed | `not_now` | 0.300 | `not_now` |
| pin back | 0.200 | 0.300 | 9.600 |
| pin deleted | `lost`: "the body `Pin` this face was on no longer exists" | 0.300 | `lost` |
| from the saved design: pin made a component and moved 0.04 mm in x | 0.060 | 0.300 | 9.800 |
| from the saved design: plate extracted to `plate.sc` | 0.100 | 0.300 | 9.800 |
| hole made ⌀11 in `plate.sc`, then `component.update_links` | 0.600 | 0.300 | 9.800 |
| `component.break_link` | 0.600 | 0.300 | 9.800 |

## Integration status

- Built on `main` at `47d91ba1d8`.
- A trial merge with `main` at `046c1b515e` has no conflicts. It was not built or tested.
- The Keep button and the list, then the labels in the view, follow in their own pull requests.
