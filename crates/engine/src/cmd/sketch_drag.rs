//! Dragging sketch geometry without jumping to another solution.
//!
//! A constrained sketch usually has several solutions for one cursor position (a two-link arm's
//! elbow up or down, a fillet inside or outside its corner). Each held solve of a drag is seeded
//! on the positions from before it: the points the solver's construction places (from distances
//! and alignments to placed points) keep the orientation they had there however far the step.
//! The rest is left to the iteration, which from far away can land on any solution, so a long
//! drag still walks from where the geometry is to where the cursor puts it in short steps, each
//! solved from the previous step's result (continuation). Continuation is what keeps lengths the
//! construction does not read (an Equal to another line, a rigid shape hanging off a held point);
//! it also lets the arc sweep guard see every step, and lets a path that crosses where the
//! geometry cannot reach stop short at the edge of that stretch and go on past it. It steps only
//! when the move is long next to the dragged geometry, so a normal mouse frame is a single solve.

use solidcraft_geom::prelude::*;
use std::f64::consts::{PI, TAU};

use cad_values::{Vec2, Vec3};
use solidcraft_sketch::{Analysis, Budget, ConstraintKind, CurveKind, DrivenReadings, Hold, LinkageGrip, Sketch, conic_rho_from_point};

use super::{Ent, Left, counted_solve};

/// Longest step, as a fraction of the smallest driving length or radius of the dragged group.
/// Each step is seeded on its pre-step positions, so what the seed constructs keeps its branch
/// whatever the step; the steps are for what it does not (an arc's sweep guard, paths across
/// unreachable stretches). The drag tests first fail at 1 (an arc end wraps through its start):
/// this keeps a factor of four. It holds where the seed placed what it could: once a held
/// solve's decomposition runs out of budget (see [`Budget::exhausted`]), the rest of the drag
/// takes `SHORT_STEP_FRACTION` steps, and continuation keeps the branch.
const STEP_FRACTION: f64 = 0.25;
/// The steps of a drag whose seed did not place everything it could (as before seeding steps).
const SHORT_STEP_FRACTION: f64 = 0.125;
/// Shortest step (mm), so a tiny feature cannot make a drag crawl.
const MIN_STEP: f64 = 1e-3;
/// Most steps one drag is split into.
const MAX_STEPS: usize = 64;
/// After a step fails, the way to it from the last solved state is halved until what is left is
/// shorter than a step over this; at most `MAX_STEPS` such solves per drag.
const HALVINGS: usize = 16;
/// Steps of a drag that isn't live solved at once past a failed step, at most (see
/// [`drag_entity`] and [`ahead_batch`]). The browser build solves one at a time.
#[cfg(not(target_arch = "wasm32"))]
const AHEAD: usize = 8;
/// An arc whose sweep gets this close (radians) to 0 or a full turn has run into its start.
const SWEEP_EPS: f64 = 1e-6;
/// A line or circle longer or wider than this before a step and shorter or narrower than
/// `SHRINK_TO` after it was shrunk to a point by that step. An edit's `shrunk` stops at 1e-5,
/// but a drag's first step shrank a horizontal 20 mm line to 1.05e-5 (#9062): its direction
/// rows (`b.y - a.y`) scale with its length, so the solve stops wherever the length times the
/// tilt is under the tolerance, and the next frames took it the rest of the way.
const SHRINK_FROM: f64 = 1e-3;
const SHRINK_TO: f64 = 1e-4;

/// A step that moves some point further than this many times the sketch's size and the
/// drag's way has thrown the geometry to a far solution: it is taken as failed.
const FLUNG: f64 = 1000.0;

/// What a drag moves, from where it is (`t = 0`) to where the cursor puts it (`t = 1`).
enum Path {
    /// Points slide by `d` (a dragged point by its way to the cursor).
    Slide { pts: Vec<(usize, Vec2)>, d: Vec2 },
    /// A circle's radius or an ellipse's minor radius follows the cursor.
    Radius { c: usize, from: f64, to: f64 },
    /// An arc's ends move along their rays from the centre `o` to the cursor's radius (a
    /// curvature-continuous round's points along theirs from its corner).
    ArcRadius { o: Vec2, ends: Vec<(usize, Vec2)>, from: f64, to: f64 },
    /// A conic's `rho` follows the cursor, read off its position between the chord's midpoint
    /// and the apex (see [`solidcraft_sketch::conic_rho_from_point`]). `a`, `b` and `apex` stay
    /// put; only the curve's fullness changes, the way an ellipse's outline changes its minor
    /// radius rather than sliding the ellipse. `cs` is the grabbed conic and its mirror images.
    ConicRho { cs: Vec<usize>, from: f64, to: f64 },
}

impl Path {
    fn length(&self) -> f64 {
        match self {
            Path::Slide { d, .. } => d.len(),
            Path::Radius { from, to, .. } | Path::ArcRadius { from, to, .. } | Path::ConicRho { from, to, .. } => (to - from).abs(),
        }
    }

    /// The points the drag moves.
    fn points(&self) -> impl Iterator<Item = usize> + '_ {
        let pts = match self {
            Path::Slide { pts, .. } | Path::ArcRadius { ends: pts, .. } => pts.as_slice(),
            Path::Radius { .. } | Path::ConicRho { .. } => &[],
        };
        pts.iter().map(|(q, _)| *q)
    }

    /// Put the dragged geometry where it is at `t` along the drag.
    fn apply(&self, sk: &mut Sketch, t: f64) {
        let mut set = |q: usize, at: Vec2| {
            if let Some(pt) = sk.points.get_mut(q) {
                pt.pos = at;
            }
        };
        match self {
            Path::Slide { pts, d } => {
                for &(q, at) in pts {
                    set(q, at + *d * t);
                }
            }
            Path::ArcRadius { o, ends, from, to } => {
                let r = from + (to - from) * t;
                for &(q, u) in ends {
                    set(q, *o + u * r);
                }
            }
            Path::Radius { c, from, to } => {
                if let Some(CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }) = sk.curves.get_mut(*c).map(|x| &mut x.kind) {
                    *r = from + (to - from) * t;
                }
            }
            Path::ConicRho { cs, from, to } => {
                for c in cs {
                    if let Some(CurveKind::Conic { rho, .. }) = sk.curves.get_mut(*c).map(|x| &mut x.kind) {
                        *rho = from + (to - from) * t;
                    }
                }
            }
        }
    }
}

