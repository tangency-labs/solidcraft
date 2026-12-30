//! The planes a thin wall run on to the next face stands on, and where it ends in an opening of the
//! material there. The kernel holding that material finds the faces and cuts the wall; where the
//! cut goes is here.

use cad_values::Vec3;

use crate::plane_geom::{WallFace, WallPlanes};
use crate::vec_geom::Vec3Geom;

impl WallPlanes {
    /// The two ends of the segment the wall starts from.
    #[must_use]
    pub fn segment(&self) -> Option<[Vec3; 2]> {
        let ends = |face: &WallFace| *face == WallFace::End;
        let mut ends = self.planes.iter().filter(|(face, _)| ends(face));
        let mut next = || ends.next().map(|(_, [at, _])| *at);
        Some([next()?, next()?])
    }

    /// The same wall from a longer segment: each of its ends moved on by `reach` and the length of
    /// the segment, so that the wall runs past everything within `reach` of either end.
    #[must_use]
    pub fn drawn_out(&self, reach: f64) -> Option<Self> {
        let [a, b] = self.segment()?;
        let by = reach + a.dist(b);
        let mut longer = self.clone();
        for (face, [at, out]) in &mut longer.planes {
            if *face == WallFace::End {
                *at += *out * by;
            }
        }
        Some(longer)
    }
}

/// A plane a wall run on from a segment stands on, and how far past it the wall ends where the
/// material on that plane has an opening.
#[derive(Clone, Copy, Debug)]
pub struct WallFloor {
    /// Where the travel from the middle of the segment meets the plane.
    at: Vec3,
    /// The plane's unit normal, on the side the wall travels to.
    normal: Vec3,
    /// The unit direction of the travel.
    along: Vec3,
    /// How far the wall travels to `at`.
    travel: f64,
    /// How far past the plane it ends in an opening, along the travel.
    overlap: f64,
}

impl WallFloor {
    /// The plane through `on`, square to `normal` (of any length, either way round), under a wall
    /// from the segment `segment` along `along`. `None` where the travel is within `grazing` (the
    /// sine of an angle) of running along the plane, or a direction has no length.
    #[must_use]
    pub fn new(
        [on, normal]: [Vec3; 2],
        [a, b]: [Vec3; 2],
        along: Vec3,
        overlap: f64,
        grazing: f64,
    ) -> Option<Self> {
        let (along, normal) = (along.normalized()?, normal.normalized()?);
        let facing = normal.dot(along);
        if !(facing.is_finite() && facing.abs() > grazing) {
            return None;
        }
        let normal = normal * facing.signum();
        let middle = a.lerp(b, 0.5);
        let travel = (on - middle).dot(normal) / facing.abs();
        Some(Self {
            at: middle + along * travel,
            normal,
            along,
            travel,
            overlap,
        })
    }

    /// The plane's unit normal, on the side the wall travels to.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.normal
    }

    /// How far the wall travels to the plane, from the middle of its segment.
    #[must_use]
    pub fn travel(&self) -> f64 {
        self.travel
    }

    /// How far `p` lies before the plane, straight up from it: less than 0 past it.
    #[must_use]
    pub fn before(&self, p: Vec3) -> f64 {
        (self.at - p).dot(self.normal)
    }

    /// Whether `p` lies on the plane: within `tol` of it per mm of the travel, and of 1 mm.
    #[must_use]
    pub fn holds(&self, p: Vec3, tol: f64) -> bool {
        self.before(p).abs() <= tol * (1.0 + self.travel.abs())
    }

    /// Whether the other is the same plane, within the angle `tol` and as [`Self::holds`] says.
    #[must_use]
    pub fn is_same(&self, other: &Self, tol: f64) -> bool {
        self.normal.dist(other.normal) <= tol && self.holds(other.at, tol)
    }

    /// Ends the wall at most halfway through material `depth` deep behind the plane, straight down
    /// from it.
    pub fn end_within(&mut self, depth: f64) {
        self.overlap = self.overlap.min(0.5 * depth / self.normal.dot(self.along));
    }

    /// The square across the travel at which the wall ends in an opening, and how deep a block on
    /// it, straight on along [`Self::normal`], holds all of the box from `lo` to `hi` past it.
    #[must_use]
    pub fn beyond(&self, [lo, hi]: [Vec3; 2]) -> ([Vec3; 4], f64) {
        let at = self.at + self.along * self.overlap;
        let far = Vec3::new(
            (lo.x - at.x).abs().max((hi.x - at.x).abs()),
            (lo.y - at.y).abs().max((hi.y - at.y).abs()),
            (lo.z - at.z).abs().max((hi.z - at.z).abs()),
        );
        let size = 2.0 * far.len();
        let u = self.normal.any_perp() * size;
        let v = self.normal.cross(u);
        ([at - u - v, at + u - v, at + u + v, at - u + v], size)
    }
}

