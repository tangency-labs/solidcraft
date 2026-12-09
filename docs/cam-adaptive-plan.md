# Adaptive clearing: the plan beyond engagement analysis

Status: **phase 1 is done** — `cam.engagement` measures the engaged arc of an existing offset
toolpath (see [engagement analysis](cam-engagement.md)). Phases 2 to 4 below are not started.
Nothing in this file has been built, so treat it as a plan with its open questions, not as
documentation of behaviour.

The goal of the whole series is a roughing path that holds the tool's engagement under a limit
instead of a fixed stepover. The name "adaptive clearing" is reserved for the last phase: until
then a path is only *engagement-checked*.

## What phase 1 already gives the later phases

- `solidcraft_cam::engagement` — the measurement every phase is judged by: the exact engaged arc
  at a sample, the swept-state test, the radial depth and chip thickness derived from it, and
  per-move reporting.
- The analytic identities the estimator is pinned to: a straight pass `h` inside a wall is
  `π/2 + asin(h/R)`; two parallel passes a stepover `s` apart is `acos(1 − s/R)` with the radial
  depth reading back `s`; a retrace is 0; a plunge into virgin material is a full turn.
- The knowledge that nothing else in the engine can carry this: `Region2` has no union or
  difference and `solidcore-ops` has no planar booleans, which is why phase 1 tests "was this
  point swept?" by distance to earlier path pieces rather than by subtracting regions.

What phase 1 deliberately does not have, and each phase needs:

- **A remaining-region model.** Phase 3 has to know the uncut area as a region, not just answer a
  point query.
- **Gouge and rest reporting.** Phase 1 measures; it does not prove a path is safe or complete.
- **Entry handling.** Plunges and ramps are measured, not planned; a bound for them is phase 2.
- **Any path change.** Phase 1 accepts what the offset operations produce.

## Phase 2 — engagement-limited offset

Still an offset path: the same rings and loops, but the distance between them and what happens at
a corner are chosen so the measured arc stays under the limit.

What changes:

- **Spacing.** A ring step from the inverse relation rather than a fixed stepover: `s = R(1 −
  cos limit)` for a straight wall, computed per pass from the local wall curvature where the
  offset curve is available (concave walls need less than `s`, convex more).
- **Corners.** Where a corner would over-engage, replace the sharp vertex with a loop or a turn:
  a circular loop of the admissible radius, entered and left tangentially, or a rounded turn of
  the path. The decision rule is measured, not geometric: insert a loop when the stepping cannot
  keep the arc under the limit, and size it from the measured arc.
- **Ordering.** Climb-only traversal, and each pass keeps the wall on the same side as the
  previous one so the cleared side is predictable.
- **Entry.** Ramp or helix into ground the previous pass already cleared wherever that exists;
  a plunge is allowed only where the arc at that point measures under the limit.
- **Feed.** Per-segment feed from chip thinning, `fz,prog = fz / (2√((ae/D)(1 − ae/D)))`, capped
  by the tool's or the machine's maximum, with the worst-case engagement used when the cap binds.
- **Exit and links.** Cut where ground is clear; rapid elsewhere, and never diagonally through
  uncut material.

Parameters it adds (all lengths or angles, all expressions, all validated): engagement limit,
spacing mode (fixed or limited), corner treatment (none, loop, turn), entry mode, maximum feed.

Acceptance: every identity from phase 1 still holds, the measured arc is under the limit on a
corpus of shapes except at listed entry and link moves, the path still clears the same area, and
the operations' existing guarantees (no gouge, ordered heights, undoable design change) are
unchanged. It is still called engagement-limited, never adaptive.

Out of scope: no stock state, no stepping against measured engagement, no trochoids in slots.

## Phase 3 — adaptive clearing

The path stops following offsets. At each step the next cutter centre is chosen so the measured
engagement equals the limit, and loops go where stepping cannot.

- **Stock state.** The uncut area per depth level as a region: the target area less everything the
  path has swept. Sweeping a segment is the union of the disc along it; that union and the
  subtraction need planar booleans on our exact line/arc loops. This is the first prerequisite;
  see "Order of work".
