//! The plain 2D maths of placing a label (a dimension's value) among other drawn things: whether
//! two segments meet, whether a segment runs into a box, how long a polyline is, whether two
//! labels stand in a row, and a point given in a frame of an origin and a direction. Applications
//! choose where a label goes (their candidates and costs); these are the measurements those
//! choices are made from, on plain numbers in any 2D space (screen points or sketch units).

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom as _;

/// How far `r` lies to the left of the line from `p` through `q` (twice the signed area of the
/// triangle `p`, `q`, `r`): positive on the left, negative on the right, zero on the line.
fn side(p: Vec2, q: Vec2, r: Vec2) -> f64 {
    (q - p).cross(r - p)
}

/// Whether `r` lies within the box spanned by `p` and `q` (bounds included).
fn within(p: Vec2, q: Vec2, r: Vec2) -> bool {
    r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y)
}

/// Whether the segments `a`–`b` and `c`–`d` cross or touch: each segment's ends on opposite sides
/// of the other's line, or an end lying on the other segment.
#[must_use]
pub fn segments_meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && within(c, d, a))
        || (d2 == 0.0 && within(c, d, b))
        || (d3 == 0.0 && within(a, b, c))
        || (d4 == 0.0 && within(a, b, d))
}

/// Whether the segment `a`–`b` runs into the box from `min` to `max` (an end inside it, bounds
/// included, or the segment meeting one of its sides).
#[must_use]
pub fn segment_meets_box(a: Vec2, b: Vec2, min: Vec2, max: Vec2) -> bool {
    if within(min, max, a) || within(min, max, b) {
        return true;
    }
    let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .any(|(c, d)| segments_meet(a, b, *c, *d))
}

/// The length of the polyline through `points` (0 for fewer than two).
#[must_use]
pub fn polyline_length(points: &[Vec2]) -> f64 {
    points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(p, q)| (*q - *p).length())
        .sum()
}

/// Whether the labels centred at `a` and `b` stand in a row or a column: their centres within
/// `tol` of each other across or along.
#[must_use]
pub fn in_row(a: Vec2, b: Vec2, tol: f64) -> bool {
    (a.y - b.y).abs() < tol || (a.x - b.x).abs() < tol
}

/// How far `p1` lies from `p0` along the unit direction `dir` (unsigned).
#[must_use]
pub fn span_along(p0: Vec2, p1: Vec2, dir: Vec2) -> f64 {
    (p1 - p0).dot(dir).abs()
}

/// The point at `local` in the frame whose origin is `origin` and whose first axis is the unit
/// direction `dir` (the second is `dir` turned a quarter counter-clockwise).
#[must_use]
pub fn from_frame(origin: Vec2, dir: Vec2, local: Vec2) -> Vec2 {
    origin + dir * local.x + dir.perp() * local.y
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// Crossing segments meet; parallel and apart ones do not; an end on the other segment and a
    /// shared end count as meeting, as a label touching a line is not clear of it.
    #[test]
    fn segments_meet_when_they_cross_or_touch() {
        assert!(segments_meet(
            v(0.0, 0.0),
            v(10.0, 10.0),
            v(0.0, 10.0),
            v(10.0, 0.0)
        ));
        assert!(!segments_meet(
            v(0.0, 0.0),
            v(10.0, 0.0),
            v(0.0, 1.0),
            v(10.0, 1.0)
        ));
        assert!(
            !segments_meet(v(0.0, 0.0), v(4.0, 0.0), v(5.0, -1.0), v(5.0, 1.0)),
            "short of the other"
        );
        assert!(
            segments_meet(v(0.0, 0.0), v(5.0, 0.0), v(5.0, -1.0), v(5.0, 1.0)),
            "an end on the other"
        );
        assert!(
            segments_meet(v(0.0, 0.0), v(5.0, 5.0), v(5.0, 5.0), v(9.0, 0.0)),
            "a shared end"
        );
        assert!(
            !segments_meet(v(0.0, 0.0), v(2.0, 0.0), v(3.0, 0.0), v(5.0, 0.0)),
            "in line, apart"
        );
    }

    /// A segment through a box, one ending inside it and one past it.
    #[test]
    fn a_segment_meets_a_box_it_runs_into() {
        let (min, max) = (v(0.0, 0.0), v(10.0, 5.0));
        assert!(
            segment_meets_box(v(-5.0, 2.0), v(15.0, 2.0), min, max),
            "through it"
        );
        assert!(
            segment_meets_box(v(5.0, 2.0), v(5.0, 20.0), min, max),
            "from inside"
        );
        assert!(
            !segment_meets_box(v(-5.0, 6.0), v(15.0, 6.0), min, max),
            "above it"
        );
        assert!(
            !segment_meets_box(v(11.0, -1.0), v(20.0, 9.0), min, max),
            "beside it"
        );
    }

    #[test]
    fn polyline_length_rows_and_frames() {
        assert_eq!(
            polyline_length(&[v(0.0, 0.0), v(3.0, 4.0), v(3.0, 10.0)]),
            11.0
        );
        assert_eq!(polyline_length(&[v(1.0, 1.0)]), 0.0);
        assert!(in_row(v(0.0, 10.0), v(50.0, 11.0), 1.5));
        assert!(in_row(v(10.0, 0.0), v(11.0, 50.0), 1.5));
        assert!(!in_row(v(0.0, 0.0), v(5.0, 5.0), 1.5));
        assert_eq!(span_along(v(0.0, 0.0), v(-30.0, 4.0), v(1.0, 0.0)), 30.0);
        // The frame's second axis is its first turned counter-clockwise: (0, 1) for (1, 0).
        assert_eq!(
            from_frame(v(5.0, 5.0), v(1.0, 0.0), v(2.0, 3.0)),
            v(7.0, 8.0)
        );
        assert_eq!(
            from_frame(v(0.0, 0.0), v(0.0, 1.0), v(2.0, 3.0)),
            v(-3.0, 2.0)
        );
    }
}
