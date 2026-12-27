//! Where the moved edge of a face on a plane ends when a neighbour, carried on along its end
//! tangent, does not meet it ([`outline`]).
//!
//! Not upstream. The moved edge is the picked one's offset, and runs on past both its ends as it
//! does towards a neighbour that is carried on ([`super::meet`]): a line on its line, a curve
//! straight along its end tangent, by an edge of its own. At a corner `P`, with `out` the way the
//! moved edge moves there, it ends by where the neighbour runs:
//! - the neighbour carried on leaves outward: where it meets the moved edge or its continuation;
//! - the neighbour runs along the edge there, within the kernel's angle tolerance, and does not
//!   leave it outward ([`rises`]; a rounded corner, or an arc drawn in two): at the moved edge's own
//!   end, joined to `P` by a straight side square to the edge, the neighbour kept;
//! - the neighbour itself heads outward (an inside corner), or runs along the edge and leaves it
//!   outward: where the moved edge or its continuation meets the neighbour, which is cut back to
//!   there, and left out when they meet at its other end.
//!
//! Each meeting point is held to the tolerance on both curves. An offset that folds ([`folds`]), a
//! moved edge past a neighbour's other end and an outline that crosses itself are refused as
//! distances too long ([`ExtendRefusal`]).
//!
//! A face on a curved surface ends its moved edge by the same rule ([`runs`]) along the
//! surface's geodesics ([`super::curved`], which takes its corners, neighbours and outline
//! check from here).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::certificate::{leaves, on_circle, turns_within, Beside, OnCircle};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::primitive::api_curves::create_line_segment;
use crate::surface::extend::ExtendRefusal;

use super::{
    crossings, is_straight, meet, meet_past, never, passes_through, segment, too_far, unsupported,
    Meeting, Moved, NewCurve, Outline, Use, REACH,
};

/// Points an edge is tested at for being an arc ([`Curve::is_arc`]).
const ARC_SAMPLES: u64 = 17;

/// What [`outline`] is asked: the picked edge and its loop, and how it moves.
pub(super) struct Asked<'a> {
    /// The picked edge, as its loop runs it.
    pub(super) picked: &'a Use,
    /// The loop's other edges, from the one after the picked edge round to the one before it
    /// (two or more).
    pub(super) round: &'a [Use],
    /// The moved edge.
    pub(super) moved: &'a Moved,
    /// Whether the edge before, and the edge after, carried on, meets the moved edge: neither when
    /// they meet it the wrong way round.
    pub(super) met: [bool; 2],
    /// The face's normal: the loop runs round it counter-clockwise.
    pub(super) normal: Vec3,
    /// How far the edge moves.
    pub(super) distance: f64,
    /// The face's size: its outline's chords, added up.
    pub(super) size: f64,
    /// The body's tolerance.
    pub(super) tol: f64,
}

/// A corner of the picked edge.
#[derive(Clone, Copy)]
pub(super) struct Corner<'a> {
    /// The corner's point.
    pub(super) at: Point3,
    /// The unit direction the moved edge moves in there.
    pub(super) out: Vec3,
    /// The unit direction the neighbour runs on in past the corner.
    pub(super) carried: Vec3,
    pub(super) neighbour: &'a Use,
    /// Whether the neighbour is the edge before the picked one, not the one after.
    pub(super) before: bool,
    /// Whether the neighbour carried on meets the moved edge.
    pub(super) met: bool,
}

/// What becomes of a corner's neighbour.
pub(super) enum Side {
    /// Carried on along its tangent to the new end.
    Carried,
    /// Kept, a side square to the picked edge joining the corner to the new end.
    Square,
    /// Cut back to the new end, at this parameter of the neighbour.
    Cut(f64),
    /// Left out: the new end is its other end.
    Gone,
}

/// A curve a neighbour is carried on along, or joined to the moved edge by, from its corner.
#[derive(Clone)]
pub(super) struct Along {
    pub(super) curve: Curve,
    /// Whether the curve runs away from the corner, not towards it.
    pub(super) away: bool,
}

impl Along {
    /// How the loop runs along it, `before` whether the neighbour is the edge before the picked
    /// one: that one's loop runs away from the corner, on to the moved edge.
    pub(super) fn orientation(&self, before: bool) -> OrientType {
        if self.away == before {
            OrientType::Same
        } else {
            OrientType::Opposite
        }
    }
}

