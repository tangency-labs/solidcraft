//! A parallel projection onto a face that goes on past the face's edges, on the face's own
//! surface continued, until the projected curve ends: [`project_past_face`].
//!
//! The projection onto the face ([`create_parallel_projection_curves`] on that face) is cut
//! where it leaves the face. Here the same curve is also projected onto the face's surface
//! extended past every side of its box ([`Surface::extended_sides`], `Natural`: an analytic
//! widened as itself, a B-spline continued on its own boundary spans), untrimmed. Each piece on
//! the face lies on one of those curves (over the face's box the extension is the surface,
//! bit for bit); that curve, from the piece on to either side, is the piece continued.
//!
//! It is followed only as far as the projection keeps to the side of the surface it met the
//! face on. Where the projecting direction grazes the surface (a fold: the surface turns away
//! seen along the projection, as a cylinder at its outline), the projected curve turns back
//! along the source, onto the far side; it stops there. The fold is found on the curve alone:
//! the projected curve is `P(t) = C(u(t)) + v(t) d` (`C` the source, `d` the direction), so
//! its tangent square to `d` is `C'(u) u'(t)` made square to `d`, and it reverses exactly where
//! `u'` changes sign, passing through zero there. It is sampled for a reversal between
//! neighbours and bisected; a source that itself turns sharply between two samples reverses it
//! too, but the projection still runs the way the source does past it, where past a fold it runs
//! back along it: that tells the two apart ([`Seen::turns_back`]).
//!
//! A piece on the face that itself runs round the outline is cut there first, so each part is
//! continued from its own middle, on its own side ([`parts_between_folds`]).
//!
//! A closed curve that leaves the face and comes back (a circle over its edge) is closed on the
//! extended surface too. It goes on right round, uncut, where nothing turns it; where it does
//! turn, the part between the turns may run over the point the closed curve starts at.
//!
//! The projection comes cut where nothing about the curve ends: where a closed source starts, and
//! where the surface closes on itself (a cylinder's seam). The part past such a cut may lie past
//! the face's edge whole, where no piece on the face leads to it, so the curves that run on into
//! each other are joined first ([`join_running_on`]).
//!
//! A continuation that ends neither at the end of the source (its point on the projecting
//! line through one of the source's ends), nor at a fold, nor where another of the curves
//! goes on from it was cut by the extension's own limit
//! (a quarter turn round an axis, an apex, a pole, a B-spline refused): it is reported as cut
//! ([`PastFace::cut`]). So is a piece that could not be continued at all (no extension made,
//! or its projection failed) and ends short of the source's ends: it is the face's piece, as
//! the projection onto the face alone gives it.
//!
//! Not upstream: SMLib projects onto the face's trimmed surface only. Deviations: none (no
//! upstream counterpart). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::from_parameters::record_of;
use crate::error::{Result, SolidError};
use crate::eval::CurveEval;
use crate::geom::certified::unit;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::query::curve_folds::folds_along;
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::{create_parallel_projection_curves, ParallelProjectionOptions};
use crate::topology::face::p2 as face_p2;
use crate::topology::{Brep, FaceId};

/// The operation name of this module's own refusals.
pub const OP: &str = "sweep::past_face";

/// Samples along a projected curve, looking for the point nearest a piece's middle and for a
/// fold: at least [`SAMPLES`], and [`SPAN_SAMPLES`] for each span of a source of several, at most
/// [`MOST_SAMPLES`] ([`Seen::of`]).
const SAMPLES: usize = 256;
const SPAN_SAMPLES: usize = 64;
const MOST_SAMPLES: usize = 4096;

/// The share of a curve's tangent left square to the projection, under which it has no direction
/// seen along it: a projected curve's at a fold, bracketed to rounding; at a sharp turn of the
/// source it is the slope the surface has there, over this down to 0.06 degrees off the projection.
const FOLD: f64 = 1e-3;

/// The cosine between the directions two curves leave their shared end in, below which one goes
/// on as the other (opposite to within 2.6 degrees).
const RUNS_ON: f64 = -0.999;

/// The sharp turns of the source followed between two neighbouring samples.
const TURNS: usize = 16;

/// Golden-section and bisection steps: each narrows the bracket by at least 0.618, so 80
/// steps take a span of 1 below 1e-16 of it.
const NARROWING: usize = 80;

