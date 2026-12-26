//! Not upstream (tangency-labs/solidcraft#39489): a curve with a loose end, where two faces run
//! within the tolerance of each other.
//!
//! ## The case
//!
//! A face of a block beside a round of varying radius is pushed in. The slice taken off has an
//! upright wall G over the round's end arc; the round's own wall F starts along G there. Near
//! the arc F and G are nowhere farther apart than the tolerance, and nowhere at a measurable
//! angle, so whether they cross at a point is decided by the last digits of the round's net.
//! The tracer then finds, or doesn't, a crossing that leaves the arc's end and stops
//! 0.005 to 0.014 mm on, in the middle of both faces, where it can no longer tell them apart.
//!
//! Such a curve divides neither face: one end is joined to nothing. Imprinted, it is a spur in
//! a loop of each face, and no region of the result was left bounded ("keeps faces that bound
//! no material").
//!
//! ## The rule
//!
//! [`drop_curves_with_a_loose_end`] drops a curve of a face pair when
//! - the pair is not coincident, and the curve is one interval, inside both faces;
//! - one of its ends, P, is inside both faces, and the other is on an edge or a vertex;
//! - no other interval, and no single point of the intersection, ends within the tolerance
//!   of P; and
//! - F and G stay within the tolerance of each other along it: with `a` the largest angle
//!   between them at [`SAMPLES`] points of the curve and `L` its length, `L sin a` is under the
//!   tolerance. A strip as wide as the curve is long then holds no point where one face is
//!   measurably on one side of the other, so the curve says nothing about either.
//!
//! Where the faces do cross at an angle, a loose end is a curve the tracer lost, and it stays.
//! `a` is read at samples, not bounded: a fitted face that turns between two of them is not
//! seen. So a combine keeps every loose end at first, as before there was the rule, and is done
//! again by the rule, and with every one dropped, where the result does not stand
//! ([`DoubtfulCurves`]).

use crate::error::Result;
use crate::intersect::curve_class::p1::CurveInterval;
use crate::intersect::point_class::{ClassGeometry, ClassObject, PointClassType};
use crate::kernel::{DoubtfulCurves, Kernel};
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::topology::face::p2 as face;

use super::coincident_strip::FacePairIntersection;
use super::duplicate_edge_run::{face_of, point_of};
use super::p1::{can_imprint, ignore_soft};

const OP: &str = "boolean::topology_intersector::loose_end::drop_curves_with_a_loose_end";

/// Points of a curve, its two ends among them, at which its faces' angle is read.
const SAMPLES: u32 = 9;

/// The parameter of the end of `on_1`/`on_2` (one interval on both faces) that is inside both
/// faces, where the other end is on an edge or a vertex of one of them.
fn loose_end<O: ClassObject>([on_1, on_2]: [&CurveInterval<O>; 2]) -> Option<f64> {
    let inside = |a: PointClassType, b: PointClassType| {
        a == PointClassType::Face && b == PointClassType::Face
    };
    if !inside(on_1.mid.point_class(), on_2.mid.point_class()) {
        return None;
    }
    let (s1, s2) = (on_1.start.point_class(), on_2.start.point_class());
    let (e1, e2) = (on_1.end.point_class(), on_2.end.point_class());
    let bounded =
        |a: PointClassType, b: PointClassType| can_imprint(a) && can_imprint(b) && !inside(a, b);
    if inside(e1, e2) && bounded(s1, s2) {
        Some(on_1.interval.max())
    } else if inside(s1, s2) && bounded(e1, e2) {
        Some(on_1.interval.min())
    } else {
        None
    }
}