/// Where the moved edge ends at a corner.
struct End {
    met: Meeting,
    side: Side,
}

impl Corner<'_> {
    /// The neighbour's other end.
    pub(super) fn far(&self, k: &Kernel) -> Result<Point3> {
        if self.before {
            self.neighbour.start(k)
        } else {
            self.neighbour.end(k)
        }
    }

    /// Whether the corner is at the greatest parameter of the neighbour's curve.
    pub(super) fn at_max(&self) -> bool {
        self.before == self.neighbour.same
    }

    /// The neighbour's parameter at the corner.
    pub(super) fn parameter(&self) -> f64 {
        if self.at_max() {
            self.neighbour.interval.max()
        } else {
            self.neighbour.interval.min()
        }
    }
}

/// How the neighbour of a corner of the picked edge runs there ([`runs`]), which says where the
/// moved edge ends (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Runs {
    /// Carried on past the corner it leaves outward.
    Outward,
    /// Along the picked edge, and it does not curve outward.
    Along,
    /// It heads outward itself, or runs along the picked edge and curves outward.
    Into,
}

/// Whether a neighbour carried on past its corner leaves outward, `lean` its unit direction's
/// part along the way the moved edge moves there: by more than the kernel's angle tolerance.
pub(super) fn leaves_outward(k: &Kernel, lean: f64) -> bool {
    lean > det::sin(k.tolerances.ang_tol_rad())
}

/// How a corner's neighbour runs, by its `lean` ([`leaves_outward`]), whether, carried on, it has
/// `met` the moved edge, and, read only where it runs along the picked edge, whether it `rises`
/// outward from it.
pub(super) fn runs(
    k: &Kernel,
    lean: f64,
    met: bool,
    rises: impl FnOnce() -> Result<bool>,
) -> Result<Runs> {
    let along = lean >= -det::sin(k.tolerances.ang_tol_rad());
    if leaves_outward(k, lean) || (met && along) {
        return Ok(Runs::Outward);
    }
    Ok(if along && !rises()? {
        Runs::Along
    } else {
        Runs::Into
    })
}

/// The in-plane unit direction to the right of `u` at its start (`at_end` false) or end, seen
/// from `normal`: the way the picked edge moves there.
fn out_at(k: &Kernel, u: &Use, at_end: bool, normal: Vec3) -> Result<Vec3> {
    u.direction(k, at_end)?
        .cross(normal)
        .unitize()
        .map_err(|_| unsupported("an edge along the plane's normal"))
}

/// The B-spline a curve is, or a conic's.
pub(super) fn spline_of(c: &Curve) -> Result<&NurbCurve> {
    c.b_spline_base()
        .ok_or_else(|| unsupported("an edge that is no line, conic or spline"))?
        .nurb_ref()
}

/// The centre and radius of the circle `c` lies on: read within a tenth of `tol`, and for a spline
/// proved within `tol` all along ([`on_circle`]).
fn arc_of(k: &Kernel, c: &Curve, tol: f64) -> Result<Option<(Point3, f64)>> {
    let Some((frame, radius, _, _)) = c.is_arc(k, ARC_SAMPLES, 0.1 * tol)? else {
        return Ok(None);
    };
    let center = frame.origin();
    let proved = !matches!(c.kind(), CurveKind::BSpline(_))
        || on_circle(k, spline_of(c)?, center, frame.z_axis(), radius, tol)? == OnCircle::Within;
    Ok(proved.then_some((center, radius)))
}

/// Whether the offset of the curved edge `picked`, `distance` outward, folds: the distance
/// reaches the edge's radius of curvature on that side, within `tol`, anywhere along it
/// ([`turns_within`]). An edge taken for straight ([`is_straight`]) never does: it moves as the line
/// between its ends, not as an offset of its curve, so how it bends within `tol` of that line moves
/// nothing.
fn folds(k: &Kernel, picked: &Use, normal: Vec3, distance: f64, tol: f64) -> Result<bool> {
    if is_straight(&picked.curve, tol)? {
        return Ok(false);
    }
    // outward is to the right of the run, so towards the left of a curve run the other way
    let axis = if picked.same { -normal } else { normal };
    let ivl = [picked.interval.min(), picked.interval.max()];
    turns_within(k, spline_of(&picked.curve)?, ivl, axis, distance + tol)
}