/// Drag: the grabbed entity follows the cursor where possible (a point or a material point on a
/// line moves toward it; a spline slides by the cursor's move; a circle or arc changes radius about its
/// centre; a conic grabbed on its curve reads its fullness, `rho`, off the cursor) and the rest
/// of the sketch moves as little as it can, staying on the
/// solution it started on. Fixed geometry stays. A step that cannot be solved with the entity
/// held (the path crosses where the geometry cannot reach) is approached by halving the way to
/// it, and the next steps are tried from the last solved state, the last of them being the whole
/// remaining move. A point or line whose exact pin fails instead minimizes cursor distance in
/// the design's remaining freedom, retaining only corrected, feasible poses. For other entities,
/// when none past it solves, the first failed step stays placed but unsolved:
/// the edit's ordinary, non-strict solve that follows (seeded on the last solved state, see
/// [`Left::MovedFrom`]) then pulls it onto the constraints, or puts the last solved state back.
/// Only a sketch that doesn't solve from there either (it failed before the drag) keeps the step.
/// A step that would sweep an arc through its own start is undone and the drag ends there.
/// Returns how far it got and what it leaves for the edit's solve ([`Left::Solved`]: the retained
/// pose satisfies the design constraints, even without progress).
///
/// `with`: the rest of a selection dragged by one of its entities; all of it slides by the
/// cursor's move as one (see [`plan_group`]).
///
/// `live`: one frame of an interactive drag, whose held solves and cursor correction share
/// one frame's work budget ([`Budget::frame`]); otherwise each has a solve's own.
///
/// A circle or arc grabbed on its edge whose radius the constraints hold (see [`held_radius`])
/// is dragged by its centre instead, moved by `to - from`; an arc's free ends go along.
///
/// `solved`: the sketch as last evaluated. When it is unchanged and solved, a grabbed entity it
/// determined is not dragged.
pub(super) fn drag_entity(
    sk: &mut Sketch,
    e: Ent,
    with: &[Ent],
    from: Vec2,
    to: Vec2,
    live: bool,
    solved: Option<&solidcraft_doc::SolvedSketch>,
) -> (Dragged, Left) {
    // An unchanged, solved entity with no freedom cannot follow a drag. Holding it at a
    // different position only makes its constraints conflict, and a large pattern would spend
    // minutes trying dense solves before returning to the same geometry (#2006).
    if solved.is_some_and(|ss| {
        ss.report.ok()
            && ss.sketch == *sk
            && match e {
                Ent::Point(q) => ss.report.point_determined.get(q),
                Ent::Curve(c) => ss.report.curve_determined.get(c),
            }
            .copied()
            .unwrap_or(false)
    }) {
        return (Dragged::default(), Left::Solved);
    }
    // With its radius held the edge can only move with the centre: the drag is a drag of the
    // centre, by the pointer's way, so the grabbed place stays under the pointer. Chosen here,
    // once for all the drag's steps.
    let held = if with.is_empty() { held_radius(sk, e) } else { None };
    let (e, from, to, ends) = match held.and_then(|(centre, ends)| Some((centre, sk.point(centre)?, ends))) {
        Some((centre, at, ends)) => (Ent::Point(centre), at, at + (to - from), ends),
        None => (e, from, to, Vec::new()),
    };
    let Some((mut path, hold, n, short)) = prepare(sk, e, with, from, to) else {
        return (Dragged::default(), Left::Unsolved);
    };
    // A point dragged alone that ends tangent lines: each step first tries with their other ends
    // held too, and only when that can't be solved lets them move. Unheld, the solver spread its
    // correction over every free point, so the line's far end moved (towards the dragged one)
    // where the curve it is tangent to could have taken the change, as holding that end by hand
    // showed.
    let mut keep = keep_line_ends(sk, e, with, &hold);
    // The grab is followed by the points dragged, not by an arc's ends that go along.
    let moving: Vec<_> = path.points().filter_map(|q| Some((q, sk.point(q)?))).collect();
    // An arc's ends move with its centre, held there too where the constraints allow it.
    if let Path::Slide { pts, .. } = &mut path
        && !ends.is_empty()
    {
        keep.get_or_insert_with(|| hold.clone()).points.extend(ends.iter().copied());
        pts.extend(ends.iter().filter_map(|&q| Some((q, sk.point(q)?))));
    }
    // Splines whose tangent handles nobody turned stay the natural curve through their moved fit
    // points: their handles follow each step. Dragging a handle itself turns it.
    let natural: Vec<usize> = {
        let moved: Vec<usize> = path.points().collect();
        sk.natural_handle_splines()
            .into_iter()
            .filter(|&c| !matches!(sk.curves.get(c).map(|x| &x.kind), Some(CurveKind::Spline { handles, .. }) if handles.iter().any(|h| moved.contains(h))))
            .collect()
    };
    // A turned spline's fit point carries its own tangent handle: both arms of its guide keep
    // their direction and length, so the curve keeps its shape round the point.
    let carried = sk.carried_spline_handles(path.points(), &natural);
    #[cfg(test)]
    let (n, short) = (n.min(step_cap::get()), short.min(step_cap::get()));
    let line_grab = if with.is_empty() { LineGrab::new(sk, e, from) } else { None };
    let start = line_grab.and_then(|g| g.point(sk)).or_else(|| if let Ent::Point(q) = e { sk.point(q) } else { None });
    let mut frame = live.then(frame_budget);
    let reach = FLUNG * (extent(sk) + path.length()).max(1.0);
    // The sketch as the drag found it: no step may press one of its lines to no length.
    let mut as_found = Geometry::default();
    as_found.take(sk);
    let cursor_step = |sk: &Sketch, points: &[bool], radii: &[bool]| {
        let (size, driving) = smallest_size(sk, &hold, Some(Group { points, radii }));
        let step = (size * SHORT_STEP_FRACTION).min(path.length()).max(MIN_STEP);
        (step, driving * SHORT_STEP_FRACTION)
    };
    let valid = |before: &Sketch, after: &Sketch, guarded: &[usize]| {
        let mut geometry = Geometry::default();
        geometry.take(before);
        !geometry.sweep_wrapped(after)
            && !geometry.shrank(after)
            && !geometry.flung(after, reach)
            && !as_found.squashed(after, guarded)
            && solidcraft_sketch::fillets_kept(before, after)
    };
    let followed_drag = |sk: &Sketch, moving, spent: bool, collapse_limit| {
        let at = line_grab.and_then(|g| g.point(sk)).or_else(|| if let Ent::Point(q) = e { sk.point(q) } else { None });
        let reached = start.zip(at).map_or(0.0, |(start, at)| {
            let d = to - start;
            if at.dist(to) < 1e-6 || d.dot(d) == 0.0 { 1.0 } else { ((at - start).dot(d) / d.dot(d)).clamp(0.0, 1.0) }
        });
        let retry = spent && start.zip(at).is_some_and(|(a, b)| a.dist(b) > 1e-9);
        (Dragged { reached, moving, line_grab, retry, collapse_limit }, Left::Solved)
    };
    let mut solves = Solves::default();
    // A single freedom usually cannot satisfy both coordinates of a hard pin.
    // On a large linkage it can consume the whole frame before cursor projection.
    // Try the constrained cursor first if the previous analysis still applies.
    if let (Some(budget), Some(ss)) = (frame.as_mut(), solved)
        && with.is_empty()
        && keep.is_none()
        && natural.is_empty()
        && ss.report.dof == 1
        && ss.report.sliding == 0
        && ss.report.ok()
        && sk.patterns.is_empty()
        && sk.groups.is_empty()
        && sk.offsets.is_empty()
        && sk.equations.is_empty()
        && sk.wires.is_empty()
        && sk.curves.iter().all(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Circle { .. }))
        && same_linkage_pose(sk, &ss.sketch)
        && let Some(grip) = match (e, line_grab) {
            (Ent::Point(q), _) => Some(LinkageGrip::Point(q)),
            (_, Some(g)) => Some(LinkageGrip::Line { line: g.curve, grab: g.local }),
            _ => None,
        }
    {
        let (points, radii) = sk.coupled(&hold.points, &hold.radii);
        // Roughly 40 columns or more before reduction. Leave small drags and
        // components with no determined points on the held path.
        if points.iter().filter(|&&p| p).count() >= 20 && points.iter().zip(&ss.report.point_determined).any(|(&p, &fixed)| p && fixed) {
            let (max_step, physical) = cursor_step(sk, &points, &radii);
            let followed = solidcraft_sketch::move_linkage_towards(sk, grip, &ss.report, to, max_step, physical, budget, valid);
            #[cfg(test)]
            {
                solves.work = budget.spent();
                solves.cut = budget.exhausted();
                last_drag::set(solves);
            }
            if let Some(limit) = followed {
                return followed_drag(sk, moving, budget.exhausted(), limit);
            }
        }
    }
    // Only success matters to these solves: the degrees of freedom of a sketch with the entity
    // held are not the sketch's. Each is seeded on the last solved state (`last`), so what the
    // constraints pin down keeps the orientation it had there. A failed or wrapping step is
    // undone (a failed solve leaves the step placed). Also returns whether the decomposition ran
    // out of budget.
    // Whether the sketch follows step `t` (with the tangent lines' far ends held, else free).
    let held = |sk: &mut Sketch, last: &Geometry, t: f64, budget: &mut Budget| {
        path.apply(sk, t);
        sk.renew_natural_handles(&natural);
        sk.carry_spline_handles(&carried);
        let kept = keep.as_ref().is_some_and(|keep| {
            let ok = counted_solve(sk, keep, Some(&last.pos), Analysis::StatusOnly, Some(&mut *budget)).ok()
                && !last.sweep_wrapped(sk)
                && !last.shrank(sk);
            if !ok {
                last.restore(sk);
                path.apply(sk, t);
                sk.renew_natural_handles(&natural);
                sk.carry_spline_handles(&carried);
            }
            ok
        });
        kept || counted_solve(sk, &hold, Some(&last.pos), Analysis::StatusOnly, Some(&mut *budget)).ok()
    };
    // How a held solve went (`ok`), judged on the sketch it left, which is put back to `last`
    // unless the step solved.
    let judge = |sk: &mut Sketch, last: &Geometry, ok: bool| {
        // A step that shrank a line to a point only met its constraints without that line.
        let outcome = if !ok || last.shrank(sk) {
            Step::Failed
        } else if last.sweep_wrapped(sk) {
            Step::Wrapped
        } else if last.flung(sk, reach) || as_found.squashed(sk, &[]) {
            Step::Failed
        } else {
            return Step::Solved;
        };
        last.restore(sk);
        outcome
    };
    let mut step = |sk: &mut Sketch, last: &Geometry, t: f64, solves: &mut Solves| {
        let mut own = Budget::full();
        let budget = frame.as_mut().unwrap_or(&mut own);
        let spent = budget.spent();
        let ok = held(sk, last, t, budget);
        solves.count += 1;
        solves.work += budget.spent() - spent;
        solves.cut |= budget.exhausted();
        solves.numeric |= budget.numeric_exhausted();
        judge(sk, last, ok)
    };
    let mut last = Geometry::default();
    last.take(sk);
    // How far along the last solved state is; the first step since it that failed.
    let (mut good, mut failed) = (0.0, None);
    let mut spare = MAX_STEPS;
    // The steps: `k` of `dt` from `base`; once a seed ran out of budget, the rest of the way in
    // short steps.
    let (mut base, mut dt, mut k, mut t) = (0.0, 1.0 / n as f64, 0, 0.0);
    // The `k`-th step from `base`; the last ends exactly at the cursor.
    let at = |base: f64, dt: f64, k: usize| {
        let t = base + dt * k as f64;
        if 1.0 - t < 0.5 * dt { 1.0 } else { t }
    };
    let mut shortened = false;
    let mut wrapped = false;
    let mut out_of_frame = false;
    'walk: while t < 1.0 {
        // A live frame whose numerical solves have done their share takes no more steps: the
        // rest of the way waits for the next frame (`retry`), instead of seconds of held solves
        // in this one, all failing where the geometry can't follow.
        if solves.numeric {
            out_of_frame = true;
            break 'walk;
        }
        if solves.cut && !shortened {
            shortened = true;
            let rest = 1.0 - t;
            let m = steps(rest * short as f64, 1.0);
            (base, dt, k) = (t, rest / m as f64, 0);
        }
        // Past a failed step, every next one starts from the last solved state again and a failed
        // one leaves nothing for the one after. Unless the drag is live (its steps share the
        // frame's budget), the next few are solved at once, one per core, and taken in order as
        // the walk would have solved them one by one: those that fail in a row count as tried,
        // and the first that solves becomes the sketch, so no step is solved twice (#7648). The
        // walk goes on from there, without the seconds of failing solves before it. With one core
        // (and in the browser build) the batch would run one step after another, so the walk
        // solves the steps itself.
        #[cfg(test)]
        let ahead = last_drag::ahead();
        #[cfg(not(test))]
        let ahead = true;
        let batch = ahead_batch();
        if ahead && batch > 1 && !live && failed.is_some() && line_grab.is_none() {
            let next: Vec<f64> =
                (1..=batch).map(|j| at(base, dt, k + j)).scan(false, |done, t| (!std::mem::replace(done, t >= 1.0)).then_some(t)).collect();
            let tried = solidcraft_kernel::map_on_threads(&next, batch, |&t| {
                let mut sk = sk.clone();
                let mut budget = Budget::full();
                let ok = held(&mut sk, &last, t, &mut budget);
                let outcome = judge(&mut sk, &last, ok);
                (outcome, sk, budget.spent(), budget.exhausted() || budget.numeric_exhausted())
            });
            #[cfg(test)]
            last_drag::add_ahead(tried.len());
            let mut used = 0;
            let mut solved = None;
            // A step whose solve ran out of budget, or wrapped, is left to the walk, which knows
            // what to do with it.
            for (outcome, copy, work, _) in tried.into_iter().map_while(|r| r.filter(|r| !r.3)) {
                if matches!(outcome, Step::Wrapped) {
                    break;
                }
                solves.count += 1;
                solves.work += work;
                used += 1;
                if matches!(outcome, Step::Solved) {
                    solved = Some(copy);
                    break;
                }
            }
            if used > 0 {
                k += used;
                t = at(base, dt, k);
                #[cfg(test)]
                last_drag::add_skipped(used - usize::from(solved.is_some()));
                if let Some(copy) = solved {
                    *sk = copy;
                    #[cfg(test)]
                    last_drag::add_taken(1);
                    (good, failed) = (t, None);
                    if t < 1.0 {
                        last.take(sk);
                    }
                }
                continue 'walk;
            }
        }
        k += 1;
        t = at(base, dt, k);
        match step(sk, &last, t, &mut solves) {
            Step::Solved => {
                (good, failed) = (t, None);
                if t < 1.0 {
                    last.take(sk);
                }
                continue;
            }
            Step::Wrapped => {
                wrapped = true;
                failed = None;
                break 'walk;
            }
            Step::Failed => {}
        }
        // Translating both ends can be impossible although a link can rotate. Do not spend
        // the frame walking more impossible pins: optimize the point actually grabbed.
        if line_grab.is_some() {
            failed = Some(t);
            break 'walk;
        }
        if failed.is_none() {
            // Halve the way to the failed step, so the state the next steps start from (and are
            // seeded on) is as close to it as the geometry follows. The shortest move is tried
            // first: geometry that cannot move at all (pinned) costs one solve, not every halving.
            let fine = dt / HALVINGS as f64;
            let mut miss = t;
            let mut first = true;
            while spare > 0 && miss - good > fine && !solves.numeric {
                spare -= 1;
                let mid = if std::mem::take(&mut first) { good + fine } else { 0.5 * (good + miss) };
                match step(sk, &last, mid, &mut solves) {
                    Step::Solved => {
                        good = mid;
                        last.take(sk);
                    }
                    Step::Wrapped => {
                        wrapped = true;
                        break 'walk;
                    }
                    Step::Failed => miss = mid,
                }
            }
            failed = Some(t);
        }
    }
    // First retain held continuation across unreachable stretches of an otherwise reachable
    // path (for example an arm dragged through the hole around its shoulder). If it cannot
    // arrive, optimize the full cursor target without relaxing the design constraints.
    if !wrapped
        && with.is_empty()
        && (matches!(e, Ent::Point(_)) || line_grab.is_some())
        && (failed.is_some() || line_grab.and_then(|g| g.point(sk)).is_some_and(|at| at.dist(to) > 1e-7))
    {
        let (points, radii) = sk.coupled(&hold.points, &hold.radii);
        let (max_step, _) = cursor_step(sk, &points, &radii);
        #[cfg(test)]
        let spent = frame.as_ref().map_or(0, Budget::spent);
        let valid = |a: &Sketch, b: &Sketch| valid(a, b, &[]);
        let followed = match (e, line_grab) {
            (Ent::Point(q), _) => solidcraft_sketch::move_point_towards(sk, q, to, max_step, frame.as_mut(), valid),
            (_, Some(g)) => solidcraft_sketch::move_line_towards(sk, g.curve, g.local, to, max_step, frame.as_mut(), valid),
            _ => false,
        };
        #[cfg(test)]
        if let Some(budget) = &frame {
            solves.work += budget.spent() - spent;
            solves.cut |= budget.exhausted();
        }
        if followed {
            // The correction moved the point on without its carried handles: they follow it
            // there when the sketch still solves with them (a handle may have constraints too)
            // and the carried pose passes the checks every other step passes. Otherwise the
            // whole corrected sketch comes back, its driven dimension values with it.
            if !carried.is_empty() {
                let corrected = sk.clone();
                let seed: Vec<_> = corrected.points.iter().map(|p| p.pos).collect();
                sk.carry_spline_handles(&carried);
                let mut own = Budget::full();
                let budget = frame.as_mut().unwrap_or(&mut own);
                let solved = counted_solve(sk, &hold, Some(&seed), Analysis::StatusOnly, Some(budget)).ok();
                if !(solved && valid(&corrected, sk)) {
                    *sk = corrected;
                }
            }
            #[cfg(test)]
            last_drag::set(solves);
            return followed_drag(sk, moving, out_of_frame || frame.as_ref().is_some_and(Budget::exhausted), Vec::new());
        }
    }
    #[cfg(test)]
    last_drag::set(solves);
    let left = match failed {
        // The failed step is left placed for the edit's solve, seeded on the last solved state.
        Some(t) => {
            path.apply(sk, t);
            Left::MovedFrom(last)
        }
        None if good > 0.0 => Left::Solved,
        None => Left::Unsolved,
    };
    // The next frame goes on only from progress: a grab that can't move asks for no more.
    (Dragged { reached: good, moving, line_grab, retry: out_of_frame && good > 0.0, collapse_limit: Vec::new() }, left)
}