/// One piece of a projection onto a face and its continuation past the face's edges.
#[derive(Debug, Clone)]
pub struct PastFace {
    /// The projection onto the face (one or more pieces of it, each cut at the face's edges,
    /// as [`create_parallel_projection_curves`] on the face gives them, and at its folds).
    pub on_face: Vec<Curve>,
    /// The same projection continued past the face's edges on its extended surface, holding
    /// every piece of [`PastFace::on_face`]; `None` where it could not be continued.
    pub whole: Option<Curve>,
    /// The projection stops before the end of the source at a limit of the surface's
    /// extension, not at a fold: past there, it is not given.
    pub cut: bool,
}

/// `curve` projected along `direction` (any length, from the curve toward the face) onto face
/// `face` of `b`, each piece on the face continued past the face's edges on the face's
/// surface extended (module docs), every curve within `tolerance` of the true projection.
/// No piece on the face is an empty list.
///
/// A failure of the extension or of its projection (but a cancellation) leaves each piece
/// as the face gives it, never refusing what the projection onto the face makes.
///
/// # Errors
///
/// `InvalidInput` ([`OP`]) for a direction not finite or not longer than `1e-12`, or a
/// tolerance not finite and positive; those of the projection onto the face; a cancellation.
pub fn project_past_face(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    curve: &Curve,
    direction: Vec3,
    tolerance: f64,
) -> Result<Vec<PastFace>> {
    let dir = unit(direction).ok_or_else(|| {
        SolidError::invalid_input(
            OP,
            "a projection direction not finite or not longer than 1e-12",
        )
    })?;
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a tolerance not finite and positive",
        ));
    }
    let faces = [face];
    let opts = ParallelProjectionOptions {
        approx_tol_3d: Some(tolerance),
        subset_faces: Some(&faces),
        want_3d: true,
        ..ParallelProjectionOptions::default()
    };
    let on = create_parallel_projection_curves(k, b, curve, dir, &opts)?
        .curves_3d
        .unwrap_or_default();
    if on.is_empty() {
        return Ok(Vec::new());
    }
    let ends = source_ends(k, curve)?;
    // How close a point must be to count as on a curve: both curves are within `tolerance`
    // of the true projection, so 2 tolerance apart at most; ten for the sampling's search.
    let near = 10.0 * tolerance;
    let ending = |p: Point3| ends.iter().any(|&s| off_line(p, s, dir) <= near);
    let mut continued = continued_projections(k, b, face, curve, dir, tolerance)?;
    if let Some(all) = continued.as_mut() {
        join_running_on(k, all, near)?;
    }

    let mut out: Vec<PastFace> = Vec::new();
    // each of `out`'s two ends
    let mut reached: Vec<[End; 2]> = Vec::new();
    // (continuation index, a stretch of it, the index in `out`) for the stretches already made
    let mut made: Vec<(usize, Extent1d, usize)> = Vec::new();
    let seen = Seen::of(curve, dir);
    for (piece, folds) in parts_between_folds(k, on, seen, near)? {
        let ivl = piece.natural_interval();
        let mid = piece.evaluate_point(k, ivl.mid())?;
        let mut alone = |piece: Curve| -> Result<()> {
            reached.push(ends_of(k, &piece, ivl, folds)?);
            out.push(PastFace {
                on_face: vec![piece],
                whole: None,
                cut: false,
            });
            Ok(())
        };
        let found = match continued.as_deref() {
            Some(all) => nearest_on_any(k, all, mid, near, seen.samples)?,
            None => None,
        };
        let Some((i, t)) = found else {
            alone(piece)?;
            continue;
        };
        if let Some(&(_, _, o)) = made
            .iter()
            .find(|(j, s, _)| *j == i && s.min() <= t && t <= s.max())
        {
            if let Some(p) = out.get_mut(o) {
                p.on_face.push(piece);
            }
            continue;
        }
        let Some(whole) = continued.as_ref().and_then(|all| all.get(i)) else {
            alone(piece)?;
            continue;
        };
        let wi = whole.natural_interval();
        let closed = whole.is_closed(k, &wi, near)?;
        // a closed curve that never leaves the face stands as the face gives it
        if closed && piece.is_closed(k, &ivl, near)? {
            alone(piece)?;
            continue;
        }
        let Some((mut stretch, mut folded)) = stretch(k, whole, t, seen)? else {
            alone(piece)?;
            continue;
        };
        // the rest of a closed curve's stretch, past where it starts and ends
        let mut over = None;
        match folded {
            [false, false] if closed => folded = [true, true],
            [true, false] if closed => {
                over = past_the_start(k, whole, wi.min(), wi.max(), stretch.min(), seen)?;
                folded = [true, true];
            }
            [false, true] if closed => {
                over = past_the_start(k, whole, wi.max(), wi.min(), stretch.max(), seen)?;
                folded = [true, true];
            }
            _ => {}
        }
        let mut stretches = vec![stretch];
        let kept = match over {
            Some(rest) => {
                // in the curve's direction: the part that runs up to its end, then on from its start
                let (first, then) = if rest.min() > stretch.min() {
                    (rest, stretch)
                } else {
                    (stretch, rest)
                };
                stretches.push(rest);
                let joined = joined_over_start(k, whole, first, then)?;
                if let Some(c) = &joined {
                    stretch = c.natural_interval();
                }
                joined
            }
            None => trimmed(k, whole, stretch)?,
        };
        let Some(kept) = kept else {
            alone(piece)?;
            continue;
        };
        for s in stretches {
            made.push((i, s, out.len()));
        }
        reached.push(ends_of(k, &kept, stretch, folded)?);
        out.push(PastFace {
            on_face: vec![piece],
            whole: Some(kept),
            cut: false,
        });
    }
    // An end short of the source's own and not at a fold is cut, unless the projection goes on
    // from it: two curves split where the surface closes on itself (its seam) meet there, each
    // leaving as the other arrives (two that only meet, at a cone's apex, do not).
    let goes_on = |at: (usize, usize), p: &End| {
        reached.iter().enumerate().any(|(o, two)| {
            two.iter().enumerate().any(|(e, q)| {
                (o, e) != at && q.at.distance(p.at) <= near && q.out.dot(p.out) < RUNS_ON
            })
        })
    };
    for (o, two) in reached.iter().enumerate() {
        let cut = two
            .iter()
            .enumerate()
            .any(|(e, p)| !p.fold && !ending(p.at) && !goes_on((o, e), p));
        if let Some(made) = out.get_mut(o) {
            made.cut = cut;
        }
    }
    Ok(out)
}