/// The refusal of an offset the kernel could not make, or not meet with a neighbour, for `e`: a
/// distance too long where the offset folds ([`folds`]), else `e`. A stop or a port defect is
/// passed on.
pub(super) fn not_offset(
    k: &Kernel,
    picked: &Use,
    normal: Vec3,
    distance: f64,
    tol: f64,
    e: SolidError,
) -> Result<SolidError> {
    native_failure::<()>(Err(e.clone()))?;
    Ok(if folds(k, picked, normal, distance, tol)? {
        too_far(ExtendRefusal::Folds)
    } else {
        e
    })
}

/// The moved edge's own end at corner `c`, met there square to it, and the unit direction that runs
/// on past it.
fn own_end(k: &Kernel, asked: &Asked<'_>, c: &Corner<'_>) -> Result<(Meeting, Vec3)> {
    let (tip, t, away) = asked.moved.tip(k, !c.before)?;
    let point = if asked.moved.straight {
        // (its line runs on past both its ends)
        c.at + c.out * asked.distance
    } else {
        tip
    };
    let met = Meeting {
        point,
        t,
        carried_from: None,
    };
    Ok((met, away))
}

/// Where the neighbour of corner `c`, carried on, meets the moved edge or its continuation there
/// ([`meet`]).
fn meets(k: &Kernel, asked: &Asked<'_>, c: &Corner<'_>) -> Result<Option<Meeting>> {
    let ray = (c.at, c.carried, REACH * (asked.size + asked.distance));
    let met = meet(k, ray, asked.moved, !c.before, asked.tol)?;
    if let Some(on) = &met {
        // the intersector meets curves up to a thousandth apart: a ray that passes that near the
        // curve's end meets its continuation
        let off = asked.moved.run.curve.evaluate_point(k, on.t)? - on.point;
        if on.carried_from.is_none() && off.length() > asked.tol {
            return meet_past(k, ray, asked.moved, !c.before, asked.tol);
        }
    }
    Ok(met)
}

/// Where the moved edge ends at corner `c` (module docs).
fn ended(k: &Kernel, asked: &Asked<'_>, c: &Corner<'_>) -> Result<End> {
    let tol = asked.tol;
    let passed = || too_far(ExtendRefusal::CrossesOutline);
    let straight = is_straight(&c.neighbour.curve, tol)?;
    match runs(k, c.carried.dot(c.out), c.met, || {
        Ok(!straight && rises(k, asked, c)?)
    })? {
        Runs::Outward => {
            // carried on under a moved curve and past it, the neighbour runs into the outline
            let missed = || {
                if asked.moved.straight {
                    never()
                } else {
                    passed()
                }
            };
            return Ok(End {
                met: meets(k, asked, c)?.ok_or_else(missed)?,
                side: Side::Carried,
            });
        }
        Runs::Along => {
            return Ok(End {
                met: own_end(k, asked, c)?.0,
                side: Side::Square,
            });
        }
        Runs::Into => {}
    }
    let far = c.far(k)?;
    // the neighbour heads outward: the moved edge ends on it, or has passed its other end
    let (mut met, t) = on_neighbour(k, asked, c)?.ok_or_else(passed)?;
    let side = if (met.point - far).length() <= tol {
        met.point = far;
        Side::Gone
    } else {
        Side::Cut(t)
    };
    Ok(End { met, side })
}

/// Whether the curved neighbour of corner `c`, which runs along the picked edge there, leaves it
/// outward ([`leaves`]): followed from the corner, it comes as far out as the edge moves, or out of
/// the angle in which it runs along the edge, before it strays `tol` to the inward side; or it ends
/// out. Out is outward of the edge's tangent and of the circle an arc edge runs on: a neighbour on
/// that very circle (the rest of an arc drawn in two) never is, nor one between the two.
fn rises(k: &Kernel, asked: &Asked<'_>, c: &Corner<'_>) -> Result<bool> {
    let circle = if asked.moved.straight {
        None
    } else {
        arc_of(k, &asked.picked.curve, asked.tol)?
    };
    let beside = Beside {
        at: c.at,
        out: c.out,
        circle,
        reach: asked.distance,
        flat: det::sin(k.tolerances.ang_tol_rad()),
    };
    let u = c.neighbour;
    let ivl = [u.interval.min(), u.interval.max()];
    leaves(k, spline_of(&u.curve)?, ivl, c.at_max(), &beside, asked.tol)
}