/// Release re-evaluates the model without writing the refined coordinates
/// back to the document. A subsequent gesture can therefore see two solved
/// versions of the same pose. Compare in scratch space only. The cursor
/// still builds and validates its own system on the actual edit.
fn same_linkage_pose(stored: &Sketch, evaluated: &Sketch) -> bool {
    if stored == evaluated {
        return true;
    }
    // Match the cursor's position stopping distance, below the solver's
    // acceptance threshold. Keep locked coordinates and driving data exact.
    const ROUNDING: f64 = 1e-7;
    let mut pose = stored.clone();
    for ((p, q), locked) in pose.points.iter_mut().zip(&evaluated.points).zip(stored.locked_points()) {
        if !locked && p.pos.dist(q.pos) < ROUNDING {
            p.pos = q.pos;
        }
    }
    for (a, b) in pose.constraints.iter_mut().zip(&evaluated.constraints) {
        if a.driven
            && b.driven
            && let (Some(x), Some(y)) = (a.kind.value(), b.kind.value())
            && (x - y).abs() < ROUNDING
        {
            a.kind.set_value(y);
        }
    }
    pose == *evaluated
}

#[test]
fn only_lines_guarded_by_the_linkage_skip_the_relative_squash_check() {
    let mut sk = Sketch::new();
    let guarded = sk.add_line(Vec2::ZERO, Vec2::X * 10., None, None, None).unwrap();
    let other = sk.add_line(Vec2::Y, Vec2::Y + Vec2::X * 10., None, None, None).unwrap();
    let mut start = Geometry::default();
    start.take(&sk);
    let end = sk.curves[guarded].kind.ends().unwrap().1;
    sk.points[end].pos.x = 0.005;
    assert!(start.squashed(&sk, &[]));
    assert!(!start.squashed(&sk, &[guarded]));
    let end = sk.curves[other].kind.ends().unwrap().1;
    sk.points[end].pos.x = 0.005;
    assert!(start.squashed(&sk, &[guarded]));
}

