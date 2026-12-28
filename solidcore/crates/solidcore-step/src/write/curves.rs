//! Curves that bound no body, as ISO 10303-42 wireframe geometry: each [`CurveSet`] becomes a
//! `GEOMETRIC_CURVE_SET` with the set's name, its curves bounded and named, in a
//! `GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION` that [`super::product`] links to the
//! shape of the product the curves belong to.
//!
//! The representation takes bounded curves only, so a record curve over an interval is first made
//! one ([`bounded`]): a line or an arc of a circle or an ellipse is a `TRIMMED_CURVE` on it with
//! both the parameters and the points of its ends, a whole circle or ellipse is itself, and a
//! B-spline is the spline that ends at its interval, its knots and control points untouched when
//! that is all of it. Nothing is approximated: a curve STEP cannot state exactly is refused.
//!
//! [`Bounded`] is also what an IGES writer takes, which states the same ends in entities of its
//! own.
//!
//! Origin: new in solidcore, with no SMLib counterpart.
//!
//! Deviations: none.

use std::f64::consts::TAU;
use std::sync::Arc;

use solidcore_nurbs::spline::{HPoint, segment};
use solidcore_record::brep::Curve as BCurve;
use solidcore_record::curve_set::CurveSet;

use super::topology::{curve_with_shift, degree};
use super::{GeomWriter, list, r};
use crate::geom::{Curve, P3, Trim, TrimPreference, norm, sub};
use crate::p21::Param;
use crate::read::R;

/// How near to a whole turn (radians) an arc is the whole circle or ellipse, and how near to an end
/// of its domain, in parts of the span there, an interval of a spline reaches it: rounding.
const WHOLE: f64 = 1e-12;

/// A curve with two ends: a STEP curve over a range of its parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct Bounded {
    /// The curve the range is on. A line starts at its origin and its parameter is the length
    /// from there; a spline's or a polyline's domain is the range.
    pub basis: Curve,
    /// Its parameters at the start and at the end, the start's below the end's.
    pub range: [f64; 2],
    /// The point at the start.
    pub start: P3,
    /// The point at the end, `start` itself when `closed` is set.
    pub end: P3,
    /// Whether it is a whole circle or ellipse.
    pub closed: bool,
}

/// `curve` over `interval` of its parameter, as a STEP curve with ends. A B-spline's
/// `closed_curve` is decided at `tolerance`.
///
/// # Errors
///
/// An interval that is not one on the curve, a curve with no length, or one STEP has no form for
/// (a traced intersection of two surfaces).
pub fn bounded(curve: &BCurve, interval: [f64; 2], tolerance: f64) -> R<Bounded> {
    let [t0, t1] = interval;
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Err(format!("[{t0}, {t1}] is no interval of a curve"));
    }
    let (basis, range, closed) = match curve {
        BCurve::Line { start, end } => {
            let (line, _) = curve_with_shift(curve, tolerance)?;
            let from = if t0 == 0.0 { *start } else { at(&line, t0)? };
            let to = if t1 == 1.0 { *end } else { at(&line, t1)? };
            let Curve::Line { direction, .. } = line else { return Err("a line that is no line".into()) };
            let length = norm(sub(to, from));
            return Ok(Bounded {
                basis: Curve::Line { origin: from, direction, magnitude: 1.0 },
                range: [0.0, length],
                start: from,
                end: to,
                closed: false,
            });
        }
        BCurve::Circle { .. } | BCurve::Ellipse { .. } => {
            let (conic, shift) = curve_with_shift(curve, tolerance)?;
            (conic, [t0 + shift, t1 + shift], t1 - t0 >= TAU - WHOLE)
        }
        BCurve::Polyline { points } => (Curve::Polyline(polyline(points, interval)?), interval, false),
        BCurve::Spline { knots, points } => {
            let controls = || points.iter().map(|p| HPoint { x: p[0], y: p[1], z: p[2], w: 1.0 }).collect::<Vec<_>>();
            let (cut, range) = match cut(knots, points.len(), interval, controls)? {
                None => (curve_with_shift(curve, tolerance)?.0, domain(knots, points.len())?),
                Some((knots, controls)) => {
                    let points = controls.iter().map(|h| [h.x, h.y, h.z]).collect();
                    (curve_with_shift(&BCurve::Spline { knots, points }, tolerance)?.0, interval)
                }
            };
            (cut, range, false)
        }
        BCurve::RationalSpline { knots, homogeneous } => {
            let controls = || homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect::<Vec<_>>();
            let (cut, range) = match cut(knots, homogeneous.len(), interval, controls)? {
                None => (curve_with_shift(curve, tolerance)?.0, domain(knots, homogeneous.len())?),
                Some((knots, controls)) => {
                    let homogeneous = controls.iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
                    (curve_with_shift(&BCurve::RationalSpline { knots, homogeneous }, tolerance)?.0, interval)
                }
            };
            (cut, range, false)
        }
        BCurve::SurfaceIntersection { .. } => return Err(super::topology::unsupported("a traced intersection curve")),
    };
    // A polyline cut out of a longer one has its own parameter, from 0.
    let range = match &basis {
        Curve::Polyline(points) => [0.0, points.len().saturating_sub(1) as f64],
        _ => range,
    };
    let start = at(&basis, range[0])?;
    let end = if closed { start } else { at(&basis, range[1])? };
    Ok(Bounded { basis, range, start, end, closed })
}

