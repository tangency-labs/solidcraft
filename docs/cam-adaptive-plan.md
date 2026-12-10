# Adaptive clearing: the plan beyond engagement analysis

Status: **phase 1 is done** — `cam.engagement` measures the engaged arc of an existing offset
toolpath (see [engagement analysis](cam-engagement.md)). Phases 2 to 4 below are not started.
The planar booleans phase 3 needs are implemented in PR #3 (`feat/cam-region-booleans`), not
merged into this base. Nothing else in this file has been built, so treat it as a plan with its
open questions, not as documentation of behaviour.

The goal of the whole series is a roughing path that holds the tool's engagement under a limit
instead of a fixed stepover. The name "adaptive clearing" is reserved for the last phase: until
then a path is only *engagement-checked*, and it stays an internal name of this plan — no command
id, label or file key uses it.

## Standing rules for every phase

These sit beside the project's clean-room rule and apply to every phase below:

- **Never read another implementation of the idea** — not GPL, LGPL or AGPL source and not a
  vendor or commercial implementation of engagement-limited or trochoidal milling, for the
  booleans, the loop shape or anything else. No licence check can see a copied idea; this rule is
  what keeps it out. Every shape in the corpus is self-authored, and no toolpath is taken from
  another product.
- **The legal review gates phase 2's corner loops, not phase 3.** Some commercial
  constant-engagement and trochoidal methods are patented. Phase 2's spacing, feed, entry and
  ordering may land first; the tangential circular corner loops of phase 2 — and everything that
  builds on them, phase 3's loops included — wait for the owner's review to clear.

## What phase 1 already gives the later phases

- `solidcraft_cam::engagement` — the measurement every phase is judged by: the exact engaged arc
  at a sample, the swept-state test, the radial depth and chip thickness derived from it, and
  per-move reporting.
- The analytic identities the estimator is pinned to, each asserted in `crates/cam/src/tests.rs`: a
  straight pass `h` inside a wall is `π/2 + asin(h/R)`; two parallel passes a stepover `s` apart
  is `acos(1 − s/R)` with the radial depth reading back `s`; a pass over cleared ground is 0; a
  plunge into virgin material is a full turn (`2π`); and a ramp is measured at the depth it
  reaches. The radial depth `R(1 − cos arc)` that `MoveEngagement` documents is read back at 120°
  as well as at a full turn, so the half-angle form cannot creep back in.
