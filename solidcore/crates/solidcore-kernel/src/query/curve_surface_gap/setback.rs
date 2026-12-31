//! Whether a curve keeps its distance from another all along it, proved: the contact line of a
//! chamfer, from the edge the chamfer was asked along (not upstream,
//! tangency-labs/solidcraft#41179 review).
//!
//! **The proof.** On a piece of the curve `C`, over the fraction `x` in `[0, 1]`, the edge `E` is
//! taken over the piece between the feet of the piece's ends, at the same fraction. Both are
//! rational polynomials of `x` there, so `D = C - E` is `N / W` with `N` and `W` polynomials, and
//! so are the two things a setback `d` asks: `|D| = d`, and `D` square to `E'`. Their Bernstein
//! coefficients, every rounding enclosed, bound them over the whole piece. A piece whose bounds
//! are too wide is halved: the pieces are matched better, and the coefficients close in on the
//! polynomials, both by the square of the length.

use super::{bernstein_product, bezier_chain, bezier_part, clamped, distinct_knots};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::Curve;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::nurbs::curve_enclosure::NurbsCurve;
use crate::query::tangent_edge::curve_nurbs;
use crate::surface::surface::composed_trim_gap::bezier_segment;
use crate::{Result, SolidError};

const OP: &str = "query::curve_surface_gap::setback";

/// How far off square to the edge the line from it may be, as a part of its length: the
/// straight distance in the plane square to the edge is then the line's, less at most about half
/// the square of this.
const SQUARE: f64 = 1e-3;
/// The pieces looked at before a curve is left unproved. A work budget, not a tolerance.
const MOST_PIECES: usize = 8192;
/// How close, as a part of the curve's parameters, two ends of pieces are one.
const HAIR: f64 = 1e-12;
/// The halvings that place the end of a piece where the curve passes a knot of the edge: all a
/// double has.
const HALVINGS: usize = 60;

/// A curve and the part of it that is meant.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    /// The curve.
    pub curve: &'a Curve,
    /// The parameters it runs over, in order.
    pub range: [f64; 2],
}

/// One curve's data on the parameters of its pieces.
struct Pieces {
    data: NurbsCurve,
    chain: bool,
    knots: Vec<f64>,
}

impl Pieces {
    /// `None` for a curve with no NURBS form, or knots its segments are not read from.
    fn of(curve: &Curve) -> Result<Option<Self>> {
        let Some(data) = curve_nurbs(curve)? else {
            return Ok(None);
        };
        let chain = bezier_chain(&data.u, data.p, data.n);
        if !chain && !clamped(&data.u, data.p, data.n) {
            return Ok(None);
        }
        let knots = distinct_knots(&data.u);
        Ok(Some(Self { data, chain, knots }))
    }

    /// The homogeneous Bernstein points of the curve from parameter `a` to `b` (either way
    /// round), a list for each coordinate; `None` across a knot.
    fn between(&self, a: f64, b: f64) -> Option<[Vec<Ivl>; 4]> {
        let (lo, hi) = (a.min(b), a.max(b));
        let i = self.knots.partition_point(|&x| x <= lo).checked_sub(1)?;
        let span = [*self.knots.get(i)?, *self.knots.get(i + 1)?];
        let segment = bezier_segment(&self.data, self.chain, span[0])?;
        let mut part = bezier_part(&segment, span, [lo, hi])?;
        if b < a {
            part.reverse();
        }
        let of = |c: usize| part.iter().filter_map(|p| p.get(c).copied()).collect();
        Some([of(0), of(1), of(2), of(3)])
    }
}

/// The sum of the products of `x` and `y`, coordinate by coordinate.
fn dot(x: &[Vec<Ivl>; 3], y: &[Vec<Ivl>; 3]) -> Option<Vec<Ivl>> {
    let mut sum: Option<Vec<Ivl>> = None;
    for (x, y) in x.iter().zip(y) {
        let product = bernstein_product(x, y)?;
        sum = Some(match sum {
            Some(sum) => sum.iter().zip(&product).map(|(&a, &b)| a + b).collect(),
            None => product,
        });
    }
    sum
}

/// `x a - y b` for each coordinate of `x` and `y`.
fn crossed(x: &[Vec<Ivl>; 3], a: &[Ivl], y: &[Vec<Ivl>; 3], b: &[Ivl]) -> Option<[Vec<Ivl>; 3]> {
    let [x0, x1, x2] = x;
    let [y0, y1, y2] = y;
    let one = |x: &[Ivl], y: &[Ivl]| -> Option<Vec<Ivl>> {
        let (p, q) = (bernstein_product(x, a)?, bernstein_product(y, b)?);
        (p.len() == q.len()).then(|| p.iter().zip(&q).map(|(&p, &q)| p - q).collect())
    };
    Some([one(x0, y0)?, one(x1, y1)?, one(x2, y2)?])
}

