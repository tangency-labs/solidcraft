//! The mitre of two rounds that touch where their rails cross, marched from that touch.
//!
//! Upstream: none (solidcore-native; the fork intersects the two whole rounds,
//! `sm_SrfSrfIntersection`).
//!
//! Both rounds are tangent to the face they share along their rails, so at X, where the rails
//! cross, they are tangent to each other. A trace has no direction there, so the general
//! intersector was asked for every crossing of the two rounds, and it searches both and traces
//! every branch through the touch before one of them is picked. What it looks for is known:
//! the crossing through X. Its direction there is the one along which the two rounds curve
//! alike: with `Q` the difference of their second fundamental forms, `Q(w) = 0` has two lines,
//! and one direction of the four runs into both rounds.
//!
//! The curve is marched from X as cubic Hermite spans to the first far rail of either round,
//! where the whole crossing ends too. Each station is solved on both rounds. A span is split
//! until it is within a tenth of the tolerance of both rounds at its quarters, as
//! `surface_plane_curve` holds its spans.
//! Anything not of this kind gives `None`, and the intersector does it as before.
//! Bounds: [`MOST`] stations, [`PASSES`] passes, [`STEPS`] solver steps. No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // a NaN must take the failing branch

use crate::blend::fillet_geom::p1::{FilletBrep, FilletVertexType};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::curve::curve::Curve;
use crate::error::{ignored, Result};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, EdgeId};

const OP: &str = "blend::fillet_executive::session::touching_mitre";

/// The most stations of one mitre, marched and split.
const MOST: usize = 256;

/// The most times the spans are split.
const PASSES: usize = 8;

/// The Newton steps a station may take.
const STEPS: usize = 16;

/// The least sine between the two rounds' normals a station is solved at.
const CROSSING: f64 = 1e-6;

/// The most sine between them that is a touch.
const TOUCHING: f64 = 1e-2;

/// The least cosine of the mitre's turn over one step (18 degrees).
const TURN: f64 = 0.95;

const FLAGS: EvaluateFlags = EvaluateFlags {
    u_side: Side::Left,
    v_side: Side::Left,
    only_upper_half: true,
    non_zero_tangents: false,
};

/// One round: its domain, and its parameters across on the rail X lies on and on the other.
struct Round<'a> {
    surface: &'a Surface,
    lo: Point2,
    hi: Point2,
    near: f64,
    far: f64,
}

impl Round<'_> {
    /// `uv` held in the domain, where it is past it by no more than rounding.
    fn held(&self, uv: Point2) -> Option<Point2> {
        let pad = (self.hi - self.lo) * 1e-9;
        let inside = uv.x >= self.lo.x - pad.x
            && uv.x <= self.hi.x + pad.x
            && uv.y >= self.lo.y - pad.y
            && uv.y <= self.hi.y + pad.y;
        inside.then(|| {
            Point2::new(
                uv.x.max(self.lo.x).min(self.hi.x),
                uv.y.max(self.lo.y).min(self.hi.y),
            )
        })
    }
}

/// A round's point, first derivatives and unit normal at one place.
#[derive(Clone, Copy)]
struct Place {
    p: Point3,
    su: Vec3,
    sv: Vec3,
    n: Vec3,
}

impl Place {
    fn of(p: Point3, su: Vec3, sv: Vec3) -> Option<Self> {
        let n = su.cross(sv);
        let length = n.length();
        (length > 0.0 && length.is_finite()).then(|| Self {
            p,
            su,
            sv,
            n: n * (1.0 / length),
        })
    }

    /// The parameters' rates along `w`, a vector in the tangent plane.
    fn rate(&self, w: Vec3) -> Point2 {
        let (e, f, g) = (
            self.su.dot(self.su),
            self.su.dot(self.sv),
            self.sv.dot(self.sv),
        );
        let (a, b) = (w.dot(self.su), w.dot(self.sv));
        let det = e * g - f * f;
        Point2::new((g * a - f * b) / det, (e * b - f * a) / det)
    }
}