/// `c` cut to `stretch` (as it is where that is all of it); `None` where the cut fails. Only a
/// cancellation is an error.
fn trimmed(k: &Kernel, c: &Curve, stretch: Extent1d) -> Result<Option<Curve>> {
    let all = c.natural_interval();
    let mut kept = c.clone();
    if stretch.min() <= all.min() && stretch.max() >= all.max() {
        return Ok(Some(kept));
    }
    let mut trim = stretch;
    match kept.trim(k, &mut trim, TrimMode::Silent) {
        Ok(()) => Ok(Some(kept)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The stretch of the closed curve `c` past the point it starts at, from its end `from` (the
/// other one, `other`, is where the stretch so far reached that point) to the first fold on the
/// way to `to`, the fold the stretch so far ends at. `None` where the curve turns back at the
/// starting point itself.
fn past_the_start(
    k: &Kernel,
    c: &Curve,
    from: f64,
    other: f64,
    to: f64,
    seen: Seen<'_>,
) -> Result<Option<Extent1d>> {
    let (before, after) = (
        across(k, c, other, seen.dir)?,
        across(k, c, from, seen.dir)?,
    );
    if after.dot(before) <= 0.0
        && seen.turns_back(k, c, (other, before), (from, after), [other, from])?
    {
        return Ok(None);
    }
    let fold = follow(k, c, from, after, to, seen)?.unwrap_or(to);
    Ok((fold != from).then(|| Extent1d::from_min_max(fold.min(from), fold.max(from))))
}

/// Joins those of `all` that run on into each other: they meet within `near`, each leaving as
/// the other arrives, where a closed source starts or the surface closes on itself. Two that only
/// meet there (at a cone's apex) and curves that do not join stay as they are. Only a cancellation
/// is an error.
fn join_running_on(k: &Kernel, all: &mut Vec<Curve>, near: f64) -> Result<()> {
    let mut i = 0;
    while let Some(c) = all.get(i) {
        let mine = ends_of(k, c, c.natural_interval(), [false, false])?;
        let mut joined = None;
        'find: for (j, d) in all.iter().enumerate().skip(i + 1) {
            let theirs = ends_of(k, d, d.natural_interval(), [false, false])?;
            for (a, p) in mine.iter().enumerate() {
                for (b, q) in theirs.iter().enumerate() {
                    if p.at.distance(q.at) > near || q.out.dot(p.out) >= RUNS_ON {
                        continue;
                    }
                    let (CurveKind::BSpline(c), CurveKind::BSpline(d)) = (c.kind(), d.kind())
                    else {
                        continue;
                    };
                    // `c` up to its shared end, then `d` on from its own
                    match BSplineCurve::create_by_joining(
                        &mut [c.clone(), d.clone()],
                        Some(&[a == 1, b == 0]),
                    ) {
                        Ok(one) => {
                            joined = Some((j, Curve::from(one)));
                            break 'find;
                        }
                        Err(e) if e.is_cancelled() => return Err(e),
                        Err(_) => {}
                    }
                }
            }
        }
        // a joined curve is looked at again: its other end may run on into one more
        match joined {
            Some((j, one)) => {
                if let Some(c) = all.get_mut(i) {
                    *c = one;
                }
                // `j` is past `i`, so `i` still names the joined curve
                let mut at = 0..all.len();
                all.retain(|_| at.next() != Some(j));
            }
            None => i += 1,
        }
    }
    Ok(())
}

/// The closed curve `c` over `first`, which runs up to its end, and on over `then`, from its
/// start, as one curve; `None` where it cannot be cut or joined so. Only a cancellation is an
/// error.
fn joined_over_start(
    k: &Kernel,
    c: &Curve,
    first: Extent1d,
    then: Extent1d,
) -> Result<Option<Curve>> {
    let (Some(a), Some(b)) = (trimmed(k, c, first)?, trimmed(k, c, then)?) else {
        return Ok(None);
    };
    let (CurveKind::BSpline(a), CurveKind::BSpline(b)) = (a.kind(), b.kind()) else {
        return Ok(None);
    };
    match BSplineCurve::create_by_joining(&mut [a.clone(), b.clone()], None) {
        Ok(joined) => Ok(Some(Curve::from(joined))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// An end of a curve made: where it is, the unit direction the curve leaves its other points in
/// there (zero where it has no tangent), and whether it is a fold.
struct End {
    at: Point3,
    out: Vec3,
    fold: bool,
}

/// The two ends of `c` over `ivl`, `folds` saying which are folds.
fn ends_of(k: &Kernel, c: &Curve, ivl: Extent1d, folds: [bool; 2]) -> Result<[End; 2]> {
    let end = |t: f64, sign: f64, fold: bool| -> Result<End> {
        let d = c.evaluate(k, t, 1, false, false)?;
        Ok(End {
            at: c.evaluate_point(k, t)?,
            out: d.get(1).copied().and_then(unit).unwrap_or_default() * sign,
            fold,
        })
    };
    Ok([
        end(ivl.min(), -1.0, folds[0])?,
        end(ivl.max(), 1.0, folds[1])?,
    ])
}

/// Each of `on` cut where it turns back at the surface's outline seen along the projection
/// ([`folds`]), in order, with whether each end is such a turn: a line across a whole cylinder,
/// one circle on it, is its near half and its far half, each continued on its own side. Turns within
/// `near` of each other along the curve are one, and one that near an end of the curve is at that
/// end: fitted, a turn can come out as two a hair apart, with a part between them on neither side.
fn parts_between_folds(
    k: &Kernel,
    on: Vec<Curve>,
    seen: Seen<'_>,
    near: f64,
) -> Result<Vec<(Curve, [bool; 2])>> {
    let mut parts = Vec::new();
    for piece in on {
        let cuts = cuts_at_folds(k, &piece, seen, near)?;
        let mut made = Vec::new();
        for w in cuts.windows(2) {
            let &[(lo, from_fold), (hi, to_fold)] = w else {
                continue;
            };
            let mut part = piece.clone();
            if from_fold || to_fold {
                match part.trim(k, &mut Extent1d::from_min_max(lo, hi), TrimMode::Silent) {
                    Ok(()) => {}
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => {
                        made.clear();
                        break;
                    }
                }
            }
            made.push((part, [from_fold, to_fold]));
        }
        if made.is_empty() {
            made.push((piece, [false, false]));
        }
        parts.append(&mut made);
    }
    Ok(parts)
}

/// The ends of `piece` and its folds between them ([`folds`]), in order, each with whether it is a
/// fold; those within `near` of each other or of an end are one ([`parts_between_folds`]).
fn cuts_at_folds(k: &Kernel, piece: &Curve, seen: Seen<'_>, near: f64) -> Result<Vec<(f64, bool)>> {
    let ivl = piece.natural_interval();
    let mut cuts = vec![(ivl.min(), false)];
    for t in folds(k, piece, seen)? {
        match cuts.last_mut() {
            Some((last, fold)) if closer(k, piece, *last, t, near)? => *fold = true,
            _ => cuts.push((t, true)),
        }
    }
    // the last fold next to the piece's own end is that end
    let mut at_end = false;
    if let [_, .., (last, _)] = cuts.as_slice() {
        at_end = closer(k, piece, *last, ivl.max(), near)?;
    }
    if at_end {
        cuts.pop();
    }
    cuts.push((ivl.max(), at_end));
    Ok(cuts)
}

/// The parameters strictly inside the interval of `projected`, a projection of `source` along
/// `direction` made within `tolerance`, where it turns back at the outline of the surface it lies
/// on seen that way ([`folds`]), in order: between two of them it lies on one side of the surface,
/// the near or the far. Two a hair apart are one, and one a hair from an end is that end.
///
/// # Errors
///
/// `InvalidInput` ([`OP`]) for a direction not finite or not longer than `1e-12`; a curve that
/// does not evaluate; a cancellation.
pub fn turns(
    k: &Kernel,
    source: &Curve,
    projected: &Curve,
    direction: Vec3,
    tolerance: f64,
) -> Result<Vec<f64>> {
    let dir = unit(direction).ok_or_else(|| {
        SolidError::invalid_input(
            OP,
            "a projection direction not finite or not longer than 1e-12",
        )
    })?;
    let cuts = cuts_at_folds(k, projected, Seen::of(source, dir), 10.0 * tolerance)?;
    Ok(match cuts.as_slice() {
        [_, inside @ .., _] => inside.iter().map(|&(t, _)| t).collect(),
        _ => Vec::new(),
    })
}

/// Whether `c` between `a` and `b` stays within `near` of where it is at `a`.
fn closer(k: &Kernel, c: &Curve, a: f64, b: f64, near: f64) -> Result<bool> {
    let from = c.evaluate_point(k, a)?;
    for t in [b, 0.5 * (a + b)] {
        if c.evaluate_point(k, t)?.distance(from) > near {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The parameters strictly inside `c`'s interval where it turns back seen along the projection, in
/// order: the curve's own turns ([`turns_of`]), and those a walk along it finds
/// ([`turns_along`]). A turn of the true projection need not be one of the curve fitted to it: a
/// circle's crosses the outline running up or down as well, and the fit's two parts square to
/// the projection pass through zero a little apart, so nowhere is neither left. The walk takes such a turn
/// too ([`Seen::turns_back`]); it can step over two turns between neighbouring samples, which the
/// curve's own are found through.
fn folds(k: &Kernel, c: &Curve, seen: Seen<'_>) -> Result<Vec<f64>> {
    let mut out = turns_of(k, c, seen.dir)?;
    let ivl = c.natural_interval();
    let step = param(ivl, 1, seen.samples) - ivl.min();
    for t in turns_along(k, c, seen)? {
        if out.iter().all(|&o| (o - t).abs() > step) {
            out.push(t);
        }
    }
    out.sort_by(f64::total_cmp);
    Ok(out)
}

/// The folds of `c` seen along the projection met walking from its start to its end ([`turn_back`]):
/// the first between each two neighbours of [`Seen::samples`] samples.
fn turns_along(k: &Kernel, c: &Curve, seen: Seen<'_>) -> Result<Vec<f64>> {
    let ivl = c.natural_interval();
    let mut out = Vec::new();
    let (first, share) = across_of(k, c, ivl.min(), seen.dir)?;
    // a curve that starts at the outline has no side of it yet
    let mut prev = (share > FOLD).then_some((ivl.min(), first));
    for i in 1..=seen.samples {
        let s = param(ivl, i, seen.samples);
        let (w, share) = across_of(k, c, s, seen.dir)?;
        if let Some((t, before)) = prev {
            if share > FOLD && w.dot(before) <= 0.0 {
                if let (a, Turn::Fold) = turn_back(k, c, seen, (t, before), s)? {
                    out.push(a);
                }
            }
        }
        if share > FOLD {
            prev = Some((s, w));
        }
    }
    Ok(out)
}

/// The turns of `c` itself inside its interval seen along unit `dir` ([`folds_along`]); none
/// where they are not known.
fn turns_of(k: &Kernel, c: &Curve, dir: Vec3) -> Result<Vec<f64>> {
    let ivl = c.natural_interval();
    let record = match record_of(k, c, &ivl) {
        Ok(r) => r,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(Vec::new()),
    };
    // A line's record has its own parameter, and no turn.
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (ivl.max() - ivl.min());
    if !(same(record.interval[0], ivl.min()) && same(record.interval[1], ivl.max())) {
        return Ok(Vec::new());
    }
    let form = record.nurbs.as_ref().unwrap_or(&record.curve);
    let Ok(eval) = CurveEval::new(form) else {
        return Ok(Vec::new());
    };
    Ok(folds_along(&eval, record.interval, dir).unwrap_or_default())
}

/// Whether the projection of `curve` along `direction` (any length) that gave `made`
/// ([`project_past_face`], with this `tolerance`) reaches the point where `curve` starts, and the
/// one where it ends: a piece, continued where it could be, ends on the projecting line through it.
///
/// # Errors
/// `InvalidInput` ([`OP`]) for a direction not finite or not longer than `1e-12`; the evaluator's.
pub fn reached_ends(
    k: &Kernel,
    made: &[PastFace],
    curve: &Curve,
    direction: Vec3,
    tolerance: f64,
) -> Result<[bool; 2]> {
    let dir = unit(direction).ok_or_else(|| {
        SolidError::invalid_input(
            OP,
            "a projection direction not finite or not longer than 1e-12",
        )
    })?;
    let near = 10.0 * tolerance;
    let source = source_ends(k, curve)?;
    let mut reached = [false; 2];
    for piece in made.iter().flat_map(|p| p.on_face.iter().chain(&p.whole)) {
        for p in source_ends(k, piece)? {
            for (reached, s) in reached.iter_mut().zip(source) {
                *reached |= off_line(p, s, dir) <= near;
            }
        }
    }
    Ok(reached)
}

/// The two end points of `curve` over its natural interval.
fn source_ends(k: &Kernel, curve: &Curve) -> Result<[Point3; 2]> {
    let ivl = curve.natural_interval();
    Ok([
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ])
}

/// The distance of `p` from the line through `s` along unit `dir`.
fn off_line(p: Point3, s: Point3, dir: Vec3) -> f64 {
    let w = p - s;
    (w - dir * w.dot(dir)).length()
}

/// `curve` projected along unit `dir` onto face `face`'s surface extended past every side of
/// its box, untrimmed; `None` where the face has no surface, the extension is refused (after
/// one retry at the distance a refusal names) or its projection fails. Only a cancellation is
/// an error.
fn continued_projections(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    curve: &Curve,
    dir: Vec3,
    tolerance: f64,
) -> Result<Option<Vec<Curve>>> {
    let Some(surface) = face_p2::surface(b, face)?.cloned() else {
        return Ok(None);
    };
    let reach = reach(k, curve, &surface, dir)?;
    // a reach not past the tolerance (or not a number) has nothing to extend
    if reach.partial_cmp(&tolerance) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let extended = match extended(k, &surface, reach) {
        Ok(Some(s)) => s,
        Ok(None) => return Ok(None),
        Err(e) => return Err(e),
    };
    let domain = match extended.natural_uv_domain_with_nurb(k) {
        Ok(d) => d,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    match extended.create_parallel_projection_curves(
        k,
        &domain,
        curve,
        dir,
        None,
        Some(tolerance),
        None,
    ) {
        Ok((curves, _)) => Ok(Some(curves)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// `surface` extended `reach` past every side of its box, `Natural`; a refusal naming a
/// shorter distance is tried once more at that distance. `None` where it cannot be made.
fn extended(k: &Kernel, surface: &Surface, reach: f64) -> Result<Option<Surface>> {
    match surface.extended_sides(k, &BoxSide::ALL, Continuity::Natural, reach) {
        Ok(x) => Ok(Some(x.surface)),
        Err(SolidError::ExtendRefused {
            distance: Some(d), ..
        }) if d.is_finite() && d > 0.0 && d < reach => {
            match surface.extended_sides(k, &BoxSide::ALL, Continuity::Natural, d) {
                Ok(x) => Ok(Some(x.surface)),
                Err(e) if e.is_cancelled() => Err(e),
                Err(_) => Ok(None),
            }
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// How far past the face's box to extend its surface: the diagonal of the box of the source's
/// sampled points, times how far the projection stretches a length onto the surface. Onto a
/// plane whose unit normal is at angle `a` to `dir` that is at most `1 / cos a`, at any slope
/// (one tenth more covers the box's sampling). On other surfaces the slope changes along the
/// curve: four, which covers slopes up to 75 degrees off square, and steeper ones end at the
/// extension's limit, reported as cut.
fn reach(k: &Kernel, curve: &Curve, surface: &Surface, dir: Vec3) -> Result<f64> {
    let ivl = curve.natural_interval();
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for i in 0..=32 {
        let p = curve.evaluate_point(k, param(ivl, i, 32))?;
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let slope = plane_normal(surface).map_or(0.0, |n| 1.1 / n.dot(dir).abs());
    let stretch = if slope.is_finite() {
        slope.max(4.0)
    } else {
        4.0
    };
    Ok(stretch * (hi - lo).length())
}

/// The unit normal of `surface` where it is a plane.
fn plane_normal(surface: &Surface) -> Option<Vec3> {
    match surface.kind() {
        SurfaceKind::Plane(p) => unit(p.evaluate_normal()),
        _ => None,
    }
}

/// Parameter `i` of `n` equal steps over `ivl`.
fn param(ivl: Extent1d, i: usize, n: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let f = i as f64 / n as f64;
    ivl.min() + (ivl.max() - ivl.min()) * f
}

/// The curve of `all` that passes within `near` of `p`, and its parameter there.
fn nearest_on_any(
    k: &Kernel,
    all: &[Curve],
    p: Point3,
    near: f64,
    samples: usize,
) -> Result<Option<(usize, f64)>> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, c) in all.iter().enumerate() {
        let (t, d) = nearest_on(k, c, p, samples)?;
        if d <= near && best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((i, t, d));
        }
    }
    Ok(best.map(|(i, t, _)| (i, t)))
}

/// The parameter of `c` nearest `p`, and the distance ([`nearest_by`]).
fn nearest_on(k: &Kernel, c: &Curve, p: Point3, samples: usize) -> Result<(f64, f64)> {
    nearest_by(c.natural_interval(), samples, |t| {
        Ok(c.evaluate_point(k, t)?.distance(p))
    })
}

/// Where in `ivl` the distance `dist` is least, and that distance: the nearest of `samples`
/// samples, narrowed by golden section between its neighbours.
fn nearest_by(
    ivl: Extent1d,
    samples: usize,
    dist: impl Fn(f64) -> Result<f64>,
) -> Result<(f64, f64)> {
    let mut best = (0usize, f64::INFINITY);
    for i in 0..=samples {
        let d = dist(param(ivl, i, samples))?;
        if d < best.1 {
            best = (i, d);
        }
    }
    let (mut a, mut b) = (
        param(ivl, best.0.saturating_sub(1), samples),
        param(ivl, (best.0 + 1).min(samples), samples),
    );
    let g = 0.5 * (5f64.sqrt() - 1.0);
    let (mut x1, mut x2) = (b - g * (b - a), a + g * (b - a));
    let (mut f1, mut f2) = (dist(x1)?, dist(x2)?);
    for _ in 0..NARROWING {
        if f1 <= f2 {
            b = x2;
            x2 = x1;
            f2 = f1;
            x1 = b - g * (b - a);
            f1 = dist(x1)?;
        } else {
            a = x1;
            x1 = x2;
            f1 = f2;
            x2 = a + g * (b - a);
            f2 = dist(x2)?;
        }
    }
    let t = 0.5 * (a + b);
    let d = dist(t)?;
    Ok(if d < best.1 {
        (t, d)
    } else {
        (param(ivl, best.0, samples), best.1)
    })
}

/// The tangent of `c` at `t` made square to unit `dir`.
fn across(k: &Kernel, c: &Curve, t: f64, dir: Vec3) -> Result<Vec3> {
    Ok(across_of(k, c, t, dir)?.0)
}

/// [`across`], and the share of the tangent's length it is (0 where the curve has no tangent).
fn across_of(k: &Kernel, c: &Curve, t: f64, dir: Vec3) -> Result<(Vec3, f64)> {
    let d = c.evaluate(k, t, 1, false, false)?;
    let v = d.get(1).copied().unwrap_or_default();
    let w = v - dir * v.dot(dir);
    let share = w.length() / v.length();
    Ok((w, if share.is_finite() { share } else { 0.0 }))
}

/// The curve projected and the unit direction it is projected along.
#[derive(Clone, Copy)]
struct Seen<'a> {
    source: &'a Curve,
    dir: Vec3,
    /// How many samples a walk along it, or along what it is projected to, takes.
    samples: usize,
}

impl<'a> Seen<'a> {
    fn of(source: &'a Curve, dir: Vec3) -> Self {
        let spans = match source.kind() {
            CurveKind::BSpline(c) => c.number_of_unique_knots().unwrap_or(2).saturating_sub(1),
            _ => 1,
        };
        let samples = spans
            .saturating_mul(SPAN_SAMPLES)
            .clamp(SAMPLES, MOST_SAMPLES);
        Self {
            source,
            dir,
            samples,
        }
    }

    /// Whether `c` at `t`, its tangent there square to the projection `w`, runs the way the source
    /// does at the point it is the projection of; `None` where either has no such direction.
    fn runs_with_source(&self, k: &Kernel, c: &Curve, t: f64, w: Vec3) -> Result<Option<bool>> {
        let p = c.evaluate_point(k, t)?;
        let (u, _) = nearest_by(self.source.natural_interval(), self.samples, |u| {
            Ok(off_line(self.source.evaluate_point(k, u)?, p, self.dir))
        })?;
        let (along, share) = across_of(k, self.source, u, self.dir)?;
        let cos = along.dot(w);
        Ok((share > FOLD && cos.is_finite() && cos != 0.0).then_some(cos > 0.0))
    }

    /// Whether the reversal of `c` between `a` and `b` (each a parameter and the tangent there
    /// square to the projection) is a fold: past one the projection runs back along the source,
    /// past a sharp turn of the source it still runs with it. This holds however roughly the
    /// projection is fitted, where the slope left at the reversal ([`FOLD`]) does not; that, read at
    /// the two parameters `at` next to it, decides only where the source's own direction is not
    /// known.
    fn turns_back(
        &self,
        k: &Kernel,
        c: &Curve,
        a: (f64, Vec3),
        b: (f64, Vec3),
        at: [f64; 2],
    ) -> Result<bool> {
        let (before, after) = (
            self.runs_with_source(k, c, a.0, a.1)?,
            self.runs_with_source(k, c, b.0, b.1)?,
        );
        if let (Some(x), Some(y)) = (before, after) {
            return Ok(x != y);
        }
        let share = |t: f64| Ok(across_of(k, c, t, self.dir)?.1);
        Ok(!(share(at[0])? > FOLD && share(at[1])? > FOLD))
    }
}

/// Where the tangent of `c` square to the projection turns back between `from` (a parameter and
/// that tangent there) and `to`: the last parameter before it, bisected, and what the turn is.
fn turn_back(
    k: &Kernel,
    c: &Curve,
    seen: Seen<'_>,
    from: (f64, Vec3),
    to: f64,
) -> Result<(f64, Turn)> {
    let ((mut a, mut wa), mut b) = (from, to);
    for _ in 0..NARROWING {
        let m = 0.5 * (a + b);
        let wm = across(k, c, m, seen.dir)?;
        if wm.dot(wa) > 0.0 {
            a = m;
            wa = wm;
        } else {
            b = m;
        }
    }
    let past = across(k, c, to, seen.dir)?;
    let turn = if seen.turns_back(k, c, from, (to, past), [a, b])? {
        Turn::Fold
    } else {
        Turn::Source {
            at: b,
            across: across(k, c, b, seen.dir)?,
        }
    };
    Ok((a, turn))
}

/// What a reversal of the tangent square to the projection is ([`turn_back`]).
enum Turn {
    /// The surface turns away: the projection turns back along the source.
    Fold,
    /// The source itself turns, and the projection goes on with it from `at`, its tangent there
    /// square to the projection `across`.
    Source { at: f64, across: Vec3 },
}

/// The stretch of `c` round `t` that keeps to one side of its surface seen along `dir`: out to
/// each end of its interval, or to the first fold on the way (module docs), and whether each
/// end is a fold. `None` where the tangent at `t` itself runs along `dir`.
fn stretch(k: &Kernel, c: &Curve, t: f64, seen: Seen<'_>) -> Result<Option<(Extent1d, [bool; 2])>> {
    let ivl = c.natural_interval();
    let w0 = across(k, c, t, seen.dir)?;
    if w0.length().partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut ends = [ivl.min(), ivl.max()];
    let mut folded = [false, false];
    for (side, end) in [ivl.min(), ivl.max()].into_iter().enumerate() {
        if let Some(a) = follow(k, c, t, w0, end, seen)? {
            if let (Some(e), Some(f)) = (ends.get_mut(side), folded.get_mut(side)) {
                *e = a;
                *f = true;
            }
        }
    }
    let [lo, hi] = ends;
    Ok((hi > lo).then(|| (Extent1d::from_min_max(lo, hi), folded)))
}

/// The first fold of `c` on the way from `t` (its tangent there square to `dir` `w0`) to `end`,
/// past each sharp turn of the source on the way; `None` where there is none.
fn follow(
    k: &Kernel,
    c: &Curve,
    t: f64,
    w0: Vec3,
    end: f64,
    seen: Seen<'_>,
) -> Result<Option<f64>> {
    let mut prev = (t, w0);
    for i in 1..=seen.samples {
        let s = param(Extent1d::from_raw(t, end), i, seen.samples);
        let w = across(k, c, s, seen.dir)?;
        // past each sharp turn of the source between the last sample and this one
        for _ in 0..TURNS {
            if w.dot(prev.1) > 0.0 {
                break;
            }
            match turn_back(k, c, seen, prev, s)? {
                (a, Turn::Fold) => return Ok(Some(a)),
                (_, Turn::Source { at, across }) => prev = (at, across),
            }
        }
        prev = (s, w);
    }
    Ok(None)
}