/// The points at `steps` equal steps along the segment, with both its ends.
pub fn even_points([a, b]: [Vec3; 2], steps: u32) -> impl Iterator<Item = Vec3> {
    (0..=steps).map(move |i| a.lerp(b, f64::from(i) / f64::from(steps.max(1))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane_geom::DirectedWall;

    /// A wall from 5 to 25 along x, its line drawn out by 30 and its own 20 at both ends.
    #[test]
    fn a_wall_drawn_out_starts_from_the_longer_segment() {
        let segment = [Vec3::new(5.0, 7.0, 3.0), Vec3::new(25.0, 7.0, 3.0)];
        let wall = DirectedWall::new(segment, -Vec3::Z, false).unwrap();
        let planes = wall.planes(10.0, 2.0);
        assert_eq!(planes.segment(), Some(segment));
        let longer = planes.drawn_out(30.0).unwrap();
        let drawn = [Vec3::new(-45.0, 7.0, 3.0), Vec3::new(75.0, 7.0, 3.0)];
        assert_eq!(longer.segment(), Some(drawn));
        assert_eq!(longer.planes[..4], planes.planes[..4]);
    }

    /// A wall from 5 to 25 along x at z = 15 leans 3 along x for 4 down, onto a plate at z = 5: it
    /// travels 12.5 from its middle (15, 7, 15) to (22.5, 7, 5). In a hole it ends 1 further on,
    /// 0.8 down, or halfway through a plate 1 thick.
    #[test]
    fn a_wall_floor_is_the_plane_the_wall_reaches() {
        let segment = [Vec3::new(5.0, 7.0, 15.0), Vec3::new(25.0, 7.0, 15.0)];
        let along = Vec3::new(3.0, 0.0, -4.0);
        let floor = |z: f64, normal: Vec3| {
            let on = Vec3::new(-40.0, 90.0, z);
            WallFloor::new([on, normal], segment, along, 1.0, 1e-6)
        };
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-12;
        for up in [Vec3::Z * 3.0, -Vec3::Z] {
            let mut plate = floor(5.0, up).unwrap();
            assert!(near(plate.normal(), -Vec3::Z) && (plate.travel() - 12.5).abs() < 1e-12);
            assert!((plate.before(Vec3::new(1.0, 2.0, 8.0)) - 3.0).abs() < 1e-12);
            assert!((plate.before(Vec3::new(1.0, 2.0, 4.0)) + 1.0).abs() < 1e-12);
            assert!(plate.is_same(&floor(5.0, Vec3::Z).unwrap(), 1e-7));
            assert!(!plate.is_same(&floor(4.999, Vec3::Z).unwrap(), 1e-7));
            let bounds = [Vec3::new(0.0, 0.0, -10.0), Vec3::new(40.0, 40.0, 20.0)];
            for (z, depth) in [(4.2, 5.0), (4.5, 1.0)] {
                plate.end_within(depth);
                let (square, size) = plate.beyond(bounds);
                assert!(square.iter().all(|p| (p.z - z).abs() < 1e-12), "{square:?}");
                let (x, y) = (square.map(|p| p.x), square.map(|p| p.y));
                let holds = |of: [f64; 4], [lo, hi]: [f64; 2]| {
                    of.iter().any(|v| *v < lo) && of.iter().any(|v| *v > hi)
                };
                assert!(holds(x, [0.0, 40.0]) && holds(y, [0.0, 40.0]) && z - size < -10.0);
            }
        }
        assert!(floor(5.0, Vec3::Y).is_none() && floor(5.0, Vec3::ZERO).is_none());
        let points: Vec<Vec3> = even_points(segment, 2).collect();
        assert_eq!(points, [segment[0], Vec3::new(15.0, 7.0, 15.0), segment[1]]);
    }
}