/// One station: the mitre's point and unit tangent, its parameters on both rounds and their
/// rates per length.
#[derive(Clone, Copy)]
struct Station {
    p: Point3,
    t: Vec3,
    uv: [Point2; 2],
    rate: [Point2; 2],
}

fn place(k: &Kernel, round: &Round<'_>, uv: Point2) -> Result<Option<Place>> {
    let Some(d) = ignored(round.surface.evaluate(k, uv, 1, 1, FLAGS))? else {
        return Ok(None);
    };
    let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    Ok(match (at(0, 0), at(1, 0), at(0, 1)) {
        (Some(p), Some(su), Some(sv)) => Place::of(p, su, sv),
        _ => None,
    })
}

/// The station at two places that agree, its tangent along `along`.
fn station([a, b]: [Place; 2], uv: [Point2; 2], along: Vec3) -> Option<Station> {
    let across = a.n.cross(b.n);
    let length = across.length();
    if !(length > CROSSING) {
        return None;
    }
    let sense = if across.dot(along) < 0.0 { -1.0 } else { 1.0 };
    let t = across * (sense / length);
    Some(Station {
        p: (a.p + b.p) * 0.5,
        t,
        uv,
        rate: [a.rate(t), b.rate(t)],
    })
}

/// The crossing's point on the plane through `q` square to `t`, from the parameters `uv`, both
/// rounds within `fine` of it. `None` where the solve leaves a domain or does not settle.
fn meet(
    k: &Kernel,
    [r0, r1]: &[Round<'_>; 2],
    q: Point3,
    t: Vec3,
    [mut uv0, mut uv1]: [Point2; 2],
    fine: f64,
) -> Result<Option<Station>> {
    for _ in 0..STEPS {
        k.check_cancelled(OP)?;
        let (Some(a), Some(b)) = (place(k, r0, uv0)?, place(k, r1, uv1)?) else {
            return Ok(None);
        };
        // where the two tangent planes and the plane through q meet
        let det = a.n.dot(b.n.cross(t));
        if !(det.abs() > CROSSING) {
            return Ok(None);
        }
        let x =
            q + (b.n.cross(t) * a.n.dot(a.p - q) + t.cross(a.n) * b.n.dot(b.p - q)) * (1.0 / det);
        if (x - a.p).length() <= fine && (x - b.p).length() <= fine {
            return Ok(station([a, b], [uv0, uv1], t));
        }
        let (Some(next0), Some(next1)) = (
            r0.held(uv0 + a.rate(x - a.p)),
            r1.held(uv1 + b.rate(x - b.p)),
        ) else {
            return Ok(None);
        };
        (uv0, uv1) = (next0, next1);
    }
    Ok(None)
}

/// The crossing's point on the far rail of `ending`, from the parameters `on` there and `uv` on
/// `other`; the station's parameters are in that order.
fn meet_far_rail(
    k: &Kernel,
    ending: &Round<'_>,
    other: &Round<'_>,
    [mut on, mut uv]: [Point2; 2],
    along: Vec3,
    fine: f64,
) -> Result<Option<Station>> {
    for _ in 0..STEPS {
        k.check_cancelled(OP)?;
        let (Some(a), Some(b)) = (place(k, ending, on)?, place(k, other, uv)?) else {
            return Ok(None);
        };
        let den = b.n.dot(a.su);
        if !(den.abs() > CROSSING * a.su.length()) {
            return Ok(None);
        }
        let du = b.n.dot(b.p - a.p) / den;
        let x = a.p + a.su * du;
        if (x - a.p).length() <= fine && (x - b.p).length() <= fine {
            return Ok(station([a, b], [on, uv], along));
        }
        let (Some(next_on), Some(next_uv)) = (
            ending.held(Point2::new(on.x + du, on.y)),
            other.held(uv + b.rate(x - b.p)),
        ) else {
            return Ok(None);
        };
        (on, uv) = (next_on, next_uv);
    }
    Ok(None)
}

/// The station at the touch X, `uv` its parameters: its tangent is the direction into both
/// rounds along which they curve alike. `None` where they do not touch there within `tol`.
fn touch(
    k: &Kernel,
    rounds: &[Round<'_>; 2],
    uv: [Point2; 2],
    tol: f64,
) -> Result<Option<Station>> {
    let mut places = Vec::with_capacity(2);
    let mut seconds = Vec::with_capacity(2);
    for (round, uv) in rounds.iter().zip(uv) {
        let Some(d) = ignored(round.surface.evaluate(k, uv, 2, 2, FLAGS))? else {
            return Ok(None);
        };
        let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(p), Some(su), Some(sv), Some(suu), Some(suv), Some(svv)) =
            (at(0, 0), at(1, 0), at(0, 1), at(2, 0), at(1, 1), at(0, 2))
        else {
            return Ok(None);
        };
        let Some(here) = Place::of(p, su, sv) else {
            return Ok(None);
        };
        places.push(here);
        seconds.push([suu, suv, svv]);
    }
    let (&[a, b], &[da, db]) = (places.as_slice(), seconds.as_slice()) else {
        return Ok(None);
    };
    if !(a.n.cross(b.n).length() <= TOUCHING && (a.p - b.p).length() <= tol) {
        return Ok(None);
    }
    // Q, the difference of the second fundamental forms about one normal
    let n = a.n;
    let bend = |at: &Place, [suu, suv, svv]: [Vec3; 3], w: Vec3| {
        let r = at.rate(w);
        (suu * (r.x * r.x) + suv * (2.0 * r.x * r.y) + svv * (r.y * r.y)).dot(n)
    };
    let q = |w: Vec3| bend(&a, da, w) - bend(&b, db, w);
    let e1 = a.su * (1.0 / a.su.length());
    let e2 = n.cross(e1);
    let (q11, q22) = (q(e1), q(e2));
    let q12 = 0.5 * (q(e1 + e2) - q11 - q22);
    // Q(cos, sin) = m + d cos 2x + q12 sin 2x
    let (m, d) = (0.5 * (q11 + q22), 0.5 * (q11 - q22));
    let r = (d * d + q12 * q12).sqrt();
    if !(m.abs() < r) {
        return Ok(None); // they curve alike along no direction, or along one: no crossing
    }
    let (c, s, g) = (d / r, q12 / r, -m / r);
    let h = (1.0 - g * g).max(0.0).sqrt();
    for h in [h, -h] {
        let (cos2, sin2) = (c * g - s * h, s * g + c * h);
        let half = if cos2 >= 0.0 {
            e1 * (1.0 + cos2) + e2 * sin2
        } else {
            e1 * sin2 + e2 * (1.0 - cos2)
        };
        let length = half.length();
        if !(length > 0.0) {
            continue;
        }
        for sense in [1.0, -1.0] {
            let t = half * (sense / length);
            let rate = [a.rate(t), b.rate(t)];
            let inward = rounds
                .iter()
                .zip(rate)
                .all(|(round, rate)| rate.y * (round.far - round.near) > 0.0);
            if inward {
                return Ok(Some(Station {
                    p: (a.p + b.p) * 0.5,
                    t,
                    uv,
                    rate,
                }));
            }
        }
    }
    Ok(None)
}

/// The mitre's end after `last`, no further than `reach` along it: the nearer of the crossings
/// with the two far rails.
fn end_after(
    k: &Kernel,
    rounds: &[Round<'_>; 2],
    last: &Station,
    reach: f64,
    fine: f64,
) -> Result<Option<Station>> {
    let [r0, r1] = rounds;
    let ([uv0, uv1], [rate0, rate1]) = (last.uv, last.rate);
    let mut best: Option<(f64, Station)> = None;
    for (ending, other, from, rate, swapped) in [
        (r0, r1, [uv0, uv1], [rate0, rate1], false),
        (r1, r0, [uv1, uv0], [rate1, rate0], true),
    ] {
        let ([on, uv], [on_rate, uv_rate]) = (from, rate);
        let left = (ending.far - on.y) / on_rate.y;
        if !(left > 0.0 && left <= reach) {
            continue;
        }
        let (Some(on), Some(uv)) = (
            ending.held(Point2::new(on.x + on_rate.x * left, ending.far)),
            other.held(uv + uv_rate * left).or(Some(uv)),
        ) else {
            continue;
        };
        let Some(mut end) = meet_far_rail(k, ending, other, [on, uv], last.t, fine)? else {
            continue;
        };
        if swapped {
            end.uv.reverse();
            end.rate.reverse();
        }
        let away = end.p - last.p;
        let ahead = away.dot(last.t) > 0.0 && away.length() <= reach && end.t.dot(last.t) >= TURN;
        if ahead && best.is_none_or(|(least, _)| away.length() < least) {
            best = Some((away.length(), end));
        }
    }
    Ok(best.map(|(_, end)| end))
}

/// The stations from the touch `first` to the first far rail.
fn march(
    k: &Kernel,
    rounds: &[Round<'_>; 2],
    first: Station,
    width: f64,
    fine: f64,
) -> Result<Option<Vec<Station>>> {
    let mut stations = vec![first];
    let mut last = first;
    let mut h = 0.125 * width;
    while stations.len() < MOST && h > 1e-4 * width {
        // the end, once it is near: no sliver of a span is left before it
        if let Some(end) = end_after(k, rounds, &last, 1.5 * h, fine)? {
            stations.push(end);
            return Ok(Some(stations));
        }
        let ([r0, r1], [uv0, uv1], [rate0, rate1]) = (rounds, last.uv, last.rate);
        let next = match (r0.held(uv0 + rate0 * h), r1.held(uv1 + rate1 * h)) {
            (Some(g0), Some(g1)) => meet(k, rounds, last.p + last.t * h, last.t, [g0, g1], fine)?,
            _ => None,
        };
        match next {
            Some(next) if next.t.dot(last.t) >= TURN && (next.p - last.p).length() <= 1.5 * h => {
                stations.push(next);
                last = next;
            }
            _ => h *= 0.5,
        }
    }
    Ok(None)
}

/// The four Bézier points of the cubic between two ends with their rates.
fn cubic(a: Vec3, ra: Vec3, b: Vec3, rb: Vec3, length: f64) -> [Vec3; 4] {
    let third = length / 3.0;
    [a, a + ra * third, b - rb * third, b]
}

fn cubic_at([p0, p1, p2, p3]: [Vec3; 4], s: f64) -> Vec3 {
    let r = 1.0 - s;
    p0 * (r * r * r) + p1 * (3.0 * r * r * s) + p2 * (3.0 * r * s * s) + p3 * (s * s * s)
}

const fn flat(p: Point2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

/// The spans from `a` to `b`: the mitre's and its trims' on both rounds, over their chord.
fn spans(a: &Station, b: &Station) -> (f64, [Vec3; 4], [[Vec3; 4]; 2]) {
    let length = (b.p - a.p).length();
    let ([a0, a1], [b0, b1]) = (a.uv, b.uv);
    let ([ra0, ra1], [rb0, rb1]) = (a.rate, b.rate);
    let trim = |a, ra, b, rb| cubic(flat(a), flat(ra), flat(b), flat(rb), length);
    (
        length,
        cubic(a.p, a.t, b.p, b.t, length),
        [trim(a0, ra0, b0, rb0), trim(a1, ra1, b1, rb1)],
    )
}

/// Whether the span from `a` to `b` is within `limit` of both rounds at its quarters.
fn holds(
    k: &Kernel,
    rounds: &[Round<'_>; 2],
    a: &Station,
    b: &Station,
    limit: f64,
) -> Result<bool> {
    let (_, curve, trims) = spans(a, b);
    for s in [0.5, 0.25, 0.75] {
        let on = cubic_at(curve, s);
        for (round, trim) in rounds.iter().zip(trims) {
            let uv = cubic_at(trim, s);
            let Some(uv) = round.held(Point2::new(uv.x, uv.y)) else {
                return Ok(false);
            };
            match ignored(round.surface.evaluate_point(k, uv))? {
                Some(p) if (p - on).length() <= limit => {}
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// The stations, every span that does not hold split in its middle until all do.
fn split(
    k: &Kernel,
    rounds: &[Round<'_>; 2],
    mut stations: Vec<Station>,
    tol: f64,
    fine: f64,
) -> Result<Option<Vec<Station>>> {
    // the spans known to hold, by the station they start at
    let mut held = vec![false; stations.len()];
    for _ in 0..PASSES {
        let mut next = Vec::with_capacity(2 * stations.len());
        let mut next_held = Vec::with_capacity(2 * stations.len());
        let mut whole = true;
        for ((a, b), &known) in stations.iter().zip(stations.iter().skip(1)).zip(&held) {
            next.push(*a);
            if known || holds(k, rounds, a, b, 0.1 * tol)? {
                next_held.push(true);
                continue;
            }
            whole = false;
            let (length, curve, [t0, t1]) = spans(a, b);
            let [r0, r1] = rounds;
            let (m0, m1) = (cubic_at(t0, 0.5), cubic_at(t1, 0.5));
            let (Some(g0), Some(g1)) = (
                r0.held(Point2::new(m0.x, m0.y)),
                r1.held(Point2::new(m1.x, m1.y)),
            ) else {
                return Ok(None);
            };
            let chord = (b.p - a.p) * (1.0 / length);
            let Some(mid) = meet(k, rounds, cubic_at(curve, 0.5), chord, [g0, g1], fine)? else {
                return Ok(None);
            };
            let along = (mid.p - a.p).dot(chord);
            if !(along > 0.25 * length && along < 0.75 * length && mid.t.dot(a.t) > 0.0) {
                return Ok(None);
            }
            next.push(mid);
            next_held.extend([false, false]);
        }
        if whole {
            return Ok(Some(stations));
        }
        next.extend(stations.last());
        if next.len() > MOST {
            return Ok(None);
        }
        (stations, held) = (next, next_held);
    }
    Ok(None)
}

/// A cubic of Bézier spans over `knots`.
fn joined(dim: u64, points: &[Point3], knots: &[f64]) -> Result<Curve> {
    let last = knots.len().saturating_sub(1);
    let multiplicities: Vec<usize> = (0..knots.len())
        .map(|i| if i == 0 || i == last { 4 } else { 3 })
        .collect();
    Ok(Curve::from(BSplineCurve::create_canonical(
        &CanonicalData {
            dim,
            degree: 3,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &multiplicities,
            knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: None,
            trim: None,
        },
    )?))
}

/// The crossing of `surfaces` from `x`, where they touch on a side of both, to the first
/// other side of either: the curve and its trims on both, from `x` unless `reversed`.
fn crossing_from_touch(
    k: &Kernel,
    surfaces: [&Surface; 2],
    x: Point3,
    reversed: bool,
    tol: f64,
) -> Result<Option<(Curve, [Curve; 2])>> {
    // as the intersector: a round whose net is within the tolerance evaluates as its net
    let _scope = NetScope::within(k, tol);
    let mut rounds = Vec::with_capacity(2);
    let mut at = Vec::with_capacity(2);
    let mut width = f64::INFINITY;
    for surface in surfaces {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let dropped =
            ignored(surface.drop_point::<NoObject>(k, x, &domain, &DropPointOptions::default()))?;
        let Some(dropped) = dropped.filter(|d| d.success && d.gap <= tol) else {
            return Ok(None);
        };
        let uv = dropped.result_uv;
        let (lo, hi) = (domain.min(), domain.max());
        let (near, far) = if uv.y - lo.y <= hi.y - uv.y {
            (lo.y, hi.y)
        } else {
            (hi.y, lo.y)
        };
        // X is on the rail
        let on = Point2::new(uv.x, near);
        let Some(rail) = ignored(surface.evaluate_point(k, on))? else {
            return Ok(None);
        };
        let Some(across) = ignored(surface.evaluate_point(k, Point2::new(uv.x, far)))? else {
            return Ok(None);
        };
        if (rail - x).length() > tol {
            return Ok(None);
        }
        width = width.min((across - rail).length());
        rounds.push(Round {
            surface,
            lo,
            hi,
            near,
            far,
        });
        at.push(on);
    }
    let (Ok(rounds), Ok(at)) = (
        <[Round<'_>; 2]>::try_from(rounds),
        <[Point2; 2]>::try_from(at),
    ) else {
        return Ok(None);
    };
    let fine = 1e-4 * tol;
    let Some(first) = touch(k, &rounds, at, tol)? else {
        return Ok(None);
    };
    let Some(stations) = march(k, &rounds, first, width, fine)? else {
        return Ok(None);
    };
    let Some(mut stations) = split(k, &rounds, stations, tol, fine)? else {
        return Ok(None);
    };
    if reversed {
        stations.reverse();
        for st in &mut stations {
            st.t = -st.t;
            st.rate = st.rate.map(|rate| rate * -1.0);
        }
    }

    let mut knots = vec![0.0];
    let mut points: [Vec<Point3>; 3] = Default::default();
    let mut along = 0.0;
    for (a, b) in stations.iter().zip(stations.iter().skip(1)) {
        let (length, curve, [t0, t1]) = spans(a, b);
        along += length;
        knots.push(along);
        for (points, span) in points.iter_mut().zip([curve, t0, t1]) {
            points.extend(span.into_iter().skip(usize::from(!points.is_empty())));
        }
    }
    let [curve, trim0, trim1] = points;
    // the trims stay on their rounds
    for (round, trim) in rounds.iter().zip([&trim0, &trim1]) {
        if trim
            .iter()
            .any(|p| round.held(Point2::new(p.x, p.y)).is_none())
        {
            return Ok(None);
        }
    }
    Ok(Some((
        joined(3, &curve, &knots)?,
        [joined(2, &trim0, &knots)?, joined(2, &trim1, &knots)?],
    )))
}

/// What the caller of [`touching_mitre`] knows of the mitre's other end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MitreEnd {
    /// It is placed already, or the mitre is not marched.
    Placed,
    /// The caller places it on the curve.
    OnTheCurve,
}

/// Gives the mitre `mitre`, the crossing of two rounds from their rails' crossing X, its curve
/// and trims (module docs), and answers whether it did. Where the other end is placed already
/// the curve must end there within a tenth of `tol`, as it holds the rounds: a curve ending
/// further beside it left the vertex's gap at the edge's very tolerance, and the body was refused
/// for it. Two exact rounds are left to the intersector: a round run along their mitre after them
/// did not keep its definition on the marched curve. Nothing is changed on `false`.
///
/// # Errors
///
/// [`crate::error::SolidError::NotFound`] for a dangling id; cancellation and unported paths
/// of the evaluations; those of making the curves.
pub(super) fn touching_mitre(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    mitre: EdgeId,
    tol: f64,
    other_end: MitreEnd,
) -> Result<bool> {
    if pseudo.brep().edge(mitre)?.curve.is_some() {
        return Ok(false);
    }
    let Some(start) = edge::vertex(pseudo.brep(), mitre)? else {
        return Ok(false);
    };
    let Some(end) = edge::other_vertex(pseudo.brep(), mitre, Some(start))? else {
        return Ok(false);
    };
    let crossing = |v| -> Result<bool> {
        let v = pseudo.fillet_vertex(v)?;
        Ok(v.fillet_vertex_type() == FilletVertexType::RailXRail && v.is_processed())
    };
    let (x, other, reversed) = match (crossing(start)?, crossing(end)?) {
        (true, false) => (start, end, false),
        (false, true) => (end, start, true),
        _ => return Ok(false),
    };
    let Some(prim) = eu1::primary_edgeuse(pseudo.brep(), mitre)? else {
        return Ok(false);
    };
    let Some(mate) = eu1::mate(pseudo.brep(), prim)? else {
        return Ok(false);
    };
    let (Some(g0), Some(g1)) = (
        pseudo.fillet_edgeuse(prim)?.fillet_geom(),
        pseudo.fillet_edgeuse(mate)?.fillet_geom(),
    ) else {
        return Ok(false);
    };
    let (Some(s0), Some(s1)) = (
        pseudo.geom(g0)?.fillet_surface(None)?,
        pseudo.geom(g1)?.fillet_surface(None)?,
    ) else {
        return Ok(false);
    };
    let traced = |s: &Surface| {
        s.procedural_blend()
            .is_some_and(|round| round.bound() > 0.0)
    };
    if g0 == g1 || !traced(s0) || !traced(s1) {
        return Ok(false);
    }
    let found = crossing_from_touch(k, [s0, s1], pseudo.vertex_point(x)?, reversed, tol)?;
    let Some((curve, [trim0, trim1])) = found else {
        return Ok(false);
    };
    let ivl = curve.natural_interval();
    if pseudo.fillet_vertex(other)?.is_processed() {
        let far = if reversed { ivl.min() } else { ivl.max() };
        let off = curve.evaluate_point(k, far)? - pseudo.vertex_point(other)?;
        if !(off.length() <= 0.1 * tol) {
            return Ok(false);
        }
    } else if other_end == MitreEnd::Placed {
        return Ok(false);
    }
    set_edge_curve(pseudo.brep_mut(), mitre, Some(curve))?;
    edge::set_interval(pseudo.brep_mut(), mitre, &ivl)?;
    pseudo.set_edgeuse_uv_curve(prim, Some(trim0), true, true)?;
    pseudo.set_edgeuse_uv_curve(mate, Some(trim1), true, true)?;
    super::note_mitre_marched();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};

    /// `(u, v, c v^2 / 2)` over `[0, 2] x [0, 1]`, or that with x and y exchanged.
    fn trough(c: f64, exchanged: bool) -> Surface {
        let net: Vec<Vec<CPoint>> = [0.0, 2.0]
            .into_iter()
            .map(|u| {
                [(0.0, 0.0), (0.5, 0.0), (1.0, 0.5 * c)]
                    .into_iter()
                    .map(|(v, z)| {
                        let (x, y) = if exchanged { (v, u) } else { (u, v) };
                        CPoint::new(x, y, z, NOW)
                    })
                    .collect()
            })
            .collect();
        let (uk, vk) = ([0.0, 0.0, 2.0, 2.0], [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        Surface::from(BSplineSurface::from_data(1, 2, 1, 2, 3, 5, &net, &uk, &vk).unwrap())
    }

    /// Two troughs touching the plane z = 0 along the axes, so each other at the origin, cross
    /// over `x = 2 y` (one bends 4 times as much), up to the far side of the flatter one.
    #[test]
    fn a_crossing_is_marched_from_the_touch_it_starts_at() {
        let k = Kernel::new(&KernelOptions::default());
        let (steep, flat) = (trough(4.0, false), trough(1.0, true));
        let tol = 1e-5;
        for reversed in [false, true] {
            let (curve, trims) =
                crossing_from_touch(&k, [&steep, &flat], Point3::ZERO, reversed, tol)
                    .unwrap()
                    .unwrap();
            let ivl = curve.natural_interval();
            for i in 0..=40 {
                let t = ivl.evaluate(f64::from(i) / 40.0);
                let p = curve.evaluate_point(&k, t).unwrap();
                assert!((p.x - 2.0 * p.y).abs() < tol, "{p:?} is off x = 2 y");
                assert!(
                    (p.z - 0.5 * p.x * p.x).abs() < tol,
                    "{p:?} is off the troughs"
                );
                for (surface, trim) in [&steep, &flat].into_iter().zip(&trims) {
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let on = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    assert!(on.distance(p) < tol);
                }
            }
            let ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
            let [from, to] = if reversed { [ends[1], ends[0]] } else { ends };
            assert!(
                from.length() < tol,
                "it starts at the touch, not at {from:?}"
            );
            assert!(
                to.distance(Point3::new(1.0, 0.5, 0.5)) < tol,
                "ends at {to:?}"
            );
        }
    }

    /// Two surfaces that cross square to each other at the point have no touch to start from.
    #[test]
    fn a_plain_crossing_is_left_to_the_intersector() {
        let k = Kernel::new(&KernelOptions::default());
        let flat = trough(0.0, false);
        let upright = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 2.0, 0.0),
                Point3::new(0.0, 0.0, 1.0),
                Point3::new(0.0, 2.0, 1.0),
            )
            .unwrap(),
        );
        let found = crossing_from_touch(&k, [&flat, &upright], Point3::ZERO, false, 1e-5).unwrap();
        assert!(found.is_none());
    }
}
