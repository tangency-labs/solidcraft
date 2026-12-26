//! The corner two straight segments share, and what tells its two angles apart: the one between
//! the segments, at most half a turn, and the one on the outside, the rest of the turn.

use cad_values::{Plane, Vec3};

use crate::vec_geom::Vec3Geom;

/// Two ends this near, as a part of the shorter segment's length (of 1 where it is shorter than
/// that), are one corner.
const SAME_END: f64 = 1e-6;

/// Two ends this near (mm) are one point, as a sketch joins them, whatever the segments' length.
const SAME_POINT: f64 = 1e-6;

/// The least sine of the angle between two legs that lie in one plane only.
const LEAST_SINE: f64 = 1e-6;

/// A corner shared by two straight segments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedCorner {
    /// The shared end, as the first segment has it.
    pub vertex: Vec3,
    /// The unit direction of each segment away from the corner.
    pub legs: [Vec3; 2],
    /// How far the second segment's end is from the first one's.
    pub gap: f64,
}

impl SharedCorner {
    /// The corner the segments `a` and `b` share, whichever way round each is given. `None` where
    /// no end of one is an end of the other, where both are (the same segment twice has no one
    /// corner), and where a segment has no length.
    #[must_use]
    pub fn of([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> Option<Self> {
        let tol = a.dist(b).min(c.dist(d)).max(1.0) * SAME_END;
        let mut corners = [(a, b, c, d), (a, b, d, c), (b, a, c, d), (b, a, d, c)]
            .into_iter()
            .filter(|(p, _, q, _)| p.dist(*q) <= tol);
        let (p, end_a, q, end_b) = corners.next()?;
        if corners.next().is_some() {
            return None;
        }
        Some(Self {
            vertex: p,
            legs: [(end_a - p).normalized()?, (end_b - q).normalized()?],
            gap: p.dist(q),
        })
    }

    /// Whether the ends meet in one point. The ends of long segments count as a corner from
    /// farther apart ([`Self::of`]), but with a gap between them no side is closed off.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.gap <= SAME_POINT
    }

    /// The cosine of the angle between the legs.
    #[must_use]
    pub fn cosine(&self) -> f64 {
        let [a, b] = self.legs;
        a.dot(b)
    }

    /// The plane both angles lie in: centred on the corner, x along the first leg, the second on
    /// the side of +y. `None` where the legs run along one line, straight on or back over each
    /// other: no plane is theirs then, and neither side of them is the outside.
    #[must_use]
    pub fn plane(&self) -> Option<Plane> {
        let [a, b] = self.legs;
        if a.cross(b).len() <= LEAST_SINE {
            return None;
        }
        let [x, y, _] = crate::frame::frame(a.into(), b.into())?;
        Some(Plane {
            origin: self.vertex,
            x: x.into(),
            y: y.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }

    /// A 3-4-5 corner at (1, 2, 3): one leg along +x, the other toward (-3, 4) in the plane z = 3.
    #[test]
    fn a_corner_is_found_whichever_way_round_the_segments_run() {
        let (at, along_x, up) = (v(1.0, 2.0, 3.0), v(11.0, 2.0, 3.0), v(-2.0, 6.0, 3.0));
        for a in [[at, along_x], [along_x, at]] {
            for b in [[at, up], [up, at]] {
                let corner = SharedCorner::of(a, b).unwrap();
                assert_eq!(corner.vertex, at);
                assert_eq!(corner.legs, [v(1.0, 0.0, 0.0), v(-0.6, 0.8, 0.0)]);
                assert!((corner.cosine() + 0.6).abs() < 1e-15);
                let plane = corner.plane().unwrap();
                assert_eq!((plane.origin, plane.x), (at, v(1.0, 0.0, 0.0)));
                assert!(
                    plane.y.dist(v(0.0, 1.0, 0.0)) < 1e-15,
                    "the second leg is on the side of +y: {plane:?}"
                );
            }
        }
    }

    #[test]
    fn segments_without_one_common_end_have_no_corner() {
        let line = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)];
        // Apart, crossing between their ends, skew, the same line twice, and no length.
        for other in [
            [v(0.0, 1.0, 0.0), v(-5.0, 9.0, 0.0)],
            [v(5.0, -5.0, 0.0), v(5.0, 5.0, 0.0)],
            [v(0.0, 0.0, 1.0), v(0.0, 5.0, 1.0)],
            line,
            [v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)],
        ] {
            assert_eq!(SharedCorner::of(line, other), None, "{other:?}");
        }
    }

    /// Two segments 1000 long: ends 0.0005 apart are still read as a corner, but not a closed one.
    #[test]
    fn a_corner_is_closed_only_where_the_ends_meet() {
        let line = [v(0.0, 0.0, 0.0), v(1000.0, 0.0, 0.0)];
        for (gap, closed) in [(0.0, true), (5e-7, true), (2e-6, false), (5e-4, false)] {
            let corner =
                SharedCorner::of(line, [v(0.0, gap, 0.0), v(-600.0, 800.0 + gap, 0.0)]).unwrap();
            assert!((corner.cosine() + 0.6).abs() < 1e-12 && (corner.gap - gap).abs() < 1e-15);
            assert_eq!(corner.is_closed(), closed, "{gap} apart");
        }
        assert_eq!(
            SharedCorner::of(line, [v(0.0, 2e-3, 0.0), v(-600.0, 800.0, 0.0)]),
            None
        );
    }

    /// Straight on (180 degrees) and doubled back (0 degrees) there is a corner but no outside.
    #[test]
    fn legs_along_one_line_have_no_plane() {
        let line = [v(0.0, 0.0, 0.0), v(3.0, 4.0, 12.0)];
        for (end, cosine) in [(v(-3.0, -4.0, -12.0), -1.0), (v(6.0, 8.0, 24.0), 1.0)] {
            let corner = SharedCorner::of(line, [line[0], end]).unwrap();
            assert!((corner.cosine() - cosine).abs() < 1e-15);
            assert_eq!(corner.plane(), None, "{end:?}");
        }
    }
}