- **Stepping.** From the current centre, take a step along the boundary of the remaining area (or
  a chosen direction), and bisect its length until the measured arc equals the limit. Bounds:
  a minimum step that still makes a clean cut, a maximum set by the chord tolerance.
- **Loops.** Where no step keeps the arc under the limit — a corner, a narrow channel, entry into
  virgin material — cut a loop instead: a circle or ellipse whose advance per turn keeps the
  leading edge under the limit, entered and left tangentially, in the climb direction. Loop
  radius and pitch are chosen from the measured arc, not a closed-form guess.
- **Retreats and links.** When neither a step nor a loop is admissible, retreat to the nearest
  remaining boundary through cleared ground (a path in the cleared region, offset inward by a
  safety margin), never straight across uncut stock.
- **Feed.** Modulate per segment as in phase 2, on the measured arc of that segment.
- **Rest.** Report the area left when the stepping stops, as a region, for phase 4 and for the
  user.

The name changes only when all of this holds on the corpus:

1. the largest sampled arc over cutting moves is within the limit plus a tolerance;
2. no sampled cutter centre or rim point gouges: every centre stays in the area offset inward by
   the tool radius plus the allowance, checked after generation;
3. the swept area covers the target within a tolerance, and what was not reachable is reported as
   rest rather than silently skipped;
4. the path is continuous: consecutive cutting moves meet, and every link is in air or in cleared
   ground;
5. the output is the same for the same input, and rotating or translating the input rotates or
   translates the output within tolerance;
6. feed never exceeds the machine's maximum, and the modelled chip thickness matches the target
   where the cap does not bind.

Out of scope: no 3D (no undercuts, no constant-Z variation), no force or deflection model.

## Phase 4 — rest machining and smoothing

- **Rest as input.** A later operation starts from the reported remaining region instead of the
  target: small tools clean corners and channels the previous tool could not reach, and the
  report says what is left after that.
- **Reuse across depths.** A cleared region at one depth seeds the next, so later passes do not
  re-cut air.
- **Smoothing.** Replace the sampled stepping with a smooth curve (spiral-like rings, or a spline
  through the accepted centres within the tolerance) so the machine does not see thousands of
  short direction changes, keeping the measured arc under the limit after smoothing.
- **Acceleration-aware feed.** Feed changes limited by what the machine can accelerate, not only
  by engagement.

## Module plan

Geometry stays in `crates/cam` (it knows nothing of documents or the kernel); the command, the
operation record and the report types stay in `crates/engine`.

| Where | What |
| --- | --- |
| `crates/cam/src/region.rs` (new) | Planar booleans and offsets on `Piece` loops: union, difference, intersection, sweep of a path. Prerequisite for phase 3. |
| `crates/cam/src/engagement.rs` (exists) | The measurement, shared by all phases; grows the gouge and rest checks. |
| `crates/cam/src/stock.rs` (new) | The remaining region per depth, swept up to a point of the path and between passes. |
| `crates/cam/src/adaptive/params.rs` (new) | Parameters, validation, limits. |
| `crates/cam/src/adaptive/stepper.rs` (new) | Engagement-driven step choice and its bisection. |
| `crates/cam/src/adaptive/loops.rs` (new) | Loop and trochoid insertion and sizing. |
| `crates/cam/src/adaptive/entry.rs` (new) | Ramp, helix, plunge and cleared-area entry selection. |
| `crates/cam/src/adaptive/link.rs` (new) | Retreats and links through cleared ground. |
| `crates/cam/src/adaptive/feed.rs` (new) | Chip thinning and feed modulation, per segment. |
| `crates/cam/src/adaptive/verify.rs` (new) | The acceptance invariants as code: gouge, coverage, rest, continuity, engagement. |
| `crates/cam/src/adaptive/mod.rs` (new) | `plan(area, islands, tool, params) -> Result<AdaptiveResult>` |
| `crates/engine/src/cmd/cam.rs` | New operation kind and command per phase; heights as today. |
| `crates/engine/src/schema/cam.rs` | Contract and reply types for each new command. |

A phase-3 operation that stores only parameters (never a toolpath) follows the existing rule:
toolpaths are worked out from the design and are not saved.

## Data types (sketch)

