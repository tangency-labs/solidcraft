# Where the time goes: the profiler

Every app is built with the profiler (`crates/profile`, the apps' default `profile` feature).
It records nothing until switched on: `SOLIDCRAFT_PROFILE=1`, the CLI's `--profile`, the
**Profile operations** preference (Graphics page) or `diagnostics.profile {"enabled": true}`.
Off, a span is one relaxed atomic load.

What it records, as nested spans on each thread:

| Category | Spans |
|---|---|
| `solidcore` | every call into solidcore, the kernel |
| `kernel` | booleans, blends, sweeps, lofts, shell/draft/offset, healing, sewing, conversions, meshing, measuring |
| `import` | the stages of a STEP or IGES import: parse, index, each solid, placement, mesh check, convert batches |
| `feature` | each feature computed, by its type; `doc evaluate` around them |
| `command` | each `Session::execute`, by command id |
| `sketch` | the stages of a sketch feature's evaluation: its clone, links, offsets, solve, profiles, 3D profiles, loose ends |
| `io` | import, export, design read and write |

Self time is a span's time less the spans inside it; its total counts only its outermost run
on a thread, so a command run by a command is not counted twice. Work handed to other threads
shows under their own spans. The report is a table (the most self time first, with self time
per category) and the individual spans as a Chrome trace-event file for chrome://tracing or
ui.perfetto.dev (at most 200,000 spans; later ones still count in the table).

```sh
solidcraft-cli run part.step --profile --profile-out trace.json   # table on stderr
solidcraft-cli run part.solidcraft --profile --quiet
solidcraft-cli bench-open part.step --profile
```

Over the control channel or MCP: `diagnostics.profile {"reset": true, "enabled": true}`, do the
work, then `diagnostics.profile {"top": 30, "trace": "trace.json"}`. A STEP or IGES import's
reply carries its own profile while recording.

# Keeping main fast: the speed and quality gate (2026-12-04, #26304)

The rig's cases, and the ladder, run on two builds side by side: locally with `cargo xtask perf
--area <area>` (or `--ladder`), which you run before pushing a kernel speed change, and nightly on
main against last night's main (2026-12-08: no longer on every pull request, whose extra build and
repeated runs cost too much CI). A case made more than 2× and 0.25 s slower (confirmed by 3 more
runs of each build), an output that opens up or gets twice as dense, or twice the calls into the
kernel with a slower case fails locally and opens an issue nightly. See `tests/kernel-cases/README.md`
("The speed and quality gate") for the rules.
The gate sees only what the cases exercise: on the release binaries it caught #25995 (7.5× and 129
faces against 46), #24689 (3.1×) and #22596 (9.8×), and #25994 failed its checks; #23681 (28 ms a
call on a small part) stayed under the 0.25 s floor. A case that scales with the model (holes,
patterns, faces) catches that kind; such cases go to solidcore's corpus.

# Design loading

## STEP import: a part away from the origin is planned once, not three times (2026-12-25, #2814)

An import checks that every face of a part has triangles (`step.mesh_check`). For a part whose first
instance sits at the origin that check already planned the body at display tolerance and kept the
plan for the display. An assembly places nearly every part elsewhere. Such a part was planned at the
coarse tolerance, the plan was thrown away, and the display planned it again: twice in the window,
which asks for the plan before the mesh, and three times in `bench-open`, which asks for the mesh
first. A part placed more than once lost its kept plan as well, because the display its copies share
started empty.

Now the check plans the body where its first instance puts it, at display tolerance, and keeps the
plan, and the shared display starts from the plans its body keeps.
`a_part_moved_by_its_assembly_is_planned_once_however_often_it_is_placed` counts the plans (one per
part at import, none for the display, in either order; without the change the display made three
more) and compares the meshes with freshly planned ones, to the bit.

`solidcraft-cli bench-open FILE --display normal --profile` with `SOLIDCRAFT_NO_MODEL_CACHE=1`, main
(5b14efd7fd) and the change alternating, Linux container with 4 threads of an Intel Xeon at 2.30 GHz,
`ci` build, medians (range). Both files are generated, every part away from the origin: 190 parts
(150 drilled blocks, 40 covers with a spline top), three times each; and two blocks with 400 holes,
twice each.

| | 190 parts, 570 bodies, before | after | 400 holes, before | after |
|---|---:|---:|---:|---:|
| Runs | 5 | 5 | 3 | 3 |
| `mesh_plan`, summed over threads | 7.8 s (7.3–9.5) | 2.3 s (2.0–2.4) | | |
| Reading (`parse`) | 5.87 s (5.79–6.00) | 6.40 s (6.12–7.45) | 0.81 s (0.81–0.83) | 0.97 s (0.94–0.99) |
| Meshes and display plans | 2.13 s (2.08–2.73) | 0.40 s (0.35–0.46) | 0.68 s (0.67–0.68) | 0.09 s (0.07–0.09) |
| Until all is shown | 8.03 s (7.96–8.81) | 6.82 s (6.58–7.99) | 1.50 s (1.50–1.53) | 1.08 s (1.03–1.09) |
| CPU time | 28.9 s | 27.6 s | 3.9 s | 2.9 s |
| Peak memory | 663 MB (612–664) | 623 MB (621–626) | 321 MB | 302 MB |
| Triangles, meshes and plans | 1,400,988 each | the same | 548,028 each | the same |

The whole run of the first file goes only from 8.15 s to 7.81 s: the checks, which used to run beside
the display's planning, now end after it (the window doesn't wait for them). The check itself plans
finer than before, so an import nobody draws pays for a plan it does not use: `solidcraft-cli eval`
takes 2.33 s instead of 2.15 s on the file with 400 holes and the same on one with spline faces.

No model changed: `solidcraft-cli eval` of four generated files gives the same bodies, measurements
and messages with both builds.

## STEP import: solids are read on up to 32 threads, not at most eight (2026-12-17)

An import reads and orients its solids on worker threads (`step_in::parallel`). `workers()` gave
it at most eight, and `bodies()` cut any count it was given to eight again. That cap was kept to
hold peak memory (#25390). But the solids in memory at once are bounded by the import's batches,
not by its threads: a batch holds at most `MAX_WINDOW` (64) jobs and the queue works at most two
windows ahead. On a 20-thread machine a large assembly's profile sat flat at eight busy threads
through most of its checks, with the other twelve idle.

Now `workers()` is the machine's hardware thread count up to `MOST_WORKERS` (32; one in the
browser, as before), and `bodies()` uses every worker it is given, up to its jobs. The bound of 32
follows the kernel pool's measurements on many-core servers (#34241); counts above 20 are not
measured here. `an_import_reads_its_solids_on_up_to_32_threads` checks the count, and that twenty
different solids shared between 12, 16 and 20 workers import exactly as on one thread.

Cold imports with `solidcraft-cli bench-open` and `SOLIDCRAFT_NO_MODEL_CACHE=1`, main and the
change alternating, on Linux, Intel Core i7-12800H, 20 threads, `profiling` build. Wall time and
peak resident memory (`/usr/bin/time -v`):

| File | Bodies | Runs | Before | After | Peak memory before | Peak memory after |
|---|---:|---:|---:|---:|---:|---:|
| `1-largest-parts-first.step` (#25383) | 121 | 5 | 2.06 s (1.87–2.07) | 1.97 s (1.94–2.04) | 0.49–0.51 GB | 0.49–0.51 GB |
| CATALYST board (FreeCAD, 26 MB) | 1,918 | 2 | 1:04.6–1:05.8 | 1:00.2–1:00.5 | 4.25–4.39 GB | 4.16–4.21 GB |
| V0 Tri/Hex assembly (FreeCAD, 22 MB) | 2,986 | 2 | 2:12.0–2:12.2 | 1:49.6–1:50.2 | 4.78–4.83 GB | 4.79–4.84 GB |
| Sherpa Mini extruder STEP | 51 | 2 | 3:37.1–3:38.1 | 3:37.7–3:38.2 | 1.54–1.56 GB | 1.63–1.66 GB |
| V0 core assembly (FreeCAD, 61 MB) | 1,116 | 2 | 6:25.0–6:31.1 | 6:06.0–6:07.4 | 10.51–11.00 GB | 11.11–11.58 GB |

The Sherpa import waits on one solid's repair, so more threads don't shorten it. Peak memory moves
by at most about 6% (Sherpa 1.56 → 1.66 GB, V0 core 11.00 → 11.58 GB at most). With the
trim-curve bound's rounding stop (#33331) also applied, the V0 core import takes 3:16 at 20
threads against 3:36 at 8, and the measurements at 8 and 16 threads are identical.

Every file imports the same bodies and triangles, and the measurements of the saved designs are
identical, each read by the build that saved it.

## STEP import: a repair edit is undone without a copy of the body (2026-12-25)

A body's tolerance repair works edit by edit: it squeezes one short edge, collapses one sliver face
or folds one doubled edge, checks the faces around it, and puts the body back when the check
refuses the edit. To be able to put it back, each of these edits first copied the whole body with
all its geometry, its table of notification records and its geometry owners. So the repair's time
was its number of edits times the size of the body, however small the place it repaired (#36256).

Now such an edit runs under an undo log (`Brep::with_undo_log`, `NotifyRecords::undo_point`): the
first write to a record keeps a copy of that record, new records are cut off again, and a refused
edit puts the kept ones back. It takes edits of any kind, also those that add, remove or
rewire topology. `WorkCounters::heal_undo_records` counts the copies:
`the_records_a_heal_copies_to_undo_its_edits_do_not_grow_with_edits_times_body` holds them on a body
with five times the faces. Removing a face now also writes only the face-use links that change.

A block on many ridges with hair steps across its top, whose risers are slivers of 0.3 µm in a body
with a tolerance of 1 µm: two squeezes and one collapse for each step, and the faces around a step
stay small whatever the number of ridges. Medians of three alternating runs of
`solidcore_ops::heal::heal_tolerance_defects`, which the STEP import calls, on Linux, a shared
4-core machine, `ci` build:

| Faces | Repair edits | Before | After |
|---:|---:|---:|---:|
| 221 | 24 | 0.30 s (0.27-0.31) | 0.24 s (0.24-0.29) |
| 821 | 24 | 1.24 s (1.24-1.67) | 0.86 s (0.84-0.88) |
| 3,221 | 24 | 7.88 s (6.58-8.47) | 4.52 s (4.38-5.28) |
| 869 | 96 | 3.43 s (3.10-3.62) | 1.35 s (1.23-1.68) |
| 3,269 | 96 | 14.61 s (14.52-15.02) | 5.76 s (4.92-5.97) |
| 1,061 | 384 | 14.57 s (11.45-15.76) | 6.17 s (6.17-6.18) |

The 24 edits themselves cost 521 million instructions on 221 faces and 1,214 on 821 before, 307 and
414 after (callgrind). The healed records, volumes, reports and face, edge and vertex counts are
identical before and after.

What still grows with the body: a fixed number of whole checks and copies for each repair, two
copies and a pointer check for each partly doubled edge that is folded, and the full copy for each
loose edge or vertex whose tolerance is tightened.

## STEP import: the repair refuses a thin face wider than its tolerance on one point (2026-12-23)

A body's tolerance repair tries to collapse every face bounded by two edges, such as the sliver
between an arc and its chord (`plan_two_edge_face_collapse`). It may do so only where the two edges
lie within the tolerance of each other. The certified bound that decides this
(`heal::stitch::bounds::curves`) also finds how far apart two edges are when they do not, over up to
4,096 cells for the pair and again for each piece of it. No caller reads that distance: they only
ask whether it is within the tolerance. So a body with many such faces paid for each of them,
sound or not, however few of its edges needed the repair (#36322).

Now `proved_apart` asks first whether one point of an edge lies farther than the tolerance from
every point of the other. Its distances are certified lower bounds, so where it says yes the bound
could only have been over the tolerance, and the face is refused as before. Where it does not, the
bound decides as it did.

Imports of a bar with a closed hollow (the shape of #36322, made again from its description), whose
outer shell has one sliver per arc and nothing to repair, and whose hollow has 24 loose edges.
Medians of three alternating runs of the whole import with its check and repair, on Linux, a
shared 4-core machine, `ci` build:

| Arcs of the outer shell | Before | After |
|---:|---:|---:|
| 45 | 8.5 s (8.3-12.2) | 1.5 s (1.4-1.9) |
| 180 | 26.6 s (25.1-33.7) | 2.6 s (2.3-3.4) |
| 360 | 48.0 s (42.0-57.0) | 5.8 s (5.1-6.2) |

The healed records, exported STEP text, volumes, areas and import remarks are identical before and
after, for these and for the 91 STEP files in the repository. What is left of the repair is the
certification of each loose edge and vertex it tightens.

## STEP import: one large solid's read, check and heal share its work out (2026-12-16)

A file with one large solid imports on one thread for most of its time: the solid is read twice
(at the tolerance the file states, then at the finer one its smallest feature needs), SMLib checks
it, and the tolerance heal and then the cusp heal each edit a copy, check it and prove it. Each
of these is a function of its inputs, so the import now works parts of them out on other threads
and takes them in the order it always did. Every part worked out ahead is taken only where it
started from exactly what the import would have given it, and otherwise is made again in order;
and the check and the heal no longer work out the same answer twice:

- **Trim images.** The certificate that a trim's image on its surface clears a radius or a speed
  bound is kept in the kernel's certificates, keyed by the trim's and the surface's data, the
  range and the bound, with the polls its work made; asked again, it is given with as many polls,
  so a stop that counts them stops where the work would have. The next pieces of a queue are
  enclosed on the kernel's workers.
- **The read.** The read at the finer tolerance starts as soon as the read at the stated one has
  joined its vertices (that settles the shortest edge, which sets the finer tolerance). It is taken
  only at that very tolerance (`first_and_fine_ahead`). Each read makes its faces' pcurves on up
  to 8 copies of the record, a face after every earlier face it shares an edge with
  (`solidcore_step::assembly::ahead`). A face is taken only where it started from the very
  tolerances, bit for bit, that the faces before it leave; a face an earlier face reached through
  a vertex alone is made again in order.
- **The heal's plans.** A squeeze pass certifies its candidates' neighbours, and the vertex-close
  pass plans its re-ends, on the kernel's workers (`crate::beside`). Each answer is given only
  while the B-rep is unwritten since (`write_stamps`), with the work it counted.
- **The heals beside the checks.** The tolerance heal of the import's one solid runs beside
  SMLib's check of it. The cusp heal of the healed body runs beside SMLib's check of that body.
  Each heal's own check of the body, and the proof of its result, run beside its edit
  (`solidcore_ops::heal::Join`), only in the heals run ahead for the import's one solid; every
  other heal runs them in turn on its own thread, as before. The proof is worked out ahead only
  where the check fails the body. Work that the answer beside it shows nobody needs (the solid
  passes the check, the healed body passes, the edit healed nothing) is stopped through a
  cancel token of its own and dropped. Work ahead of a body that was written to in the meantime is
  dropped too. A heal with a fuel limit works nothing out ahead: that work would spend a tank of
  its own.

Nothing is worked out on the kernel's workers where the stop counts its polls (they would count
in another order), with one core, or on one of those workers. The read and the heals beside the
checks share their work out only for a file's one solid: the solids of a file of several already
share the workers. The import's answer is the same at any number of threads.

Tests:

- `a_trim_image_answer_kept_is_given_again_with_the_polls_of_its_work` covers the trim images.
- `a_solid_read_with_work_made_ahead_is_the_solid_read_in_order`,
  `a_face_whose_making_ahead_panics_is_made_again_in_order`,
  `faces_made_ahead_give_the_record_made_face_by_face` and
  `a_face_whose_numbers_moved_after_it_was_made_ahead_is_made_again_in_order` cover the read,
  `faces_at_one_edge_wait_in_a_chain` which faces wait for which, and
  `only_a_files_one_solid_under_an_uncounted_stop_is_read_with_work_ahead` when it is shared out.
- `squeezes_worked_out_ahead_heal_as_without_workers` and
  `neighbours_worked_out_ahead_are_dropped_after_a_write` cover the heal's plans.
- `a_heal_whose_check_is_worked_out_beside_it_answers_as_without` and
  `work_ahead_that_the_edit_does_not_need_is_stopped_and_dropped` (which counts the work done
  after the stop) cover the heals beside the checks; `only_a_heal_run_ahead_starts_a_thread_beside_its_edit`
  counts their threads, and `a_body_the_check_passes_has_no_proof_worked_out_ahead` their proofs.
- `a_heal_with_a_fuel_limit_has_nothing_worked_out_ahead` and
  `work_ahead_is_dropped_where_the_body_was_written_to_meanwhile` cover the heals that work nothing
  out ahead or drop it, `an_unneeded_heal_ahead_makes_no_form` one that is not needed any more, and
  `a_heal_inside_a_kernel_call_is_refused_with_work_beside_it_too` one called from inside another
  kernel call.
- `a_panic_beside_is_caught_and_the_callers_work_is_done` covers a panic in the work beside, and
  `settings_of_a_thread_without_fixes_set_aside_the_worker_threads_own` the settings it runs under.

Cold `solidcraft-cli run` imports of one file each (`SOLIDCRAFT_NO_MODEL_CACHE=1`, `profiling`
build, then `inspect.measure`), before and after alternating, 3 runs each, on macOS, Apple M2 Max
(12 cores), 64 GB. Before is #33062 with main merged in, which this change starts from:

| File | Faces | Before | After | Heal before → after | Peak memory before → after |
|---|---:|---:|---:|---:|---:|
| A private single-solid part (its tolerance heal is kept) | | 46.9–47.7 s | 14.0–14.3 s | 23.7–24.1 s → 3.3–3.4 s | 1,063–1,068 → 1,296–1,325 MB |
| A generated ring of 32 × 32 spline faces that fails the check (its heal is kept) | 1,024 | 37.4–37.9 s | 8.3–8.8 s | 12.1–12.2 s → 0.20–0.21 s | 420–431 → 543–548 MB |
| The same ring, well formed (the check passes, nothing is healed) | 1,024 | 2.04–2.08 s | 1.68–1.71 s | | 184–187 → 237–246 MB |

The CPU time of the private part's import fell too (61.4–61.8 → 52.7–53.6 s): the heal does less
work over all. That of the rings grew by 14–22%, the work ahead that was stopped. The peak memory
is that of the work held together: the two reads of the solid, each with up to 8 copies of its
record (4 copies make the failing ring's import about a fifth slower), and the heal's copies
beside the check's.

Every run gives the same repairs, the same measurements and the same exported STEP as before.

## STEP import: the trim-curve check stops halving at rounding (2026-12-15)

After the change below, the Sherpa Mini extruder STEP still spent 3 minutes in one solid's
repair (the rear housing, `housing_rear_nema14`), on one thread. The repair checks each trim
curve it cleans against the original, window by window between their knots. Most windows are
unchanged, so the two curves agree there to rounding. The bound (`heal::stitch::bounds::centred`)
halves a cell until its derivative term is a thousandth of its bound. But here the bound is the
rounding itself: the difference at the cell's middle is an interval a few units in the last place
wide around zero, and it is as wide on each half as on the cell. Halving shrinks only the
derivative term, so the test never passed, and each such window halved to the 4,096-cell budget
to move the bound in its last digits (1.10e-15 to 0.90e-15 on a sampled window). Through the
first 8,192 bounds of that repair, the ones that ended below 1e-12 took 92% of the cells.

A cell now also stops halving when its derivative term is within that rounding. A cell whose
bound is more than about a thousand times the rounding passes the old test first, so only bounds
at the rounding level change, and only in their rounding digits. For a polyline against itself
with a knot more, checked window by window, the bound encloses 256 cells instead of 30,464
(`a_piece_against_itself_stops_halving_at_the_rounding_of_their_difference`); a curve against
itself 1e-3 to 1e-9 later is bounded bit for bit as before
(`curves_apart_are_bounded_as_before_the_rounding_stop`).

Cold imports, this change against main with the change below, alternating, on the machine and
build of the change below:

| File | Runs | Before | After | Import checks |
|---|---:|---:|---:|---:|
| Sherpa Mini extruder STEP | 2 | 3:38.7–3:41.0 | 0:48.9–0:50.6 | 206 s → 36 s |
| V0 core assembly (FreeCAD, 61 MB) | 2 | 6:38.5–6:40.7 | 3:52.9–3:53.0 | 289 s → 120 s |
| V0 Tri/Hex assembly (FreeCAD, 22 MB) | 2 | 2:43.2–2:43.2 | 2:40.1–2:41.8 | 94.6 s → 91.3 s |
| CATALYST board (FreeCAD, 26 MB) | 2 | 1:09.1–1:09.8 | 1:09.1–1:10.0 | 13.2 s → 12.9 s |
| V0-2 printer (FreeCAD, 5 MB) | 3 | 22.7 s (22.4–22.8) | 22.6 s (21.4–23.1) | 7.03 s → 7.01 s |

Every file imports the same bodies and triangles, and each build's saved designs measure the
same, body for body (volume, area, bounds and mass).

## STEP import: the trim-curve check of a body's repair reads each spline once (2026-12-14)

A body's tolerance repair checks each trim curve it cleans against the original
(`clean_degenerate_trims`). The check is a certified distance bound between the two curves
(`heal::stitch::bounds::centred`), once per knot span of the trim. It splits the pair into up to
4,096 cells. Each cell enclosed both curves four times and their rates twice, and each of those
validated the whole spline: every knot and every control point. The rates copied the spline too.
A cell only needs the control points of the spans it meets. So the work grew with the cells times
the spans times the control points. On the public Sherpa Mini extruder STEP, one solid (the rear
housing, `housing_rear_nema14`) spent 39 minutes there on one thread.

Now a spline is validated and its data built once per bound. Each cell checks only that its range
lies in the spline's interval: once the spline's storage is accepted, that is all the validation
still decides. The spans a range meets and a knot's multiplicity are found by bisection in the
nondecreasing knot vector, not by reading every knot. For a pair of 400-point splines the bound
read a whole spline 32,514 times before and reads it at most 6 times now
(`the_centred_bound_reads_each_whole_spline_a_fixed_number_of_times`).
`a_spline_checked_once_encloses_each_cell_as_checking_it_per_cell_does` compares every box, rate
and refusal of both paths, bit for bit, over more than 3,000 ranges.

Cold imports with `solidcraft-cli bench-open` and `SOLIDCRAFT_NO_MODEL_CACHE=1`, main and the
change alternating, on Linux, Intel Core i7-12800H, 20 threads, `profiling` build. The V0 files are
one user's FreeCAD designs of a Voron V0 printer:

| File | Bodies | Runs | Before | After | Repair of the slowest solid |
|---|---:|---:|---:|---:|---:|
| Sherpa Mini extruder STEP ([Annex Engineering](https://github.com/Annex-Engineering/Sherpa_Mini-Extruder/blob/e95e98dcb83f523c33f022acfd5be4893082ae3c/CAD/sherpa_mini_release_2_rev1.STEP)) | 51 | 1 | 38:58 | 3:21 | 2,327 s → 190 s |
| V0 core assembly (FreeCAD, 61 MB) | 1,116 | 1 | 42:44 | 6:33 | the same housing part |
| V0 Tri/Hex assembly (FreeCAD, 22 MB) | 2,986 | 2 | 2:57.1–2:57.3 | 2:40.5–2:41.3 | |
| CATALYST board (FreeCAD, 26 MB) | 1,918 | 2 | 1:10.2–1:10.6 | 1:08.4–1:08.6 | |
| V0-2 printer (FreeCAD, 5 MB) | 201 | 3 | 24.1 s (23.6–24.5) | 23.3 s (21.6–23.4) | |

Every file imports the same bodies and triangles, and the measurements of the saved designs
(each body's volume, area, bounds and mass) are identical, each read by the build that saved it.

## STEP import: a solid with voids decides its shells' sides on the volume estimate first (2026-12-12)

A solid with voids certified every shell's volume sign with the kernel's enclosure
(`solidcore_step::kernel::shell_volume_positive`), one enclosure per shell, each on a body
converted from the whole record. A six-shell part therefore ran six enclosures per read, and an
import reads a part twice: at the stated tolerance, then at the finer one its smallest feature
needs. `solidcore_step::kernel::shell_volume_positive_at_its_place` now tries the
translation-invariant volume estimate first, as `solid_faces_out` has for a solid without voids:
an estimate that puts the shell on the side its place gives it (the outer shell out, a void into
its cavity) keeps that side, and only an estimate that does not asks for the certified enclosure,
which alone turns a shell. The estimate settles only a shell whose sides the file writes
consistently: after parity repair every shell's absolute side is still certified, as the import's
stage 13 requires. A six-shell part whose voids are written as declared runs no enclosure
per read (`a_solid_with_five_voids_is_oriented_without_an_enclosure`), while a void written
facing out is still certified and turned. The file's shell order is still declared as kept only
when every shell's side is known this way (`enclosing_shell_first`).

## STEP import: a solid with voids keeps the order its file declares (2026-12-02)

SMLib takes a region's first shell as the one enclosing the others. A STEP solid with voids
(`BREP_WITH_VOIDS`) names its outer shell and its voids, and the reader lists the outer shell
first. SMLib was not told so: making its body of the record, it proved the order again
(`put_enclosing_shells_first`), one containment test per void, each casting rays from the void
through the faces of the outer shell. The work grows with the voids times the outer shell's faces:
in an assembly from a user, one part with 10 voids and 1,700 faces spent 15 s there.

The reader now says when the order is the file's and certain: a solid with voids whose outer
shell faces out and every void into its cavity, certified or met by the volume estimate on the
side its place gives it (`solidcore_step::topology::Solid::enclosing_shell_first`). The import
then makes SMLib's body with that order kept
(`solidcraft_smlib::Brep::from_record_enclosing_first`): no containment
test, and the body says its order is proven. A copy of the part moved to another place keeps it
too. Whether each void really lies inside the outer shell is still the modelling check's to say,
as for any body.

`benchmark_declared_void_order` (`crates/kernel-solidcore/src/step_in/tests.rs`) reads a solid with 100
cavities (each a box) inside an outer shell of 200 extruded B-spline sides, then makes SMLib's body
of it both ways, alternating, five runs each in one process (Windows 11, Intel Core i7-12700H,
20 threads, `profiling` build):

| SMLib's body made | Containment tests | Median | Range |
|---|---:|---:|---:|
| Proving the order | 100 | 1,706 ms | 1,689–1,851 ms |
| Keeping the file's order | 0 | 21 ms | 19–22 ms |

Both bodies are the same: `a_record_with_its_enclosing_shell_first_keeps_its_order_proven`
(`crates/smlib`) compares their exports and volume and counts the containment tests, none when the
order is kept. A file built the same way, opened with `solidcraft-cli bench-open`, took
3.63 s to import before (3.61–3.90 s, three runs) and 1.76 s after (1.73–1.94 s).

## STEP import: periodic-seam completion skips enclosing-shell ray tests (2026-12-07)

The previous change removed `put_enclosing_shells_first` from `from_record_enclosing_first` when
building the final SMLib body, but `solidcore_ops::pcurve::complete_periodic_seams_noted` still
converted each imported record via `solidcore_convert::brep::to_kernel`, which ran
`put_enclosing_shells_first` again on every solid with voids. Neither periodic-seam completion nor
`to_record` reads a region's shell list order (`to_record` derives each region's outer shell
topologically via face-use mates from the infinite region), and the temporary kernel body is
discarded immediately after `to_record`.

`solidcore_convert::brep::to_kernel_enclosing_first` now constructs the temporary kernel body
without re-running `put_enclosing_shells_first`, and `complete_periodic_seams_noted` calls it.
Measured on `release` builds (3 runs each, Windows 11, 24 threads) via
`solidcraft_kernel_solidcore::step_import_shared` against `upstream/main` (`1014683ca1`):

| Model | Bodies | Before median (range) | After median (range) | Delta |
|---|---:|---:|---:|---:|
| Assembly A (25 bodies; one 3,774-face part with 33 voids) | 25 | 16,005 ms (15,942–16,967) | 9,120 ms (9,088–9,832) | -43.0% (1.76×) |
| Assembly B (28 bodies; voided parts) | 28 | 7,830 ms (7,808–8,242) | 6,228 ms (6,226–6,379) | -20.5% (1.26×) |
| Assembly C (53 bodies) | 53 | 4,071 ms (4,059–4,205) | 3,903 ms (3,894–4,279) | -4.1% |
| A4Tv2 assembly (262 bodies; includes a 954-face part with 5 voids) | 262 | 47,331 ms (44,166–47,624) | 46,305 ms (43,558–49,063) | -2.2% |
| Assembly D (34 bodies, no voids) | 34 | 12,002 ms (11,779–12,108) | 12,008 ms (11,807–12,147) | +0.05% |
| Part E (1 body, no voids) | 1 | 3,149 ms (3,103–3,840) | 3,176 ms (3,121–3,866) | +0.9% |

All 80 in-repo STEP corpus files (`tests/kernel-cases/import`, `tests/step-conformance`,
`tests/step-regressions`, `tests/synthetic-step/step`, `solidcore-step/tests/fixtures`) produced
identical body and warning counts (80/80 ok, 89 bodies, 85 warnings, 0 diffs).

## An imported SVG: one search, and a preview imported once (2026-11-25)

A 55 mm emblem imported from a 52 KB SVG (5,256 straight segments in 70 outlines) took 70 ms to
insert, and every change of its position or angle in the Insert SVG window took as long again:
the window previews a placement by running `sketch.insert_svg` on a scratch session and
evaluating the result, so it reads the file, adds the geometry, solves the sketch and finds its
profiles each time. `--profile` put 55 ms of that insert (78 %) in one span, `sketch profiles`,
the search for the closed regions the sketch draws; changing the angle once the sketch already
holds the drawing put 76 ms of 119 ms there. That span is where the time goes for any change to a
sketch holding an imported drawing, not only an import.

Two parts of that search were slower than they needed to be:

1. `without_lobes_of_no_area` walks each traced loop looking for a stretch that comes back to the
   node it left (a lobe of no area, which is not a region). It scanned forward from every edge to
   find the next edge leaving its node, so a loop that visits each of its own nodes once — every
   imported outline — cost the square of its length. It now takes the next edge from the node's
   list of them, and a loop where no node is left twice has no lobe to look for at all.
2. `islands` groups the curves into islands whose boxes touch, to search each group on its own.
   Every line became 16 boxes whatever its length: 84,000 boxes to sort and sweep for this
   emblem. The parts are now a 64th of the drawing's extent: a short segment is one box, a long
   line is still cut up.

`sketch.insert_svg` through `solidcraft-cli run`, alternating the old and the new search in one
build, three runs each, medians (Apple M2 Max, `profiling` build, machine with a load average of 42 from other
work, so the times are high; the ratio is what the change is):

| Drawing | Before | After | |
|---|---:|---:|---:|
| the emblem, 5,256 segments | 120 ms | 79 ms | 1.5× |
| a drawn outline, 12,000 segments | 713 ms | 166 ms | 4.3× |
| a drawn outline, 19,800 segments | 1,717 ms | 301 ms | 5.7× |

Both columns come from the same alternating runs, so the machine's load counts in both. Timed
once more with the change in and nothing else running, the three take 48 ms, 107 ms and 190 ms.

Nothing changed in what the search finds: the profiles, their order and their curve ids are the
same, which the sketch crate's tests check by comparing an island-by-island search with one over
the whole sketch, and two new tests cover the loop that visits each node once and an imported
outline of 3,000 segments as one profile.

The Insert SVG window used to re-import and re-evaluate the drawing for every change of X, Y,
scale or angle: 59 ms a change for this emblem, 120 ms once the sketch already held the drawing.
It now imports the drawing once, as drawn with its middle at the sketch's origin, and draws that
preview moved by the window's placement: the similarity goes on each piece before it is sampled
(`sketch_display::curve_with_budget_placed`), so it is exact — an arc keeps its sweep, a conic its
weight. Each change costs a frame, 4-6 ms, and starts no worker at all. The drawing's box follows
the placement, so Fit and the view's depth range see where it is, and OK still imports it once
more with the placement shown.

Painting the drawing was never the cost: a frame of the window over the 5,256-curve preview costs
1.3 ms still, and 4-6 ms while it moves. Its segment count is what the region search reads, so
fewer segments make imports and every later edit of the sketch cheaper too.

### Simplifying a dense drawing on the way in

The insert now takes `simplify`, the Simplify box of the Insert SVG/DXF window: a distance in mm
of the drawing as it is drawn (the same at any size factor, so the window's preview at scale 1
and the confirmed insert retain the same edges), within which runs of lines that meet end to end
are followed by fewer lines (Douglas-Peucker, each removed vertex no further than that from the
outline kept; arcs, circles, splines and text stay as drawn). It is off by default, 0 — it moves
the outline by up to its value.

A dense drawing's Simplify row opens on **Auto**: the smallest distance at which `sketch.insert_svg`
actually adds the drawing to a sketch, worked out by `sketch.drawing_bounds`' `fit` on the read the
window already does. It tries the insert on a scratch sketch at the cap (a hundredth of the
drawing's span), doubles down to a distance that fits, then bisects to 0.01 mm, so the answer is
the distance asked for, not a guess from the drawing's size: a distance no distance can fit (more
splines or circles than a sketch takes, which Simplify leaves as drawn) leaves Auto unavailable
instead. Auto owns the number; turning it off keeps it and lets it be lowered by hand. Reading and
fitting cost a 55 mm, 900,000-edge drawing 373–402 ms (`drawing_bounds`, `profiling`, three runs),
against 155–195 ms to read it without the fit; a 1,000,000-edge one 700 ms against 486–494 ms —
all of it beside the window, in the operations panel's row, so nothing of it is on the window
thread.

`sketch.insert_svg` through `solidcraft-cli run`, `profiling` build, a quiet machine (load 17),
three runs each, medians:

| Drawing | As drawn | Simplify 0.05 mm |
|---|---:|---:|
| the emblem, 5,256 edges | 49 ms, 5,256 curves | 19 ms, 1,807 curves |
| a circle of 30,000 edges | refused (a sketch takes 20,000) | 9 ms, 64 curves |
| a circle of 200,000 edges | refused (a sketch takes 20,000) | 54 ms, 64 curves |
| a circle of 500,000 edges, 8.7 MB | refused (a sketch takes 20,000) | 130 ms, 64 curves |

The reader took at most 200,000 drawn entities; it now takes 1,000,000 (about 80 MB of geometry,
on top of the 64 MB file cap), so a very dense drawing can be simplified on the way in instead of
being refused. Nothing else about the import changed: every edge as drawn at 0, the same arcs,
circles, splines and text whatever the distance, and the sketch's own point cap still applies to
the curves added. A run too complex for the simplifier's work budget is kept as drawn, with a
warning, never coarser than the distance asked for.

## Building for measurements: the `profiling` profile (2026-10-29, #8185)

`cargo build --profile profiling -p solidcraft -p solidcraft-cli` builds `release` without
its thin LTO and incrementally, into `target/profiling/` (run `target/profiling/solidcraft-cli`,
not the one in `target/release/`). Iterate with it, and take the numbers a pull
request reports with `--release`.

Apple M4 Max, `main` at 9cba66c1, a private function added to one file, then the app rebuilt:

| | edit in `ui-egui` | edit in `kernel` |
|---|---:|---:|
| `release` | 86–94 s | 127–128 s |
| `profiling` | 3.3–3.5 s | 8.7–9.3 s |

65–70 s of each `release` rebuild was the thin LTO link of the `solidcraft` binary. The cost
when running, three alternating runs each: `bench-open` of a 1,280-body design without the
model cache took 9.6 s of CPU time against 9.0 s (wall 3.94–5.08 s against 3.76–4.82 s), and
`run examples/acceptance/sensor_enclosure.json` 3.4 s against 3.2–3.3 s (wall 1.40–1.42 s
against 1.33–1.41 s): about 4–7% more CPU time.
## The stand-up offer waits beside the window (2026-11-12)

After a STEP or IGES file opens, SolidCraft may offer to stand it up, after weighing how its
bodies rest. That meshes up to 64 of them. Just after an open, the same bodies are being meshed
beside the window (`open_meshing`), and the window thread waited for that work: the frame that
finished the open of a 561-body STEP printer assembly took 0.96–1.66 s, of which 0.79–1.51 s
was the offer (`SOLIDCRAFT_PROFILE_FRAMES=1`, NVIDIA GB10, release build, three opens each,
alternating). Only about 0.2 s of that was work: `perf` found the window thread waiting on the
meshes' `OnceLock`.

While bodies are being meshed, the estimate now runs on a thread of its own and the offer is made
on a later frame; a design changed meanwhile gets no offer. The same frame now takes 136–168 ms,
none of it in the offer.

## Edges made by booleans: each point evaluated once (2026-10-16)

A boolean meshes both operands with truck-meshalgo, which first divides every edge into a
polyline (`bounded_polyline`, vendored). An edge that an earlier boolean made is an
intersection curve. Each of its points is found by a grid search on each of the two surfaces,
51 × 51 evaluations of a NURBS surface each, before Newton. The division evaluated both ends of
every piece again, so 2 of its 4 evaluations per piece repeated a point it already had.
Profiles of `main` (01b1b705) on the machine below put the division at 42 % of the CPU time
of opening the rover, 58 % of `bench-agent` and 82-85 % of a drilled hub or a union of tubes.

Each piece now carries the points of its ends, and its midpoint is both the probe and an end of
both halves: 2 evaluations per piece. The fallbacks for samples that do not evaluate (#1364) are
kept: a midpoint that fails is NaN as a probe and the curve's approximation as an end, exactly as
before. The polyline is the same, bit for bit: `edge_polyline_tests` compares it with the
previous division (points, order and number of evaluations) on the intersection curves of a
drilled cylinder and on a circle.

Release `solidcraft-cli` from `main` (73493b94) and the same with the change, 3 alternating
pairs (before/after, after/before, before/after), each run a new process timed with
`/usr/bin/time -v`, started once the 1-minute load average was below 2.5. Medians, with the
range of the 3 runs. 2018 laptop: Intel Core i7-8565U (4 cores / 8 threads, 15 W), 7.4 GB,
Ubuntu (Linux 7.0), on mains power:

| Run | Evaluation | Meshes | Wall time | CPU time | Peak RSS |
|---|---:|---:|---:|---:|---:|
| `bench-open`, `examples/acceptance/sensor_enclosure.json` | 3,203 → 3,089 ms | 6 → 6 ms | 3.2 → 3.1 s | 8.7 → 8.5 s | 91 → 91 MB |
| `bench-open`, a hub barrel with one radial hole cut through it | 966 → 817 ms | 878 → 481 ms | 1.9 → 1.4 s (-24 %) | 4.4 → 2.8 s (-37 %) | 27 → 30 MB |
| `bench-open`, the frame of the `bench-agent` bicycle (one union of tilted tubes) | 8,204 → 6,277 ms | 1,711 → 893 ms | 9.9 → 7.2 s (-28 %) | 33.3 → 20.6 s (-38 %) | 44 → 46 MB |
| `bench-open`, a rover (3,324 features, 1,395 bodies) | 26,783 → 22,792 ms | 7,960 → 6,046 ms | 35.7 → 29.8 s (-17 %) | 129.0 → 101.9 s (-21 %) | 2,076 → 2,079 MB |
| `bench-agent` (build 33.5 → 30.2 s, -10 %) | 10,553 → 8,565 ms | 2,778 → 2,081 ms | 47.6 → 41.1 s (-14 %) | 124.0 → 91.0 s (-27 %) | 1,428 → 1,432 MB |

`bench-agent`'s evaluation and meshes are those of reopening the saved design. CPU time is the
steadier measure on this 15 W processor: its before and after ranges are apart for the four
cases with boolean edges (the hub 3.0-4.4 s before, 2.5-2.9 s after; the rover 113.6-133.5 s,
101.0-102.5 s), while the first pair's "before" run, which started on a cool processor, overlaps
the "after" wall times of the two short cases. The sensor enclosure does not change: its time goes
to grid searches in face meshing, which this does not touch. An earlier series on `main`
(8535d229), on a quieter machine, gave -38 %, -35 %, -18 % and -16 % of wall time for the same
four cases. The CPU time saved is close to half the division's share in the profile. The mesh
phase gains as well, so these display meshes also call the reference mesher somewhere (where is
not traced here; `tess::edges`, the display plans' own edge division, already evaluated each
point once). In the rover, the second shell (which names every body's faces, so meshes them all)
goes from 7.8 s to 5.7 s.

No model changed. `solidcraft-cli eval` of the five designs (the bicycle as `bench-agent` saved
it) is the same with both binaries apart from the per-feature milliseconds: bodies, volumes,
areas, centres, bounding boxes, topology counts and warnings. `bench-open` meshes the same
triangle counts, and the bicycles both binaries save differ only in the document's name.

## STEP assemblies: a repeated part is meshed once (2026-10-14)

The reader already converts each B-rep item once and keeps it for the instances that list it
again. Every instance still became a body of its own geometry (it has to: features cut and join
it where it is), and each of those bodies made its own display mesh: tessellation, seam and
tangent flags, the most expensive step of opening a large assembly. A board with 60 of each
resistor meshed the same resistor 60 times.

A later instance of an item now shows its first instance's display mesh, placed by the
difference of the two placements: the same triangles, faces and edge flags, moved. The mesh is
made once, by whichever instance is drawn first. Only a rotation and translation is shared
this way (anything else meshes itself), and anything that changes what a body shows (split
lines; any operation, which makes a new body) drops the link. Measurements, booleans and export
read the instance's own geometry as before, so `solidcraft-cli eval` of an assembly is unchanged.

Two generated assemblies (SolidCraft designs with placed copies of components, exported as STEP
AP214 assemblies), `solidcraft-cli bench-open`, release build, shared 16-core Linux box:

| file | bodies | mesh phase before | after | CPU before | after | peak RSS before | after |
|---|---:|---:|---:|---:|---:|---:|---:|
| 4 parts, 500 instances (bolts with a torus ring, brackets) | 901 | 2,215 ms | 139 ms | 28.4 s | 4.1 s | 918 MB | 749 MB |
| 10 filleted parts with 8 pins, 600 instances | 5,401 | 1,028 ms | 85 ms | 16.7 s | 6.0 s | 1,095 MB | 783 MB |

Both import to the same triangle counts (4,404,412 and 4,316,412). Each instance's display plan
(the GPU viewport draws bodies from plans) is still made per instance; sharing those the same
way is the next step.
## Designs built by agents: work per command that grew with the design (2026-10-14)

A design an agent builds over MCP is made of many small commands: a cylinder per spoke, a box
per chain plate, one part built at the origin and its component moved into place. Each command
did work over the whole design, so the 1,000th command cost far more than the first and a
1,300-body design took minutes to build and to show. `solidcraft-cli bench-agent` builds such a
design (a generated bicycle: about 1,260 commands, 1,280 bodies, 1,250 features, wheels built at
the origin and moved), timing each command and then what a window needs to draw its result (the
world state and its display meshes), and finally opens the saved design like `bench-open`. The
script is generated, so it needs no fixture; `--scale` changes the counts and `--script-out`
writes the commands for replaying elsewhere (`engine.execute` one by one over the control
channel reproduces the desktop case).

What grew with the design, per command:

- **Moved components were placed again after every change.** `world_state` transformed every
  body of a component whose occurrence is moved and gave it a new, empty display mesh, so every
  command meshed all those bodies again (the two wheels: 150 bodies and two tori, 130-190 ms per
  command). It now keeps the bodies it placed and reuses each one whose definition (same body,
  same display cell) and placement are unchanged.
- **A free `dN` name searched the design once per number** (`next_d_name`), quadratic in the
  number of named inputs, for every new feature input.
- **Every expression evaluated every parameter** (`Document::eval`), several times per
  feature command (each coordinate, each size). Parameters are now evaluated only when the
  expression names one.
- **The parameter table's `used_by` searched all parameters for each one** (quadratic); it is
  one pass now. The desktop also stops gathering expression completions (eleven parameter
  tables) on every change while no text box has focus.

`solidcraft-cli bench-agent`, release build, 16-core Linux shared with other builds (load
average 15-20), one run each:

| per command, by design size | before: command | before: display | after: command | after: display |
|---|---:|---:|---:|---:|
| 200 commands (227 bodies) | 6.0 ms | 129 ms | 1.8 ms | 2.7 ms |
| 600 commands (621 bodies) | 19.9 ms | 169 ms | 4.9 ms | 2.4 ms |
| 1,000 commands (1,021 bodies) | 45.1 ms | 187 ms | 9.8 ms | 4.5 ms |
| 1,200 commands (1,221 bodies) | 56.8 ms | 194 ms | 12.5 ms | 5.6 ms |
| whole build (1,260 commands) | 241 s | | 16.3 s | |

The command column still grows (the timeline's fingerprints and parameter values are walked
once per command), but slowly. `solidcraft-cli eval` output for the design corpus, the examples,
the regression scripts, the generated bicycle and a 3,300-feature agent-built design is
unchanged apart from the timings.

The viewport rebuilt its whole model scene after every change and uploaded all of it again
(every body's triangles and edges, 60 MB for the bicycle where bodies are built on the CPU). It
now builds the scene in blocks of a few bodies, cut where a body's own key says so that adding
or removing a body changes only its block, and keeps each block's bytes and GPU buffers while
the block comes back unchanged. The bodies' boxes (fit, picking, the ground shadow) are kept per
mesh the same way. Built command by command over the control channel (`engine.execute`, then
`ui.inspect`) in the desktop app under Xvfb with software GL:

| desktop, bicycle built over the control channel | main | with #1148 and this |
|---|---:|---:|
| UI work per change at ~1,000 bodies (`frame_ms`) | 1,374 ms | 18 ms |
| model scene build at ~1,000 bodies (`build_ms`) | 41 ms | 1.4 ms |
| whole build | 1,409 s | 210 s |

Most of what is left there is software rendering of 770k triangles per frame.

## STEP import: shells and item solids without copies (2026-10-13)

A file that lists one product definition many times (a bolt used 70 times, a panel in several
assemblies) is imported item by item, and every item's B-rep was deep copied twice before it was
handed on: once by the caller of `Solid::try_new`, which clones the shells so that the failure
path still has them, and once by the reader's own cache, which kept the solid for a later item
that might list the same definition.

`read_item` now runs those four checks (non-empty, connected, closed, no singular vertices) on
borrowed shells, so a shell that passes is moved into the solid instead of cloned. The reader
keeps each prepared solid in an `Arc`, and an item counts as *once* when one representation
lists it and exactly one product-definition walk reaches it: that item's solid is moved out of
the cache with `Arc::try_unwrap` instead of copied, because no later item can ask for it. The
walk follows `MAPPED_ITEM` targets too, so an item reached through a mapping in another product's
node is still converted once - a second conversion would repeat that item's warnings. A file
whose walk exceeds the work budget (`MAX_CLOSURE_WORK`, 65 536 nodes) falls back wholesale to
the copying path, as does any file with component occurrences, which walks a definition again per
instance.

Nothing observable changed. Fifteen fixtures (primitives, a void, a fillet, a revolve, colours,
centimetre units, 70 duplicates of one definition, a broken file with mappings, a two-instance
assembly and an expanded one; 99 bodies) give the same import dump - name, path, closed flag,
file faces, face origin, topology and merged counts, bounding box, volume, area, centroid, paint,
warnings and tree - apart from the per-feature milliseconds, and all fifteen STEP in/out round
trips are byte-identical.

Two generated flat STEP files, timed like the table above (same binary pair, no other work
running); four alternating runs each, two for the 31 MB file:

| File | Baseline peak RSS | Patched peak RSS | Import |
|---|---:|---:|---:|
| 2500 boxes, 9.5 MB | 150.1 MB | 145.9 MB | 1.81 s → 1.74 s |
| 2500 filleted boxes, 31 MB | 428 MB | 433 MB | 70.3 s → 71.0 s |

The first row's ranges do not overlap (150.0-150.6 MB against 145.0-146.0 MB), and the saving is
the shell copy that is no longer made for every item. The second file's runs land between 422 MB
and 444 MB either way, so two runs each do not resolve it: there the conversion of the geometry
dominates the per-item copy. An item that keeps every conversion - an assembly, or a file over the
work budget - is unchanged.

## Display tessellation plans (#303, 2026-10-12)

`Body::display_mesh` meshes from a `TessPlan` (`solidcore/crates/solidcore-tess/src/mesher`): every edge is
sampled once and both faces use those nodes exactly (watertight by construction); planar
faces are a constrained Delaunay triangulation of their edge nodes alone; faces bounded by
their parameter box are structured grids zipped to the edge nodes; other four-cornered faces
are Coons grids; only genuinely trimmed curved faces (holes, more than four corners) use
spade's constrained Delaunay with sag and Ruppert refinement. A body the planner cannot
handle is meshed by truck-meshalgo as before, which also still meshes for modelling
(booleans, measure, provenance). Evaluating a plan (surface points and normals) runs on the
CPU (`TessPlan::evaluate`) or in a compute shader (`solidcraft-gpu`).

Release build, Apple M4 Max, medians of five. 400-hole plate (200 × 200 × 5 mm, 806
faces), `cargo test --release -p solidcraft-gpu bench_plate -- --ignored --nocapture`:

| Tolerance | Reference mesher | Plan | CPU evaluation | GPU evaluation | Triangles (reference / plan) |
|---|---:|---:|---:|---:|---:|
| 0.3 mm | 23.3 ms | 11.9 ms | 1.1 ms | 1.1 ms | 20,812 / 20,812 |
| 0.03 mm | 54.2 ms | 31.6 ms | 2.5 ms | 1.9 ms | 76,812 / 52,812 |
| 0.006 mm | 118.9 ms | 65.1 ms | 5.3 ms | 3.1 ms | 302,412 / 104,012 |

Planning (edge sampling, parameter projection, triangulation) dominates; evaluation is a
few milliseconds either way, so GPU evaluation saves little until planning is cheaper. The
GPU timing includes upload and read-back.

## Parallel STEP body preparation (2026-10-12)

Profiling an original 48-cylinder STEP fixture before changing the importer measured
3.17 ms parsing, 6.06 ms reconstructing B-reps and 45.58 ms preparing/orienting bodies.
The five complete imports had a median of 59.21 ms. The expensive orientation mesh,
rather than the text parser, was the first parallelization target for #287.

Desktop import now prepares consecutive independent solids in a representation with
up to eight workers. Each batch contains at most 64 solids. Parsing, B-rep reconstruction,
assembly traversal, first-use unit resolution, naming and result collection remain ordered.
Mapped items end a batch. Fewer than four solids use the serial path; wasm always uses it.
Thread creation failure falls back to serial work, and kernel/worker failures remain
per-body errors reported by the importer.

Windows x64, AMD Ryzen AI Max+ 395 (16 cores / 32 logical processors), optimized `ci`
profile, no concurrent build: three fresh test processes per fixture, five alternating
serial/parallel pairs in each process. These are complete uncached kernel imports,
including parsing and body preparation; fixture generation/export and later desktop
display meshing are outside the timer. Both paths use the same input text and code.

| Original generated fixture | Bodies | Serial median | 8 workers median | Reduction |
|---|---:|---:|---:|---:|
| Cylinders, radius 5 mm, height 12 mm | 48 | 57.54 ms | 17.38 ms | 69.8% |
| Cylinders, radius 5 mm, height 12 mm | 512 | 896.31 ms | 313.06 ms | 65.1% |
| Tori, major radius 20 mm, minor radius 4 mm | 48 | 269.05 ms | 51.90 ms | 80.7% |
| Boxes, 10 × 15 × 12 mm | 512 | 247.97 ms | 90.15 ms | 63.6% |
| Boxes, 10 × 15 × 12 mm | 4 | 1.49 ms | 1.02 ms | 31.5% |
| One cylinder (serial fallback) | 1 | 1.22 ms | 1.29 ms | serial fallback |

There are 15 samples per cell. The single-cylinder modes run identical serial code; their
0.07 ms median difference is within the overlapping 1.11–1.57 / 1.13–1.52 ms ranges. The 512-cylinder runs ranged from 567.40–983.61 ms
serial and 197.72–345.51 ms parallel; scheduling/thermal variation is material. These
synthetic results do not establish a speedup for every assembly or complete desktop Open.
In particular, parts containing only one solid are not parallelized across assembly nodes.
Cross-part scheduling, parallel B-rep reconstruction and later display meshes remain open.

Reproduce after compiling, without other builds running:

```sh
cargo test -p solidcraft-kernel-solidcore --profile ci benchmark_independent_step_solids --no-run
SOLIDCRAFT_STEP_BENCH_COUNT=512 SOLIDCRAFT_STEP_BENCH_KIND=cylinder \
  cargo test -p solidcraft-kernel-solidcore --profile ci benchmark_independent_step_solids \
  -- --ignored --nocapture --test-threads=1
```

Use `torus` or `box` for the other fixtures and repeat in three fresh processes.
`SOLIDCRAFT_STEP_BENCH_FIXTURE` optionally writes the original STEP for native inspection.
No timing threshold runs in CI. Regressions compare serial and threaded imports with
different worker counts: exact display meshes, measures, body/face source identities,
names, colours/opacity, units, rotated assembly placements, duplicates and partial failures
across the batch boundary. The public analytic/FreeCAD reference suite also checks STEP
export/import; its current results are reported in docs/oracle.md.
## Design storage: container and binary payloads (#303, phase one)

Design containers avoid formatting/parsing imported mesh coordinates as JSON numbers.
The metadata serializer replaces embedded fields before creating JSON values, without
cloning the full document or duplicating its schema. Binary coordinates retain `f64`
precision, indices retain `u32`, and SHA-256 deduplicates identical payloads. The reader
checks archive budgets, CRCs, hashes, exact lengths, finite coordinates and index bounds.

Reproduce the storage measurements with an optimized `ci` IO test executable:

```sh
cargo test -p solidcraft-io --profile ci benchmark_ -- --ignored --nocapture --test-threads=1
```

The benchmarks generate an original 100,000-vertex/100,000-triangle mesh and a STEP
containing 512 disjoint 10 mm boxes. Fixtures are written under `CARGO_TARGET_DIR`
(or the crate's `target` directory). Each compares nine encoding/decoding samples;
atomic-save samples include encoding, temporary-file flush, replacement and `.bak`
creation and alternate JSON/container ordering. Documents are compared after decoding.
These are storage measurements, separate from timeline evaluation or first-frame latency.

On Windows x64, based on upstream `e6e0a7e` before STEP parallelism (#312), three
consecutive optimized runs without concurrent compilation gave
the following medians of the three nine-sample medians (milliseconds, fast mode):

| Fixture / operation | JSON | Container |
|---|---:|---:|
| Mesh size, bytes | 15,139,115 | 3,600,828 |
| Mesh encode | 23.336 | 6.094 |
| Mesh decode | 57.175 | 2.962 |
| Mesh atomic save | 52.924 | 14.856 |
| STEP size, bytes | 1,998,793 | 1,950,056 |
| STEP encode | 1.507 | 1.473 |
| STEP decode | 1.479 | 1.318 |
| STEP atomic save | 7.213 | 7.087 |

Three alternating fresh-process `solidcraft-cli bench-open` runs of each STEP encoding
returned the same 512 bodies and 6,144 triangles. Median read-plus-parse was 2.274 ms
for JSON and 2.151 ms for the container; median evaluation was 218.559/236.915 ms and
display meshing 203.160/197.790 ms respectively. Geometry dominates and these variable
results do not establish an end-to-end STEP opening improvement. Fresh processes do
not imply a cold operating-system file cache, and these are not desktop first-frame times.

Fast mode stores STEP and mesh payloads directly. Explicit `"compression":"compact"`
compresses them at Deflate level one; it is a space/CPU tradeoff. In the initial
512-box STEP experiment, compression reduced 1,998,793 JSON bytes to 578,659 package
bytes but increased median encoding from 1.68 to 5.02 ms and decoding from 1.76 to
4.18 ms. That regression is why compression is not the default. PNG/JPEG are stored
directly in either policy; small parametric metadata uses Deflate level one.

Plain JSON remains a supported Save As/export format; `.json` saves keep JSON and
scripts may explicitly select either format. The CLI detects packages before attempting
JSON parsing. Desktop/browser recovery and browser downloads also use the container.
See [the versioned container format](design-container.md) for layout and bounds.

This phase does not restore evaluated B-reps, skip STEP import, or make cold geometry
rebuilds instant. A matching cache key is not enough to trust unvalidated geometry.
The native B-rep increment described below supplies provisional display, not editable
session restoration. It is separate from #287's import parallelism.

## Opt-in mesh preview measurements (#303, phase one)

The phase-one desktop implementation can show an experimental saved picture while the file worker rebuilds geometry.
It requires an explicit `preview: true` engine Save/Save As call. Ordinary saves omit
display meshes to avoid the measured overhead; these measurements predate native B-rep caching.
The cache contains only already warm evaluated display meshes, capped at 8 MiB, 1,024
bodies and 100,000 triangles. Larger or cold models save without it. Cached geometry is
never used for editing, measurements or picking. Source/document fingerprints and
payload validation reject stale or malformed caches; cancellation and document/revision
checks prevent a background result from replacing newer work.

The cached picture is prepared on the file worker from the same file snapshot as the
normal Open command. It adds work before reconstruction, rather than bypassing it, so
measure preview readiness and full editing readiness separately. Cached display also
adds file size and save work; the storage-only results above exclude that optional data.

For an engine-level save benchmark, first generate the original 512-box STEP fixture
with the ignored IO benchmark, then run the warmed-session benchmark:

```sh
cargo test --workspace --profile ci benchmark_step_storage -- --ignored --nocapture --test-threads=1
cargo test --workspace --profile ci benchmark_warm_design_save_with_preview -- --ignored --nocapture --test-threads=1
```

Set `CARGO_TARGET_DIR` to the workspace's absolute target directory in both commands.
The engine benchmark alternates nine JSON/container atomic saves, includes the optional
display cache, and verifies both preview decoding and authoritative document identity.
Three runs on Windows, with no concurrent build or test suite, measured median atomic
JSON saves of 7.679/7.610/7.630 ms and container-with-preview saves of
10.319/10.633/10.541 ms. Preview decoding took 0.964/0.961/1.130 ms; the container
was 2,510,490 bytes. This optional preview costs save time on this STEP fixture.
An actual desktop sensor-enclosure opening on e8a8e0f prepared its saved picture in
24.320 ms; geometry reconstruction, display warmup and thumbnail preparation took
8,913.212 ms. The same preview experiment is now explicitly opt-in; full geometry
readiness still requires reconstruction.
For actual desktop opening phases, launch with `SOLIDCRAFT_PROFILE_OPEN=1`: `ready_ms`
reports saved-picture preparation, while the normal phase log reports reconstruction,
display warmup and thumbnail completion. Neither log measures the exact GPU first frame.

## Native cache opening (#303)

The portable native B-rep cache is opt-in with `cache: true` on warm container
saves, without duplicating display meshes. Ordinary saves and browser downloads
default to `cache: false`: the measurements below do not justify imposing the
additional save time and file size on every design. Desktop Open reads metadata and
optional geometry through a seekable file, produces a bounded provisional picture,
then resolves original sources and reconstructs the complete session before editing.
This improves the opportunity for early display, not the cost of authoritative feature
evaluation. An absent, invalid or incompatible cache uses the original reconstruction.
Browser OPFS/downloads share the format; browser opening still rebuilds synchronously.

The reproducible engine benchmarks separate atomic saving, provisional mesh readiness,
reconstruction and final display-mesh readiness:

```sh
cargo test -p solidcraft-io --profile ci benchmark_step_storage -- --ignored --nocapture --test-threads=1
cargo test -p solidcraft-engine --profile ci benchmark_native_cache_save -- --ignored --nocapture --test-threads=1
cargo test -p solidcraft-engine --profile ci benchmark_native_cache_open -- --ignored --nocapture --test-threads=1
```

Use an absolute `CARGO_TARGET_DIR`. The save benchmark defaults to the generated
512-box STEP document and accepts `SOLIDCRAFT_BENCH_FILE` for another public design.
It alternates nine saves of each encoding, including flush/replacement/backup, and
verifies document identity and native-cache presence. It never times initial fixture
evaluation as save work. Open runs once per process; `SOLIDCRAFT_BENCH_ENCODING`
selects 0=JSON, 1=container without cache, 2=native cache, 3=compact native cache.
Changing only `cache/key.json`'s application version provides a cache-miss control.
Fresh processes do not imply a cold operating-system file cache. The engine callback
time is provisional mesh readiness, not a rendered desktop frame; use the desktop
profile log and actual screenshots to check the saved picture and completed model.

Measured 2026-10-13 on Windows 11, Ryzen AI MAX+ 395 (16 cores/32 threads), `ci`
profile, with the neutral codec revision `75381fa`, envelope `SCBREP03`, producer
`solidcraft-truck-adapter/2`, and opening integration revision `3243422` on upstream `2880525`
(0.6.0). These replace the earlier prototype measurements. They compare encodings
on the same code and do not attribute upstream modelling improvements to the cache.
Runs started after local builds and the complete CI suite finished; ordinary
desktop activity remained. Save values are medians of nine alternating atomic
saves. Open values are medians of five fresh processes per encoding, alternating
forward/reverse order. Memory is each process's peak working set from Windows
`GetProcessMemoryInfo`, sampled every 10 ms, then the median across those five
processes; it excludes a desktop window/GPU.

The original STEP fixture is a 32 by 16 array of 10 mm cubes, 12 mm apart, exported
by SolidCraft: 512 bodies and 6,144 final triangles. Its JSON embeds about 2 MB of
STEP. Every encoding reopens without feature errors and with those same counts.

| STEP encoding | Bytes | Atomic save, ms |
|---|---:|---:|
| JSON | 1,998,826 | 12.616 |
| Container, no cache | 1,950,084 | 10.516 |
| Native cache, fast | 4,694,035 | 47.755 |
| Native cache, compact | 837,067 | 44.015 |

| STEP encoding | Provisional mesh, ms | Reconstructed, ms | Final meshes, ms | Peak working set, MiB |
|---|---:|---:|---:|---:|
| JSON | none | 175.842 | 748.911 | 40.102 |
| Container, no cache | none | 175.885 | 722.306 | 40.504 |
| Native cache, fast | 62.099 | 228.794 | 747.976 | 40.883 |
| Native cache, compact | 65.981 | 235.403 | 762.120 | 40.918 |
| Native cache miss | none | 169.039 | 647.617 | 40.453 |

The public `examples/acceptance/sensor_enclosure.json` script, saved as a JSON
design, has 21 features, two bodies and 4,364 final triangles on this revision.

| Sensor enclosure encoding | Bytes | Atomic save, ms |
|---|---:|---:|
| JSON | 52,281 | 5.243 |
| Container, no cache | 5,545 | 4.969 |
| Native cache, fast | 379,095 | 12.646 |
| Native cache, compact | 72,603 | 14.111 |

| Sensor enclosure encoding | Provisional mesh, ms | Reconstructed, ms | Final meshes, ms | Peak working set, MiB |
|---|---:|---:|---:|---:|
| JSON | none | 3,979.063 | 3,984.593 | 70.438 |
| Container, no cache | none | 4,038.127 | 4,042.006 | 71.789 |
| Native cache, fast | 241.541 | 4,269.124 | 4,274.272 | 70.465 |
| Native cache, compact | 236.739 | 4,271.254 | 4,275.159 | 70.148 |
| Native cache miss | none | 4,136.517 | 4,140.903 | 69.941 |

Native display is available earlier, at the cost of encoding, file size and work
before reconstruction. It does not make the full design editable earlier, and
these results do not establish a memory reduction. Final-mesh readiness varied
from 611 to 856 ms for STEP and 3.84 to 4.60 s for the enclosure; small differences
in full-opening medians should not be read as modelling speedups. Compact storage
reduces this STEP example's size and atomic-save time, but costs slightly more save
time on the enclosure. The default `cache: false` retains the phase-one save path;
`compression: "compact"` is an explicit space/CPU choice. Larger or unsupported
geometry can exceed the documented budgets and reopen without a provisional image.

A separate desktop check used a fresh 0.6.0 application process for each enclosure
encoding, with no local compilation or test suite running. The native cache's
provisional picture was prepared at 429 ms and captured visibly during opening;
the completed model was adopted in 6.48 s. JSON had no provisional picture and
completed in 6.08 s. These are single visual checks, not repeated timing medians;
the worker reported 6.10/5.66 s respectively, and external observations include
UI scheduling and screenshot requests. During native opening, 94 control-channel
inspections had a median round trip of 20.8 ms and a maximum of 106.5 ms (JSON:
95 inspections, 20.3/36.9 ms). The provisional picture is explicitly labelled as
being checked before editing; the final frame shows the rebuilt Case and Lid and
their editable feature timeline. This demonstrates early feedback, not faster
completion of feature evaluation or a worst-case UI-latency guarantee.

## Analytic extrusion source preparation

New-body extrusion certificates now prepare the sketch's bounded analytic segments once
per certification pass instead of allocating segments and resolving their points for each
generated cap boundary and side face. Saved designs run this same code during cold rebuilds.
Exact containment tolerances, ambiguous-source rejection and the certification work budget
are unchanged. Prepared segments borrow an immutable evaluated sketch and are not retained
across edits.

The reproducible microbenchmark is:

```sh
cargo test -p solidcraft-doc --profile ci benchmark_prepared_extrude_sources -- --ignored --nocapture
```

Three Windows x64 optimized `ci` runs, during other compilation, compared the previous
segment reconstruction loop and the prepared matcher in the same process. For 1,000
analytic lines and 1,000 generated face segments, median time fell from **45.90 ms to
12.30 ms** (73% less, about 3.7x faster). Preparation is included and every returned source
identity is compared. This measures certification only, not complete extrusion, file-open
latency or Boolean operations; it does not establish an end-to-end loading speedup.
Remaining cold geometry rebuild and import costs are tracked in
[#255](https://github.com/bherbruck/solidcraft/issues/255); certification work is
[#254](https://github.com/bherbruck/solidcraft/issues/254).

## Cold geometry rebuilds after 0.3.1

Three alternating cold-process comparisons on the same Windows machine and optimized
`ci` profile, with no concurrent build, compare the unchanged 0.3.1 source with the
straight-line projection and exact surface-refinement reuse changes:

| Saved design | Before, median evaluation | After | Reduction |
|---|---:|---:|---:|
| Public sensor enclosure, 21 features, 52 KB | 11.96 s | 8.85 s | 26.0% |
| Local Pi case assembly, 25 features, 2,990 bodies | 14.75 s | 11.57 s | 21.6% |

These are geometry rebuild times, not complete desktop opening times. The public fixture
can be generated with `solidcraft-cli run examples/acceptance/sensor_enclosure.json
--save sensor.sc --quiet`, then measured with `solidcraft-cli bench-open
sensor.sc`. Each benchmark starts a new process; this does not measure a warm
timeline-cache hit. The local assembly is private and is not part of the repository.

Straight segments now use guarded algebraic closest-point projection instead of sampling
65 points and running Newton iterations. Other curve types retain their existing behavior.
Curved-face refinement reuses derivative and midpoint evaluations with exact finite input
keys and bounded, local caches. It keeps the original tolerance, seam and singularity
checks, refinement passes, and triangle limits.

Identity assembly placements retain the definition body's shared display-mesh cache.
Changed placements continue to build separate meshes in their own coordinates. Face-name
preparation remains eager during placement: deferring it merely shifted expensive work to
thumbnails and the first face query, so that approach was excluded.

Both saved fixtures retain exactly the same body names, face/edge/vertex/shell counts,
bounds, volumes, and surface areas. Focused tests compare cached and uncached refinement
coordinates and normals bit for bit on periodic, singular and transformed surfaces.

For desktop phase profiling, set `SOLIDCRAFT_PROFILE_OPEN=1` before launching the app.
Interactive Open reports geometry, placement, tessellation, thumbnail and total worker
times to stderr without logging the source path. Thumbnails were about 0.1 seconds of
the slow assembly's open and were not the main bottleneck. Further cold Boolean and
import costs remain; these changes do not make all documents open instantly.

### Prepared assembly geometry and selection

Prepared world geometry is now keyed by the document, evaluated model and exact placement
context instead of the session revision. Selecting a face or edge, changing visibility,
or moving the view no longer discards already prepared assembly bodies and meshes.
Geometry edits, pending occurrence moves, authoring context changes, undo/redo and timeline
rollback still invalidate the cache. Scratch sessions share prepared geometry while their
inputs match, and adopting a computed session retains its warm cache.

On the private 2,990-body Pi assembly, a matched Linux desktop control probe reduced an
edge-selection round trip from 9.24 s to 0.57 s. Initial opening stayed essentially unchanged
(33.54 s to 33.32 s); this fixes a separate selection stall, not cold geometry evaluation.
Three fresh Windows desktop runs with the corrected cache measured a median 15.87 s to
ready: 13.04 s geometry, 2.20 s placement, 0.53 s meshing and 0.07 s thumbnails. These used
the optimized `ci` profile and actual Vulkan rendering, with isolated settings and caches.
Linux and Windows timings are separate measurements and must not be compared as a speedup.

`solidcraft-cli bench-open design.sc` reports JSON lines for file reading,
JSON decoding and migrations (including input-name repair), timeline evaluation, individual
features, and world placement/display meshing. `--parse-only` stops before geometry evaluation.
The parse timer includes document validation and repair, not just the JSON parser.

Windows x64, optimized `ci` profile, measured during other builds:

| Design | Parse/repair | Evaluate | Display meshes |
|---|---:|---:|---:|
| 19-feature enclosure, 34 KB | 1.2 ms | 14.9 s | 6 ms |
| 25-feature assembly, 15.2 MB, 2,990 bodies | 21 ms | 12.5 s | 2.1 s |
| Generated 1,000 independent boxes, 185 KB | 5 ms | 0.82 s | 0.15 s |
| Generated 5,000 boxes in five grids, 10 features | 0.45 ms | 17.6 s | 0.81 s |

The enclosures spend most of evaluation in joins and cuts, not parsing. Designs save feature
definitions; opening them rebuilds their geometry. Those times remain after the repair fix.

A separate generated timeline with missing input names reproduced minutes in the reader:

| Timeline (geometry rolled back) | Parse/repair before | After |
|---|---:|---:|
| 2,000 boxes, 6,000 unnamed inputs | 78.1 s | 10–20 ms |
| 5,000 boxes, 15,000 unnamed inputs | interrupted after 131 s, still repairing | 26–46 ms |

Previously, each missing input restarted the `d1`, `d2`, … search, scanning the document for
every candidate. This approaches cubic work as unnamed inputs accumulate. Loading now reserves
names once and assigns missing names with an advancing cursor. Existing names, names on later
features, parameter collisions and reuse of surplus names retain the previous behavior.
Regression tests compare the old and bulk repairs and load a 5,000-feature unnamed timeline.

# Viewport performance

Measured with the control channel (`ui.inspect` `frame_ms`: CPU time of one UI frame, which
includes picking under the cursor) on the sample plate patterned 20 × 20 (400 bodies, about
600k triangles), 1600 × 1000 window under Xvfb, release build. Hover: 60 cursor moves across
the model; orbit: a right-drag.

| | hover median | hover p90 | orbit median |
|---|---|---|---|
| before | 18.7 ms | 37.5 ms | 21.0 ms |
| after | 1.9 ms | 2.4 ms | 2.6 ms |
| after, Browser hidden | 0.4 ms | — | 0.4 ms |

What changed:
- **Picking culls by bounding box.** Per-body boxes are cached until the model changes. The
  face raycast skips bodies whose box the ray misses or enters behind the nearest hit so far.
  Edge and vertex tests skip bodies whose box, projected on screen, is not under the cursor.
- **Picks are reused** while the cursor, camera and model are unchanged, and **no picking runs
  while the view moves** (orbit, pan, zoom).
- **The model extent is cached** (it sets the view's depth range and was recomputed from every
  mesh several times per frame).

With 49 bodies the frame was already 2.8 ms (hover) before these changes. The remaining frame
time with the Browser shown is mostly the Browser listing every body row. GPU ID-buffer picking
was not needed at this size.

## Browser

Same model and method (400 bodies, Bodies folder open, 60 hover moves over the viewport):

| | median | p90 |
|---|---|---|
| Browser shown, before | 1.95 ms | 2.71 ms |
| Browser shown, after | 0.72 ms | 1.19 ms |
| Browser hidden | 0.30 ms | 0.72 ms |

What changed: rows scrolled out of view only reserve their height. They register no widgets
and paint nothing (no text layout, icons or eye/fold buttons), so the cost follows the rows on
screen rather than the rows in the tree. Scrolling, Find in Browser and drag and drop still see
every row's place.

## The active placement's bodies: one name index for the listing (2026-11-12)

With a component active (a STEP assembly opens with its top component active), the model scene
asks for the active placement's bodies at every build. Listing them named each placement's
bodies with a fresh index of every occurrence and body in the design (`WorldNames::new`), once for
every placement in the subtree: the subtree times the design. On a 561-body STEP printer
assembly that was about 70 ms of each model scene build, so every appearance or visibility edit
cost a frame of over 100 ms. The listing now makes the index once, when a placement first needs
it.

Measured on that assembly (NVIDIA GB10, release build, `SOLIDCRAFT_PROFILE_FRAMES=1`, two runs
each, alternating): eight colour changes of 20 bodies, and the model scene of the frame that
finishes the open.

| | each colour change | model scene, finishing the open |
|---|---|---|
| before (`main`) | 111–202 ms | 136–188 ms |
| after | under 50 ms (no slow frame) | 7–8 ms |

## Each frame of a large assembly: less work for what is not on screen (2026-11-12)

Every pointer move over the window draws a frame, and a laptop draws up to 120 of them a second
(ProMotion): a frame's own work is what the window costs in power while it is used. On a
561-body STEP printer assembly (hundreds of Rigid Group joints), the window thread spent about
5 ms on each frame with the pointer over nothing. A third of it went to work for things off
screen or answers that had not changed:

- The History bar made every joint chip at every frame (hit-testing, painting, a tooltip and a
  menu each), its scroll area showing a few dozen; it also copied every joint's name first. Chips
  out of view now keep only their place and their handle.
- The Browser's placement rows each went through every joint of the design, naming the other
  placement by a search of every occurrence. The joints of each placement are now indexed once
  per design version.
- The view's free-area search, quartic in the edges of the panels over the view, ran several
  times a frame with the same panels. Its recent answers are remembered.
- Every icon drawn looked its id up along the alias and accent lists; an id's master and accent
  are now remembered (the icon audit still hears every request).
- Which joint glyphs to draw looked up the Joints folder's visibility again for every joint.

Window thread CPU per pointer move (400 moves through the control channel, NVIDIA GB10, release
build, median of three runs each, alternating; a busy shared machine, so the runs vary):

| | over empty view | over the model | over the Browser |
|---|---|---|---|
| before (`main`) | 5.4 ms | 4.6 ms | 4.9 ms |
| after | 3.5 ms | 3.9 ms | 3.6 ms |

What is left is mostly what is on screen: about 100 joint chips, the Browser's rows, the
toolbar, and egui's tessellation and painting. With nothing moving, the window draws no frames
(0.8 % of a core idle with the assembly open).

## Whole-body highlights: edges drawn from the model's own lines (2026-11-11, #5646)

Hovering a Browser row that holds a whole assembly lights every body under it. The faces were
already lit from what the model has on the GPU (its plans, blocks and placements), but the
edges were not: the highlight built a copy of every edge of every lit body on the CPU (a halo, a
line and a dimmed hidden line for each segment) and uploaded it, at each change of the hovered
row.

Now each body's edge lines are recorded where the model's blocks hold them, and the highlight
draws those same lines again in its own colours and widths (`LitEdges`, the `vs_line_lit`
shader entry, which reads the style from the draw's first vertex). Nothing is built or uploaded.
Where the view draws no edges (Shaded), the highlight still copies them.

Measured on a 561-body STEP printer assembly (194 parts, 2.8 million triangles, 600,000 edge
segments), NVIDIA GB10, 3774 × 2094 viewport, release build, Shaded with edges: the pointer
moved on and off the assembly's row 20 times through the control channel, `SOLIDCRAFT_PROFILE_FRAMES=1`
reporting each highlight build.

| | highlight build | edge bytes built and uploaded |
|---|---|---|
| before (`main`) | 20–24 ms (median 22) | 57 MB (38 MB lines, 19 MB hidden) |
| after | 1–2 ms | 0 |

The GPU draws the same segments as before. The few edges a body can be picked by that the view
does not draw (smooth edges between tangent faces, in a shaded view) are still copied, so the
highlight lights the same edges as before. `whole_body_hover_edges_look_as_their_copies_did`
renders the hover both ways.

In Wireframe the model draws no faces, so a whole hovered body's faces are still copied (239 MB
and about 150 ms for this assembly): the next section removes that copy.

## Whole-body highlights in Wireframe: faces evaluated from plans (2026-11-12)

In Wireframe the model draws no faces, so a whole hovered or selected body's faces could not be
drawn again from the model's own triangles, as they are when the view shades: the highlight
copied every triangle of every lit body on the CPU and uploaded it, at each change of the
hovered row. Now the highlight hands the GPU each body's display plan and draws the triangles
the GPU evaluates from it (the highlight scene's own `planned` bodies), as the model does when
it shades. Without GPU evaluation the triangles are copied as before.

Measured on the 561-body STEP printer assembly (2.8 million triangles), NVIDIA GB10, 3774 × 2094
viewport, release build, Wireframe: the pointer moved on and off the assembly's Browser row 20
times through the control channel, `SOLIDCRAFT_PROFILE_FRAMES=1` reporting each highlight build.

| | highlight build | triangle bytes built and uploaded |
|---|---|---|
| before (`main`) | 178–190 ms, each a frame over 180 ms | 239 MB |
| after | 21–36 ms (median 22) | 0 |

The GPU evaluates the 561 plans in under 5 ms (the longest GPU workload in an `nsys` trace of
the same hovers). The remaining CPU time was the copy of the bodies' edges, which drawing the
model's own edge lines again (the section above) removes as well.

## The History bar: a step out of view only takes its place (2026-11-13)

The History bar paints only the steps in view, but every step of a long history still did work
at every frame. The bar copied each feature's name into a list and built a table of every
result. Then, for each step, in view or not, its widget copied the theme, built the step's handle
name and copied it into the handle registry. For each step out of view it also asked egui twice,
for the focus and for open menus. On Rover-v7 (3,324 features) that was 0.86 ms of every frame.

What changed:
- **The bar's list is kept while the features stay the same**: each feature's name, icon, icon
  accent and handle name. Its key is of the same kind as the vertical History's row plan's: the
  session, its revision, the document's address and the feature count. When the key changes,
  the list is checked against the features, value by value and without allocating (about
  0.06 ms here), and built again only if one differs: a selection or a step of a sketch drag
  builds nothing. Nothing in the list depends on the theme, the results, the selection or the
  marker.
- **A step's result is read at its own place** while the results line up with the features, one
  result each. Otherwise the table is built as before.
- **A step out of view takes its place and publishes its kept handle**, nothing more. A run of
  such steps asks egui once about the focus and open menus.

Every step still publishes its `timeline:` handle, and the marker, drops and Shift+click ranges
see every step's place as before.

Median UI time of a frame on Rover-v7, in a headless test build (Windows 11, 48 CPU threads,
`ci` profile, 300 frames a round, window 2560 × 1392, the camera turning every frame). Each
number is the median of the rounds measured, two before and six after. For the frame, the rounds
stayed within 0.02 ms of each other before and 0.13 ms after; for the bar, within about 0.01 ms.

| | frame, before | frame, after | inside the bar, before | inside the bar, after |
|---|---|---|---|---|
| History bar shown | 3.09 ms | 2.34 ms | 0.86 ms | 0.17 ms |
| a feature selected | 3.12 ms | 2.40 ms | 0.89 ms | 0.20 ms |
| "Fold the History bar into groups" on | 3.06 ms | 2.61 ms | 0.84 ms | 0.37 ms |
| History bar hidden | 2.05 ms | 2.07 ms | — | — |

Nothing drawn changed: each state painted the same number of shapes before and after (562, 566,
772 and 408), and a test compares a frame drawn from the kept list with the frame that built it
(the same handles at the same points, the same shapes).

What remains inside the bar is one pass over the steps (about 40 ns each). With "Fold the
History bar into groups" on, the grouping plan (`entries`, `folders`, `view`, `within`) and its
per-feature marks are now cached across frames in egui context memory keyed by document/session
state, grouping preference, scope, marker and fold revision (`Folds::revision`), with viewport
hover (`from_view`) resolved in O(1) without rebuilding either cache; steady-state frames and
viewport hover changes no longer recompute grouping or rebuild the results table.

## A picked Move feature: each body's faces measured once (2026-11-13)

A Move feature makes no body and names no faces, so the highlight of a picked or hovered one
comes from `changed_faces`, which compares the states either side of the feature. It skipped
the bodies a feature left alone (#14166), but a Move changes every body it moves: each was
measured with `Body::faces` before and after, and `Body::faces` meshes the whole body. The
highlight is built again at every hover change, and the feature's faces are asked for once for
the selection and once more while the feature is under the pointer.

Now a body's faces are measured once per geometry and tolerance (`ModelBody::faces_at`, shared
by snapshots like its mesh), so a rebuild of the highlight meshes nothing. The same faces are
lit: the measurements are the ones `Body::faces` gave, at the same tolerance. The Configuration
Table's Add Column menu had the same cost: its Face Appearance list of a body's faces measured
the body again at each frame while it was open, and now reads the joints' measurement
(`ModelBody::joint_faces`, the same tolerance).

Measured on an assembly of 103 moved bodies (imported STEP parts, 671 faces, about 1.7 million
triangles in the design), Ryzen 5 7600X, NVIDIA GeForce RTX 5070, Windows, release build, through
the control channel with `SOLIDCRAFT_PROFILE_FRAMES=1`. Inside one build of the highlight on
`main`: 1554 ms in `changed_faces`, of it 1552 ms in `Body::faces`; drawing the lit faces 16 ms.

| | before (`main`) | after |
|---|---|---|
| the pointer first comes onto the Move feature's row | 1.5 s | 1.6 s, once |
| click the row | 3.0 s | 6 ms |
| 25 pointer moves across the model, the feature picked | 28 s | no frame over 50 ms |
| the pointer onto the first items of the feature's menu | 1.9 s | no frame over 50 ms |

First hover and edits of a non-copy rigid `Move` feature now avoid calling `Body::faces` on the
UI thread whenever the evaluated rigid motion alone proves whether every face moved (zero move,
pure translation, screw motion, or off-axis rotation outside the body's `outline_bounds`),
emitting face points in a single mesh pass per body and lazily consulting `faces_at` only if a
later feature renamed a face or a rotation axis passes directly through a body (in which case
only the post-move body is measured, recovering pre-move centroids/normals by the inverse rigid
matrix). Selecting multiple faces on one body (such as a picked Move feature) also batches their
highlight triangles and hidden outlines into a single mesh/edge pass per body.

# Recompute performance

`solidcraft-cli bench-edit <script> <param> "(<old>) * 1.02"` builds a design from its script
(timing the build), then times a parameter edit, setting the parameter back to its old
expression, undo and redo. Each cell is before → after the evaluation cache, with the number of
features recomputed in parentheses. Release build, on a machine shared with other build jobs (load average about 45; the
times vary by ±50 % run to run, so compare the recompute counts and the zeros). "Early" edits a parameter of the
first sketch or feature, "late" one of the last features.

| Design | Edit | Build | Edit | Set back | Undo | Redo |
|---|---|---|---|---|---|---|
| sample plate, 20 × 20 pattern | early (`width`) | 7587 ms (10) → 1764 ms (10) | 7969 ms (10) → 1691 ms (10) | 7557 ms (10) → 0 ms (0) | 6534 ms (0) → 0 ms (0) | 4570 ms (0) → 0 ms (0) |
| sample plate, 20 × 20 pattern | late (`d9`) | 7870 ms (10) → 1699 ms (10) | 3944 ms (1) → 812 ms (1) | 4039 ms (1) → 0 ms (0) | 1464 ms (0) → 0 ms (0) | 1398 ms (0) → 0 ms (0) |
| oracle 58 phone stand | early (`d1`) | 163 ms (6) → 140 ms (6) | 228 ms (5) → 140 ms (5) | 171 ms (5) → 0 ms (0) | 158 ms (0) → 0 ms (0) | 130 ms (0) → 0 ms (0) |
| oracle 58 phone stand | late (`d4`) | 144 ms (6) → 195 ms (6) | 118 ms (1) → 118 ms (1) | 145 ms (1) → 0 ms (0) | 149 ms (0) → 0 ms (0) | 187 ms (0) → 0 ms (0) |
| oracle 59 enclosure base | late (`d8`) | 11582 ms (11) → 11179 ms (11) | 5772 ms (1) → 5742 ms (1) | 5606 ms (1) → 0 ms (0) | 6023 ms (0) → 0 ms (0) | 6119 ms (0) → 0 ms (0) |
| oracle 60 pipe flange | early (`d1`) | 8137 ms (7) → 8348 ms (7) | 7569 ms (6) → 10143 ms (6) | 8354 ms (6) → 0 ms (0) | 8607 ms (0) → 0 ms (0) | 10034 ms (0) → 0 ms (0) |
| oracle 60 pipe flange | late (`d6`) | 7661 ms (7) → 11990 ms (7) | 67 ms (1) → 361 ms (1) | 69 ms (1) → 0 ms (0) | 84 ms (0) → 0 ms (0) | 66 ms (0) → 0 ms (0) |
| oracle 61 shaft keyway | early (`d1`) | 1723 ms (6) → 3016 ms (6) | 1785 ms (5) → 2745 ms (5) | 1760 ms (5) → 2323 ms (5) | 1667 ms (0) → 0 ms (0) | 1719 ms (0) → 0 ms (0) |
| oracle 61 shaft keyway | late (`d4`) | 1905 ms (6) → 2247 ms (6) | 1734 ms (1) → 2101 ms (1) | 1682 ms (1) → 0 ms (0) | 1719 ms (0) → 0 ms (0) | 1876 ms (0) → 0 ms (0) |
| oracle 62 heat sink | early (`d1`) | 382 ms (6) → 643 ms (6) | 362 ms (5) → 697 ms (5) | 233 ms (5) → 568 ms (5) | 245 ms (0) → 0 ms (0) | 360 ms (0) → 0 ms (0) |
| oracle 62 heat sink | late (`d5`) | 479 ms (6) → 688 ms (6) | 270 ms (1) → 657 ms (1) | 321 ms (1) → 0 ms (0) | 413 ms (0) → 0 ms (0) | 283 ms (0) → 0 ms (0) |
| oracle 63 hinge knuckle | early (`d1`) | 1305 ms (8) → 1671 ms (8) | 1329 ms (7) → 2397 ms (7) | 1971 ms (7) → 0 ms (0) | 1705 ms (0) → 0 ms (0) | 1321 ms (0) → 0 ms (0) |
| oracle 63 hinge knuckle | late (`d4`) | 1430 ms (8) → 2072 ms (8) | 1387 ms (1) → 2073 ms (1) | 1480 ms (1) → 0 ms (0) | 1192 ms (0) → 0 ms (0) | 1035 ms (0) → 0 ms (0) |

What changed: every feature evaluation is cached by a key made of the feature's own inputs
(definition and parameter values), the document context it may read (construction planes,
sheet metal and plastic rules, components) and a digest of the model it starts from, in which
each body is identified by the evaluation that produced it (bodies a feature passes through
unchanged keep their identity). The same feature on the same inputs is never evaluated twice:
setting a value back, undo, redo, a preview followed by the same command, and the repeated
evaluations while a script builds the design all reuse earlier results. The cache is shared by a
model and its copies (previews, scratch sessions), and keeps the last 4096 results within 64 MiB.

An edit still recomputes the edited feature and every later feature whose starting model
changed; in these parts every later feature works on the edited body, so early edits recompute
almost everything, as they must. `cached_evaluation_matches_from_scratch` checks that cached and
from-scratch evaluation give the same models (bodies, volumes and areas to 1e-6, topology,
errors) through edits, suppression, roll-back, undo and redo. Setting a sketch dimension back
can still recompute (oracle 61, 62): solving the sketch moves its points by rounding noise, so
its inputs are not exactly the old ones. Oracle 59's first parameter edit fails (a recipe
expression the bench's `* 1.02` can't scale) and is left out.

Renaming a parameter changes no value, so it recomputes no feature (#611): as for a body or a
feature rename (#3044), the model keeps every result and takes the renamed design's fingerprints.
A sketch the rename reaches (a dimension's parameter, a point's or a pattern's expression) keeps
its solve: the solved copies the model keeps of it take the new name, as solving the renamed
sketch gives them, and their cache keys follow. A rename that reaches sheet metal or plastic
rules, canvases or placements, or a message that quotes the old name, is still evaluated. On the
20 x 20 hole plate (`parameters.rename` of the box length) the step went from 22413 ms (every
feature evaluated) to 1.2 ms (none); with the plate's width a sketch dimension's parameter, from
18660 ms to 1.4 ms.

## A long design: what keeps its commands fast and its memory small (2026-12-23, #27041)

A command used to pay for every feature and every body its design already had, and each state and
each undo step kept most of them again: the time and the memory of a session grew with the square
of its commands. Eight measures end that. Each but S4, which has its own type, stands in the code
under a marker (`git grep "Speed #27041"`), and a test fails when it is lost:

| | Measure | Where | Without it | Test (`crates/doc`) |
|---|---|---|---|---|
| S1 | An evaluation goes on where the last one ended | `eval.rs`, `Tail` | every command walks every feature | `speed_27041_a_command_at_the_end_costs_what_it_adds` |
| S2 | The states share their records of the features, in blocks of 32 | `shared_map.rs` | every state holds every record before it | `memory_27041_a_session_holds_each_body_once` |
| S3 | The states share the bodies a feature left alone, also in a design opened again and after a rename | `eval.rs`, `BodyList`; `shared_list.rs`, `Together` | every state and undo step copies every body | the same, `memory_27041_an_opened_a_cancelled_and_an_uncached_design_hold_no_more`, `memory_27041_a_rename_holds_the_body_and_the_sketch_once` |
| S4 | The copies of a design share its features until a command changes one | `features.rs`, `Features` | every copy of a design copies every feature | `copies_of_a_design_share_their_features_until_one_changes_them` |
| S5 | What the states hold is read along the timeline, by what two neighbours do not share | `eval_release.rs`, `apart` | every evaluation looks at every body of every state | `speed_27041_an_early_edit_costs_each_feature_a_few_reads` |
| S6 | What a feature asks of all the bodies lies in rows, brought from state to state | `eval_along.rs` | every feature evaluated reads every body before it | the same |
| S7 | The undo steps are measured along the timeline too | `state_steps.rs`; `eval.rs`, `StepEvaluationLedger` | every command reads every body of every undo step | `speed_27041_undo_and_redo_cost_each_feature_a_few_reads` |
| S8 | A resumed evaluation caches a whole model once per 32 features | `eval.rs`, `RESUMED_CHECKPOINT` | every command caches a copy of the model | `features_added_one_by_one_keep_a_whole_model_once_per_checkpoint` |

The guards (`speed_27041_*`, `memory_27041_*`) count and do not time, so they give one answer on
every machine. Each builds its designs at 16, 32 and 64 parts, of boxes moved, of components, of
parameters and of extruded sketches, and allows a command a few reads for each feature, never one
for each feature and body. A small design hides such a loss: at 800 parts it is the difference
below.

`solidcraft-cli run` of the scripts that `scripts/dev/long-design-cases.py` writes, `profiling`
builds of `main` (684b27326a) and of this change run alternately, medians of three runs, on a Ryzen
9 9950X3D2 (Windows). They were taken on 2026-12-23, with S4 and S7 in an earlier form: a command then
copied only the features it changed, and now the whole list once. Time of the whole script and the
most memory the process held:

| Script | Time, `main` | Time, 2026-12-23 | Memory, `main` | Memory, 2026-12-23 |
|---|---:|---:|---:|---:|
| `boxes_moves_800` | 8.5 s | 3.9 s | 1990 MB | 462 MB |
| `components_800` | 3.0 s | 1.8 s | 786 MB | 235 MB |
| `edits_800` | 22.3 s | 3.5 s | 955 MB | 334 MB |
| `params_800` | 17.7 s | 6.6 s | 683 MB | 332 MB |
| `undo_redo_800` | 12.7 s | 5.9 s | 1599 MB | 422 MB |

When a long design is slow again, or its memory grows:

1. Run the guards: `cargo test -p solidcraft-doc --lib -- 27041
   features_added_one_by_one_keep_a_whole_model_once_per_checkpoint` (one line; the second name is
   the guard of S8). A failure names the measure that was lost, and its marker says what it does.
2. If they pass, the loss is in something they do not count. Write the scripts
   (`python3 scripts/dev/long-design-cases.py target/long-design 400 800 1600`) and run each kind at
   its three sizes (`solidcraft-cli run target/long-design/edits_800.json --quiet --timings`). The
   kind whose time or memory grows four times when the design doubles shows the part that is lost.
3. Bisect on that script between a build that was fast and the slow one, then profile it
   ("Where the time goes", above). Add the count that would have caught it to the guards.

## Boundary Surface through 3D sketch splines: each side proved once a span (2026-12-04, #26358)

A boundary surface through a network of 3D sketch splines took tens of seconds, and the time
grew with the fit points of its four outer curves, not with the surface. A canopy 1.1 m by
1.78 m through 13 × 7 splines took 33.6 s, all but 0.1 s of it in one kernel query,
`curve_face_gap_bound`, run 864 times.

After the surface is built, each side's drawn curve is proved to lie within its edges'
tolerance (#16510, `input_gap` in `crates/kernel-solidcore/src/boundary_network.rs`). The proof took a 3D
sketch curve as the points the surface is fitted to, 24 for each span of a drawn spline, and
ran once for every line between two of them. A proof costs the same for a short line as for a
whole span: 257 nearest-point searches on the surface, the first a global search over its
control net, then the enclosure of the gap over at least 32 pieces. So one span, a single
cubic, cost 24 proofs, and a network's proofs were 24 times the spans of its four sides.

A side is now proved against the 3D sketch path's own curves (`CurveSource::Path`,
`path_pieces`): each span of a drawn spline, each arc, each line, one proof a curve. The
surface is fitted to the same points as before, and the kernel's proof is the same.

`solidcraft-cli run` of a script that draws the splines and builds the surface, `profiling`
builds of `main` (0796c7d6c6) and of this change run alternately, three runs each, on an Apple
M3 Pro (11 cores, load average 6 to 12 from the system's file indexing). Medians and ranges of
the `surface.boundary` command:

| Network | Proofs before | Proofs now | `main` | Now |
|---|---:|---:|---|---|
| Canopy, 5 × 4 splines | 336 | 14 | 8.61 s (8.49–8.87) | 0.72 s (0.70–0.77) |
| Canopy, 7 × 5 | 480 | 20 | 17.60 s (17.18–17.79) | 0.71 s (0.70–0.78) |
| Canopy, 9 × 5 | 576 | 24 | 22.35 s (21.95–23.24) | 0.84 s (0.82–0.88) |
| Canopy, 13 × 7 | 864 | 36 | 33.63 s (33.61–33.76) | 0.98 s (0.96–0.99) |
| 200 mm panel, 4 × 3 splines, 14 spans on its sides | 336 | 14 | 3.54 s (3.44–3.54) | 0.25 s (0.18–0.26) |
| 200 mm panel, 4 × 3 splines, 96 spans on its sides | 2,304 | 96 | 16.31 s (15.98–16.67) | 0.67 s (0.66–0.68) |

The canopy's script is in #26358; every fit point of it is a crossing. The design that showed
the problem (13 × 7 splines, a 201 × 319 control net) went from 84.9 s to 4.8 s for the whole
run, 1,056 proofs to 44 (one run each).
`benchmark_network_of_drawn_splines` (`crates/kernel-solidcore/src/boundary_network.rs`) builds the
canopy both ways in one process, alternating: 9.3 s (9.2–9.6) against 0.67 s (0.66–0.70) for
5 × 4, and 32.6 s (32.5–33.5) against 0.99 s (0.98–1.03) for 13 × 7.

The surface is the same: one face each, the same area to the last digit printed
(2,044,045.095397 mm² for 13 × 7), and a STEP export that matches line for line, the split
of the canopy by a closed 3D spline included. What changes is what the edges' tolerance
states. It was twice the proved distance of those lines from the surface, so it carried each
line's sag from the spline. It is twice the proved distance of the spline itself: 0.110 mm
became 0.015 mm for the 5 × 4 canopy, 0.0125 mm became 0.0021 mm for 13 × 7 (the one
number that differs in the STEP files, their uncertainty), and 0.023 mm became 0.014 mm in
the design that showed the problem.

A split of such a face by a closed 3D spline is not faster (3.5 s for 23 fit points, 13.2 s
for 89 on the 13 × 7 canopy, as on `main`): that is the surface intersection of each span's
strip with the face, #26359.

## A modelled Thread on holes: every wall set to size in one face move, then one cut (2026-12-04)

A modelled Thread feature on several holes took time that grew with the square of its faces. A
120 × 200 × 13 mm plate with 4 mm holes 20 mm apart, threaded M4x0.7, took 68 s for 6 holes and
269 s for 12. Each hole's wall is first set to the thread's size by a face move (`sized_face`,
`kernel::offset_faces`), then its groove is cut. The holes went one at a time, so the face move
of the k-th hole ran on a body that already had k − 1 grooves. The face move copies the whole
body, bounds the trim curves of every face again and checks that the body faces outward. The
grooves' helical faces are most of that work: 12 holes with 6 of them threaded took 70 s, as 6
holes all threaded did (69 s). Threading 5 holes, then a 6th in a second feature, took 49.3 s
and 21.9 s; the 6th hole alone takes 1.5 s.

A Thread feature now cuts internal threads on holes that lie apart as a pattern of tapped holes
does (`cut_apart_taps`): it sets every wall to size first, joins the grooves into one tool, and
cuts them with one boolean and one check. The grooves keep the feature's flank style.

The walls also move to size together (`sized_faces`). A face move works on the whole body, so one
move per wall still cost each wall the body's size: 0.57 s a wall with 6 holes, 0.82 to 0.88 s
with 12, 10.0 s of the feature's 23.9 s. Walls whose moves differ by no more than `AT_SIZE` (1e-6
mm) now share one move. One thread's holes measure radii a few bits apart: grouped by exact
distance, 12 holes made 3 moves and 4 holes 4. A group of external threads (`cut_grouped`) moves
its faces the same way.

Release builds on a 14-core Mac, run with the command-line tool. `main` (41d4326ba3) and one move
per wall (131ee45ca5 with the grouped cut) ran alternately, load average under 8. One face move is
this change on ae46216a22, 6 and 12 holes alternating. The thread code and the face move are the
same on both bases. `main` at ae46216a22 took 71.8 s for 6 holes and 283.1 s for 12 (one run
each, load average up to 16).

| Holes threaded | `main` | One move per wall | One face move |
|---|---|---|---|
| 1 | 1.6 s | 1.5 s | 1.5 s |
| 6 | 68.2 s (67.8 to 69.6, 3 runs) | 10.1 s (10.0 to 10.3, 3 runs) | 9.1 s (9.1 to 9.3, 3 runs) |
| 12 | 269.4 s | 23.3 s | 18.3 s (18.2 to 18.3, 3 runs) |
| 54 | not run | 218.3 s | not run |

The times are the Thread feature's. A whole run of the 6-hole plate took 10.0 to 10.2 s and the
12-hole plate 20.0 s (3 runs each), 1.99 times as long. The one face move took 2.29 s for 6 walls
and 4.55 s for 12, 0.38 s a wall at both. At 6 and 12 holes the plate's volume, area, face count
and edge count match `main`: 311,212.60 and 310,425.20 mm³.

The walls still go one at a time where the grooves can't share a cut: tools that meet, chamfered
ends, a thread run to a hole's bottom, a taper thread, a hole narrowed first, and a build with
validation other than each feature. Each wall there still pays for the grooves before it; that
cost is the kernel's face move.

## Mirror: a body of planes and splines is its record reflected (2026-12-03)

Mirroring a body made a new body in SMLib: the body's SMLib form, `SmBrep::Transform` on a copy
of it, then that copy's export read back as the mirror image. A reflection goes through
`SmBrep::Transform`'s decomposition and mirror steps, and the mirror step makes the trim curves
of every face again (`solidcore-kernel`'s `topology::brep::mirror`). A user's IGES surface body
of about 3,000 spline faces took 30 minutes to mirror (`solid.mirror`, 1,797.7 s through
`solidcraft-cli run`), and moving it took 0.02 s.

A mirror keeps lengths and angles, so a record of planes, splines, lines and conics is reflected
as it is moved: every point and control point is reflected and every parameter, pcurve and
tolerance stays (`solidcraft_kernel::placement::reflected`). What a reflection changes is the
side: each surface's natural normal comes out against the image of its old one, so each shell
uses each face from its other side, and each edge's radial cycle runs the other way round it.
The canonical walk takes a face used from its other side backwards, so the edges and vertices
are numbered again; faces keep their order, and the history maps each edge to its source's. A
body with other surfaces (cylinders, cones, spheres, tori, revolutions, blends, sweeps) or a
mirror that also scales still goes through SMLib.

`benchmark_mirror_large_sheet` (`crates/kernel-solidcore/src/placement_tests.rs`) imports an open sheet of
n × n bilinear spline patches from IGES and mirrors it both ways, alternating, three runs each in
one process (Windows 11, 6 cores, `profiling` build, other builds running), medians and ranges:

| Faces | SMLib's mirror | Record reflected |
|---:|---:|---:|
| 100 | 272 ms (226–956 ms) | 1.5 ms (1.2–1.6 ms) |
| 400 | 1,360 ms (1,260–2,912 ms) | 7.5 ms (7.4–8.1 ms) |
| 900 | 4,348 ms (4,152–4,558 ms) | 17 ms (17–70 ms) |
| 1,600 | 4,196 ms (4,108–5,050 ms) | 57 ms (36–79 ms) |

At 400 faces `SmBrep::Transform` was 2,528 ms of the 2,912 ms profiled; reading its export back
took 185 ms more. A rotation of the same sheets takes 0.3–9 ms. On the same machine the user's
body took 1,709 s through SMLib, 1,707 s of it in `SmBrep::Transform`; its record is reflected in
0.05–0.29 s (two runs), with the same counts, area and box, and the whole `solid.mirror` command
takes 0.73 s.

The image is the one SMLib made: `a_mirrored_sheet_is_its_record_reflected` checks, for a sheet
of patches and a box, the same face, edge and vertex counts, area, volume and box as SMLib's
mirror, every face at the image of its source's points and facing the image of the side it
faced, the history, a valid SMLib check of the record read back, and the source again when
mirrored twice. On the user's body, `inspect.compare` of the body and its mirror image gives the
same counts and area as before, and the same deviations (largest, mean, area past the tolerance)
to 1e-12 mm.


## Prism pairs, body measurements and the evaluation cache budget (2026-10-13)

A design whose features repeat one shape (a hole pattern, a plate cut by many tools, a part built
by one growing body) pays several per-feature costs that a rebuild was paying again and again.

**A body's size is measured once, not once per call.** Every kernel tolerance is a fraction of
the body's bounding-box diagonal, and `Body::size()` walked every vertex of the solid to work it
out. `Body::new` already reads those vertices to orient the body, so it keeps the diagonal it
measured there; a body built by hand, or a mesh body, still measures once.

**The same volume is not measured twice.** A boolean measures both operands' volumes to bound its
result, and the body it returns becomes the next feature's operand, so a timeline of *n* cuts
meshed every intermediate body twice. `Body::volume_at(tol)` keeps the last measurement for the
solid, shared by its clones (they share the solid), and the bounds ask at the same tolerance every
time.

**A prism pair is decided in 2D before either operand is meshed.** The general boolean builds a
refined mesh of both operands before it can decide anything, and that mesh is most of its cost: a
pattern, or a sketch with several profiles, rebuilds the whole target's mesh once per tool. A
plate and a tool through it are prisms along one direction, which `prism::prism_boolean` decides
exactly from their 2D sections - and that route ran *after* the meshes. A cut or an intersection
now asks it first and returns without building them. A pair the route cannot answer takes the old
path unchanged, meshes and all; a union still asks after the sampled shortcut. One answer is sent
back to that shortcut on purpose: when the 2D route returns one of its operands (a tool that
misses its target, or covers it whole), the sampled path returns that very body, so an untouched
body keeps its identity in the timeline (`ops::prism_fast_path_tests`).

**A placement reads its orientation from its matrix.** Placing a body (a pattern instance, an
aligned copy) used to mesh the whole copy to decide which way its faces point and to count the
faces its coarse mesh misses. A rigid placement leaves both as they were; a mirrored one (a
negative determinant) turns the solid inside out. Both are now read from the matrix, so only the
geometry is transformed.

**The evaluation cache is bounded by the bytes it keeps.** It held the last 4096 results, and a
result is as big as the model it holds, so a long editing session kept every superseded state:
nothing dropped the entries nothing referred to any more. It now also holds at most 64 MiB, oldest
first, and always keeps the newest result, so a single evaluation is never thrown away in the same
breath.

Release `solidcraft-cli`, `eval <design> --quiet`, wall time of the whole process and peak RSS
from `/usr/bin/time -v`, alternating the baseline and patched binaries, median of 12 runs each
(8 for the 400-hole plate and the vent plate), no other build or test running (Fedora Linux, AMD
Ryzen 7 5700X, 8 cores / 16 threads, 32 GB):

| Design | Baseline | Patched | Change | Baseline peak RSS | Patched peak RSS |
|---|---:|---:|---:|---:|---:|
| 400 × 400 × 6 mm box, one sketch with 100 circles cut through it | 1.24 s | 0.83 s | -33% | 151 MB | 119 MB |
| The same plate with 400 circles in the sketch | 5.67 s | 4.04 s | -29% | 556 MB | 481 MB |
| Vent plate, a 10 × 8 pattern of one cut | 0.10 s | 0.08 s | -20% | 22 MB | 22 MB |
| 14 × 14 pattern of a filleted box (196 copies) | 6.70 s | 6.52 s | -2.6% | 67 MB | 67 MB |
| 60 sketches, 60 extrudes into one growing body | 8.80 s | 8.88 s | +0.9% | 225 MB | 225 MB |
| `examples/acceptance/sensor_enclosure.json` | 3.81 s | 3.30 s | -13% | 198 MB | 196 MB |

The hole plates are what the prism route is for: one boolean whose tool is a prism with 100 or 400
sections, in a sketch with that many circles, so the tool's mesh alone is what the route saves.
A variant of the patched tree with the route asked in the old order - after the operands' meshes -
timed the 100-hole plate at 1.27 s and 157 MB (range 1.22-1.30 s), the baseline's own numbers
(1.25 s and 156 MB over the same runs, range 1.21-1.33 s). The two plate rows, and the peak they
lose, are the prism route.

The last three designs are the other side: their booleans are not that case. The 196-copy design
and the 60-sketch design are within 2.6% and 0.9% with overlapping ranges. The sensor enclosure's
medians differ by 13%, but its runs land anywhere between 3.0 s and 5.0 s and the two ranges
overlap (3.01-4.97 s against 3.00-4.89 s), so its row is not a result either way and is left as
measured. The body measurements, the placement and the cache budget are not what these rows
measure: they stop work the corpus repeats too rarely to see (a hidden vertex walk, an operand
meshed twice for one number, an orientation mesh per placement, a cache with no byte bound).

No model changed. The evaluation dump of 21 designs (10 to 400 circles in a plate, 16 × 16 to
31 × 31 box grids with and without fillets, 2500-body grids, assemblies of 40 to 500 bodies, 30 and
60 sketches, a 196-instance pattern, the bundled sample and the sensor enclosure) is the same model
before and after - bodies, volumes, areas, centres, bounding boxes, topology counts and warnings -
apart from the per-feature milliseconds. The
kernel's test suite passes, including four new tests for the prism route and its identity rule.

Reproduce after compiling a release build, without other builds running: time
`target/release/solidcraft-cli eval <design>` with `/usr/bin/time -v`, alternating the
baseline and patched binaries, and compare the middle of the runs. The corpus (20 generated designs:
hole plates, box grids, assemblies, many-sketch parts) and the measuring scripts are in
https://github.com/sahenjp/solidcraft-perf under `perf/`.

## Desktop loading and recent thumbnails (2026-10-10)

The Arduino Uno enclosure (19 features, 34 KB) and Raspberry Pi 5 case (24 features,
61 KB) each decode in about 1 ms. A release build spends roughly 12.1 s and 8.2 s,
respectively, evaluating their geometry on this Windows machine. Changing the document
encoding does not eliminate these boolean operations.

Interactive Open, recent-file clicks, drag/drop and STEP/mesh insertion now execute on a
worker, including preparation of the world-space bodies and display meshes. The existing
design stays available until the result is ready; a failed or cancelled job cannot replace
it. Insertion preserves the file, saved state, earlier undo history and view settings.
Timeline copies share their lazy mesh cell, and adopting a prepared session keeps its warm
world-space cache instead of transforming and tessellating its components again on the UI.
A STEP body's missing-face check reuses its orientation tessellation when the tolerances
match and its orientation was not reversed.

Live desktop tests (`ci` profile, with other builds/tests running) opened the Arduino and
Pi case in 15.2 s and 10.5 s. During those jobs, median `ui.inspect` round trips were 20.5 ms
and 8.3 ms; the slowest were 33.7 ms and 28.6 ms. This fixes the window freeze, not the
remaining cost of cold geometry evaluation.

Recent thumbnails are 240 × 150 PNG files in `SolidCraft/thumbnails` under the platform
cache directory (`LOCALAPPDATA` on Windows). Their keys include the source path, file size
and modification time. Open and Save render from the model already in memory. Cached
recents decode the PNG without reading or rebuilding a document, and run before cold
recents and sample thumbnails. Missing or invalid pictures fall back to a background rebuild.
No thumbnail or base64 image is added to the design JSON. A regression test verifies the
source bytes remain unchanged, a cached picture works even without a parseable source
file, and changing the source invalidates the cache.

`solidcraft-cli bench-open` also accepts STEP/IGES. For exchange files its `parse` phase
includes constructing and checking the imported B-rep, not merely decoding STEP syntax.

The live test loaded both cached recent cards in 21 ms and inserted the 2 MB lightweight
Pi STEP (27 bodies) into the case in 279 ms; undo restored the original two bodies. The
full 77 MB board STEP (2689 solid definitions, 45,689 faces) still had not completed after
300 s. Its window continued handling inspection and Cancel, and cancelling preserved the
case. Complex STEP construction remains an outstanding kernel performance problem.

# Sketch solver and drags (2026-10-11)

Unknowns the constraints pin down one after another from the constants (each one's own rows
of full, well-conditioned rank, reading nothing but constants and unknowns pinned before it)
are eliminated exactly: values the constructive seed placed and whose constraints hold there
stay constants while Levenberg–Marquardt solves the rest, and the rank analysis (degrees of
freedom, determined geometry) runs on the remainder only. A component tied to no constant takes
one point as a constant first (its translation). All the held solves of one live drag frame
share a 1M decomposition work budget (about 16 ms; a solve's own, 20M, is about 0.3 s), and a
drag's steps are a quarter of the smallest held size instead of an eighth, except once a seed
ran out of budget: the rest of that drag goes in eighths, as before, and continuation keeps
the branch the seed no longer places.

`cargo run --release -p solidcraft-sketch --example solve_bench`, macOS arm64, load average
45–75 (best of 5):

| Grid (origin corner fixed, rows horizontal, columns vertical, every edge a distance) | Start | Before | After |
|---|---|---:|---:|
| 10 × 10 | at solution | 0.36 ms | 0.21 ms |
| 10 × 10 | ±1 mm | 0.34 ms | 0.21 ms |
| 15 × 15 | at solution | 1.41 ms | 0.41 ms |
| 15 × 15 | ±1 mm | 1.39 ms | 0.40 ms |
| 20 × 20 | at solution | 4.06 ms | 0.72 ms |
| 20 × 20 | ±1 mm | 4.44 ms | 0.73 ms |

The seed constructs every grid point, so LM gets no variable (a test counts them). Before, the
time was the dense rank analysis of the whole grid. A 100-rectangle strip with nothing fixed,
solved whole from a moved corner, still costs 20–27 ms: nothing is constructed there and LM
iterates on every point with dense normal equations (a sparse solve would be the next step).

Drag frames, `sketch.drag` + `world_state()` per frame (60 frames of 0.5 mm, best of 5; the
"before" column is one run of the same bench on the previous code):

| Sketch | Points | Scripted ms/frame before → after | Live ms/frame before → after | `drag_end` ms before → after |
|---|---:|---:|---:|---:|
| 100 rectangles | 401 | 2.77 → 2.37 | 1.13 → 1.02 | 1.44 → 1.37 |
| 100 rectangles, rolled back under an extrude | 401 | 2.49 → 2.33 | 1.13 → 0.97 | 1.42 → 1.28 |
| 100-rectangle connected strip | 401 | 100.9 → 2.32 | 1.32 → 1.20 | 53.6 → 1.41 |
| 100-rectangle strip, rolled back under an extrude | 401 | 203.8 → 2.23 | 1.31 → 1.18 | 54.0 → 1.42 |
| rigid truss of 40 triangles, pinned at one end, dragged at the other | 42 | — → 6.8 | — → 6.3 | — → 0.59 |

The strip floats (nothing fixed), so its full solves (scripted frames, `drag_end`) ran the
dense rank analysis on 800 variables; with one corner taken as a constant all of it is
eliminated. A live frame's held solve was already cheap: the seed places the strip and LM
returns at once. Of a live strip frame, the seed reads the constraints in about 0.15 ms, so a
per-gesture cache of that reading is not worth its invalidation (its signs depend on the
reference positions, which change every step).

## Portable thumbnail save cost (#303)

Portable thumbnail generation requires explicit `cache: true`. Ordinary saves and
browser downloads default to `cache: false`, so they incur none of the thumbnail
work or added bytes measured below.

Measured 2026-10-13 on the same Windows machine and `ci` profile as above, but
with **SolidCraft 0.7.0** on both sides: `d3d215b` before the thumbnail change and
thumbnail revision `e180cdc` after it. These measurements precede the integration
of upstream `9f88537`; later geometry changes are not included in these timings.
A preserved executable of the baseline
and the new executable ran the existing `benchmark_native_cache_save` on the same
STEP and sensor documents. Three paired batches alternated before/after order;
each batch performed nine alternating atomic saves per encoding. The values below
are medians of the three batch medians, not a percentile of all individual saves.
No compilation, test suite or desktop model was running during these measurements.

| 512-cube STEP encoding | Before PNG (ms) | After PNG (ms) | Container bytes before → after |
|---|---:|---:|---:|
| Plain JSON | 10.334 | 9.676 | 1,998,826 → 1,998,826 |
| Container, `cache: false` | 8.850 | 9.013 | 1,950,084 → 1,950,084 |
| Native cache, fast | 45.323 | 53.473 | 4,694,035 → 4,720,385 |
| Native cache, compact | 42.739 | 48.643 | 837,067 → 863,417 |

The PNG itself is 25,916 bytes; its key and ZIP records bring the increase to
26,350 bytes. Fast-cache batch medians ranged from 41.585–47.779 ms before and
53.212–56.556 ms after. Compact ranged from 36.672–43.040 ms before and
47.688–51.724 ms after. The approximately 8 ms fast-save increase is a measured
cost on this example, not a general latency bound. JSON bytes and document/source
blob bytes were compared across both implementations and remained identical.

The sensor enclosure deliberately receives **no portable PNG**: its projected
triangle boxes total 4,293,457 supersampled pixels, above the four-million work
budget. The native fast container remains 379,099 bytes. Its save batch medians
are 14.714 ms before (12.187–14.956) and 13.728 ms after (13.439–14.648); these
vary within the observed run ranges and do not establish a speedup. Home retains
its existing thumbnail-generation fallback for this case. A small triangle count
alone does not guarantee eligibility, because large overlapping faces cost more.

Actual desktop check: copy the STEP container to a new public temporary path,
start SolidCraft 0.7.0 with that path in Recent and an empty local thumbnail cache,
and show Home without opening the design. The portable picture was ready in one
observed 47.6 ms check; no local PNG was created and the active document remained
empty. The screenshot shows the transferred file's picture while built-in sample
pictures are still loading. This is one functional visual check, not a first-frame
benchmark. The separate counting-reader regression proves source-blob deferral.

## Extrude drag preview delivery

On macOS with Metal, editing a 15 mm radius cylinder's 10 mm extrusion and dragging its
arrow upward by 150 screen points (120 input steps, Ctrl held) exposed preview starvation.
A completed worker result was discarded whenever the pointer had already changed the
requested distance. The arrow also drew the previous frame's distance.

Main's tool-only preview already delivers intermediate Join/Cut/Intersect geometry. New Body
extrusions (including feature edits) and Offset Face use full-result previews and still discard
completed distances during a moving drag. Those paths now accept successful intermediate
distances from the same setup. Selections, operation, extent mode, feature identity, revision
and colours remain part of the setup identity. Errors still apply only to the exact requested
inputs, and the final distance is computed normally. Tool previews and background Apply retain
their existing paths. The arrow and value-box anchor use the current frame's pointer value.

Release-build control-channel checks against upstream `4dc63810` with the arrow fix alone,
then with the distance fallback, used the same 150-point, 120-step drags. The cylinder used
the setup above; planar-face Press Pull (Join) and Offset Face used a 30 × 30 × 10 mm box.
The samples captured 25–27 distinct requested distances per drag:

| Preview updates before reaching the final distance | Main + arrow fix | With distance fallback |
|---|---:|---:|
| Edited New Body extrusion | 0 | 24 |
| Planar-face Press Pull (Join) | 22 | 24 |
| Offset Face | 0 | 23 |

Join already streams on main; the small count difference reflects sampling, not a change to
that path. Applying the fixed New Body extrusion produced the requested 19.585 mm height;
applying the 11.672 mm face offset produced a 21.672 mm tall box.

These are sampled preview deliveries (`ui.inspect.preview.ms` changes), not every rendered
frame or a geometry-kernel speed benchmark. With main's preview code unchanged, the New Body,
edited New Body and Offset Face drag regressions fail while Join passes. With the fallback,
all six distance-preview regressions pass, covering intermediate geometry, exact final
convergence, unchanged document/undo, obsolete errors and setup changes. A separate regression
checks the arrow's position on each held input frame.

## Move drag preview: built once, moved on the GPU (2026-11-13)

The Move preview draws the moved bodies from their own triangles, without evaluating the design.
It still built a new scene at every change of the move: every triangle of the moved bodies
transformed on the window thread, every triangle again as the ghost of where the bodies were,
and the viewport uploaded the whole scene. Now the bodies are built once where they stand and
the renderer draws them moved by one rigid motion, as it draws a component dragged with its
triad (`MovingLayer`); the ghost is built once too and stays in the preview's own scene. A step
of the drag builds and uploads nothing. Where the view draws no layer (no GPU, a section, an
analysis or isocurves shown, a component moved and not captured), the bodies move differently
from each other, or they stand more than 65.536 m from the origin along an axis (a layer keeps
the `f32` rounding of where its bodies stand), they are built where they land as before. A
frame that draws no layer (Ctrl held to pick through the preview, also when it is pressed
before or let go after a free drag) makes the renderer let the scene go, so the scenes are
built once more afterwards. A motion that turns the bodies still moves each of their drawn
points once a step, to find the preview's extent; the ring's times below include it.

Measured on a Move of 103 bodies (imported STEP parts, about 1.7 million triangles in the
design), Ryzen 5 7600X, NVIDIA GeForce RTX 5070, Windows, release build: the triad dragged
through the control channel (`ui.drag`), frame times taken as the gaps between frames.

| Dragging the triad | `main` (`af8a0f755`) | this PR |
|---|---|---|
| An arrow, the distance changing at every frame: frame time (two drags of 40 steps, median of each) | 98 and 99 ms (10 fps) | 9 and 27 ms (38 to 111 fps) |
| The same drags: worst frame | 117 and 119 ms | 33 ms |
| The same drags: window thread per frame, median | 32 ms | 5 and 19 ms |
| A ring, 40 steps: frame time, median and 90th percentile | 26 and 80 ms | 11 and 31 ms |
| An arrow moved slowly (1 px a frame), 120 steps: frame time, median and 90th percentile | 8 and 78 ms | 9 and 30 ms |

During a Move dialog triad drag drawn as a preview `MovingLayer`, pointer picking and hover
re-evaluation are now suppressed by `viewport_drag_layer::holds_pointer` unless the user enables
`move_drag_highlights`, eliminating per-frame raycasts and highlight rebuilds whenever the
pointer crosses faces behind the dragged triad. When the highlight does rebuild with Move bodies
picked, `build_highlight` uses O(1) `HashSet` lookups for replaced/live/deduplicated bodies and
passes the rigid carry transform directly to `moved_body_outline` without cloning meshes.
`a_move_drawn_as_a_layer_looks_as_it_did_built_where_it_lands` renders the preview both ways.

## Placement-only model reuse

`Model::evaluate_shared(&Arc<Document>)` retains the document that produced a model and a weak
reference to that exact model state. A subsequent shared document can keep the model without
entering `Model::evaluate` when its geometry inputs are unchanged and all its features have
explicitly supported local inputs. Session opening and refresh use this entry point; drive,
reach, occurrence movement, scratch sessions and Undo/Redo share its decision. Joint solving,
motion traces, view revision and world placement still follow the normal refresh path.

Eligibility is computed during ordinary evaluation with its existing feature-owner index and
per-feature before/after model states. The supported set covers component-local parametric
features whose inputs and targets stay strictly inside their own component: boxes, cylinders
(without reference edges), spheres, tori and cones (new-body and component-local join/cut/intersect),
embedded STEP/mesh imports, sketches on explicit local planes without links or 3D wires,
extrudes (without To/From Object or picked placements), revolves (without To Object or external
axes), sweeps and lofts over own sketches/bodies, pipes (along an own sketch or an own body's edges),
coils (numeric or own-sketch axis; own section sketch), construction planes on local planes, fillets, chamfers, shells, drafts (on local
neutral planes), holes (without To Object or reference edges), threads (faces, target bodies and
the bodies they mark or cut all their own; Up To a local plane), patterns and mirrors (without
component patterns, picked placements, external axes or foreign sources), moves (without model
rotation axes), scales (fixed origin or centre), splits (local plane, own sketch or own tool
bodies), combines of own bodies, local sheet-metal features (`SheetBase`, `SheetContour`,
`SheetFlange`, `SheetHem`, `SheetPerforate`, `SheetFold`, `SheetPath`, `SheetTab`, `SheetBead`,
`SheetUnfold`; excluding world-placement conversions), and local frame features (`FrameMember`
without cross-component pairs, `FrameMemberTurn`, `FrameTrim` on own members/local planes,
`FrameCope` on own bodies). Any cross-component reference, external plane/face/axis, foreign
boolean target, `CapturePosition`, unclassified feature, failed/skipped/stale result, primed
evaluation, singular occurrence transform or `no_cache` conservatively retains ordinary evaluation.
The borrowed-document `evaluate` invalidates the retained proof. A saved model establishes a
shared-input proof on its first ordinary refresh; this does not change saved model formats.
Renaming results and adopting solved sketches also invalidate it: result labels and
fingerprints can change while the geometry state stays identical.

`placement_local_feature` matches every feature kind by name, with no catch-all: a new kind does not
compile until it is given a rule or listed as not classified. Kinds not classified yet are listed
together, so adding one means checking all of its inputs and moving it to its own arm with a test.

Every non-placement document field and every feature field is compared explicitly. Immutable
import arrays/text are accepted by retained Arc identity; replacing an allocation conservatively
evaluates again, including an equal-content replacement. New fields of the document, feature,
mesh or supported feature variants require a decision in this comparison/eligibility policy.
There is still a linear comparison of lightweight feature definitions and result freshness on a
new document Arc. This is not a constant-time geometry revision system; the avoided work is the
evaluator, parameter/context preparation, fingerprints and imported-payload traversal.

Regression tests in the existing placement-cache and evaluation-cost suites check zero timeline
evaluations, real world-space vertices/normals/topology against fresh evaluation, actual joint
poses, retained snapshots, scratch and Undo/Redo. Direct geometry/parameter changes, mesh payload
and metadata replacements, foreign model results, live sketches and unknown features invalidate
or retain the fallback. The cross-component cut control is a 10 x 10 x 4 mm plate and a 2 x 2 x
6 mm tool: after a 5 mm slider move it still evaluates to 392 mm3, undo to 384 mm3, redo to 392 mm3.

### Release measurements (2026-10-25)

Windows x64, Intel Core i9-14900K, Rust 1.99.0, release profile (opt-level 3, thin LTO, 16 codegen
units). Baseline is main `ac53fc1e6fab85a50bdc410178cc75133183393f`; the changed build adds only
this placement-reuse implementation. Each new process warms canonical meshes and eight operations,
then runs 64 alternating +10/-10 degree drives/reaches. Three pairs alternate which build runs
first. Numbers below are medians of the three per-run command/total medians, in milliseconds.
Total includes the command, world placement and canonical display/reference mesh preparation;
it excludes UI scene packing, GPU/presentation and input-to-photon latency.

To separate additional benefit from #5480, a second comparison includes that same PR's
`4720ac3c3f296bfc1d957c0363c656bce8d845cd` implementation in both builds, preserving main's
feature-JSON and body-measurement caches when integrating it locally:

| Case, with #5480 in both builds | Command before | Command after | Total before | Total after |
| --- | ---: | ---: | ---: | ---: |
| One moving component, 256 box bodies | 0.8599 | 0.5457 | 2.7114 | 2.3632 |
| SO-101 drive | 0.3829 | 0.1363 | 1.4217 | 1.1349 |
| SO-101 reach (the drag command) | 0.4024 | 0.1401 | 1.4474 | 1.1314 |
| Cross-component cut, fallback control | 0.0335 | 0.0339 | 0.0842 | 0.0866 |

That is 36.5% less command time / 12.8% less total for 256 bodies, and 65.2% / 21.8% for SO-101
reach in this integration. The fallback control has no intended speedup; its small absolute
variation is retained in the table. Against main alone, 256 bodies measure 0.8666 -> 0.5524 ms
command and 2.7039 -> 2.3913 ms total. SO-101 reach measures 2.8656 -> 0.1443 ms command and
4.0597 -> 1.1411 ms total; that larger difference overlaps #5480 and is not additive to it.

Every pair agrees on all 64 command responses and occurrence matrices, the final world-space
position/normal/topology hash, body/triangle counts and Undo/Redo. SO-101 retains its public
13 bodies / 398,884 triangles; its input SHA-256 is
`a335456ea4fba3729d41f901374575c785a14d2c4e6bf3bb7081d64062f3f7cb`.

A separate counting build uses #6465's recorder from `969c15c2`, with only the model-evaluation
and feature-fingerprint hooks wired. It records 1 evaluation / 256 fingerprints -> 0 / 0 for
256 boxes, and 1 / 1 -> 0 / 0 for SO-101 drive and reach. The cut control stays at 1 / 3.
The captures are complete for those two instrumented units; no claim is made about the other
recorder units. The control explicitly disables reuse while retaining the ordinary feature
cache. These counting-only hooks/switch are absent from the published source and timing builds.

[Reproduction code, exact source/executable hashes and per-operation release samples](https://gist.github.com/takuto-NA/cf4c0c9a40f50d44e1b6cda96bba18bd)
cover both baseline contexts and the independent counting probe.

## Occurrence placements: one children-by-parent index (2026-11-05)

`Document::placements` walks the assembly tree from the root and, for each component it visits,
scanned every occurrence for that component's children: placements times occurrences. It runs
for every world placement (`body_frames`), the Browser, the viewport, edit in place, motion and
export. `OccurrenceTree` (`crates/doc/src/occurrence_tree.rs`) builds the children of each
component once, in one pass and in document order, and the walk reads them from it. The walk's
order, its depth and count caps and where it stops are unchanged; a test compares it with the
scanning walk on 13 shapes and on hostile generated documents. `inside_component` uses the same
index.

`benchmark_placements_walk` (ignored; `cargo test --release -p solidcraft-doc --lib
benchmark_placements_walk -- --ignored --nocapture`) times both walks on a generated board-like
assembly: `top` modules, each holding `parts` parts of 9 pins. It runs each order in turn (the
scanning walk first in each round, then the tree first), so neither walk always runs on a cache
the other warmed. Windows x64, AMD Ryzen 7 7800X3D, Rust 1.99.1, release profile; median of 9
rounds per order, in milliseconds, the tree's time including building it:

| Occurrences | Placements | First | Scanning | Tree |
| ---: | ---: | --- | ---: | ---: |
| 1,010 | 10,011 | scanning | 6.118 | 1.645 |
| 1,010 | 10,011 | tree | 6.022 | 1.643 |
| 2,539 | 97,540 | scanning | 121.283 | 15.711 |
| 2,539 | 97,540 | tree | 120.094 | 15.456 |

The order moves either walk by about 1%.

Both walks return the same placements in the same order (the benchmark asserts it).

## A camera move patches the model scene's changed blocks (2026-11-22)

The model scene was built again after every camera move. `scene_key` hashed the display
refinement's generation (`display_lod::Lod::generation`), and the planner bumps it whenever the
set of drawn steps changes — its bodies' edge simplification steps, one per body, chosen from how
many pixels per millimetre the view gives it. On an assembly, a camera move of any size flips
some body's step, so the key changed and `publish_model_scene` built the scene again: every shown
body's draw, its palette slots and its block, to throw away every block the block cache (#1148)
kept. On grid100 (56,100 bodies, 276 M triangles, 3,600 blocks) the app's own frame log put
168–180 ms of each camera move's 383 ms in "model scene"; the GPU frame is 9 ms.

The published scene now keeps the draws of each of its blocks, and a change of the refinement's
generation alone patches it: the bodies whose edge step changed have the blocks they are in
rebuilt from those draws, keyed as a build keys them, and republished with a new patch number
(as `publish_levels` already republishes levels) so the renderer uploads only the changed blocks.
Nothing else in the key may have changed; a body drawn at another step draws other triangles and
so a new block, which still builds the scene, as any other change does.

`scene_rebuild_cost` (in `crates/ui-egui/src/viewport.rs`, ignored: a manual measurement on
`SOLIDCRAFT_SCALE_DESIGN`) times the build and the patch on the same design, `ci` profile,
Apple M2 Max, a load average of 5–18 from other work on the machine (the whole rebuild is the
number that matters; the patch is two orders below it):

| grid100 | ms |
|---|---:|
| whole scene, cold (first build after the open) | 2,784 |
| whole scene, warm (what a camera move did) | 136 |
| patch, one body's edge step changed, one block rebuilt | 1.1 |
| patch, all 56,099 bodies' steps changed, every block rebuilt | 658 |

The still picture is unchanged: the ORBIT harness on grid100 (40 frames orbiting 56,100 bodies)
printed `painted=bf55f6f89fd7978a` both before and after, over the same 276,227,800 triangles.

The harness never shows the rebuild itself (`scene_builds=0` either way): its pointer orbit does
not let the camera rest for `REFINE_STILL_MS`, so the refinement, and with it the rebuild, only
happens in the app when a person's camera move ends.

# Drawings

## A sheet's views: bodies prepared and meshed once between them (2026-12-03, #25781)

A design of 104 bodies with spline (NURBS) skins, on a sheet with the four standard views at 1:5,
took about 12 s to draw in the Drawing workspace, and each change of the base view's scale took
about 9 s to draw again (the view and the two projected from it). A CPU sample of the view threads
put nearly all of a view's time in `hlr::prepare`, which prepares a body for exact hidden lines:
it trims every face, inverting the face's surface at each boundary sample, and that iterates on a
spline surface. Two things were done once per view that do not depend on the view:

1. **Each view prepared every body again.** The window draws a view per job, and each job started
   with nothing prepared, so four views prepared each body four times; a sheet built in one go
   (`drawing.export`, `drawing.scene`) already shared them. A job now lends what it prepared to the
   next through the scene cache, for as long as a view of that model state waits. Once no view
   waits, nothing is kept.
2. **Each view meshed every body again.** Bodies drawn from the mesh are meshed at the view's
   chord (0.05 mm of model at 1:5: 611,560 triangles here), then welded and indexed for the
   hidden-line tests. None of that depends on the direction of view. Views that ask for the same
   bodies at the same chord now share the meshes and their index, lent with the prepared bodies;
   this serves a sheet built in one go too.

Opening the sheet in the app, alternating builds of main and of the change, each run on a fresh
sheet (Apple M2 Max, `profiling` builds, display on, load average 13 to 21 from other work,
medians with the range):

| | Before | After | |
|---|---:|---:|---:|
| four standard views drawn (4 runs each) | 11.6 s (11.5 to 12.9) | 4.2 s (3.8 to 5.0) | 2.8× |
| base view's scale changed, three views redrawn (6 runs each) | 8.9 s (8.2 to 10.6) | 4.0 s (3.6 to 4.6) | 2.2× |

This table first gave 95 s and 31 s, and 58 s and 26 s. Those were taken with the display off,
when macOS ran the app on its efficiency cores only: every time was 7 to 10 times longer, the
ratios about the same. Take timings with the display on (`taskpolicy -b -p <pid>` shows the
slowdown on demand).

What was left was the first view, which still prepared every body (about 2.8 s of the 4.2 s).
Nearly all of that trimmed the faces of bodies that have a freeform face and are then drawn from
their mesh; telling such a body before it is trimmed was a change of its own (#22974, merged).

Nothing changed in what is drawn: the sheet exported as SVG from both builds has the same paths
(compared with the object ids, which each run draws anew, left out).

Painting was measured too and left alone: with the views drawn, a frame of the sheet page took
about 3 ms at any zoom.

## A view drawn again: nothing prepared or projected twice for one model (2026-12-03, #25781)

On the same design, changing the base view's scale still took 3.5 s after the change above: the
view and the two projected from it were drawn from nothing. Two things were thrown away that a view
drawn again can use:

1. **The prepared bodies went once the sheet was drawn.** They now stay with the drawing, without
   the meshes, and without the bodies themselves once they hold more than 256 MiB as
   `hlr::Prepared::heap_bytes` estimates it (what `hlr` can't draw stays known either way). The
   cap was first 200,000 faces, which let a 2,244-body assembly keep about 7.5 GB: a face's trim
   is sampled whatever the face's size, so the faces alone don't say what a body holds.
2. **`hlr` drew each scene again.** A scene's hidden lines do not depend on the view's scale or on
   what the view shows of them (hidden lines, tangent edges' style), only on its bodies, where they
   stand, and the direction of sight. What `hlr` drew is kept by those (up to 400,000 lines over
   all scenes), and a view asking for a scene again takes it.

Neither helped until a third thing was fixed: on an assembly, any change to the design gives the
model a new state, a scale change too, and everything kept was kept for the old one. What is kept
is now carried to the new state body by body: a body the new state holds unchanged (the same
display cell under the same name) stays prepared, and a scene stays when every body in it does.
So a model change prepares only the bodies it changed.

Changing the base view's scale between 1:4 and 1:5, three views redrawn each time, builds run in
turn (Apple M2 Max, `profiling` builds, display on, load average 17 to 45, 6 runs each):

| | main | views share (above) | this change |
|---|---:|---:|---:|
| scale changed, three views redrawn | 8.9 s (8.2 to 10.6) | 3.5 s (3.5 to 3.6) | 0.68 s (0.65 to 0.83) |

A fresh sheet takes what it took (3.7 s in these runs for both). What a scale change still does is
mesh the bodies drawn from their mesh at the new chord and project them.

The sheets exported as SVG at 1:4, 1:2 and 1:5 after the changes have the same paths from both
builds.

## A command that reads a drawn sheet draws nothing again (2026-12-03, #25781)

`drawing.export`, `drawing.print`, `drawing.scene` and `drawing.scene.hit` read a sheet by building
it: every view was drawn again, although the window had just drawn the same views from the same
model and kept them. On the design above, each export of the sheet the window showed took 5 s. The
build now takes a view from the provider cache when the cache holds it as it draws now (the same
model state, or one that shows the same, and the same view settings), and draws only the others.
A view's job draws as the build does, so the lines are the same.

The sheet with four views, drawn in the window, then read by command (Apple M2 Max, `profiling`
builds, 2 rounds of each build in turn):

| | Before | After |
|---|---:|---:|
| `drawing.export` to SVG (6 runs) | 5.0 s (5.0 to 5.4) | 0.05 s (0.03 to 0.06) |
| `drawing.export` to PDF (2 runs) | 5.0 s | 0.05 s |
| `drawing.scene` (2 runs) | 5.0 s (4.9 to 5.1) | 0.05 s |

The SVG has the same paths from both builds (object ids left out, as each run makes new ones). A
sheet no window has drawn is built as before.

## The drawing changes together, on main (2026-12-03)

The three changes above and #22974 (a body with a freeform face is told before it is trimmed)
measured together, main before the first of them (1a7ba4b495) against main with all four
(5122c0de0b), on the same design of 104 bodies and the same sheet (Apple M2 Max, `profiling`
builds, display on, load average 8 to 23, medians with the range):

| | Before | After | |
|---|---:|---:|---:|
| four standard views drawn (4 runs each) | 11.0 s (10.9 to 11.8) | 1.86 s (1.83 to 1.98) | 5.9× |
| base view's scale changed, three views redrawn (6 runs each) | 8.8 s (8.5 to 9.9) | 0.68 s (0.64 to 0.78) | 13× |
| `drawing.export` of the sheet on screen, to SVG | about 6 s | 0.05 s | |

The export's "before" was taken in a round with a load average over 65, and is high for that; the
5 s of the section above is the calmer figure. The sheet exported as SVG has the same paths from
both builds.

## An assembly's views drawn from its meshes: no hidden pieces nobody draws (2026-12-04)

Every view of an assembly of 2,244 bodies (194 distinct meshes) was refused with "the lines take
more work than the limit allows", after 7 to 12 s. Its bodies are drawn from their meshes, and the
mesh projection (`crates/engine/src/mesh_lines/scene.rs`) hit two of its limits:

- It made every hidden piece of every line, and a view with hidden lines off drops them only
  afterwards. Of the 2.0 to 2.1 million pieces a view of the assembly makes, 2.0 to 2.1 million are
  hidden and 5,700 to 32,000 visible, against a limit of 1 million pieces.
- Its occlusion work has a fixed limit of 200 million steps, whatever the scene's size. The
  assembly's views need 223 to 378 million, about 100 to 180 for each of their 2.0 to 2.1 million
  segments. With both limits lifted, the occlusion of a view takes 1.5 to 2.3 s.

Now a view that draws no hidden lines makes no hidden pieces, and the work limit grows by 400
for each segment (up to the 4 million segments allowed). The three views of the assembly are drawn:

| View | Segments | Occlusion | Snapshot, all told |
|---|---:|---:|---:|
| front | 2,071,224 | 1.7 s | 11.4 s |
| top | 2,032,004 | 2.0 s | 7.3 s |
| iso | 2,138,838 | 2.9 s | 8.3 s |

Most of the rest is meshing the bodies, 4.5 to 5.2 s, once for the views that follow. On the design
of 104 bodies above, its four standard views take as long as before (3 runs each, alternating:
2.21 to 2.50 s on main 3c0f5c97f2, 2.01 to 2.33 s with the change), and the sheet it exports as SVG
draws the same lines: each straight line of it covers the same length in both, to 0.001 mm. A line
two bodies' edges both lie on can be drawn by the other body's edge, in more pieces, because where
lines lie on each other the mesh projection gave a stretch to the body with the nearest piece,
hidden ones included. For the same reason a view without hidden lines reports fewer
`covered_pieces`: a hidden piece under a visible one no longer counts.

Apple M2 Max, `profiling` builds, display on.

## A design change meshes and indexes only the bodies it changed (2026-12-04)

On the Drawing sheet, a change to the design redrew the sheet's four views in about as long as
drawing them the first time: 1.6 s against 1.7 s on a design of 104 bodies, whether the change
touched two bodies or twenty. The first view after the change did most of it: it meshed every
shown body again for the mesh projection, and welded each mesh and built its triangle tree again,
though the change left all but a few bodies as they were. The sheet let go of the meshes after
every redraw and on every change to the design.

Now the sheet keeps each body's mesh, found again only for the very same body (the same record,
split lines and mesh, showing the same placement) at the same tolerance, and what it made of each
mesh for finding lines, found again for a mesh with the same contents at the same merge tolerance.
Each is kept within 256 MiB.

Changing a parameter and back, on the design of 104 bodies with spline skins, its four standard
views on a sheet (3 rounds of 4 changes each, the builds alternating; main 340cd0f562; Apple M2
Max, `profiling` builds, display on):

| | Main | With the change |
|---|---:|---:|
| the sheet redrawn after a change | 1.57 to 1.68 s | 1.36 to 1.48 s |
| of which the first view prepares | 555 to 635 ms | 375 to 424 ms |
| heap held once drawn | 405 MB | 525 MB |

The sheets the two builds export are the same. What is left of a change's redraw is the exact
bodies prepared again (their estimate is 667 MB, over the 256 MiB the sheet keeps) and each view's
hidden lines found again, as every view holds a body that changed.

On an assembly of 2,244 bodies, its front, top and iso views take 9.6, 6.8 and 7.2 s with the
change against 11.8, 8.5 and 7.5 s on main (one run each), and the heap held after them is the
same (5.70 and 5.75 GB).

## A sheet keeps at most 512 MiB between drawings (2026-12-05)

A drawing sheet keeps what it made between drawings: prepared bodies, the bodies' meshes, the
index over the meshes and the scenes `hlr` drew. It keeps one store of these for the design's views
and one for each section view. Each kind in each store had its own cap, so a sheet with sections
held several caps' worth at once. On the design of 104 bodies above, with its four standard views,
two full sections and a detail view, the stores held about 806 MB once drawn:

| Store | Prepared bodies | Meshes | Index | Scenes |
|---|---:|---:|---:|---:|
| the design's | 80 MB | 151 MB | 203 MB | 3 MB |
| one section's | 37 MB | 30 MB | 117 MB | 0 MB |
| the other's | 52 MB | 27 MB | 105 MB | 1 MB |

Now, once no view waits, the sheet lets go of what it keeps beyond 512 MiB in all
(`SHEET_KEPT_BYTES`). It goes by kind, the quickest to make again for its bytes first: the index,
then the meshes, the prepared bodies and the scenes. Within each kind, the section drawn longest ago
goes first and the design's own store last.

On that sheet (3 rounds, the builds alternating; main 4222519f4c; Apple M2 Max, `profiling` builds,
display on):

| | Main | With the change |
|---|---:|---:|
| heap held once drawn (`heap -s`) | 1,374 to 1,376 MB | 1,060 to 1,061 MB |
| four views drawn | 1.55 to 1.65 s | 1.56 to 1.60 s |
| a parameter changed, four views | 2.59 to 2.70 s | 2.63 to 3.07 s |
| a parameter changed, seven views | 6.06 to 6.49 s | 6.11 to 6.86 s |

A change with seven views costs up to about 0.4 s more, as part of the index is made again. The
sheets the two builds export are the same.

## A public assembly for drawing work (2026-12-06)

The drawing work above was measured on private designs, which a pull request can't show.
`examples/perf/large-assembly.json` builds a public stand-in: a 60 × 40 × 6 mm plate with a 6 × 4
grid of 3 mm holes and a lofted spline bump (so its body is drawn from its mesh), made a component
and placed 22 × 22 × 4 times, 1,936 bodies in all:

```sh
solidcraft-cli run examples/perf/large-assembly.json --save large-assembly.sc
```

It takes about 30 s and saves a 250 KB design. Its front, top and iso drawing views were refused
before #26423 ("the lines take more work than the limit allows", after 2 to 4 s each). On main
5806b40e63 they are drawn from the meshes in 3.3, 3.8 and 6.6 s (Apple M2 Max, `profiling`
build). Change the counts in its two patterns to make it smaller or larger.

## A sheet's lines tessellated once for where it is on screen (2026-12-06, #25781)

The drawing page painted every line of the sheet again each frame. Each line was stroked into egui
shapes, which egui then tessellated into triangles, even when only the pointer had moved. On the
public assembly's sheet of standard views, a 12 s profile of the window thread spent 844 of its
1,738 samples in `Marks::paint_some` and 1,345 in egui's `tessellate_shapes`, and 4 in the sheet's
own work.

Now a sheet whose marks hold no pictures keeps the meshes its lines were tessellated into, with
what they were made for: the sheet's place and scale on screen, the part of it showing, the ink,
the pixels per point and the clip. A frame with the same key paints the kept meshes. Panning,
zooming, a new scene or another ink tessellates once again. A sheet with pictures is painted as
before, as its pictures sit among its lines.

On the public assembly's sheet (`examples/perf/large-assembly.json`, four standard views) and a
private design's sheet of 30 views (2 rounds, the builds alternating; main 54cd5f1c3f; Apple M2
Max, `profiling` builds, display on; a busy machine, load average 119 to 153). Frame times are
`frame_ms` from `ui.inspect`; a move is `ui.move` then `ui.inspect`, 60 of them over the sheet:

| | Main | With the change |
|---|---:|---:|
| public assembly: a frame, pointer over the sheet | 13 to 15 ms | 1.8 to 2.7 ms |
| public assembly: a frame that lights a line | 24 to 27 ms | 9.3 to 9.8 ms |
| public assembly: a move, median (p90) | 68 ms (115 to 120 ms) | 34 ms (70 to 73 ms) |
| 30 views: a frame | 10 to 11 ms | 4.4 to 6.4 ms |
| 30 views: a move, median | 40 to 47 ms | 33 ms |

Screenshots of the drawn sheet from both builds are the same pixel for pixel.

## What a filter or a hidden part leaves alone, counted (2026-12-30, #36651)

`ui.inspect` gives `view_work`: how many scenes, bodies, shared parts and annotations the view made,
and how many it kept. They count work, not time, so a test can compare them on any machine.

The workload of `filtering_callouts_and_hiding_one_copy_leave_the_rest_of_a_large_file_as_it_was` and
`a_warm_view_makes_little_and_keeps_only_what_it_shows` (`viewport_navigation_cache_tests.rs`) is 1,000
copies of a bolt, 64 plates and 2,000 feature control frames on 100 annotation planes. Each runs
twice: as the desktop draws, and as a browser without compute shaders does. No step meshes a body or
evaluates a feature. "Before" is what the code did; it had no counters.

| | Before | Now |
|---|---|---|
| first view | | 1,064 bodies, 2 shared parts and 2,000 annotations made |
| filter the frames | the scene put together again | nothing made |
| hide one of the 100 planes, undo it | the design evaluated again, 2,000 annotations worked out, the scene put together | 2,000 annotations kept, the scene kept |
| edit one frame | the same | the 20 of its plane worked out, 1,980 kept, the scene kept |
| hide one of the 1,000 bolts | the scene put together from kept blocks | the same: the bolt's block written again (64 bodies at most), over 990 bodies and both shared parts kept |
| hide and show 20 bolts, one by one | | at most a tenth of the bodies made that are kept, no shared part made, no more held than after the first view |

What changed:
- An edit of only notes and annotations is known as one (`Document::differs_only_in_callouts`): the
  model and the placed world stay, and the view moves its scene to the edited design
  (`follow_callout_edit`).
- Annotations are kept by plane (`PlaneWork`). One is worked out again when it, its standard or the
  model changed.
- The annotation filter is no part of the scene's key: annotations are drawn over the scene.
- The pictures of render shots are kept while something is picked or annotations are filtered.

# Motion studies

## Motion Interference: close pairs measured on several cores (2027-01-02, #287)

`motion.interference` measured one pair of bodies at a time. Nearly all of its time is spent there
on machines whose parts stand close together (screws in their holes, parts that turn in place), so
the other cores had nothing to do.

Now the pairs to measure at a position are measured ahead on up to 16 threads (`measure_ahead` in
`contact_sweep.rs`), in the steps the check takes them through: the short depth search, the volume of
the pairs it leaves open, and the full search of those that share some. What is found is kept where the
check looks for what it measured before, and the check then goes over the pairs in order and counts their
work as it did, so the collisions, their depths and where a work limit runs out do not depend on the
number of threads. A check that stops at the first collision still measures one pair at a time.

Three generated machines (two of linear axes with screws, four-bar linkages, an arm and a gear train, and
ten gears 1 mm apart), one study of 17 samples that moves everything. Medians of `motion.interference` from
`--timings`, the builds alternating; main 1fa596e18d; Windows, Core i5-12400F (6 cores, 12 threads),
`profiling` profile:

| | Runs | Main | With the change |
|---|---:|---:|---:|
| 38 parts | 5 | 2.00 s | 0.95 s |
| Ten gears 1 mm apart | 5 | 0.42 s | 0.19 s |
| 112 parts, 6 with modelled threads | 2 | 16.6 s | 4.49 s |
| 38 parts, held to one core | 3 | 1.95 s | 2.10 s |
| 112 parts, held to one core | 1 | 16.6 s | 17.4 s |

The replies are the same from both builds. The gain is less than the number of cores: a position
waits for its slowest pair. Held to one core the check is 5 to 8 % slower.
