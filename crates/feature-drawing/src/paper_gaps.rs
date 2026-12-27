//! Original bounded paper-stroke cutting; no implementation is ported from another product.
//! Intersecting half-plane parameter bounds follows Liang and Barsky, ACM TOG 3 (1984),
//! DOI 10.1145/357332.357333, and Cyrus and Beck, Computers & Graphics 3 (1978),
//! DOI 10.1016/0097-8493(78)90021-3. The union of excluded intervals is complemented.
//! Coordinates are finite within ±100000; margins are finite within 0..=5000 paper units.

use crate::{Refused, Result};
use cad_geom::det::DetMath;
use cad_values::Vec2;
use cad_values::Vec3;
use solidcraft_math::SliceSort as _;
use solidcraft_math::prelude::*;

pub(super) const LIMIT: f64 = 100_000.0;
pub(super) const MAX_MARGIN: f64 = 5_000.0;
const EPS: f64 = 1e-9;
// Cross products carry two lengths; use a dimensionless angular tolerance.
const ANGLE_EPS: f64 = 16.0 * f64::EPSILON;
pub(super) const MAX_OBSTACLES: usize = 100_000;

/// One remaining straight segment and its distance from the uncut stroke's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Start point in paper coordinates.
    pub start: [f64; 2],
    /// End point in paper coordinates.
    pub end: [f64; 2],
    /// Distance from the original stroke start.
    pub distance: f64,
}

fn valid(p: [f64; 2]) -> bool {
    p.into_iter().all(|x| x.is_finite() && x.abs() <= LIMIT)
}
fn bad() -> Refused {
    Refused { operation: "geom::paper_gaps::cut", reason: "invalid or excessive paper gap geometry" }
}

/// The length of the straight stroke from `a` to `b`.
pub fn straight_length(a: [f64; 2], b: [f64; 2]) -> f64 {
    (Vec2::from(b) - Vec2::from(a)).length()
}

/// Whether the endpoints of a model line project to distinct points in the given plane.
pub fn projected_endpoints_are_distinct(origin: [f64; 3], axes: [[f64; 3]; 2], ends: [[f64; 3]; 2]) -> bool {
    let origin = Vec3::from(origin);
    let axes = axes.map(Vec3::from);
    let [a, b] = ends.map(|point| axes.map(|axis| (Vec3::from(point) - origin).dot(axis)));
    extend(a, b, 0.0).is_ok()
}

/// Two orthogonal strokes through a circle's centre, each reaching beyond its radius by
/// `overshoot`. The strokes must fit within the permitted paper coordinates.
pub fn centre_cross(centre: [f64; 2], radius: f64, overshoot: f64) -> Option<[[[f64; 2]; 2]; 2]> {
    centre_cross_ends(centre, radius, [overshoot; 4])
}

/// [`centre_cross`] with each arm its own `overshoot` past the circle, by +x, +y, -x and -y. The
/// first stroke runs from the -x end to the +x end, the second from the -y end to the +y end. With
/// every overshoot the same, the strokes are [`centre_cross`]'s to the bit.
pub fn centre_cross_ends(centre: [f64; 2], radius: f64, overshoot: [f64; 4]) -> Option<[[[f64; 2]; 2]; 2]> {
    projected_centre_cross(centre, [radius; 2], overshoot)
}

/// The same paper limits apply to a rim with different horizontal and vertical radii.
pub(crate) fn projected_centre_cross(centre: [f64; 2], radii: [f64; 2], overshoot: [f64; 4]) -> Option<[[[f64; 2]; 2]; 2]> {
    if !valid(centre) || !radii.iter().all(|r| r.is_finite() && *r > 0.0) || !overshoot.iter().all(|o| (0.0..=MAX_MARGIN).contains(o)) {
        return None;
    }
    let ends = cad_geom::circle_points::centre_cross_ends(centre.into(), radii, overshoot, EPS)?.map(|line| line.map(Into::into));
    // Each end must lie on the permitted paper, whichever way the longer arm points.
    ends.into_iter().flatten().all(valid).then_some(ends)
}

pub(super) fn line_edge(p: [f64; 2], q: [f64; 2]) -> Result<(Vec2, Vec2, Vec2)> {
    if !valid(p) || !valid(q) {
        return Err(bad());
    }
    let (p, q) = (Vec2::from(p), Vec2::from(q));
    let edge = q - p;
    if edge.length() <= EPS {
        return Err(bad());
    }
    Ok((p, q, edge))
}