- The knowledge that nothing else in the engine can carry this yet: there is no union or
  difference on `Region2` or on `Loop2`, and `solidcore-ops`'s planar boolean
  (`solidcore_ops::boolean2d`) takes B-rep sheets, which `cam` (layer L1, with no edge to the
  kernel) cannot reach. That is why phase 1 tests "was this point swept?" by distance to earlier
  path pieces rather than by subtracting regions; phase 3's booleans are ours, inside `crates/cam`.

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
  cos(limit/2))` for a straight wall, computed per pass from the local wall curvature where the
  offset curve is available (concave walls need less than `s`, convex more). The half limit is
  what the acceptance gate needs: it takes the maximum engaged arc over each move, and at the
  start of a piece that is the static arc, the whole lens `2 acos(1 − s/R)` — twice the
  steady-state `acos(1 − s/R)` the closed form assumes. Deriving the step from the full limit
  instead left the measurement to halve it in retry until the delivered step was a quarter to an
  eighth of the closed form. The relation is still the inverse of the radial depth `R(1 − cos
  arc)` that `cam.engagement` reports, read at arc `limit/2`. It is monotone, and so meaningful,
  only for `limit ≤ π`: above π the straight-wall constraint is inactive — no straight-wall pass
  engages more than half a turn, whatever the step — and only corners and entries can still
  over-engage, so it is their limits, not the spacing, that bound the transient at a piece's
  start.
- **Corners.** Where a corner would over-engage, replace the sharp vertex with a loop or a turn:
  a circular loop of the admissible radius, entered and left tangentially, or a rounded turn of
  the path. The decision rule is measured, not geometric: insert a loop when the stepping cannot
  keep the arc under the limit, and size it from the measured arc. These loops are what the legal
  review gates (see "Standing rules"), so they land after it, not before.
- **Ordering.** Climb-only traversal, and each pass keeps the wall on the same side as the
  previous one so the cleared side is predictable.
- **Entry.** Ramp or helix into ground the previous pass already cleared wherever that exists;
  a plunge is allowed only where the arc at that point measures under the limit.
- **Feed.** Per-segment feed from chip thinning, `fz,prog = fz / (2√((ae/D)(1 − ae/D)))`, capped
  by the tool's or the machine's maximum, with the worst-case engagement used when the cap binds.
- **Exit and links.** A link between passes retracts to the retract height and rapids in air; a
  move through ground the previous pass already cleared is a `Move::Feed`. A sideways rapid below
  the retract height is rejected by `verify`, so no link may be one.

Parameters it adds (all lengths or angles, all expressions, all validated): engagement limit
(above 0 and at most `2π`, with the spacing formula in use up to `π`), spacing mode (fixed or
limited, default fixed), corner treatment (none, loop, turn), entry mode, maximum feed.

It is a **new operation kind**, `CamOperationKind::EngagementLimited`, not a changed `Pocket`:
the existing pocket keeps its fixed stepover and every default it has today, so `Changes a
default:` stays `no`. The new kind reuses the pocket generator's rings and chooses only the step
between them, the corner treatment, the entry and the feed.

Acceptance, each item a check rather than a judgement:

- the only moves over the limit are entry and link moves, at the indices the operation's own
  report lists (a per-move `index` and `over`, as `cam.engagement` already reports them); an
  over-engaged *cut* move fails the phase;
- every identity phase 1 pins still holds on the new paths;
- coverage: on a 0.25 mm grid over the operation's target, every point that is within `R` of the
  region the tool centre may occupy — the target offset inward by `R`, from `Shape::offset` — is
  within `R` of a cutting move at its own depth, and every point outside that band is reported
  as rest, not skipped;
- `verify()` passes on every generated path;
- `cam.simulate` reports no gouge: its `max_gouge` against the part is zero. `verify` checks
  heights, rapids and bounds, not gouge, so it is `simulate` and its `compare` that answer this;
- the operation is still a normal, undoable design change with ordered heights.

The label is engagement-limited, never adaptive.

Out of scope: no stock state, no stepping against measured engagement, no trochoids in slots.

## Phase 3 — adaptive clearing

The path stops following offsets. At each step the next cutter centre is chosen so the measured
engagement stays at or under the limit, and loops go where stepping cannot.

- **Stock state.** The uncut area per depth level as a region: the target area less everything the
  path has swept. Sweeping a segment is the union of the disc along it; that union and the
  subtraction need planar booleans on our exact line/arc loops. This is the first prerequisite;
  see "Order of work" and "What the planar booleans need". The inward offsets this phase needs
  are the existing `Shape::offset` in `offset.rs`, not a second implementation.
- **Stepping.** From the current centre, take a step along the boundary of the remaining area (or
  a chosen direction) and measure the arc it produces. Take the **largest** step that keeps the
  measured arc under the limit: shrink only while a step is rejected, never "until the arc equals
  the limit", which a straight wall never reaches. Bounds: a minimum step that still makes a
  clean cut, a maximum set by the chord tolerance. The spacing domain is phase 2's: `s = R(1 −
  cos(limit/2))` is monotone, and so meaningful, only for `limit ≤ π`; above π the straight-wall
  constraint is inactive and only corners, loops and entries can over-engage. That half limit is
  only the starting point here: the measurement along the step decides, its start included.
- **Loops.** Where no step keeps the arc under the limit — a corner, a narrow channel, entry into
  virgin material — cut a loop instead: circular arcs, split when a turn reaches a full turn
  (`Move::Arc` is circular and `verify` requires equal radii, so an ellipse is not
  representable), or polylines within the chord tolerance. The advance per turn keeps the leading
  edge under the limit, entered and left tangentially, in the climb direction. Loop radius and
  pitch are chosen from the measured arc, not a closed-form guess. These are the tangential
  circular loops the legal review gates.
- **Retreats and links.** When neither a step nor a loop is admissible, retreat to the nearest
  remaining boundary through cleared ground (a path in the cleared region, offset inward by a
  safety margin), never straight across uncut stock. The retreat is a `Move::Feed`: a sideways
  `Move::Rapid` below the retract height is rejected by `verify`.
- **Feed.** Modulate per segment as in phase 2, on the measured arc of that segment.
- **Rest.** Report the area left when the stepping stops, as a region, for phase 4 and for the
  user: `rest_area` (mm²) in the command's reply, with `rest_levels` per depth once that question
  is settled (see "Open questions").

The name changes only when all of this holds on the corpus:

1. the largest sampled arc over cutting moves is within `limit + arc_tolerance`; the arc is
   measured on the generated cutting moves, and each candidate step is sampled along its length
   inside the step choice (or a monotonicity of the arc along a step is stated and pinned by a
   test). The numbers: the limit and `arc_tolerance` in radians, the latter a constant of
   `adaptive/verify.rs`, and the spacing at which a candidate step is sampled in mm, a parameter;
2. no sampled cutter centre or rim point gouges: every centre stays in the target offset inward
   by `R + wall_allowance`, which `Shape::offset` gives, within `wall_tolerance`, the numeric
   slack of the exact line/arc boundary — checked after generation against that boundary, not a
   mesh;
3. the swept area covers the target within a tolerance, and what was not reachable is reported as
   rest rather than silently skipped;
4. the path is continuous: consecutive cutting moves meet, and every link is in air or in cleared
   ground;
5. the output is identical for the same input. Translating the input moves the path with it: the
   entry point, the pass kinds and steps, the cut length and the reported arc are the same for any
   translation that does not flip one of the plan's near-degenerate region decisions, and the cut
   geometry differs by at most a chord phase — measured 0.005 mm on the 40 × 30 rectangle, bounded
   by the chord tolerance. A translation comparable to the plan's internal coincidence tolerances
   can select a different, equally valid pass structure, so bit-identical output across placements
   is not claimed. Rotating the input rotates it within `pose_tolerance`, a Hausdorff bound between
   the cut points that the test sets in mm (0.05 mm; measured 0.002 mm on the T) and samples at no
   more than 0.01 mm, so the bound is not confused with the sampling step;
6. feed never exceeds `max_feed`, the parameter's maximum feed and so the machine's cap, and the
   modelled chip thickness matches its target `feed / (rpm · flutes)` — feed per tooth — wherever
   the cap does not bind; where it binds the chip is below the target.

Out of scope: no 3D (no undercuts, no constant-Z variation), no force or deflection model.

## Phase 4 — rest machining and smoothing

- **Rest as input.** A later operation starts from the reported remaining region instead of the
  target: small tools clean corners and channels the previous tool could not reach, and the
  report says what is left after that. This needs a new `CamGeometry` input naming the earlier
  operation whose rest is the target, so the regions come from that operation's own report and no
  toolpath is stored.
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
| `crates/cam/src/region.rs` (new) | Planar booleans and the sweep of a path on `Piece` loops: union, difference, intersection, sweep. Prerequisite for phase 3; PR #3 (`feat/cam-region-booleans`) is it. It adds no offset of its own: where an inward offset is needed — the step's `allowed` region, the gouge check — `Shape::offset` in `offset.rs` is used, not a second one. |
| `crates/cam/src/engagement.rs` (exists) | The measurement, shared by all phases. It takes no gouge or rest check: those are in `adaptive/verify.rs`, so `engagement` never depends on `region`. |
| `crates/cam/src/stock.rs` (new) | The remaining region per depth, swept up to a point of the path and between passes. |
| `crates/cam/src/adaptive/params.rs` (new) | Parameters, validation, limits. |
| `crates/cam/src/adaptive/stepper.rs` (new) | Engagement-driven step choice and its bisection. |
| `crates/cam/src/adaptive/loops.rs` (new) | Loop and trochoid insertion and sizing. |
| `crates/cam/src/adaptive/entry.rs` (new) | Ramp, helix, plunge and cleared-area entry selection. |
| `crates/cam/src/adaptive/link.rs` (new) | Retreats and links through cleared ground. |
| `crates/cam/src/adaptive/feed.rs` (new) | Chip thinning and feed modulation, per segment. |
| `crates/cam/src/adaptive/verify.rs` (new) | The acceptance invariants as code: gouge, coverage, rest, continuity, engagement, with their tolerances as named constants (`arc_tolerance` in radians, `wall_tolerance` in mm). |
| `crates/cam/src/adaptive/mod.rs` (new) | `plan(area, islands, tool, params) -> Result<AdaptiveResult>` |
| `crates/doc/src/manufacture.rs` | The new `CamOperationKind` variant per phase, and phase 4's `CamGeometry` variant for a rest input. |
| `crates/doc/src/format/pending/<slug>.rs` | The design-format change, as **one** new file: what the new kind and key save, and what an older design gets without them. |
| `crates/engine/src/cmd/cam.rs` | The command for each new kind; heights as today. Ids and labels name the engagement, never "adaptive clearing". |
| `crates/engine/src/schema/cam.rs` | Contract and reply types for each new command: the per-move engagement summary the acceptance reads, and the rest fields. |
| `assets/locales/pending/<slug>.json` | The command labels and their help texts, for every language. |
| `attribution/pending/<slug>.md` | The attribution row for those strings. |
| `docs/book/src/reference/glossary.md` | The glossary entry for each new term (the operation kind, its limit, rest). |
| `cargo xtask features` | Regenerates `docs/features.md` from the command registry. It is generated and never committed, so the only change is running it. |

### What the planar booleans need

`crates/cam/src/region.rs` (PR #3, branch `feat/cam-region-booleans`) is where this lives, and
what it has to do is more than "union and difference":

- **Splitting and dedupe where pieces coincide.** `Piece::intersections` deliberately reports
  nothing for two collinear lines or for two arcs of one circle. A boolean on regions that share
  a wall would keep it twice or drop it without noticing, so each piece is classified by its
  midpoint against the other operand, and a coincident wall is kept or dropped once, by whether
  the two interiors are on the same side.
- **An exact boundary-side test.** `Shape::inside` needs a point at least `sag` from the boundary
  and walks arcs in chords, so it cannot classify a piece sitting on a wall, which is exactly
  where a boolean decides. The classification is an exact winding count over lines and arcs, with
  a crossing at a joint counted once.
- **Loop nesting.** The result comes out as `Vec<Region2>`: one outer loop, counter-clockwise, per
  component, with the loops inside it as clockwise holes, chosen by containment.
- **One tolerance, stated.** The chord tolerance for spline and conic boundaries, and the
  coincidence and joint tolerances, are named constants of the module; every phase uses the same
  ones.

A phase-3 operation that stores only parameters (never a toolpath) follows the existing rule:
toolpaths are worked out from the design and are not saved.

## Data types (sketch)

```rust
struct AdaptiveParams {
    cut: Cut,            // heights, feeds and the stepdown, as every operation has them
    max_arc: f64,        // engaged-arc limit, radians
    ramp_angle: f64,
    wall_allowance: f64,
    floor_allowance: f64,
    min_cut: f64,        // shortest useful cut, mm
    tolerance: f64,      // chord error on curved boundaries
    climb: bool,
    max_steps: usize,    // hard bound on generated steps
    max_feed: f64,
}