/// Where the moved edge or its continuation meets the neighbour of corner `c`, nearest the corner
/// along it, and the neighbour's parameter there.
fn on_neighbour(k: &Kernel, asked: &Asked<'_>, c: &Corner<'_>) -> Result<Option<(Meeting, f64)>> {
    let tol = asked.tol;
    let length = asked.size + asked.distance;
    let (own, away) = own_end(k, asked, c)?;
    let past = own.point + away * length;
    // each stretch of the moved edge, and whether it is the curve itself
    let stretches = if asked.moved.straight {
        let line = create_line_segment(own.point - away * length, past)?;
        vec![(Curve::from(line), true)]
    } else {
        let line = create_line_segment(own.point, past)?;
        vec![
            (asked.moved.run.curve.copy(k)?, true),
            (Curve::from(line), false),
        ]
    };
    let corner = c.parameter();
    let mut best: Option<(Meeting, f64)> = None;
    for (stretch, itself) in &stretches {
        for met in crossings(k, &c.neighbour.curve, stretch, c.at, tol)? {
            let Some((point, t, on)) = held(k, &c.neighbour.curve, stretch, met, tol)? else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(_, b)| (on - corner).abs() < (b - corner).abs())
            {
                let met = if *itself {
                    Meeting {
                        point,
                        t,
                        carried_from: None,
                    }
                } else {
                    Meeting::past(own.point, own.t, point, tol)
                };
                best = Some((met, on));
            }
        }
    }
    Ok(best)
}

/// The curves from corner `c`'s neighbour to the moved edge's new end `at`, `side` what becomes of
/// the neighbour, in the loop's order, each with whether it is new ground (carried or added, not
/// only kept or cut). `along` is the curve it is carried or joined along; none for a straight one.
pub(super) fn joined(
    k: &Kernel,
    c: &Corner<'_>,
    at: Point3,
    side: &Side,
    along: Option<Along>,
    tol: f64,
) -> Result<Vec<(NewCurve, bool)>> {
    let u = c.neighbour;
    let lengthens = match (side, &along) {
        (Side::Carried, Some(along)) => is_straight(&along.curve, tol)?,
        _ => true,
    };
    let straight = lengthens && is_straight(&u.curve, tol)?;
    // a straight side towards the moved edge, run as the loop runs
    let piece = |from: Point3, to: Point3| {
        if c.before {
            segment(from, to)
        } else {
            segment(to, from)
        }
    };
    let kept = |curve: Curve| NewCurve {
        from: Some(u.edge),
        curve,
        orientation: u.orientation(),
    };
    let mut curves = match *side {
        Side::Carried | Side::Cut(_) if straight => {
            let mut whole = piece(c.far(k)?, at)?;
            whole.from = Some(u.edge);
            vec![(whole, matches!(side, Side::Carried))]
        }
        Side::Carried | Side::Square => {
            let joining = match along {
                Some(along) => NewCurve {
                    from: None,
                    orientation: along.orientation(c.before),
                    curve: along.curve,
                },
                None => piece(c.at, at)?,
            };
            vec![(kept(u.curve.copy(k)?), false), (joining, true)]
        }
        Side::Cut(t) => {
            let mut span = if c.at_max() {
                Extent1d::from_raw(u.interval.min(), t)
            } else {
                Extent1d::from_raw(t, u.interval.max())
            };
            let mut curve = u.curve.copy(k)?;
            curve.trim(k, &mut span, TrimMode::Silent)?;
            vec![(kept(curve), false)]
        }
        Side::Gone => Vec::new(),
    };
    if !c.before {
        curves.reverse();
    }
    Ok(curves)
}