#[test]
fn pose_matching_keeps_locks_and_driving_values_exact() {
    let mut stored = Sketch::new();
    let p = stored.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    stored.add_constraint(ConstraintKind::Distance { p: 0, q: p, value: 10.0 }, None).unwrap();
    let mut evaluated = stored.clone();
    evaluated.points[p].pos.y = 1e-9;
    assert!(same_linkage_pose(&stored, &evaluated));
    evaluated.points[p].pos.y = 1e-5;
    assert!(!same_linkage_pose(&stored, &evaluated));
    evaluated.points[p].pos.y = 0.0;
    evaluated.points[0].pos.y = 1e-9;
    assert!(!same_linkage_pose(&stored, &evaluated));
    evaluated.points[0].pos.y = 0.0;
    evaluated.constraints[0].kind.set_value(10.0 + 1e-9);
    assert!(!same_linkage_pose(&stored, &evaluated));
    stored.constraints[0].driven = true;
    evaluated.constraints[0].driven = true;
    assert!(same_linkage_pose(&stored, &evaluated));
}

/// The held solves of one drag: how many, their shared work (including cursor correction),
/// and whether it ran out of budget.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Solves {
    pub count: usize,
    pub work: usize,
    pub cut: bool,
    /// The frame's numerical solves have done their share ([`Budget::numeric_exhausted`]).
    pub numeric: bool,
}

/// How many steps past a failed one a drag that isn't live solves at once: one per core, at most
/// [`AHEAD`]. The browser build has one thread: there a batch would solve its steps one after
/// another, also those the walk never needs.
fn ahead_batch() -> usize {
    #[cfg(target_arch = "wasm32")]
    return 1;
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(AHEAD)
}

/// One live frame's decomposition budget (smaller in tests that set one).
fn frame_budget() -> Budget {
    #[cfg(test)]
    if let Some(work) = last_drag::frame_work() {
        return Budget::new(work);
    }
    #[cfg(test)]
    if let Some(work) = last_drag::frame_numeric() {
        return Budget::frame().with_numeric(work);
    }
    Budget::frame()
}

/// What the last drag on this thread did, and a frame budget for tests to set.
#[cfg(test)]
pub(super) mod last_drag {
    use std::cell::Cell;

    use super::Solves;

    thread_local! {
        static LAST: Cell<Solves> = const { Cell::new(Solves { count: 0, work: 0, cut: false, numeric: false }) };
        static FRAME: Cell<Option<usize>> = const { Cell::new(None) };
        static NUMERIC: Cell<Option<usize>> = const { Cell::new(None) };
        static AHEAD: Cell<bool> = const { Cell::new(true) };
        static SKIPPED: Cell<usize> = const { Cell::new(0) };
        static AHEAD_SOLVED: Cell<usize> = const { Cell::new(0) };
        static TAKEN: Cell<usize> = const { Cell::new(0) };
    }

    pub fn set(s: Solves) {
        LAST.with(|c| c.set(s));
    }

    /// The held solves of the last drag.
    pub fn get() -> Solves {
        LAST.with(Cell::get)
    }

    pub fn frame_work() -> Option<usize> {
        FRAME.with(Cell::get)
    }

    /// Restores the frame budget when dropped, also when the test panics.
    struct Restore(Option<usize>);

    impl Drop for Restore {
        fn drop(&mut self) {
            FRAME.with(|c| c.set(self.0));
        }
    }

    /// Run `f` with live frames given `work` units of decomposition budget.
    pub fn with_frame_work<R>(work: usize, f: impl FnOnce() -> R) -> R {
        let _restore = Restore(FRAME.with(|c| c.replace(Some(work))));
        f()
    }