```rust
struct AdaptiveParams {
    max_arc: f64,        // engaged-arc limit, radians
    stepdown: f64,       // axial, as today
    ramp_angle: f64,
    wall_allowance: f64,
    floor_allowance: f64,
    min_cut: f64,        // shortest useful cut, mm
    tolerance: f64,      // chord error on curved boundaries
    climb: bool,
    max_steps: usize,    // hard bound on generated steps
    max_feed: f64,
}

enum Move { Cut { at, arc, feed }, Loop { at, radius, pitch, arc }, Ramp { .. }, Helix { .. }, Link { .. }, Rapid { .. } }

struct AdaptiveResult { passes: Vec<Pass>, rest: Vec<Region2>, warnings: Vec<Warning>, stats: Stats }
```

The engine maps `AdaptiveResult` onto the existing `Toolpath`/`Move` types, so posting, the
G-code reader, simulation and the check in `verify` all keep working unchanged.

## Per-pass algorithm

1. `allowed` = target area offset inward by `R + wall_allowance`, islands offset outward by the
   same. Empty: report the tool does not fit and stop.
2. `remaining` = target area less the swept area at this depth (from the previous pass or none).
3. Pick the entry: the largest inscribed circle of `allowed` for a closed pocket, or the open
   side for an open one.
4. Loop: from the current centre, choose the next centre so the measured arc equals the limit
   (bisection on the step). Update `remaining` with the sweep of the step.
5. If no admissible step, try a loop sized from the measured arc; if none, retreat through
   cleared ground to the nearest remaining boundary.
6. Stop when no remaining component is wider than `min_cut`, or the step budget is spent; report
   the remaining area as rest.
7. Verify: gouge, coverage, continuity, engagement. A path that fails is not returned.

## Guards

Every parameter is hostile input: the limit must be inside `(0, 2π]`, lengths above 0 and finite,
the tool diameter above 0, the allowance not negative, the step budget inside a fixed cap. The
generator has a hard bound on steps and on moves, and aborts with a typed error rather than
truncating silently. Degenerate geometry is refused with a message: an empty area, an area with no
usable width, self-intersecting or non-finite loops, islands touching walls, a tool that does not
fit. Bounded work is a promise: every loop of the generator has a limit and every limit produces
an error, not a hang. No `unwrap`, `expect`, `panic` or `unsafe` in any of it.

## Verification

Corpus of self-authored shapes (no vendor demo parts, no copied toolpaths): rectangle with
islands, L, T, U, star, stadium, comb, a spiral slot, and a shape whose channel is narrower than
the tool. Deterministic property tests over generated polygons with fixed seeds.

Each phase's tests extend the area's existing test files (`crates/cam/src/tests.rs`,
`crates/engine/src/cmd/cam_tests.rs`, `crates/engine/src/schema/cam_tests.rs`), not new per-bug
files. The invariants of phase 3 run as assertions on every corpus shape, and the acceptance
numbers (largest arc, coverage, rest area) are recorded per shape so a regression shows as a
number, not as a picture.

## Order of work

1. **Planar booleans on line/arc loops** in `crates/cam` (union, difference, sweep of a path),
   with their own tests. Inside the CAM crate, not the kernel: these are CAM-internal decisions
   on geometry the crate already owns, and the kernel stays untouched.
2. **Remaining-region state** on top of them, with a test that a sweep of a known path leaves a
   known area.
3. **Phase 2** (spacing, corners, entry, feed) — it needs no booleans, only the measurement, so it
   can start in parallel with 1 and 2.
4. **Phase 3** after 2 and the acceptance invariants exist.
5. **Phase 4** last, reusing the rest output.

## Open questions to settle before phase 3

- **Legal review.** Some commercial constant-engagement and trochoidal methods are patented. Get
  a review before shipping phase 3, and do not read GPL or commercial-adjacent implementations of
  the idea at any point.
- **Entry bound.** What arc a ramp, helix or plunge may reach, and whether it is a parameter or
  derived from the limit.
- **Thin walls.** Whether material on the far side of a thin wall counts as engagement (deflection,
  not chip load) — today the measurement ignores it.
- **Cost.** Booleans per step make the generator's cost proportional to steps; the budget and the
  fallback (coarser tolerance, fewer levels) need deciding with real parts.
- **Rest semantics.** Whether rest is reported per depth level or accumulated over the whole
  operation.