pub(super) fn box_edges(corners: [[f64; 2]; 4]) -> Result<([Vec2; 4], [Vec2; 4], f64)> {
    if !corners.into_iter().all(valid) {
        return Err(bad());
    }
    let points = corners.map(Vec2::from);
    let [p0, p1, p2, p3] = points;
    let edges = [p1 - p0, p2 - p1, p3 - p2, p0 - p3];
    if edges.iter().any(|edge| edge.length() <= EPS) {
        return Err(bad());
    }
    let [e0, e1, e2, e3] = edges;
    let sign = e0.cross(e1).signum();
    let turns = [(e0, e1), (e1, e2), (e2, e3), (e3, e0)];
    if sign == 0.0 || turns.into_iter().any(|(first, second)| sign * first.cross(second) <= ANGLE_EPS * first.length() * second.length()) {
        return Err(bad());
    }
    Ok((points, edges, sign))
}

/// Cut a line around intersections and ordered convex quadrilaterals, expanding by `margin`.
/// Inputs are bounded in paper units; output distances are measured along the original line.
///
/// # Errors
/// Rejects out-of-range, non-finite, degenerate, non-convex or excessive inputs.
pub fn cut(a: [f64; 2], b: [f64; 2], lines: &[([f64; 2], [f64; 2])], boxes: &[[[f64; 2]; 4]], margin: f64) -> Result<Vec<Piece>> {
    if !valid(a)
        || !valid(b)
        || !margin.is_finite()
        || !(0.0..=MAX_MARGIN).contains(&margin)
        || lines.len().saturating_add(boxes.len()) > MAX_OBSTACLES
    {
        return Err(bad());
    }
    let (a, b) = (Vec2::from(a), Vec2::from(b));
    let d = b - a;
    let length = d.length();
    if length <= EPS {
        return Err(bad());
    }
    let mut cuts = Vec::<(f64, f64)>::new();
    for &(p, q) in lines {
        let (p, q, e) = line_edge(p, q)?;
        let denominator = d.cross(e);
        if denominator.abs() <= ANGLE_EPS * length * e.length() {
            if (p - a).cross(d).abs() <= EPS * length {
                let first = (p - a).dot(d) / d.len2();
                let second = (q - a).dot(d) / d.len2();
                let lo = (first.min(second) - margin / length).max(0.0);
                let hi = (first.max(second) + margin / length).min(1.0);
                if lo < hi {
                    cuts.push((lo, hi));
                }
            }
            continue;
        }
        let t = (p - a).cross(e) / denominator;
        let u = (p - a).cross(d) / denominator;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            cuts.push(((t - margin / length).max(0.0), (t + margin / length).min(1.0)));
        }
    }
    for corners in boxes {
        let (points, edges, sign) = box_edges(*corners)?;
        let (mut lo, mut hi): (f64, f64) = (0.0, 1.0);
        for (&p, &edge) in points.iter().zip(edges.iter()) {
            let c = sign * edge.cross(a - p) + margin * edge.length();
            let slope = sign * edge.cross(d);
            if slope.abs() <= ANGLE_EPS * edge.length() * length {
                if c < 0.0 {
                    lo = 1.0;
                    hi = 0.0;
                    break;
                }
            } else if slope > 0.0 {
                lo = lo.max(-c / slope);
            } else {
                hi = hi.min(-c / slope);
            }
        }
        if lo < hi && hi > 0.0 && lo < 1.0 {
            cuts.push((lo.max(0.0), hi.min(1.0)));
        }
    }
    cuts.sort_by_erased(|x, y| x.0.total_cmp(&y.0));
    let mut result = Vec::new();
    let mut from: f64 = 0.0;
    for (lo, hi) in cuts {
        if lo > from && (lo - from) * length > EPS {
            result.push(Piece { start: (a + d * from).into(), end: (a + d * lo).into(), distance: from * length });
        }
        from = from.max(hi);
    }
    if (1.0 - from) * length > EPS {
        result.push(Piece { start: (a + d * from).into(), end: <[f64; 2]>::from(b), distance: from * length });
    }
    Ok(result)
}

/// One remaining piece of a cut arc: where it starts and how far it turns, in radians as the arc
/// was given, and its distance along the uncut arc from that arc's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcPiece {
    pub start: f64,
    pub sweep: f64,
    pub distance: f64,
}