    pub fn frame_numeric() -> Option<usize> {
        NUMERIC.with(Cell::get)
    }

    /// Restores the numerical allowance when dropped, also when the test panics.
    struct RestoreNumeric(Option<usize>);

    impl Drop for RestoreNumeric {
        fn drop(&mut self) {
            NUMERIC.with(|c| c.set(self.0));
        }
    }

    /// Run `f` with live frames given `work` units for their numerical solves.
    pub fn with_frame_numeric<R>(work: usize, f: impl FnOnce() -> R) -> R {
        let _restore = RestoreNumeric(NUMERIC.with(|c| c.replace(Some(work))));
        f()
    }

    pub fn ahead() -> bool {
        AHEAD.with(Cell::get)
    }

    /// Failed steps taken as tried from the steps solved at once, since the last call.
    pub fn skipped() -> usize {
        SKIPPED.with(|c| c.replace(0))
    }

    pub fn add_skipped(n: usize) {
        SKIPPED.with(|c| c.set(c.get() + n));
    }

    /// Steps solved at once past a failed one, and those of them that solved and became the
    /// sketch, since the last call.
    pub fn ahead_counts() -> (usize, usize) {
        (AHEAD_SOLVED.with(|c| c.replace(0)), TAKEN.with(|c| c.replace(0)))
    }

    pub fn add_ahead(n: usize) {
        AHEAD_SOLVED.with(|c| c.set(c.get() + n));
    }

    pub fn add_taken(n: usize) {
        TAKEN.with(|c| c.set(c.get() + n));
    }

    /// Restores solving steps ahead when dropped, also when the test panics.
    struct RestoreAhead(bool);

    impl Drop for RestoreAhead {
        fn drop(&mut self) {
            AHEAD.with(|c| c.set(self.0));
        }
    }

    /// Run `f` with every step of a drag solved one by one, as before steps were solved ahead.
    pub fn one_by_one<R>(f: impl FnOnce() -> R) -> R {
        let _restore = RestoreAhead(AHEAD.with(|c| c.replace(false)));
        f()
    }
}

/// How one held solve of a drag went.
enum Step {
    Solved,
    Failed,
    /// Solved, but it swept an arc through its own start.
    Wrapped,
}

/// How far a drag got.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Dragged {
    /// The part of the way from where it was grabbed to the cursor the geometry followed (0..1).
    pub reached: f64,
    /// The points the drag moves (not the fixed ones it holds), where they were before it.
    pub moving: Vec<(usize, Vec2)>,
    pub line_grab: Option<LineGrab>,
    /// Cursor work stopped at its budget after making progress; another frame can continue.
    pub retry: bool,
    pub collapse_limit: Vec<usize>,
}

impl Dragged {
    /// Where the grab went on its way from `from` to `to`: moved as the moving point that got
    /// furthest toward `to` moved. A selection part of which is held back (a rectangle with a
    /// corner on the origin) has its free part follow the pointer; the average of all its points
    /// lagged the grab, and the next frame's catch-up took the free part past the pointer.
    pub(super) fn at(&self, sk: &Sketch, from: Vec2, to: Vec2) -> Vec2 {
        if let Some(at) = self.line_grab.and_then(|g| g.point(sk)) {
            return at;
        }
        let d = to - from;
        let furthest = self.moving.iter().filter_map(|&(q, was)| Some(sk.point(q)? - was)).max_by(|a, b| a.dot(d).total_cmp(&b.dot(d)));
        from + furthest.unwrap_or(Vec2::ZERO)
    }
}

/// The grabbed position in a line's frame, retained through rotation and constraint correction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LineGrab {
    curve: usize,
    a: usize,
    b: usize,
    local: Vec2,
}

impl LineGrab {
    fn new(sk: &Sketch, e: Ent, from: Vec2) -> Option<Self> {
        let Ent::Curve(curve) = e else { return None };
        let CurveKind::Line { a, b } = sk.curves.get(curve)?.kind else { return None };
        let pa = sk.point(a)?;
        let d = sk.point(b)? - pa;
        let len2 = d.dot(d);
        if !(len2 > 1e-18) {
            return None;
        }
        Some(Self { curve, a, b, local: Vec2::new((from - pa).dot(d) / len2, d.cross(from - pa) / len2) })
    }

    fn point(self, sk: &Sketch) -> Option<Vec2> {
        let a = sk.point(self.a)?;
        let d = sk.point(self.b)? - a;
        Some(a + d * self.local.x + Vec2::new(-d.y, d.x) * self.local.y)
    }
}

/// The geometry a step changes (point positions; curves, for radii and the arc ends a solve
/// may swap) and what the driven dimensions read there ([`DrivenReadings`]), kept to undo a step.
/// Its buffers are reused from step to step.
#[derive(Default)]
pub(in crate::cmd) struct Geometry {
    pub(super) pos: Vec<Vec2>,
    curves: Vec<(CurveKind, bool)>,
    /// Closed-group text/pattern metadata synced by `solve_inner`: captured only when groups carry
    /// texts or patterns so a rejected drag step restores them without leaving stale mutations.
    group_sync: Option<(Vec<solidcraft_sketch::SketchPattern>, Vec<solidcraft_sketch::Constraint>, Vec<solidcraft_sketch::Link>)>,
    driven: DrivenReadings,
}

impl Geometry {
    pub(super) fn take(&mut self, sk: &Sketch) {
        self.pos.clear();
        self.pos.extend(sk.points.iter().map(|p| p.pos));
        self.curves.clear();
        self.curves.extend(sk.curves.iter().map(|c| (c.kind.clone(), c.reversed)));
        if sk.groups.iter().any(|b| !b.is_open() && (!b.texts.is_empty() || !b.patterns.is_empty())) {
            self.group_sync = Some((sk.patterns.clone(), sk.constraints.clone(), sk.links.clone()));
        } else {
            self.group_sync = None;
        }
        self.driven.take(sk);
    }

    pub(super) fn restore(&self, sk: &mut Sketch) {
        for (p, at) in sk.points.iter_mut().zip(&self.pos) {
            p.pos = *at;
        }
        for (c, (kind, reversed)) in sk.curves.iter_mut().zip(&self.curves) {
            c.kind = kind.clone();
            c.reversed = *reversed;
        }
        if let Some((patterns, constraints, links)) = &self.group_sync {
            sk.patterns.clone_from(patterns);
            sk.constraints.clone_from(constraints);
            sk.links.clone_from(links);
        }
        self.driven.restore(sk);
    }

    /// Did the step press a line to (nearly) no length: under 1/1000 of what it had when this
    /// geometry was taken? A line with no length has no direction left for the constraints on
    /// it, so an end dragged past the point where its line would have to turn over stops there.
    /// The linkage solver bounds each step of its Equal lines and checks
    /// an absolute floor. A relative floor would stop long links too soon.
    fn squashed(&self, sk: &Sketch, guarded: &[usize]) -> bool {
        self.curves.iter().enumerate().any(|(i, (kind, _))| {
            let CurveKind::Line { a, b } = *kind else { return false };
            let (Some(a0), Some(b0)) = (self.pos.get(a), self.pos.get(b)) else { return false };
            let before = a0.dist(*b0);
            before > 1e-3 && sk.point(a).zip(sk.point(b)).is_some_and(|(a1, b1)| a1.dist(b1) < before * 1e-3) && !guarded.contains(&i)
        })
    }

    /// Did the step throw some point further than `reach` (or to no number at all)?
    fn flung(&self, sk: &Sketch, reach: f64) -> bool {
        sk.points.iter().zip(&self.pos).any(|(p, was)| !(p.pos.dist(*was) <= reach))
    }