/// Whether something else of the intersection ends within `tol` of `p`: an interval other than
/// the only one of curve `skip` (its pair and place), or a single point.
fn meets_another<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    skip: (usize, usize),
    p: Point3,
    tol: f64,
) -> Result<bool> {
    for (pi, (_, _, _, fi, points)) in intersections.iter().enumerate() {
        k.check_cancelled(OP)?;
        if points.iter().any(|q| q.distance(p) <= tol) {
            return Ok(true);
        }
        for (ci, cc) in fi.cc1.iter().enumerate() {
            if (pi, ci) == skip {
                continue;
            }
            for ll in 0..cc.size() {
                let interval = cc.at(ll)?.interval;
                for t in [interval.min(), interval.max()] {
                    if point_of(k, g, cc, t)?.is_some_and(|q| q.distance(p) <= tol) {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether the two faces of `pair` stay within `tol` of each other along its curve `ci`, whose
/// only interval is `interval` (module docs, "The rule"). `false` where a normal is not known.
fn faces_run_together<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    pair: &FacePairIntersection<O>,
    ci: usize,
    tol: f64,
) -> Result<bool> {
    let (f1, f2, _, fi, _) = pair;
    let [curves, uv1, uv2] = &fi.cc_curves;
    let Some(cc) = fi.cc1.get(ci) else {
        return Ok(false);
    };
    // (a curve without a hit has no classification, so the lists don't run along with those;
    // and one that lost a curve names none)
    let Some(at) = curves.iter().position(|&h| Some(h) == cc.curve()) else {
        return Ok(false);
    };
    if uv1.len() != curves.len() || uv2.len() != curves.len() {
        return Ok(false);
    }
    let interval = cc.at(0)?.interval;
    let normal = |f: O, uv: &[O], t: f64| -> Result<Option<Vec3>> {
        let Some((b, id)) = face_of(g, f) else {
            return Ok(None);
        };
        let Some(curve) = uv.get(at).and_then(|&h| g.curve(h)) else {
            return Ok(None);
        };
        let (Some(surface), Some(p)) = (
            face::surface(b, id)?,
            ignore_soft(curve.evaluate_point(k, t))?,
        ) else {
            return Ok(None);
        };
        ignore_soft(surface.evaluate_normal(k, Point2::new(p.x, p.y), Side::Left, Side::Left))
    };
    let (mut length, mut sine) = (0.0_f64, 0.0_f64);
    let mut last: Option<Point3> = None;
    for i in 0..SAMPLES {
        let t = interval.evaluate(f64::from(i) / f64::from(SAMPLES - 1));
        let (Some(p), Some(n1), Some(n2)) = (
            point_of(k, g, cc, t)?,
            normal(*f1, uv1, t)?,
            normal(*f2, uv2, t)?,
        ) else {
            return Ok(false);
        };
        let s = n1.cross(n2).length();
        // (a normal that is no number, or none, says nothing)
        if !s.is_finite() || n1.length() < 0.5 || n2.length() < 0.5 {
            return Ok(false);
        }
        sine = sine.max(s);
        length += last.map_or(0.0, |q| q.distance(p));
        last = Some(p);
    }
    Ok(length * sine < tol)
}

/// Drops the curves with a loose end along which their two faces stay within `tol` of each
/// other (module docs), or every one, or none, as [`DoubtfulCurves`] says. Returns how many.
///
/// # Errors
///
/// Those of the curve evaluations and the topology reads; cancellation.
pub(super) fn drop_curves_with_a_loose_end<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
    tol: f64,
) -> Result<usize> {
    crate::profile::profile_scope!(k, "boolean::drop_curves_with_a_loose_end");
    let curves = k.contact_readings().doubtful_curves();
    let found = curves_with_a_loose_end(k, g, intersections, tol, curves);
    if curves == DoubtfulCurves::SharedRuns {
        if found.is_err() {
            // (none is dropped; what cannot be read is in doubt)
            k.check_cancelled(OP)?;
            k.contact_readings().note_loose_end(true);
        }
        return Ok(0);
    }
    let loose = found?;
    for &(pi, ci) in &loose {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        for cc in [fi.cc1.get_mut(ci), fi.cc2.get_mut(ci)]
            .into_iter()
            .flatten()
        {
            cc.remove_at(0)?;
        }
    }
    Ok(loose.len())
}

/// The curves with a loose end that `curves` drops, by pair and place, each loose end noted
/// ([`DoubtfulCurves::SharedRuns`] is told those [`DoubtfulCurves::Measured`] drops).
fn curves_with_a_loose_end<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    tol: f64,
    curves: DoubtfulCurves,
) -> Result<Vec<(usize, usize)>> {
    let mut loose: Vec<(usize, usize)> = Vec::new();
    for (pi, pair) in intersections.iter().enumerate() {
        let (_, _, are_coincident, fi, _) = pair;
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            if c1.size() != 1 || c2.size() != 1 {
                continue;
            }
            let Some(t) = loose_end([c1.at(0)?, c2.at(0)?]) else {
                continue;
            };
            let Some(p) = point_of(k, g, c1, t)? else {
                continue;
            };
            if meets_another(k, g, intersections, (pi, ci), p, tol)? {
                continue;
            }
            let dropped = curves == DoubtfulCurves::All || faces_run_together(k, g, pair, ci, tol)?;
            k.contact_readings().note_loose_end(dropped);
            if dropped {
                loose.push((pi, ci));
            }
        }
    }
    Ok(loose)
}