/// The Bernstein coefficients of the derivative.
fn slope(x: &[Ivl]) -> Vec<Ivl> {
    let degree = Ivl::from(x.len().saturating_sub(1) as f64);
    let next = x.iter().skip(1);
    x.iter()
        .zip(next)
        .map(|(&a, &b)| degree * (b - a))
        .collect()
}

/// Whether the points `c` of the curve are proved to lie `least` to `most` from those `e` of the
/// edge at the same fraction, on lines square to it within [`SQUARE`].
fn held(
    [cx, cy, cz, cw]: [Vec<Ivl>; 4],
    [ex, ey, ez, ew]: [Vec<Ivl>; 4],
    [least, most]: [f64; 2],
) -> Option<bool> {
    let positive = |x: &[Ivl]| x.iter().all(|x| x.is_positive());
    if !(positive(&cw) && positive(&ew)) {
        return Some(false);
    }
    let (c, e) = ([cx, cy, cz], [ex, ey, ez]);
    // `D = n / w`
    let n = crossed(&c, &ew, &e, &cw)?;
    let w = bernstein_product(&cw, &ew)?;
    let (n2, w2) = (dot(&n, &n)?, bernstein_product(&w, &w)?);
    let (low, high) = (Ivl::from(least), Ivl::from(most));
    let far = n2
        .iter()
        .zip(&w2)
        .all(|(&n, &w)| (n - low * low * w).lo >= 0.0 && (high * high * w - n).lo >= 0.0);
    if !far {
        return Some(false);
    }
    // the edge's direction, `ew^2 E'`
    let [ex, ey, ez] = &e;
    let slopes = [slope(ex), slope(ey), slope(ez)];
    let along = crossed(&slopes, &ew, &e, &slope(&ew))?;
    let speed = dot(&along, &along)?
        .iter()
        .fold(f64::INFINITY, |s, x| s.min(x.lo));
    let weight = w.iter().fold(f64::INFINITY, |s, x| s.min(x.lo));
    if !(speed > 0.0 && speed.is_finite()) {
        return Some(false);
    }
    // `|n . along| <= SQUARE least w |along|`, both sides squared
    let room = Ivl::from(SQUARE) * low * Ivl::from(weight);
    let room = room * room * Ivl::from(speed);
    let lean = dot(&n, &along)?;
    Some(lean.iter().all(|&x| (room - x * x).lo >= 0.0))
}

