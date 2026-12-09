//! Rational quadratic arcs (`Seg2::Conic`) that a projection flattens onto one line.

use crate::prelude::*;
use cad_values::Vec2;

/// The straight line the conic from `a` round `apex` to `b` with middle weight `w` (end weights 1)
/// covers when its three points lie on one line to 1e-9 of its size, as a circle seen edge-on
/// does: from the nearest to the farthest point it reaches along that line. Those can lie past `a`
/// or `b` (a quarter circle seen edge-on along its chord reaches its middle), so the ends come from
/// the curve's turning points, not its control points. `None` for any other conic, or one with no
/// length.
pub fn edge_on(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<[Vec2; 2]> {
    let size = a.dist(apex).max(a.dist(b)).max(apex.dist(b));
    if !(size.is_finite() && size > 0.0 && w.is_finite() && w > 0.0) {
        return None;
    }
    let far = if a.dist(b) >= a.dist(apex) { b } else { apex };
    let along = (far - a) * (1.0 / a.dist(far));
    let tolerance = 1e-9 * size;
    if [apex, b]
        .into_iter()
        .any(|p| (p - a).cross(along).abs() > tolerance)
    {
        return None;
    }
    // Along the line the conic is (n1 t + n2 t²) / (1 + d1 t + d2 t²) from `a`, for t in [0, 1].
    // Its turning points are where n1 + 2 n2 t + (n2 d1 - n1 d2) t² is 0.
    let (s1, s2) = ((apex - a).dot(along), (b - a).dot(along));
    let (n1, n2) = (2.0 * w * s1, s2 - 2.0 * w * s1);
    let (d1, d2) = (2.0 * w - 2.0, 2.0 - 2.0 * w);
    let at = |t: f64| (n1 * t + n2 * t * t) / (1.0 + d1 * t + d2 * t * t);
    let (qa, qb, qc) = (n2 * d1 - n1 * d2, 2.0 * n2, n1);
    let mut turns = Vec::with_capacity(2);
    if qa.abs() <= f64::EPSILON * (qb.abs() + qc.abs()) {
        if qb != 0.0 {
            turns.push(-qc / qb);
        }
    } else {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc >= 0.0 {
            let root = disc.sqrt();
            turns.extend([(-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)]);
        }
    }
    let reach = [0.0, s2]
        .into_iter()
        .chain(turns.into_iter().filter(|t| *t > 0.0 && *t < 1.0).map(at));
    let (low, high) = reach.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), s| {
        (low.min(s), high.max(s))
    });
    (low.is_finite() && high.is_finite() && high > low).then(|| [a + along * low, a + along * high])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_1_SQRT_2;

    /// A quarter circle of radius 15 seen edge-on is the line it covers: seen along one end's
    /// radius, from the centre to the other end; seen along its chord, from the ends to its middle,
    /// which reaches past both. A conic off one line is not one.
    #[test]
    fn an_edge_on_conic_is_the_line_it_covers() {
        let on = |x: f64| Vec2::new(x, 4.0);
        let span = |ends: Option<[Vec2; 2]>| {
            let [a, b] = ends.unwrap();
            assert!(a.y == 4.0 && b.y == 4.0, "{a:?} {b:?}");
            (a.x.min(b.x), a.x.max(b.x))
        };
        let (low, high) = span(edge_on(on(15.0), on(15.0), on(0.0), FRAC_1_SQRT_2));
        assert!(
            low.abs() < 1e-12 && (high - 15.0).abs() < 1e-12,
            "{low} {high}"
        );
        let end = 15.0 * FRAC_1_SQRT_2;
        let (low, high) = span(edge_on(on(end), on(2.0 * end), on(end), FRAC_1_SQRT_2));
        assert!(
            (low - end).abs() < 1e-12 && (high - 15.0).abs() < 1e-12,
            "{low} {high}"
        );
        let quarter = (
            Vec2::new(6.0, 2.0),
            Vec2::new(6.0, 7.0),
            Vec2::new(1.0, 7.0),
        );
        assert_eq!(
            edge_on(quarter.0, quarter.1, quarter.2, FRAC_1_SQRT_2),
            None
        );
        assert_eq!(edge_on(on(1.0), on(1.0), on(1.0), FRAC_1_SQRT_2), None);
    }
}
