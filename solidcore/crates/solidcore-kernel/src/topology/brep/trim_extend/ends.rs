//! Where the moved edge of a face on a plane ends when a neighbour, carried on along its end
//! tangent, does not meet the moved edge itself ([`outline`]).
//!
//! Not upstream. The moved edge is the picked one's offset, running on past both its ends: a
//! line on its line, an arc on its own circle, a spline straight along its end tangent. It stays
//! one edge. At a corner `P`, with `out` the way the moved edge moves there, it ends by where
//! the neighbour runs:
//! - the neighbour carried on leaves outward: where it meets the moved edge or its continuation;
//! - the neighbour runs along the edge there, within the kernel's angle tolerance, and does not
//!   curve outward ([`rises`]; a rounded corner, or an arc drawn in two): at the moved edge's own
//!   end, joined to `P` by a straight side square to the edge, the neighbour kept;
//! - the neighbour itself heads outward (an inside corner), or runs along the edge and curves
//!   outward: where the moved edge meets the neighbour, which is cut back to there, and left
//!   out when they meet at its other end.
//!
//! Lines and arcs meet in closed form; splines and curved neighbours by the kernel's
//! intersector, each point then held to the tolerance on both curves. An offset that folds
//! ([`folds`]), a carried neighbour that passes beside a shrunken arc, a moved edge past a
//! neighbour's other end and an outline that crosses itself are refused as distances too long
//! ([`ExtendRefusal`]).
//!
//! A face on a curved surface ends its moved edge by the same rule ([`runs`]) along the
//! surface's geodesics ([`super::curved`], which takes its corners, neighbours and outline
//! check from here).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::ellipse::p2::EllipseOptions;
use crate::curve::ellipse::Ellipse;
use crate::error::intersect::IntersectFailure;
use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, HALF_PI, TWO_PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_adv::p1::CurveEnd;
use crate::primitive::api_curves::create_line_segment;
use crate::surface::extend::ExtendRefusal;

use super::{
    crossings, first_crossing, is_straight, outward, passes_through, segment, too_far, unsupported,
    NewCurve, Use, OP, REACH,
};

/// Points an edge is tested at for being an arc ([`Curve::is_arc`]).
const ARC_SAMPLES: u64 = 17;

/// Steps a spline edge's curvature is read at between two knots ([`folds`]).
const FOLD_STEPS: u32 = 32;

/// What [`outline`] is asked: the picked edge and its loop, and how it moves.
pub(super) struct Asked<'a> {
    /// The picked edge, as its loop runs it.
    pub(super) picked: &'a Use,
    /// The loop's other edges, from the one after the picked edge round to the one before it
    /// (two or more).
    pub(super) round: &'a [Use],
    /// The picked edge's offset, a curved edge's; none for a straight one.
    pub(super) moved: Option<&'a Curve>,
    /// Whether the edge before, and the edge after, carried on, meets the moved edge itself:
    /// neither when they meet it the wrong way round.
    pub(super) met: [bool; 2],
    /// The face's normal: the loop runs round it counter-clockwise.
    pub(super) normal: Vec3,
    /// The plane's axes.
    pub(super) axes: [Vec3; 2],
    /// How far the edge moves.
    pub(super) distance: f64,
    /// The face's size: its outline's chords, added up.
    pub(super) size: f64,
    /// The body's tolerance.
    pub(super) tol: f64,
}

/// The new outer loop ([`outline`]).
pub(super) struct Outline {
    /// Its curves, in the loop's order.
    pub(super) curves: Vec<NewCurve>,
    /// Points the plane has to hold: the moved edge's ends and an arc's outermost points.
    pub(super) corners: Vec<Point3>,
}

/// What the moved edge runs on.
enum Path {
    /// A line.
    Line,
    /// A circle, and the angle the moved edge turns on it.
    Arc {
        center: Point3,
        radius: f64,
        turn: f64,
    },
    /// A spline, straight past its ends.
    Spline(Box<BSplineCurve>),
}

/// An end of the moved edge: the point, and the unit direction running on past it.
#[derive(Clone, Copy)]
struct Tip {
    at: Point3,
    away: Vec3,
}