/// Whether every point of `curve` that runs beside `edge` is proved to lie `distance` from it
/// within `within`, straight and square to it (module docs). A stretch past an end of the edge is
/// beside nothing and is passed over. `false` where it is not proved: a point off the distance, no
/// stretch beside the edge, a curve with no NURBS form, or the work budget spent.
///
/// # Errors
///
/// The kernel's errors evaluating the curves and dropping points on the edge; a cancellation.
pub fn keeps_setback(
    k: &Kernel,
    curve: Part<'_>,
    edge: Part<'_>,
    distance: f64,
    within: f64,
) -> Result<bool> {
    let bounds = [distance - within, distance + within];
    if !(within >= 0.0 && bounds.iter().all(|x| x.is_finite() && *x > 0.0)) {
        return Ok(false);
    }
    let (Some(c), Some(e)) = (Pieces::of(curve.curve)?, Pieces::of(edge.curve)?) else {
        return Ok(false);
    };
    let ([lo, hi], [start, end]) = (curve.range, edge.range);
    let over = Extent1d::from_min_max(start, end);
    let foot = |t: f64| -> Result<Option<f64>> {
        let p = curve.curve.evaluate_point(k, t)?;
        let op = SolverOperation::Minimize;
        let d = edge.curve.drop_point(k, &over, p, None, within, None, op)?;
        Ok(d.success.then_some(d.parameter))
    };
    // the pieces' ends, each with its foot: the knots of the curve, and where it passes those of
    // the edge and the edge's ends
    let mut at = vec![lo];
    at.extend(c.knots.iter().copied().filter(|&t| lo < t && t < hi));
    at.push(hi);
    let mut ends = Vec::new();
    for &t in &at {
        let Some(s) = foot(t)? else {
            return Ok(false);
        };
        ends.push((t, s));
    }
    let inner = e.knots.iter().copied().filter(|&s| start < s && s < end);
    for s in [start, end].into_iter().chain(inner) {
        let jet = edge.curve.evaluate(k, s, 1, true, true)?;
        let [p, d, ..] = jet.as_slice() else {
            return Err(SolidError::invalid_input(OP, "a curve with no derivative"));
        };
        let past =
            |t: f64| -> Result<bool> { Ok((curve.curve.evaluate_point(k, t)? - *p).dot(*d) > 0.0) };
        for window in at.windows(2) {
            let &[mut a, mut b] = window else { continue };
            let first = past(a)?;
            if first == past(b)? {
                continue;
            }
            for _ in 0..HALVINGS {
                let mid = f64::midpoint(a, b);
                if past(mid)? == first {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            // (the plane square to a bent edge passes the curve again across the bend, where the
            // edge's nearest point is another)
            let there = curve.curve.evaluate_point(k, b)?;
            let Some(nearest) = foot(b)? else {
                return Ok(false);
            };
            let nearest = there.distance(edge.curve.evaluate_point(k, nearest)?);
            if there.distance(*p) > nearest + within {
                continue;
            }
            // (a hair from a piece's end already there, that one's foot is taken as the knot: any
            // foot will do that the proof holds with, and no piece is left too short to cut)
            match ends
                .iter_mut()
                .find(|(t, _)| (*t - b).abs() <= HAIR * (hi - lo))
            {
                Some(end) => end.1 = s,
                None => ends.push((b, s)),
            }
        }
    }
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut pieces: Vec<[(f64, f64); 2]> = Vec::new();
    for window in ends.windows(2) {
        let &[a, b] = window else { continue };
        // no stretch, or one past an end of the edge
        if a.0 < b.0 && !(a.1 == b.1 && (a.1 == start || a.1 == end)) {
            pieces.push([a, b]);
        }
    }
    let mut proved = false;
    let mut looked = 0;
    while let Some([a, b]) = pieces.pop() {
        k.check_cancelled(OP)?;
        looked += 1;
        if looked > MOST_PIECES {
            return Ok(false);
        }
        let of = c.between(a.0, b.0).zip(e.between(a.1, b.1));
        if of.and_then(|(c, e)| held(c, e, bounds)) == Some(true) {
            proved = true;
            continue;
        }
        let mid = f64::midpoint(a.0, b.0);
        let p = curve.curve.evaluate_point(k, mid)?;
        let Some(s) = foot(mid)? else {
            return Ok(false);
        };
        // off the distance here, so no halving proves it
        let away = p.distance(edge.curve.evaluate_point(k, s)?);
        let [least, most] = bounds;
        if !(least <= away && away <= most && a.0 < mid && mid < b.0) {
            return Ok(false);
        }
        pieces.push([a, (mid, s)]);
        pieces.push([(mid, s), b]);
    }
    Ok(proved)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_curves::{create_arc, create_line_segment};

    /// Whether all of `curve` is proved `distance` from all of `edge`, within a tenth of `off`.
    fn kept(curve: &Curve, edge: &Curve, distance: f64, off: f64) -> bool {
        let all = |curve| -> Part<'_> {
            let range = Curve::natural_interval(curve);
            Part {
                curve,
                range: [range.min(), range.max()],
            }
        };
        let k = Kernel::default();
        keeps_setback(&k, all(curve), all(edge), distance, 0.1 * off).unwrap()
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        let [a, b] = [a, b].map(|[x, y, z]| Point3::new(x, y, z));
        Curve::from(create_line_segment(a, b).unwrap())
    }

    /// A line 0.5 beside another, either way along it and past its end, keeps 0.5; one that leans
    /// 1e-5 over its length doesn't, nor one wholly past the end.
    #[test]
    fn a_line_beside_a_line_keeps_its_distance_and_a_leaning_one_does_not() {
        let edge = line([0.0, 0.0, 0.0], [0.0, 0.0, 10.0]);
        let (low, high) = ([0.3, 0.4, 1.0], [0.3, 0.4, 12.0]);
        for (a, b) in [(low, high), (high, low)] {
            assert!(kept(&line(a, b), &edge, 0.5, 1e-9));
            assert!(!kept(&line(a, b), &edge, 0.5 + 1e-9, 1e-9));
        }
        assert!(!kept(&line(low, [0.3, 0.40002, 12.0]), &edge, 0.5, 1e-5));
        assert!(!kept(&line([0.3, 0.4, 11.0], high), &edge, 0.5, 1e-5));
    }

    /// Circles about one axis: of radius 4 in the plane of one of radius 5, and of radius 5 and
    /// height 1 above it, keep the distance 1; an excentric one doesn't.
    #[test]
    fn circles_about_one_axis_keep_their_distance() {
        let arc = |x: f64, z: f64, r: f64, to: f64| {
            Curve::from(create_arc(Point3::new(x, 0.0, z), r, 10.0, to).unwrap())
        };
        let edge = arc(0.0, 0.0, 5.0, 300.0);
        assert!(kept(&arc(0.0, 0.0, 4.0, 250.0), &edge, 1.0, 1e-7));
        assert!(kept(&arc(0.0, 1.0, 5.0, 250.0), &edge, 1.0, 1e-7));
        assert!(!kept(&arc(1e-4, 0.0, 4.0, 250.0), &edge, 1.0, 1e-5));
    }
}