/// Cut an arc around line crossings and convex quadrilaterals, expanding each by `margin` as
/// [`cut`] does for a straight stroke. The arc runs `sweep` radians (negative clockwise, at most
/// one turn) from the angle `start` on the circle of `radius` about `centre`. Crossings are the
/// circle's exact intersections with each obstacle line; a box's gap is where the circle lies
/// inside every one of its edges' offset half-planes, between the roots of those edges. Output
/// distances are measured along the original arc.
///
/// # Errors
/// Rejects out-of-range, non-finite, degenerate, non-convex or excessive inputs.
pub fn cut_arc(
    centre: [f64; 2],
    radius: f64,
    start: f64,
    sweep: f64,
    lines: &[([f64; 2], [f64; 2])],
    boxes: &[[[f64; 2]; 4]],
    margin: f64,
) -> Result<Vec<ArcPiece>> {
    use std::f64::consts::TAU;
    if !valid(centre)
        || !radius.is_finite()
        || radius <= EPS
        || centre.iter().any(|x| x.abs() + radius > LIMIT)
        || !start.is_finite()
        || !sweep.is_finite()
        || sweep.abs() <= EPS
        || sweep.abs() > TAU
        || !margin.is_finite()
        || !(0.0..=MAX_MARGIN).contains(&margin)
        || lines.len().saturating_add(boxes.len()) > MAX_OBSTACLES
    {
        return Err(bad());
    }
    let c = Vec2::from(centre);
    let length = radius * sweep.abs();
    // Where on the arc, as a fraction of it, the angle `angle` lies: the fraction ahead of the
    // start, and the same place a turn behind it, so a gap just before the start still trims it.
    let fractions = |angle: f64| {
        let ahead = (sweep.signum() * (angle - start)).rem_euclid(TAU) / sweep.abs();
        [ahead, ahead - TAU / sweep.abs()]
    };
    let at = |t: f64| start + sweep * t;
    let mut cuts = Vec::<(f64, f64)>::new();
    let half = margin / length;
    for &(p, q) in lines {
        let (p, _, e) = line_edge(p, q)?;
        // |p + u e - c|^2 = r^2 for u in 0..=1.
        let w = p - c;
        let (qa, qb, qc) = (e.len2(), 2.0 * w.dot(e), w.len2() - radius * radius);
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            continue;
        }
        let root = disc.sqrt();
        for u in [(-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)] {
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let point = w + e * u;
            for t in fractions(point.y.det_atan2(point.x)) {
                let (lo, hi) = ((t - half).max(0.0), (t + half).min(1.0));
                if lo < hi {
                    cuts.push((lo, hi));
                }
            }
        }
    }
    for corners in boxes {
        let (points, edges, sign) = box_edges(*corners)?;
        // Inside edge k's offset half-plane where A cos θ + B sin θ + D >= 0.
        let terms: Vec<(f64, f64, f64)> = points
            .iter()
            .zip(edges.iter())
            .map(|(&p, &edge)| (-sign * radius * edge.y, sign * radius * edge.x, sign * edge.cross(c - p) + margin * edge.length()))
            .collect();
        let mut breaks = vec![0.0, 1.0];
        for &(a, b, d) in &terms {
            let r = a.det_hypot(b);
            if r <= EPS || d.abs() > r {
                continue;
            }
            let phase = b.det_atan2(a);
            let spread = (-d / r).clamp(-1.0, 1.0).det_acos();
            for angle in [phase - spread, phase + spread] {
                breaks.extend(fractions(angle).into_iter().filter(|t| (0.0..=1.0).contains(t)));
            }
        }
        solidcraft_math::sort_f64(&mut breaks);
        for pair in breaks.windows(2) {
            let [lo, hi] = [pair[0], pair[1]];
            if hi - lo <= 0.0 {
                continue;
            }
            let (cos, sin) = (at((lo + hi) / 2.0).det_cos(), at((lo + hi) / 2.0).det_sin());
            if terms.iter().all(|&(a, b, d)| a * cos + b * sin + d >= 0.0) {
                cuts.push((lo, hi));
            }
        }
    }
    cuts.sort_by_erased(|x, y| x.0.total_cmp(&y.0));
    let mut result = Vec::new();
    let mut from: f64 = 0.0;
    for (lo, hi) in cuts {
        if lo > from && (lo - from) * length > EPS {
            result.push(ArcPiece { start: at(from), sweep: sweep * (lo - from), distance: from * length });
        }
        from = from.max(hi);
    }
    if (1.0 - from) * length > EPS {
        result.push(ArcPiece { start: at(from), sweep: sweep * (1.0 - from), distance: from * length });
    }
    Ok(result)
}