/// Where on the moved edge's path an end of the new side lies.
#[derive(Clone, Copy)]
enum On {
    /// Past its own end by this much: an angle on an arc (negative within it), a length on a
    /// spline.
    Past(f64),
    /// At this parameter of the spline.
    Within(f64),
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
    /// Whether the neighbour carried on meets the moved edge itself.
    pub(super) met: bool,
}

/// What becomes of a corner's neighbour.
pub(super) enum Side {
    /// Carried on along its tangent to the new end.
    Carried,
    /// Kept, a side square to the picked edge joining the corner to the new end.
    Square,
    /// Cut back to the new end: at this parameter of a curved neighbour, none of a straight one.
    Cut(Option<f64>),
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
    at: Point3,
    on: On,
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
/// `met` the moved edge itself, and, read only where it runs along the picked edge, whether it
/// `rises` outward from it.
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

/// The centre and radius of the circle `c` lies on, within a tenth of `tol`.
fn arc_of(k: &Kernel, c: &Curve, tol: f64) -> Result<Option<(Point3, f64)>> {
    Ok(c.is_arc(k, ARC_SAMPLES, 0.1 * tol)?
        .map(|(frame, radius, _, _)| (frame.origin(), radius)))
}

/// The curvature of `c` at `t` towards `out`, a unit direction square to it there: positive
/// where the curve bends that way.
pub(super) fn curvature(k: &Kernel, c: &Curve, t: f64, from_left: bool, out: Vec3) -> Result<f64> {
    let d = c.evaluate(k, t, 2, from_left, true)?;
    let (Some(d1), Some(d2)) = (d.get(1), d.get(2)) else {
        return Err(SolidError::invalid_input(
            OP,
            "a curve without two derivatives",
        ));
    };
    Ok(d2.dot(out) / d1.length_squared())
}

/// Whether the offset of the curved edge `picked`, `distance` outward, folds: the distance
/// reaches the edge's radius of curvature on that side. Exact for an arc (its offset shrinks to
/// the centre); a spline's curvature is read at [`FOLD_STEPS`] steps between its knots.
fn folds(k: &Kernel, picked: &Use, normal: Vec3, distance: f64, tol: f64) -> Result<bool> {
    if is_straight(&picked.curve, tol)? {
        return Ok(false);
    }
    if let Some((center, radius)) = arc_of(k, &picked.curve, tol)? {
        let out = out_at(k, picked, false, normal)?;
        return Ok((center - picked.start(k)?).dot(out) > 0.0 && distance >= radius - tol);
    }
    for span in stops_of(k, picked)?.windows(2) {
        let &[from, to] = span else { continue };
        for i in 0..=FOLD_STEPS {
            let t = from + (to - from) * (f64::from(i) / f64::from(FOLD_STEPS));
            let last = i == FOLD_STEPS;
            let d = picked.curve.evaluate(k, t, 1, last, true)?;
            let Some(d1) = d.get(1) else { continue };
            let run = if picked.same { *d1 } else { -*d1 };
            let Ok(out) = run.cross(normal).unitize() else {
                continue;
            };
            if curvature(k, &picked.curve, t, last, out)? * distance >= 1.0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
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

/// The moved edge's path, and its ends at the picked edge's start and end.
fn path_of(k: &Kernel, asked: &Asked<'_>) -> Result<(Path, [Tip; 2])> {
    let picked = asked.picked;
    let (v0, v1) = (picked.start(k)?, picked.end(k)?);
    let Some(moved) = asked.moved else {
        let (u, out) = outward(v0, v1, asked.normal)?;
        let by = out * asked.distance;
        return Ok((
            Path::Line,
            [
                Tip {
                    at: v0 + by,
                    away: -u,
                },
                Tip {
                    at: v1 + by,
                    away: u,
                },
            ],
        ));
    };
    if folds(k, picked, asked.normal, asked.distance, asked.tol)? {
        return Err(too_far(ExtendRefusal::Folds));
    }
    let run = Use {
        edge: picked.edge,
        curve: moved.copy(k)?,
        same: picked.same,
        interval: moved.natural_interval(),
    };
    let tips = [
        Tip {
            at: run.start(k)?,
            away: -run.direction(k, false)?,
        },
        Tip {
            at: run.end(k)?,
            away: run.direction(k, true)?,
        },
    ];
    let [t0, t1] = tips;
    if let Some((center, _)) = arc_of(k, &picked.curve, asked.tol)? {
        let radius = (t0.at - center).length();
        if ((t1.at - center).length() - radius).abs() <= asked.tol {
            let d = t1.at - center;
            let turn = det::atan2(d.dot(-t0.away), d.dot(t0.at - center) / radius);
            let turn = if turn > 0.0 { turn } else { turn + TWO_PI };
            return Ok((
                Path::Arc {
                    center,
                    radius,
                    turn,
                },
                tips,
            ));
        }
    }
    let spline = match moved.kind() {
        CurveKind::BSpline(s) => s.copy(),
        CurveKind::Ellipse(e) => e.base().copy(),
        _ => return Err(unsupported("an edge curve the kernel cannot continue")),
    };
    Ok((Path::Spline(Box::new(spline)), tips))
}

impl Path {
    /// Where the ray leaving corner `c` along `along` (unit) first meets the path at its end
    /// `tip`, past the tolerance from the corner: on the moved edge itself or running on past
    /// that end.
    fn meets(
        &self,
        k: &Kernel,
        asked: &Asked<'_>,
        c: &Corner<'_>,
        along: Vec3,
        tip: Tip,
    ) -> Result<Option<(Point3, On)>> {
        let tol = asked.tol;
        let reach = REACH * (asked.size + asked.distance);
        match self {
            Self::Line => {
                let rise = along.dot(c.out);
                let s = (tip.at - c.at).dot(c.out) / rise;
                Ok((s.is_finite() && s > tol && s <= 2.0 * reach)
                    .then(|| (c.at + along * s, On::Past(0.0))))
            }
            Self::Arc { center, radius, .. } => {
                let w = c.at - *center;
                let b = w.dot(along);
                let square = b * b - (w.length_squared() - radius * radius);
                if square < 0.0 {
                    return Ok(None);
                }
                let root = det::sqrt(square);
                let Some(s) = [-b - root, -b + root].into_iter().find(|s| *s > tol) else {
                    return Ok(None);
                };
                let p = c.at + along * s;
                Ok(Some((p, On::Past(angle_past(*center, tip, p)))))
            }
            Self::Spline(moved) => {
                let moved = Curve::from(moved.copy());
                let ray = Curve::from(create_line_segment(c.at, c.at + along * reach)?);
                if let Some((p, t, _)) = searched(first_crossing(k, &ray, &moved, c.at, tol))? {
                    // the intersector meets curves up to a thousandth apart: a ray that passes
                    // that near the end meets its continuation
                    if (moved.evaluate_point(k, t)? - p).length() <= tol {
                        return Ok(Some((p, On::Within(t))));
                    }
                }
                // the ray against the straight run past the end, both in the plane
                let cross = |a: Vec3, b: Vec3| a.cross(b).dot(asked.normal);
                let w = tip.at - c.at;
                let den = cross(along, tip.away);
                let (s, past) = (cross(w, tip.away) / den, cross(w, along) / den);
                let there = s.is_finite() && s > tol && s <= reach && past >= -tol && past <= reach;
                Ok(there.then(|| (c.at + along * s, On::Past(past.max(0.0)))))
            }
        }
    }

    /// The moved edge's curve between its new ends (`starts` and `ends` where its loop starts
    /// and ends on it), and how the loop runs along it; none for a line. `picked` is the edge
    /// it was. Refused where the ends have passed each other or an arc closes on itself.
    fn between(
        &self,
        k: &Kernel,
        picked: &Use,
        tip: Tip,
        starts: On,
        ends: On,
        tol: f64,
    ) -> Result<Option<(Curve, OrientType)>> {
        let passed = || too_far(ExtendRefusal::CrossesOutline);
        match self {
            Self::Line => Ok(None),
            Self::Arc {
                center,
                radius,
                turn,
            } => {
                let (On::Past(back), On::Past(on)) = (starts, ends) else {
                    return Err(unsupported("an arc's end not on its circle"));
                };
                let sweep = turn + back + on;
                if !(sweep * radius > tol && (TWO_PI - sweep) * radius > tol) {
                    return Err(passed());
                }
                let (x, y) = turned(*center, tip, *radius, -back);
                let arc = Ellipse::new_circle(
                    k,
                    *center,
                    x,
                    y,
                    Extent1d::from_raw(0.0, sweep.to_degrees()),
                    *radius,
                    &EllipseOptions::default(),
                )?;
                Ok(Some((Curve::from(arc), OrientType::Same)))
            }
            Self::Spline(moved) => {
                // the loop starts at the curve's least parameter when it runs along it
                let (low, high) = if picked.same {
                    (starts, ends)
                } else {
                    (ends, starts)
                };
                let mut run = moved.copy();
                for (on, end) in [(low, CurveEnd::Start), (high, CurveEnd::End)] {
                    let On::Past(length) = on else { continue };
                    if length > tol {
                        run = run
                            .create_extended_curve_by_distance(length, end, ContinuityType::G1)?
                            .ok_or_else(|| {
                                unsupported("an edge curve the kernel cannot continue")
                            })?;
                    }
                }
                let whole = run.natural_interval();
                let from = if let On::Within(t) = low {
                    t
                } else {
                    whole.min()
                };
                let to = if let On::Within(t) = high {
                    t
                } else {
                    whole.max()
                };
                if to <= from {
                    return Err(passed());
                }
                let mut curve = Curve::from(run);
                curve.trim(k, &mut Extent1d::from_raw(from, to), TrimMode::Silent)?;
                Ok(Some((curve, picked.orientation())))
            }
        }
    }
}

/// How far `p`, on the circle about `center`, lies past the moved arc's end `tip`, as an angle:
/// negative back along the arc.
fn angle_past(center: Point3, tip: Tip, p: Point3) -> f64 {
    let (r, d) = (tip.at - center, p - center);
    det::atan2(d.dot(tip.away), d.dot(r) / r.length())
}

/// The unit direction from `center` to the point `angle` along the moved arc from its start
/// `tip` (behind it when negative), and the unit direction the arc runs in there.
fn turned(center: Point3, tip: Tip, radius: f64, angle: f64) -> (Vec3, Vec3) {
    let (r, run) = ((tip.at - center) * (1.0 / radius), -tip.away);
    let (sin, cos) = det::sin_cos(angle);
    (r * cos + run * sin, run * cos - r * sin)
}

/// Where the moved edge ends at corner `c` (module docs): `tip` its own end there, `tips` both.
fn ended(
    k: &Kernel,
    asked: &Asked<'_>,
    path: &Path,
    c: &Corner<'_>,
    tip: Tip,
    tips: [Tip; 2],
) -> Result<End> {
    let tol = asked.tol;
    let straight = is_straight(&c.neighbour.curve, tol)?;
    match runs(k, c.carried.dot(c.out), c.met, || {
        Ok(!straight && rises(k, path, c, tol)?)
    })? {
        Runs::Outward => {
            let (at, on) = path
                .meets(k, asked, c, c.carried, tip)?
                .ok_or_else(|| too_far(ExtendRefusal::NeverMeets))?;
            return Ok(End {
                at,
                on,
                side: Side::Carried,
            });
        }
        Runs::Along => {
            return Ok(End {
                at: tip.at,
                on: On::Past(0.0),
                side: Side::Square,
            });
        }
        Runs::Into => {}
    }
    let far = c.far(k)?;
    // the neighbour heads outward: the moved edge ends on it, or has passed its other end
    let passed = || too_far(ExtendRefusal::CrossesOutline);
    let (at, on, cut) = if straight {
        let (at, on) = path
            .meets(k, asked, c, -c.carried, tip)?
            .ok_or_else(passed)?;
        if (at - c.at).length() > (far - c.at).length() + tol {
            return Err(passed());
        }
        (at, on, None)
    } else {
        let (at, on, t) = on_curved(k, asked, path, c, tip, tips)?.ok_or_else(passed)?;
        (at, on, Some(t))
    };
    Ok(if (at - far).length() <= tol {
        End {
            at: far,
            on,
            side: Side::Gone,
        }
    } else {
        End {
            at,
            on,
            side: Side::Cut(cut),
        }
    })
}

/// Whether the curved neighbour of corner `c`, which runs along the picked edge there, curves
/// outward: followed from the corner, it first strays more than `tol` to the outward side of
/// both the edge's tangent and the circle an arc edge runs on. A neighbour on that very circle
/// never does (its moved edge would never meet it), nor one between the two. Read at
/// [`FOLD_STEPS`] steps between the neighbour's knots.
fn rises(k: &Kernel, path: &Path, c: &Corner<'_>, tol: f64) -> Result<bool> {
    let height = |p: Point3| {
        let over = (p - c.at).dot(c.out);
        let Path::Arc { center, .. } = path else {
            return over;
        };
        let past = (p - *center).length() - (c.at - *center).length();
        // outward is towards the centre of an arc that curves into the face
        let inward = (*center - c.at).dot(c.out) > 0.0;
        over.min(if inward { -past } else { past })
    };
    for t in steps_of(k, c)?.into_iter().skip(1) {
        let h = height(c.neighbour.curve.evaluate_point(k, t)?);
        if h.abs() > tol {
            return Ok(h > 0.0);
        }
    }
    Ok(false)
}

/// The parameters the neighbour of corner `c` is read at, from the corner on: [`FOLD_STEPS`]
/// steps between two knots of its curve.
pub(super) fn steps_of(k: &Kernel, c: &Corner<'_>) -> Result<Vec<f64>> {
    let mut stops = stops_of(k, c.neighbour)?;
    if c.at_max() {
        stops.reverse();
    }
    let mut steps = vec![c.parameter()];
    for span in stops.windows(2) {
        let &[from, to] = span else { continue };
        for i in 1..=FOLD_STEPS {
            steps.push(from + (to - from) * (f64::from(i) / f64::from(FOLD_STEPS)));
        }
    }
    Ok(steps)
}

/// The ends of `u`'s interval and its curve's knots between them, in order.
fn stops_of(k: &Kernel, u: &Use) -> Result<Vec<f64>> {
    let (a, z) = (u.interval.min(), u.interval.max());
    let (knots, _) = u.curve.knots(k, None)?;
    let mut stops = vec![a];
    stops.extend(knots.into_iter().filter(|t| *t > a && *t < z));
    stops.push(z);
    Ok(stops)
}

/// What the intersector found, `r`: a search it fails is refused; a stop (a cancellation, fuel
/// run out) or a port defect is passed on ([`native_failure`]).
fn searched<T>(r: Result<T>) -> Result<T> {
    native_failure(r)?
        .ok_or_else(|| unsupported("a moved edge the kernel cannot intersect with the outline"))
}

/// Where the moved edge, running on past its end `tip`, meets the curved neighbour of corner `c`
/// nearest the corner along it: the point, where on the moved edge's path, and the neighbour's
/// parameter.
fn on_curved(
    k: &Kernel,
    asked: &Asked<'_>,
    path: &Path,
    c: &Corner<'_>,
    tip: Tip,
    tips: [Tip; 2],
) -> Result<Option<(Point3, On, f64)>> {
    let tol = asked.tol;
    let length = asked.size + asked.distance;
    let past = match path {
        // up to a quarter turn on, and never round to the arc's other end
        Path::Arc { turn, .. } => HALF_PI.min(0.5 * (TWO_PI - turn)),
        _ => length,
    };
    let (starts, ends) = if c.before {
        (On::Past(past), On::Past(0.0))
    } else {
        (On::Past(0.0), On::Past(past))
    };
    let [first, _] = tips;
    let run = match path.between(k, asked.picked, first, starts, ends, tol)? {
        Some((run, _)) => run,
        None => Curve::from(create_line_segment(
            tip.at - tip.away * length,
            tip.at + tip.away * length,
        )?),
    };
    let corner = c.parameter();
    let mut best: Option<(Point3, f64, f64)> = None;
    for (p, on_run, on_neighbour) in searched(crossings(k, &c.neighbour.curve, &run, c.at, tol))? {
        let nearer =
            best.is_none_or(|(_, _, t)| (on_neighbour - corner).abs() < (t - corner).abs());
        if nearer {
            best = Some((p, on_run, on_neighbour));
        }
    }
    let Some((p, t, on_neighbour)) = best else {
        return Ok(None);
    };
    if (run.evaluate_point(k, t)? - p).length() > tol {
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: 0,
        });
    }
    let on = match path {
        Path::Line => On::Past(0.0),
        Path::Arc { center, .. } => On::Past(angle_past(*center, tip, p)),
        Path::Spline(moved) => {
            let own = moved.natural_interval();
            if t >= own.min() && t <= own.max() {
                On::Within(t)
            } else {
                On::Past((p - tip.at).dot(tip.away).max(0.0))
            }
        }
    };
    Ok(Some((p, on, on_neighbour)))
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
    let mut curves = match side {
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
        Side::Cut(cut) => {
            let t = cut.ok_or_else(|| unsupported("a curved neighbour cut at no parameter"))?;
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
                Err(e) => return searched(Err(e)),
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
///   ([`ExtendRefusal::Folds`]); a neighbour carried on passes beside it
///   ([`ExtendRefusal::NeverMeets`]); it runs past a neighbour's other end, its ends pass each
///   other, or the outline crosses itself ([`ExtendRefusal::CrossesOutline`]);
/// - `Unsupported`: a curve the kernel cannot continue;
/// - `NotConverged`: a meeting point not within the tolerance of both curves;
/// - those of the curve and intersection routines.
pub(super) fn outline(k: &Kernel, asked: &Asked<'_>) -> Result<Outline> {
    let tol = asked.tol;
    let picked = asked.picked;
    let (Some(after), Some(before)) = (asked.round.first(), asked.round.last()) else {
        return Err(unsupported("an outer loop of two edges"));
    };
    let (path, tips) = path_of(k, asked)?;
    let [t0, t1] = tips;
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
    let e0 = ended(k, asked, &path, &c0, t0, tips)?;
    let e1 = ended(k, asked, &path, &c1, t1, tips)?;

    let mut corners = vec![e0.at, e1.at];
    let moved =
        if let Some((curve, orientation)) = path.between(k, picked, t0, e0.on, e1.on, tol)? {
            if let (Path::Arc { center, radius, .. }, On::Past(back)) = (&path, e0.on) {
                // the outermost points of the arc along the plane's axes
                let span = curve.natural_interval();
                let (x, y) = turned(*center, t0, *radius, -back);
                let end = curve.evaluate_point(k, span.max())? - *center;
                let sweep = det::atan2(end.dot(y), end.dot(x)).rem_euclid(TWO_PI);
                let [u, v] = asked.axes;
                for d in [u, v, -u, -v] {
                    if det::atan2(d.dot(y), d.dot(x)).rem_euclid(TWO_PI) < sweep {
                        corners.push(*center + d * *radius);
                    }
                }
            }
            NewCurve {
                from: Some(picked.edge),
                curve,
                orientation,
            }
        } else {
            // the moved line still runs the way the picked one did
            if (e1.at - e0.at).dot(t1.away) <= tol {
                return Err(too_far(ExtendRefusal::CrossesOutline));
            }
            let mut line = segment(e0.at, e1.at)?;
            line.from = Some(picked.edge);
            line
        };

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
    curves.extend(joined(k, &c0, e0.at, &e0.side, None, tol)?);
    curves.push((moved, true));
    curves.extend(joined(k, &c1, e1.at, &e1.side, None, tol)?);
    if curves.len() < 2 {
        return Err(unsupported("a grown outline of one open edge"));
    }
    if crosses(k, &curves, tol)? {
        return Err(too_far(ExtendRefusal::CrossesOutline));
    }
    Ok(Outline {
        curves: curves.into_iter().map(|(c, _)| c).collect(),
        corners,
    })
}

#[cfg(test)]
#[path = "ends_tests.rs"]
mod tests;