// `AdaptiveMove`, not `Move`: `path::Move` is the type it is mapped onto.
enum AdaptiveMove { Cut { at, arc, feed }, Loop { at, radius, pitch, arc }, Ramp { .. }, Helix { .. }, Link { .. }, Rapid { .. } }

// One entry per depth level: without the Z, a per-level answer could not be reported at all.
struct RestLevel { z: f64, region: Vec<Region2>, area: f64 }

struct AdaptiveResult { passes: Vec<Pass>, rest: Vec<RestLevel>, warnings: Vec<Warning>, stats: Stats }
```

The engine maps `AdaptiveResult` onto the existing `Toolpath`/`Move` types, so posting, the
G-code reader and simulation keep working. `verify` keeps working too, but only for a generator
that obeys its rules: every link is either a rapid at or above the retract height or a
`Move::Feed` through cleared ground. A sideways rapid below the retract height is rejected, and
that is the generator's job to avoid, not a reason to loosen the check.

## Per-pass algorithm

1. `allowed` = target area offset inward by `R + wall_allowance`, islands offset outward by the
   same. Empty: report the tool does not fit and stop.
2. `remaining` = target area less the swept area at this depth (from the previous pass or none).
3. Pick the entry: the largest inscribed circle of `allowed` for a closed pocket, or the open
   side for an open one.
4. Step: from the current centre, choose the next centre by the largest admissible step — bisect
   only to find the largest step whose measured arc stays under the limit. Update `remaining`
   with the sweep of the step.
5. If no admissible step, try a loop sized from the measured arc; if none, retreat through
   cleared ground to the nearest remaining boundary as a `Move::Feed`.
6. Stop when no remaining component is wider than `min_cut`, or the step budget is spent; report
   the remaining area as rest.
7. Verify: gouge, coverage, continuity, engagement. A path that fails is not returned.

## Guards

Every parameter is hostile input: the limit must be inside `(0, 2π]` — the spacing formula is in
use only up to `π`, above which the straight-wall constraint is inactive and is not applied —
lengths above 0 and finite, the tool diameter above 0, the allowance not negative, the step
budget inside a fixed cap. The generator has a hard bound on steps and on moves, and aborts with
a typed error rather than truncating silently. Degenerate geometry is refused with a message: an
empty area, an area with no usable width, self-intersecting or non-finite loops, islands touching
walls, a tool that does not fit. Bounded work is a promise: every loop of the generator has a
limit and every limit produces an error, not a hang. No `unwrap`, `expect`, `panic` or `unsafe`
in any of it.

## Verification

Corpus of self-authored shapes (no vendor demo parts, no copied toolpaths): rectangle with
islands, L, T, U, star, stadium, comb, a spiral slot, and a shape whose channel is narrower than
the tool. That last one asserts that no cutting move enters the channel at all: the channel's
area comes back in `rest_area` with a warning, the rest of the pocket is still cut, and
`cam.simulate` reports no gouge. A shape the tool fits nowhere is refused instead, with a
message. Deterministic property tests over generated polygons with fixed seeds.

Each phase's tests extend the area's existing test files (`crates/cam/src/tests.rs`,
`crates/engine/src/cmd/cam_tests.rs`, `crates/engine/src/schema/cam_tests.rs`), not new per-bug
files. "The booleans get their own tests" means their own cases, in a section of the same
`crates/cam/src/tests.rs`, as PR #3 adds them — not a file of their own. The invariants of phase
3 run as assertions on every corpus shape, and the acceptance numbers (largest arc, coverage,
rest area) are recorded per shape so a regression shows as a number, not as a picture.

## Order of work

The order is sequential: 1, 2, 3, 4, 5.

1. **Planar booleans on line/arc loops** in `crates/cam` (union, difference, sweep of a path),
   with their cases in `tests.rs`. Inside the CAM crate, not the kernel: these are CAM-internal
   decisions on geometry the crate already owns, and the kernel stays untouched.
2. **Remaining-region state** on top of them, with a test that a sweep of a known path leaves a
   known area.
3. **Phase 2** (spacing, feed and entry first, then the corner loops the legal review gates) — it
   needs no booleans, only the measurement, but it is not parallel-safe with 1 and 2: all three
   write the `mod` block in `crates/cam/src/lib.rs` and the single `crates/cam/src/tests.rs`, so
   3 waits for 2. The only way to overlap them is to land those shared lines first, in a commit
   of their own; that is not the plan.
4. **Phase 3** after 2 and the acceptance invariants exist.
5. **Phase 4** last, reusing the rest output.

## Open questions

There are two kinds: decisions only the owner can make, and questions evidence settles. Each
recommendation below is exactly that — a recommendation, not a decision, and none of these is
settled.

### Owner decisions

- **Legal review timing.** Some commercial constant-engagement and trochoidal methods are
  patented. *Recommendation:* review before phase 2's tangential circular loops land, so the
  loops are not designed against a method the review then rejects.
- **Thin walls.** Whether material on the far side of a thin wall counts as engagement
  (deflection, not chip load) — today the measurement ignores it. *Recommendation:* keep ignoring
  it, and warn when the far side of the wall is within one tool diameter, where deflection
  matters.
- **Rest per level or accumulated.** *Recommendation:* report per level (`rest_levels`, each with
  its Z) and carry an accumulated `rest_area` as the summary number.

### Questions evidence settles

- **Entry arc bound.** What arc a ramp, helix or plunge may reach, and whether it is a parameter
  or derived from the limit. *Recommendation:* a parameter `entry_limit`, defaulting to the
  limit.
- **Boolean cost and fallback.** Booleans per step make the generator's cost proportional to
  steps. *Recommendation:* a fixed step budget plus a measured time budget, falling back to a
  coarser chord tolerance first.