/// The stroke from `a` to `b` lengthened by `overshoot` past each end along its own direction, as
/// a centre line reaches past the points it joins; with no `overshoot`, whether its ends are apart.
/// The ends may lie anywhere finite (a caller bounds them to its paper); `overshoot` is within
/// 0..=5000 paper units, as [`cut`]'s margin is.
///
/// # Errors
/// Rejects non-finite input or output, an out-of-range `overshoot`, and ends that coincide.
pub fn extend(a: [f64; 2], b: [f64; 2], overshoot: f64) -> Result<([f64; 2], [f64; 2])> {
    extend_ends(a, b, [overshoot; 2])
}

/// [`extend`] with its own `overshoot` past each end: past `a`, then past `b`. With both the same,
/// the ends are [`extend`]'s to the bit.
///
/// # Errors
/// As [`extend`], for either overshoot.
pub fn extend_ends(a: [f64; 2], b: [f64; 2], overshoot: [f64; 2]) -> Result<([f64; 2], [f64; 2])> {
    let bad = || Refused { operation: "geom::paper_gaps::extend", reason: "non-finite or coincident paper stroke ends" };
    let finite = |p: [f64; 2]| p.into_iter().all(f64::is_finite);
    if !finite(a) || !finite(b) || !overshoot.iter().all(|o| o.is_finite() && (0.0..=MAX_MARGIN).contains(o)) {
        return Err(bad());
    }
    let (a, b) = (Vec2::from(a), Vec2::from(b));
    let d = b - a;
    let length = d.length();
    if !length.is_finite() || length <= EPS {
        return Err(bad());
    }
    let [before, after] = overshoot.map(|o| d * (o / length));
    let (start, end) = ((a - before).into(), (b + after).into());
    if !finite(start) || !finite(end) {
        return Err(bad());
    }
    Ok((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_endpoints_must_be_distinct_in_the_view() {
        let origin = [10.0, 0.0, 0.0];
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert!(!projected_endpoints_are_distinct(origin, axes, [[11.0, 2.0, 3.0], [11.0, 2.0, 9.0]]));
        assert!(projected_endpoints_are_distinct(origin, axes, [[11.0, 2.0, 3.0], [12.0, 2.0, 9.0]]));
    }

    #[test]
    fn centre_cross_extends_beyond_the_circle_along_both_axes() {
        let cross = centre_cross([10.0, 20.0], 3.0, 2.0).unwrap();
        assert_eq!(cross, [[[5.0, 20.0], [15.0, 20.0]], [[10.0, 15.0], [10.0, 25.0]]]);
        let [a, b] = cross[0];
        assert!((straight_length(a, b) - 10.0).abs() < EPS);
        assert!(centre_cross([LIMIT, 0.0], 3.0, 2.0).is_none());
    }

    /// Each arm's end is checked where it lies (#32423): near the paper's edge, a long arm that
    /// points inward fits, and the same arm pointing outward doesn't.
    #[test]
    fn centre_cross_ends_fit_by_where_each_end_lies() {
        let inward = centre_cross_ends([99_000.0, 0.0], 500.0, [0.0, 0.0, 2_000.0, 0.0]).unwrap();
        assert_eq!(inward, [[[96_500.0, 0.0], [99_500.0, 0.0]], [[99_000.0, -500.0], [99_000.0, 500.0]]]);
        assert!(centre_cross_ends([99_000.0, 0.0], 500.0, [2_000.0, 0.0, 0.0, 0.0]).is_none());
        assert!(centre_cross_ends([0.0, -99_000.0], 500.0, [0.0, 2_000.0, 0.0, 0.0]).is_some());
        assert!(centre_cross_ends([0.0, -99_000.0], 500.0, [0.0, 0.0, 0.0, 2_000.0]).is_none());
        assert!(centre_cross_ends([0.0, 0.0], f64::MAX, [0.0; 4]).is_none());
    }

    #[test]
    fn crossings_and_text_boxes_merge_and_preserve_start_distances() {
        let lines = [([4.0, -2.0], [4.0, 2.0]), ([5.0, -2.0], [5.0, 2.0])];
        let boxes = [[[7.0, -1.0], [8.0, -1.0], [8.0, 1.0], [7.0, 1.0]]];
        let p = cut([0.0, 0.0], [10.0, 0.0], &lines, &boxes, 0.5).unwrap();
        // The expected positions are exact paper values; allow arithmetic roundoff.
        let expected = [
            Piece { start: [0.0, 0.0], end: [3.5, 0.0], distance: 0.0 },
            Piece { start: [5.5, 0.0], end: [6.5, 0.0], distance: 5.5 },
            Piece { start: [8.5, 0.0], end: [10.0, 0.0], distance: 8.5 },
        ];
        assert_eq!(p.len(), expected.len());
        for (actual, wanted) in p.iter().zip(expected) {
            for (actual, wanted) in actual.start.into_iter().chain(actual.end).zip(wanted.start.into_iter().chain(wanted.end)) {
                assert!((actual - wanted).abs() <= 1e-12, "{actual} != {wanted}");
            }
            assert!((actual.distance - wanted.distance).abs() <= 1e-12);
        }
        assert_eq!(cut([0.0, 0.0], [10.0, 0.0], &[([0.0, 0.0], [10.0, 0.0])], &[], 0.5).unwrap(), Vec::new());
        assert_eq!(cut([0.0, 0.0], [10.0, 0.0], &[], &[], 0.5).unwrap().len(), 1);
    }

    #[test]
    fn hostile_and_malformed_inputs_are_refused() {
        let box_bad = [[[0.0, 0.0], [1.0, 1.0], [0.0, 1.0], [1.0, 0.0]]];
        assert!(cut([0.0, 0.0], [10.0, 0.0], &[], &box_bad, 0.5).is_err());
        assert!(cut([f64::MAX, 0.0], [10.0, 0.0], &[], &[], 0.5).is_err());
        assert!(cut([0.0, 0.0], [10.0, 0.0], &[], &[], f64::NAN).is_err());
        assert!(cut([0.0, 0.0], [10.0, 0.0], &[], &[], MAX_MARGIN + 1.0).is_err());
        assert!(cut([0.0, 0.0], [10.0, 0.0], &[([1.0, 1.0], [1.0, 1.0])], &[], 0.5).is_err());
    }
    #[test]
    fn short_perpendicular_crossing_and_box_scale_with_the_geometry() {
        for scale in [1e-5, 1.0, 1e4] {
            let pieces = cut([0.0, 0.0], [scale, 0.0], &[([0.5 * scale, -0.5 * scale], [0.5 * scale, 0.5 * scale])], &[], 0.1 * scale).unwrap();
            assert_eq!(pieces.len(), 2);
            assert!((pieces.first().unwrap().end.into_iter().next().unwrap() - 0.4 * scale).abs() < scale * 1e-12);
            assert!((pieces.get(1).unwrap().start.into_iter().next().unwrap() - 0.6 * scale).abs() < scale * 1e-12);
            let text = [[[0.4 * scale, -0.1 * scale], [0.6 * scale, -0.1 * scale], [0.6 * scale, 0.1 * scale], [0.4 * scale, 0.1 * scale]]];
            let pieces = cut([0.0, 0.0], [scale, 0.0], &[], &text, 0.0).unwrap();
            assert_eq!(pieces.len(), 2);
            assert!((pieces.first().unwrap().end.into_iter().next().unwrap() - 0.4 * scale).abs() < scale * 1e-12);
            assert!((pieces.get(1).unwrap().start.into_iter().next().unwrap() - 0.6 * scale).abs() < scale * 1e-12);
        }
    }

    #[test]
    fn extend_lengthens_both_ends_along_the_stroke_and_refuses_coincident_ends() {
        let (start, end) = extend([1.0, 1.0], [4.0, 5.0], 2.5).unwrap();
        // The stroke is 3-4-5, so 2.5 along it is (1.5, 2.0).
        assert!((start[0] + 0.5).abs() < 1e-12 && (start[1] + 1.0).abs() < 1e-12);
        assert!((end[0] - 5.5).abs() < 1e-12 && (end[1] - 7.0).abs() < 1e-12);
        assert_eq!(extend([2.0, 3.0], [7.0, 3.0], 0.0).unwrap(), ([2.0, 3.0], [7.0, 3.0]));
        assert!(extend([2.0, 3.0], [2.0, 3.0], 1.0).is_err());
        assert!(extend([0.0, 0.0], [1.0, 0.0], f64::NAN).is_err());
        assert!(extend([0.0, 0.0], [1.0, 0.0], 5_001.0).is_err());
        assert!(extend([0.0, f64::INFINITY], [1.0, 0.0], 1.0).is_err());
        assert!(extend([-f64::MAX, 0.0], [f64::MAX, 0.0], 0.0).is_err());
        // Ends off any paper are still apart: the caller bounds them to its paper.
        assert_eq!(extend([0.0, 0.0], [2e5, 0.0], 0.0).unwrap(), ([0.0, 0.0], [2e5, 0.0]));
    }
}