impl Bounded {
    /// The one STEP entity it is: a line, a circle or an ellipse trimmed at its ends, each given by
    /// its parameter and its point, or the curve itself where that has the ends already.
    #[must_use]
    pub fn step(&self) -> Curve {
        let turn = match self.basis {
            Curve::Line { .. } => false,
            Curve::Circle { .. } | Curve::Ellipse { .. } if !self.closed => true,
            _ => return self.basis.clone(),
        };
        // STEP takes the parameter of a closed curve modulo its turn: an arc over the start of
        // its circle ends at a smaller parameter than it starts at.
        let parameter = |t: f64| if turn { within_a_turn(t) } else { t };
        let [t0, t1] = self.range;
        Curve::Trimmed {
            basis: Arc::new(self.basis.clone()),
            trim_1: vec![Trim::Point(self.start), Trim::Parameter(parameter(t0))],
            trim_2: vec![Trim::Point(self.end), Trim::Parameter(parameter(t1))],
            sense: true,
            preference: TrimPreference::Parameter,
        }
    }
}

/// The angle as one in `[0, 2π)`, and 0 where only rounding keeps it from a whole turn.
fn within_a_turn(t: f64) -> f64 {
    let t = t.rem_euclid(TAU);
    if TAU - t <= WHOLE { 0.0 } else { t }
}

fn at(curve: &Curve, t: f64) -> R<P3> {
    curve.point(t).filter(|p| p.iter().all(|x| x.is_finite())).ok_or_else(|| format!("a curve with no point at {t}"))
}

/// The domain of a B-spline on `knots` with `count` control points.
fn domain(knots: &[f64], count: usize) -> R<[f64; 2]> {
    let degree = degree(knots, count)?;
    match (knots.get(degree), knots.get(count)) {
        (Some(a), Some(b)) if a < b => Ok([*a, *b]),
        _ => Err("a B-spline with no domain".into()),
    }
}

/// The part of a B-spline on `interval`, its knots and `controls`, exactly
/// ([`solidcore_nurbs::spline::segment`]); `None` where that is all of a spline that already
/// starts at its first control point and ends at its last, which is written as it is.
///
/// An end is taken as the domain's where it is within [`WHOLE`] of the first or last span: a
/// spline of degree `p` goes at most `p` legs of its control polygon over that span, so its end
/// moves by `p * WHOLE` of the longest leg at most. A part of the whole domain has no such bound,
/// as a span may be narrower than it. Past the domain there is no curve to lose.
fn cut(knots: &[f64], count: usize, [t0, t1]: [f64; 2], controls: impl Fn() -> Vec<HPoint>) -> R<Option<(Vec<f64>, Vec<HPoint>)>> {
    let p = degree(knots, count)?;
    let [lo, hi] = domain(knots, count)?;
    let first = knots.iter().copied().find(|k| *k > lo).unwrap_or(hi);
    let last = knots.iter().rev().copied().find(|k| *k < hi).unwrap_or(lo);
    let past = WHOLE * (hi - lo);
    let from = if lo - t0 <= past && t0 - lo <= WHOLE * (first - lo) { lo } else { t0 };
    let to = if t1 - hi <= past && hi - t1 <= WHOLE * (hi - last) { hi } else { t1 };
    let clamped = knots.iter().take(p + 1).all(|k| *k == lo) && knots.iter().rev().take(p + 1).all(|k| *k == hi);
    if from == lo && to == hi && clamped {
        return Ok(None);
    }
    segment(p, knots, &controls(), from, to).map(Some).map_err(|e| e.to_string())
}

/// The points of a polyline on `interval`, segment `i` being `[i, i + 1]`.
fn polyline(points: &[P3], [t0, t1]: [f64; 2]) -> R<Vec<P3>> {
    let last = points.len().saturating_sub(1) as f64;
    if !(t0 >= 0.0 && t1 <= last) {
        return Err(format!("[{t0}, {t1}] is not on a polyline of {} points", points.len()));
    }
    let whole = Curve::Polyline(points.to_vec());
    let inner = points.iter().enumerate().filter(|(i, _)| (*i as f64) > t0 && (*i as f64) < t1).map(|(_, p)| *p);
    let mut out = vec![at(&whole, t0)?];
    out.extend(inner);
    out.push(at(&whole, t1)?);
    Ok(out)
}

/// Write `sets` as `GEOMETRIC_CURVE_SET`s, each with its name and its curves', and give their
/// entity ids. A set with no curve is left out. `Err` is the name of the set that does not write
/// and why.
pub(super) fn curve_sets(g: &mut GeomWriter<'_>, sets: &[CurveSet], tolerance: f64) -> Result<Vec<u64>, (String, String)> {
    let mut out = Vec::new();
    for set in sets.iter().filter(|s| !s.curves.is_empty()) {
        let mut members = Vec::new();
        for c in &set.curves {
            let made = bounded(&c.curve, c.interval, tolerance).map_err(|e| (set.name.clone(), format!("curve {}: {e}", c.name)))?;
            let id = g.named_curve(&c.name, &made.step());
            // The members are a set: one curve given twice is one member.
            if !members.contains(&id) {
                members.push(id);
            }
        }
        out.push(g.w.add_distinct("GEOMETRIC_CURVE_SET", &[Param::Str(set.name.clone()), list(members.into_iter().map(r).collect())]));
    }
    Ok(out)
}