    /// Did the step drive some arc's end through its start: the sweep jumped through 0 / a full
    /// turn, or ran from clear of them onto one? An arc already that close may still move.
    /// Measured on the arc's ends as they were before the step (a solve may swap them).
    ///
    /// A sweep that changed by half a turn is the arc mirrored across its chord (a quarter arc
    /// read from its old ends now sweeps three quarters): it jumped as well. Solved exactly, that
    /// change is exactly half a turn, so it is compared within `SWEEP_EPS`: compared with `>`
    /// alone, whether a fillet may be dragged through to the other side of its corner hung on
    /// the rounding the solve stopped at.
    fn sweep_wrapped(&self, sk: &Sketch) -> bool {
        let was = |q: usize| self.pos.get(q).copied();
        let now = |q: usize| sk.point(q);
        let clear = |s: f64| (SWEEP_EPS..=TAU - SWEEP_EPS).contains(&s);
        self.curves.iter().any(|(kind, _)| {
            let CurveKind::Arc { c, a, b } = *kind else { return false };
            let (Some(s0), Some(s1)) = (sweep(was(c), was(a), was(b)), sweep(now(c), now(a), now(b))) else { return false };
            (s1 - s0).abs() >= PI - SWEEP_EPS || (clear(s0) && !clear(s1))
        })
    }

    /// Did the step shrink a line or circle to a point (from longer or wider than `SHRINK_FROM`
    /// to under `SHRINK_TO`)? A line with no length has no direction left, so its horizontal,
    /// parallel or point-on-line constraints hold anything: a solve took that to put a point it
    /// couldn't reach on the line, and the construction line it was on vanished (#9062).
    fn shrank(&self, sk: &Sketch) -> bool {
        let was = |q: usize| self.pos.get(q).copied();
        self.curves.iter().zip(&sk.curves).any(|((kind, _), now)| match (kind, &now.kind) {
            (CurveKind::Line { a, b }, _) => match (was(*a).zip(was(*b)), sk.point(*a).zip(sk.point(*b))) {
                (Some((a0, b0)), Some((a1, b1))) => a0.dist(b0) > SHRINK_FROM && !(a1.dist(b1) >= SHRINK_TO),
                _ => false,
            },
            (CurveKind::Circle { r: r0, .. }, CurveKind::Circle { r: r1, .. }) => *r0 > SHRINK_FROM && !(*r1 >= SHRINK_TO),
            _ => false,
        })
    }
}

/// The centre and the free ends of `e`, a circle or arc whose radius can't change while its
/// centre stays where it is: a radius or diameter dimension on it, an Equal to a dimensioned
/// circle, or anything else the constraints determine it by. `None` for a free radius (the edge
/// drag sets it), a centre that can't move, and other entities.
fn held_radius(sk: &Sketch, e: Ent) -> Option<(usize, Vec<usize>)> {
    let Ent::Curve(c) = e else { return None };
    let (centre, mut ends) = match sk.curves.get(c)?.kind {
        CurveKind::Circle { c: centre, .. } => (centre, Vec::new()),
        CurveKind::Arc { c: centre, a, b } => (centre, vec![a, b]),
        _ => return None,
    };
    if sk.curve_locked(c) || sk.point_locked(centre) {
        return None;
    }
    let driving = || sk.constraints.iter().filter(|k| !k.driven).map(|k| &k.kind);
    let dimensioned = driving().any(|k| matches!(*k, ConstraintKind::Radius { c: of, .. } | ConstraintKind::Diameter { c: of, .. } if of == c));
    // Without a dimension, the rank is compared only when something can hold the radius at all.
    let bound = || {
        ends.iter().any(|&q| sk.point_locked(q))
            || driving().any(|k| k.indices().1.contains(&c) || sk.constraint_points(k).iter().any(|p| ends.contains(p)))
    };
    if !(dimensioned || (bound() && radius_determined(sk, c, centre))) {
        return None;
    }
    ends.retain(|&q| !sk.point_locked(q));
    Some((centre, ends))
}

/// Whether the constraints determine the radius of circle or arc `c` with its centre held: a
/// radius dimension added to them then takes no degree of freedom away.
fn radius_determined(sk: &Sketch, c: usize, centre: usize) -> bool {
    let hold = Hold { points: vec![centre], radii: Vec::new() };
    let mut probe = sk.clone();
    let before = counted_solve(&mut probe, &hold, None, Analysis::Freedom, None);
    let Some(value) = probe.radius(c) else { return false };
    if !before.ok() || probe.add_constraint(ConstraintKind::Radius { c, value }, None).is_err() {
        return false;
    }
    let after = counted_solve(&mut probe, &hold, None, Analysis::Freedom, None);
    after.ok() && after.dof == before.dof
}

/// The held solves dragging `e` from `from` to `to` takes (0 when it cannot move): the plan
/// `drag_entity` runs, for tests.
#[cfg(test)]
pub(super) fn drag_steps(sk: &Sketch, e: Ent, from: Vec2, to: Vec2) -> usize {
    prepare(sk, e, &[], from, to).map_or(0, |(_, _, n, _)| n)
}

/// A drag's path, what its solves hold and its number of steps (and of short steps, see
/// `SHORT_STEP_FRACTION`), or `None` if it cannot move.
/// `hold` plus the far ends of the tangent lines a lone dragged point ends (not locked ones, nor the
/// point itself), or `None` when there are none.
fn keep_line_ends(sk: &Sketch, e: Ent, with: &[Ent], hold: &Hold) -> Option<Hold> {
    let Ent::Point(q) = e else { return None };
    if !with.is_empty() {
        return None;
    }
    let locked = sk.locked_points();
    let mut keep = hold.clone();
    // Only lines tangent to a curve: there the far end is what the solver chose to move, where a
    // free curve could take the change. Other drags keep their one solve a frame.
    let tangent = |line: usize| sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Tangent { a, b } if a == line || b == line));
    for (i, c) in sk.curves.iter().enumerate() {
        if let CurveKind::Line { a, b } = c.kind {
            if !tangent(i) {
                continue;
            }
            let far = if a == q {
                b
            } else if b == q {
                a
            } else {
                continue;
            };
            if far != q && !locked.get(far).copied().unwrap_or(true) && !keep.points.contains(&far) {
                keep.points.push(far);
            }
        }
    }
    (keep.points.len() > hold.points.len()).then_some(keep)
}

fn prepare(sk: &Sketch, e: Ent, with: &[Ent], from: Vec2, to: Vec2) -> Option<(Path, Hold, usize, usize)> {
    if !(from.is_finite() && to.is_finite()) {
        return None;
    }
    let (path, hold) = if with.is_empty() { plan(sk, e, from, to)? } else { plan_group(sk, e, with, to - from)? };
    let n = step_count(sk, &hold, path.length(), STEP_FRACTION);
    let short = step_count(sk, &hold, path.length(), SHORT_STEP_FRACTION);
    Some((path, hold, n, short))
}

/// A cap on the steps `drag_entity` takes on this thread, for tests that measure what fewer
/// steps keep (the planned count, `drag_steps`, is not capped).
#[cfg(test)]
pub(super) mod step_cap {
    use std::cell::Cell;

    thread_local! {
        static CAP: Cell<usize> = const { Cell::new(super::MAX_STEPS) };
    }

    pub fn get() -> usize {
        CAP.with(Cell::get)
    }

    /// Restores the cap when dropped, also when the test panics.
    struct Restore(usize);

    impl Drop for Restore {
        fn drop(&mut self) {
            CAP.with(|c| c.set(self.0));
        }
    }

    /// Run `f` with drags split into at most `cap` steps (at least one).
    pub fn with<R>(cap: usize, f: impl FnOnce() -> R) -> R {
        let _restore = Restore(CAP.with(|c| c.replace(cap.max(1))));
        f()
    }
}