/// Whether a new curve of the loop `curves` (each with whether it is new) crosses another. Two
/// that adjoin cross where they meet again after parting ([`meet_again`]): at a tangent corner
/// the intersector, to a thousandth, can also meet them beside the corner. Two that do not adjoin
/// cross where they come within the tolerance of each other ([`held`]). The two uses of one edge (a
/// seam) don't cross.
pub(super) fn crosses(k: &Kernel, curves: &[(NewCurve, bool)], tol: f64) -> Result<bool> {
    let n = curves.len();
    for (i, (a, new)) in curves.iter().enumerate() {
        if !new {
            continue;
        }
        for (j, (b, also)) in curves.iter().enumerate() {
            let apart = i.abs_diff(j);
            if apart == 0 || (*also && j < i) || (a.from.is_some() && a.from == b.from) {
                continue;
            }
            let found = match intersect_curves(k, &a.curve, &b.curve, false) {
                Ok(found) => found,
                Err(e)
                    if matches!(
                        e.intersect_failure(),
                        Some(IntersectFailure::NoIntersection)
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
            let adjoin = apart == 1 || apart + 1 == n;
            for (&on_a, &on_b) in found.params1.iter().zip(&found.params2) {
                let again = if adjoin {
                    meet_again(k, &a.curve, &b.curve, on_a, on_b, tol)?
                } else {
                    let p = a.curve.evaluate_point(k, on_a)?;
                    held(k, &a.curve, &b.curve, (p, on_b, on_a), tol)?.is_some()
                };
                if again {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Steps that settle where two curves meet ([`held`]).
const HOLD_STEPS: u32 = 16;

/// The meeting `met` of `line` and `target` the intersector found (the point, its parameter on
/// `target` and on `line`), within the tolerance of both: the intersector takes two curves a
/// thousandth apart for meeting (one that passes just beyond the other's end), so one not within
/// it is settled on both curves: where they meet, else where they came nearest on the way there (two
/// that only touch have no point to settle on). `None` where they do not come that near. A meeting
/// of two straight ones can be up to a thousandth past an end of either (it is that of their
/// lines): it is read at the end.
pub(super) fn held(
    k: &Kernel,
    line: &Curve,
    target: &Curve,
    met: (Point3, f64, f64),
    tol: f64,
) -> Result<Option<(Point3, f64, f64)>> {
    let (on_target, on_line) = (target.natural_interval(), line.natural_interval());
    let mut t = on_target.clamp_value(met.1);
    let mut along = on_line.clamp_value(met.2);
    let p = if along == met.2 {
        met.0
    } else {
        line.evaluate_point(k, along)?
    };
    if (target.evaluate_point(k, t)? - p).length() <= tol {
        return Ok(Some((p, t, along)));
    }
    // the nearest within the tolerance so far, and how near
    let mut nearest: Option<(f64, (Point3, f64, f64))> = None;
    let mut keep = |p: Point3, q: Point3, t: f64, along: f64| {
        let gap = (q - p).length();
        if gap <= tol && nearest.is_none_or(|(least, _)| gap < least) {
            nearest = Some((gap, (p, t, along)));
        }
    };
    for _ in 0..HOLD_STEPS {
        let a = line.evaluate(k, along, 1, along >= on_line.max(), true)?;
        let b = target.evaluate(k, t, 1, t >= on_target.max(), true)?;
        let (Some(&p), Some(&u), Some(&q), Some(&v)) = (a.first(), a.get(1), b.first(), b.get(1))
        else {
            break;
        };
        keep(p, q, t, along);
        // the least squares step to where the two tangents come nearest
        let gap = q - p;
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let den = uu * vv - uv * uv;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(den > 0.0) {
            break;
        }
        let on_u = (gap.dot(u) * vv - gap.dot(v) * uv) / den;
        let on_v = (gap.dot(u) * uv - gap.dot(v) * uu) / den;
        along = on_line.clamp_value(along + on_u);
        t = on_target.clamp_value(t + on_v);
    }
    let (p, q) = (line.evaluate_point(k, along)?, target.evaluate_point(k, t)?);
    keep(p, q, t, along);
    Ok(nearest.map(|(_, met)| met))
}

/// Whether `a` and `b`, which share a corner, meet away from it at their parameters `on_a` and
/// `on_b`: within `tol` of each other there, and farther apart half way along `a` from the
/// corner (at a tangent corner they stay within it for a while).
fn meet_again(k: &Kernel, a: &Curve, b: &Curve, on_a: f64, on_b: f64, tol: f64) -> Result<bool> {
    let p = a.evaluate_point(k, on_a)?;
    if (b.evaluate_point(k, on_b)? - p).length() > tol {
        return Ok(false);
    }
    let (ia, ib) = (a.natural_interval(), b.natural_interval());
    let ends = [
        b.evaluate_point(k, ib.min())?,
        b.evaluate_point(k, ib.max())?,
    ];
    // within ten of the tolerance, as the face constructor merges the loop's vertices
    let near = |q: Point3, r: Point3| (q - r).length() <= 10.0 * tol;
    for corner in [ia.min(), ia.max()] {
        let q = a.evaluate_point(k, corner)?;
        if !ends.iter().any(|e| near(*e, q)) {
            continue;
        }
        if near(p, q) {
            return Ok(false);
        }
        let between = a.evaluate_point(k, 0.5 * (corner + on_a))?;
        if passes_through(k, b, between, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The outer loop with its picked edge moved outward, each end where the module docs say.
///
/// # Errors
///
/// - `ExtendRefused`, naming no distance: the moved edge's offset folds
///   ([`ExtendRefusal::Folds`]); it runs past a neighbour's other end, its ends pass each other, a
///   neighbour carried on runs into the outline, or the outline crosses itself
///   ([`ExtendRefusal::CrossesOutline`]);
/// - `Unsupported`: a neighbour carried on that never meets a straight moved edge;
/// - those of the curve and intersection routines.
pub(super) fn outline(k: &Kernel, asked: &Asked<'_>) -> Result<Outline> {
    let tol = asked.tol;
    let picked = asked.picked;
    let (Some(after), Some(before)) = (asked.round.first(), asked.round.last()) else {
        return Err(unsupported("an outer loop of two edges"));
    };
    if folds(k, picked, asked.normal, asked.distance, tol)? {
        return Err(too_far(ExtendRefusal::Folds));
    }
    let [met0, met1] = asked.met;
    let c0 = Corner {
        at: picked.start(k)?,
        out: out_at(k, picked, false, asked.normal)?,
        carried: before.direction(k, true)?,
        neighbour: before,
        before: true,
        met: met0,
    };
    let c1 = Corner {
        at: picked.end(k)?,
        out: out_at(k, picked, true, asked.normal)?,
        carried: -after.direction(k, false)?,
        neighbour: after,
        before: false,
        met: met1,
    };
    let e0 = ended(k, asked, &c0)?;
    let e1 = ended(k, asked, &c1)?;
    let (w0, w1) = (e0.met.point, e1.met.point);

    let mut moved = if asked.moved.straight {
        // the moved line still runs the way the picked one did
        if (w1 - w0).dot(picked.direction(k, false)?) <= tol {
            return Err(too_far(ExtendRefusal::CrossesOutline));
        }
        segment(w0, w1)?
    } else {
        let (t0, t1) = (e0.met.t, e1.met.t);
        if t0 == t1 || (t1 > t0) != picked.same {
            return Err(too_far(ExtendRefusal::CrossesOutline));
        }
        let mut curve = asked.moved.run.curve.copy(k)?;
        let mut span = Extent1d::from_raw(t0.min(t1), t0.max(t1));
        curve.trim(k, &mut span, TrimMode::Silent)?;
        NewCurve {
            from: None,
            curve,
            orientation: picked.orientation(),
        }
    };
    moved.from = Some(picked.edge);

    // from the edge after the neighbour after the picked one, round
    let mut curves = Vec::new();
    for u in asked
        .round
        .iter()
        .skip(1)
        .take(asked.round.len().saturating_sub(2))
    {
        let kept = NewCurve {
            from: Some(u.edge),
            curve: u.curve.copy(k)?,
            orientation: u.orientation(),
        };
        curves.push((kept, false));
    }
    let mut run_on = Vec::new();
    curves.extend(joined(k, &c0, w0, &e0.side, None, tol)?);
    if let Some(from) = e0.met.carried_from {
        run_on.push(curves.len());
        curves.push((segment(w0, from)?, true));
    }
    curves.push((moved, true));
    if let Some(from) = e1.met.carried_from {
        run_on.push(curves.len());
        curves.push((segment(from, w1)?, true));
    }
    curves.extend(joined(k, &c1, w1, &e1.side, None, tol)?);
    if curves.len() < 2 {
        return Err(unsupported("a grown outline of one open edge"));
    }
    if crosses(k, &curves, tol)? {
        return Err(too_far(ExtendRefusal::CrossesOutline));
    }
    Ok(Outline {
        curves: curves.into_iter().map(|(c, _)| c).collect(),
        corners: vec![w0, w1],
        run_on,
    })
}

#[cfg(test)]
#[path = "ends_tests.rs"]
mod tests;