/// Steps of at most `step` covering `length`: at least one, at most `MAX_STEPS`.
fn steps(length: f64, step: f64) -> usize {
    let n = (length / step).ceil();
    if n.is_finite() && n >= 1.0 { (n as usize).min(MAX_STEPS) } else { 1 }
}

/// The dragged geometry's path and what the solves hold, or `None` if it cannot move.
fn plan(sk: &Sketch, e: Ent, from: Vec2, to: Vec2) -> Option<(Path, Hold)> {
    let mut hold = Hold::default();
    let path = match e {
        Ent::Point(q) => {
            if sk.point_locked(q) {
                return None;
            }
            hold.points.push(q);
            let at = sk.point(q)?;
            Path::Slide { pts: vec![(q, at)], d: to - at }
        }
        Ent::Curve(c) => {
            if sk.curve_locked(c) {
                return None;
            }
            let kind = sk.curves.get(c).map(|x| x.kind.clone())?;
            let locked = sk.locked_points();
            let free = |q: &usize| !locked.get(*q).copied().unwrap_or(true);
            // A cursor on the centre leaves the radius as it is.
            let radius_to = |o: Vec2, r: f64| Some(o.dist(to)).filter(|x| *x > 1e-9).unwrap_or(r);
            // A curvature-continuous round sizes as an arc does, about its corner: the point of it
            // under the cursor stays there.
            if let Some(round) = kind.lead_in() {
                let o = sk.point(round.corner)?;
                let reach = sk.point(round.ends()[0])?.dist(o);
                let grabbed = from.dist(o);
                if reach <= 1e-9 || grabbed <= 1e-9 {
                    return None;
                }
                hold.points.extend(round.sides);
                hold.points.push(round.corner);
                let ends = round.sides.into_iter().filter(free).filter_map(|q| Some((q, (sk.point(q)? - o) * (1.0 / reach)))).collect();
                return Some((Path::ArcRadius { o, ends, from: reach, to: reach * radius_to(o, grabbed) / grabbed }, hold));
            }
            match kind {
                CurveKind::Circle { c: cc, r } => {
                    let to_r = sk.point(cc).map_or(r, |o| radius_to(o, r));
                    hold.points.push(cc);
                    hold.radii.push(c);
                    Path::Radius { c, from: r, to: to_r }
                }
                CurveKind::Arc { c: cc, a, b } => {
                    let o = sk.point(cc)?;
                    let r = sk.radius(c).unwrap_or(0.0);
                    hold.points.extend([cc, a, b]);
                    let ends = [a, b].into_iter().filter(free).filter_map(|q| Some((q, (sk.point(q)? - o).normalized()?))).collect();
                    Path::ArcRadius { o, ends, from: r, to: radius_to(o, r) }
                }
                CurveKind::Ellipse { c: cc, m, r } => {
                    // Grabbed on the outline: the minor radius follows (the major stays).
                    let (o, pm) = (sk.point(cc)?, sk.point(m)?);
                    let u = (pm - o).normalized().unwrap_or(Vec2::X);
                    let minor = u.cross(to - o).abs();
                    hold.points.extend([cc, m]);
                    hold.radii.push(c);
                    Path::Radius { c, from: r, to: if minor > 1e-9 { minor } else { r } }
                }
                CurveKind::Conic { a, b, apex, rho } => {
                    // Grabbed on the curve itself: its fullness (`rho`) follows the drag, the
                    // way an ellipse's outline changes its minor radius rather than sliding the
                    // ellipse. `a`, `b` and the apex (the tangent intersection, dragged
                    // separately as an ordinary point) stay where they are.
                    let (pa, px, pb) = (sk.point(a)?, sk.point(apex)?, sk.point(b)?);
                    hold.points.extend([a, b, apex]);
                    let to_rho = conic_rho_from_point(pa, px, pb, to);
                    let cs = mirror_images(sk, c);
                    // An image that is fixed, projected or a pattern's copy keeps its shape, and so
                    // does the conic that mirrors it.
                    let copied = |id: &String| sk.patterns.iter().flat_map(|p| &p.instances).any(|i| i.curves.contains(id));
                    if cs.iter().any(|&c| sk.curve_locked(c) || sk.curves.get(c).is_some_and(|x| copied(&x.id))) {
                        return None;
                    }
                    Path::ConicRho { cs, from: rho, to: to_rho }
                }
                k => {
                    // Lines and splines slide with the cursor. An ellipse's construction axis
                    // takes the ellipse and the other axis along, keeping their sizes, as a
                    // rectangle's diagonal does through the corners it shares with the edges.
                    let mut ids = k.point_ids();
                    // Whichever axes are left: one may have been deleted.
                    if let Some((e, major, minor)) = (0..sk.curves.len()).find_map(|e| {
                        let (major, minor) = sk.ellipse_axis_lines(e)?;
                        (major.is_some_and(|(l, _)| l == c) || minor.is_some_and(|(l, ..)| l == c)).then_some((e, major, minor))
                    }) && let Some(kind) = sk.curves.get(e).map(|x| &x.kind)
                    {
                        ids.extend(kind.point_ids());
                        ids.extend(major.map(|(_, q)| q));
                        ids.extend(minor.into_iter().flat_map(|(_, n1, n2)| [n1, n2]));
                        hold.radii.push(e);
                    }
                    ids.sort_unstable();
                    ids.dedup();
                    let pts = ids.iter().filter(|q| free(q)).filter_map(|&q| Some((q, sk.point(q)?))).collect();
                    hold.points.extend(ids);
                    Path::Slide { pts, d: to - from }
                }
            }
        }
    };
    Some((path, hold))
}

/// Whether point `p` lies on line `l`.
fn on_line(sk: &Sketch, p: usize, l: usize) -> bool {
    let Some(&CurveKind::Line { a, b }) = sk.curves.get(l).map(|x| &x.kind) else { return false };
    let (Some(p), Some(a), Some(b)) = (sk.point(p), sk.point(a), sk.point(b)) else { return false };
    let flat = |v: Vec2| Vec3::new(v.x, v.y, 0.0);
    a != b && cad_geom::vec_geom::line_point_distance(flat(a), flat(b) - flat(a), flat(p)) < 1e-6
}

/// Conic `c` and the conics that mirror it, directly or through another image. `sketch.mirror`
/// ties their points with Symmetric constraints, but `rho` is not a point the solver moves, so
/// whatever reshapes one of them has to give the others the same `rho`.
fn mirror_images(sk: &Sketch, c: usize) -> Vec<usize> {
    let conic = |i: usize| match sk.curves.get(i).map(|x| &x.kind) {
        Some(&CurveKind::Conic { a, b, apex, .. }) => Some((a, b, apex)),
        _ => None,
    };
    let mut tied = std::collections::HashSet::new();
    for k in &sk.constraints {
        if let ConstraintKind::Symmetric { p, q, l } = k.kind {
            tied.insert((p, q, l));
            tied.insert((q, p, l));
        }
    }
    let mut lines: Vec<usize> = tied.iter().map(|t| t.2).collect();
    lines.sort_unstable();
    lines.dedup();
    let mut found = vec![c];
    let mut next = 0;
    while let Some(&x) = found.get(next) {
        next += 1;
        let Some((a, b, apex)) = conic(x) else { continue };
        for d in 0..sk.curves.len() {
            let Some((a2, b2, apex2)) = conic(d) else { continue };
            // Two conics on the same three points are no images of each other.
            let same = apex == apex2 && ((a == a2 && b == b2) || (a == b2 && b == a2));
            // A point on the mirror line is its own image, so the two conics share it.
            let mirrored = !same
                && !found.contains(&d)
                && lines.iter().any(|&l| {
                    let image = |u: usize, v: usize| tied.contains(&(u, v, l)) || (u == v && on_line(sk, u, l));
                    image(apex, apex2) && ((image(a, a2) && image(b, b2)) || (image(a, b2) && image(b, a2)))
                });
            if mirrored {
                found.push(d);
            }
        }
    }
    found
}

/// A selection dragged by one of its entities (`e`, the rest `with`): every free point of all of
/// them slides by `d` and the solves hold them all (circles and ellipses keep their radii, an
/// ellipse's axis brings its ellipse), so the selection moves as one instead of its free ends
/// trailing behind the grabbed entity.
fn plan_group(sk: &Sketch, e: Ent, with: &[Ent], d: Vec2) -> Option<(Path, Hold)> {
    let mut hold = Hold::default();
    for e in std::iter::once(&e).chain(with) {
        match *e {
            Ent::Point(q) => hold.points.push(q),
            Ent::Curve(c) => {
                let Some(kind) = sk.curves.get(c).map(|x| &x.kind) else { continue };
                hold.points.extend(kind.point_ids());
                if matches!(kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. }) {
                    hold.radii.push(c);
                }
                // An ellipse's axis takes the ellipse and the other axis along, as it does dragged
                // alone (see `plan`).
                if let Some(e) = sk.ellipse_of_axis(c)
                    && let (Some(kind), Some((major, minor))) = (sk.curves.get(e).map(|x| &x.kind), sk.ellipse_axis_lines(e))
                {
                    hold.points.extend(kind.point_ids());
                    hold.points.extend(major.map(|(_, q)| q));
                    hold.points.extend(minor.into_iter().flat_map(|(_, n1, n2)| [n1, n2]));
                    hold.radii.push(e);
                }
            }
        }
    }
    hold.points.sort_unstable();
    hold.points.dedup();
    hold.radii.sort_unstable();
    hold.radii.dedup();
    let locked = sk.locked_points();
    let pts: Vec<(usize, Vec2)> =
        hold.points.iter().filter(|q| !locked.get(**q).copied().unwrap_or(true)).filter_map(|&q| Some((q, sk.point(q)?))).collect();
    if pts.is_empty() {
        return None;
    }
    Some((Path::Slide { pts, d }, hold))
}

/// Steps for a move of `length`: enough that none is longer than `fraction` of the smallest
/// size of the geometry the solve moves with what it holds (at least `MIN_STEP`), at most
/// `MAX_STEPS`. A move short next to every size in the sketch (a normal mouse frame) is one
/// step, found without grouping the sketch.
fn step_count(sk: &Sketch, hold: &Hold, length: f64, fraction: f64) -> usize {
    let step = |size: f64| (size * fraction).max(MIN_STEP);
    if length <= step(smallest_size(sk, hold, None).0) {
        return 1;
    }
    let (points, radii) = sk.coupled(&hold.points, &hold.radii);
    steps(length, step(smallest_size(sk, hold, Some(Group { points: &points, radii: &radii })).0))
}

/// What a solve moves together: per point and per curve radius.
#[derive(Clone, Copy)]
struct Group<'a> {
    points: &'a [bool],
    radii: &'a [bool],
}

impl Group<'_> {
    /// Does an entity with these points and curves belong to the group?
    fn has(&self, points: &[usize], curves: &[usize]) -> bool {
        let any = |flags: &[bool], ids: &[usize]| ids.iter().any(|i| flags.get(*i).copied().unwrap_or(false));
        any(self.points, points) || any(self.radii, curves)
    }
}

/// The size of the sketch: the diagonal of its points' box and its circles' diameters.
fn extent(sk: &Sketch) -> f64 {
    let (lo, hi) = sk
        .points
        .iter()
        .map(|p| p.pos)
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
            (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
        });
    let radius = sk
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } => Some(r.abs()),
            _ => None,
        })
        .filter(|r| r.is_finite())
        .fold(0.0, f64::max);
    let diagonal = if lo.x <= hi.x { lo.dist(hi) } else { 0.0 };
    diagonal + 2.0 * radius
}

/// The smallest size that can make a constrained shape take another solution (of the geometry
/// in `group`, or of the whole sketch), or infinity when there is none: every length the
/// constraints hold. That is driving length dimensions (offsets along an axis or from a line
/// too: the solver holds their size, either side), radii and the current lengths of lines held
/// equal to another (a link's length can come from an Equal as well as a dimension). A line that
/// only keeps a direction (a rectangle's side) holds no length: it may pass through zero and turn
/// over, so it does not shrink the steps. Nor does a distance between two held points (the
/// dragged line's own length): held geometry moves as one. A circle's radius counts when the
/// solve moves the radius itself (not merely its centre).
/// Return the minimum both including and excluding Equal lines. The live
/// linkage predictor limits those lines individually as their lengths vary.
fn smallest_size(sk: &Sketch, hold: &Hold, group: Option<Group>) -> (f64, f64) {
    // Point lists are built only to test a size smaller than the smallest so far against the
    // group; without a group nothing is built.
    let in_group = |points: &dyn Fn() -> Vec<usize>, curves: &[usize]| group.is_none_or(|g| g.has(&points(), curves));
    // A radius is the circle's own variable, or (an arc's) the distance between its points.
    let radius_in_group = |c: usize| match sk.curves.get(c).map(|x| &x.kind) {
        Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. }) => in_group(&Vec::new, &[c]),
        Some(k) => in_group(&|| k.point_ids(), &[]),
        None => false,
    };
    let line_length = |l: usize| super::line_pts(sk, l).map(|(a, b)| a.dist(b));
    let points = |k: &ConstraintKind| sk.constraint_points(k);
    let mut equal = f64::INFINITY;
    let mut min = f64::INFINITY;
    let mut take = |size: f64, counts: &dyn Fn() -> bool| {
        let size = size.abs();
        if size.is_finite() && size > 1e-9 && size < min && counts() {
            min = size;
        }
    };
    for k in sk.constraints.iter().filter(|k| !k.driven).map(|k| &k.kind) {
        match *k {
            ConstraintKind::Equal { a, b } => {
                if let Some(v) = line_length(a).into_iter().chain(line_length(b)).reduce(f64::min)
                    && v > 1e-9
                    && v < equal
                    && in_group(&|| points(k), &[])
                {
                    equal = v;
                }
            }
            // The live linkage predictor limits only lines held equal to lines.
            ConstraintKind::EqualLineArc { a, b } => {
                if let Some(v) = line_length(a).into_iter().chain(line_length(b)).reduce(f64::min) {
                    take(v, &|| in_group(&|| points(k), &[]));
                }
            }
            ConstraintKind::Radius { c, value } => take(value, &|| radius_in_group(c)),
            ConstraintKind::Diameter { c, value } => take(value / 2.0, &|| radius_in_group(c)),
            _ => {
                if let Some(v) = driving_length(k) {
                    // Held points move as one: a length between them never changes.
                    take(v, &|| {
                        let pts = points(k);
                        !pts.iter().all(|p| hold.points.contains(p)) && in_group(&|| pts.clone(), &k.indices().1)
                    });
                }
            }
        }
    }
    for c in 0..sk.curves.len() {
        if let Some(r) = sk.radius(c) {
            take(r, &|| radius_in_group(c));
        }
    }
    (min.min(equal), min)
}

/// The length a driving dimension sets (a linear diameter's radius), if it sets one.
fn driving_length(k: &ConstraintKind) -> Option<f64> {
    if k.is_angle() {
        return None;
    }
    let v = k.value()?;
    Some(if matches!(k, ConstraintKind::LinearDiameter { .. }) { v / 2.0 } else { v })
}

/// Counter-clockwise sweep (radians, `[0, 2π)`) from `a` to `b` about `c`.
fn sweep(c: Option<Vec2>, a: Option<Vec2>, b: Option<Vec2>) -> Option<f64> {
    let (o, pa, pb) = (c?, a?, b?);
    Some(((pb - o).angle() - (pa - o).angle()).rem_euclid(TAU))
}
