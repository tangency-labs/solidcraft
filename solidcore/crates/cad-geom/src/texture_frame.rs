//! Where one repeat of a flat pattern lies on a part: its origin, the directions and lengths of
//! its two sides, and whether it is mirrored. A picture is laid on a part with it by eye: the
//! origin on a hole, a side along an edge, a length typed or dragged.
//!
//! The two sides are square to each other and lie in the mapping plane. `normal` is the side the
//! plane is looked at from: seen from there, V is a quarter turn anticlockwise from U, or
//! clockwise when the pattern is mirrored. The pattern is laid straight through the part along
//! the normal, so the origin's height above the plane changes nothing that is seen.

use cad_values::Vec3;

use crate::det;
use crate::size_walls::SizeWall;
use crate::vec_geom::Vec3Geom;

/// The shortest and the longest repeat (mm).
pub const REPEAT_RANGE: std::ops::RangeInclusive<f64> = 1e-3..=1e6;

/// A direction whose part in the plane is shorter than this share of it is square to the plane.
const SQUARE_TO_PLANE: f64 = 1e-6;

/// Why a pattern cannot be laid as asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRefusal {
    /// A point or a length is not finite.
    NotFinite,
    /// The plane has no normal.
    NoPlane,
    /// The direction has no length: its two points are the same.
    NoDirection,
    /// The direction is square to the plane, so it points nowhere in it.
    SquareToPlane,
    /// A repeat is outside [`REPEAT_RANGE`].
    Repeat,
}

/// One repeat of a pattern on a part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureFrame {
    /// The corner of the pattern's picture that stays put when it is turned or resized (mm).
    pub origin: Vec3,
    /// From the origin along one whole repeat across the picture (mm).
    pub u: Vec3,
    /// From the origin along one whole repeat up the picture (mm).
    pub v: Vec3,
    /// V is turned clockwise from U, seen from the normal's side.
    pub mirrored: bool,
}

/// `dir` laid into the plane across `normal`, of length 1.
pub fn in_plane(dir: Vec3, normal: Vec3) -> Result<Vec3, FrameRefusal> {
    if !dir.is_finite() || !normal.is_finite() {
        return Err(FrameRefusal::NotFinite);
    }
    let n = normal.normalized().ok_or(FrameRefusal::NoPlane)?;
    let d = dir.normalized().ok_or(FrameRefusal::NoDirection)?;
    let flat = d - n * d.dot(n);
    if flat.len() < SQUARE_TO_PLANE {
        return Err(FrameRefusal::SquareToPlane);
    }
    flat.normalized().ok_or(FrameRefusal::SquareToPlane)
}

/// The foot of `point` on the plane through `on` across `normal`.
pub fn dropped_onto(point: Vec3, on: Vec3, normal: Vec3) -> Result<Vec3, FrameRefusal> {
    let n = normal.normalized().ok_or(FrameRefusal::NoPlane)?;
    let foot = point - n * (point - on).dot(n);
    if foot.is_finite() {
        Ok(foot)
    } else {
        Err(FrameRefusal::NotFinite)
    }
}

impl TextureFrame {
    /// The pattern at `origin` in the plane across `normal`, with U along `along` (laid into the
    /// plane) turned anticlockwise by `turn` radians, and the two `repeat` lengths.
    pub fn new(
        origin: Vec3,
        normal: Vec3,
        along: Vec3,
        turn: f64,
        repeat: [f64; 2],
        mirrored: bool,
    ) -> Result<Self, FrameRefusal> {
        if !origin.is_finite() || !turn.is_finite() {
            return Err(FrameRefusal::NotFinite);
        }
        if repeat.iter().any(|r| !REPEAT_RANGE.contains(r)) {
            return Err(FrameRefusal::Repeat);
        }
        let x = in_plane(along, normal)?;
        let n = normal.normalized().ok_or(FrameRefusal::NoPlane)?;
        let y = n.cross(x);
        let (sin, cos) = (det::sin(turn), det::cos(turn));
        let (u, v) = (x * cos + y * sin, y * cos - x * sin);
        Ok(Self {
            origin,
            u: u * repeat[0],
            v: if mirrored { -v } else { v } * repeat[1],
            mirrored,
        })
    }

    /// The side the plane is looked at from, of length 1.
    #[must_use]
    pub fn normal(&self) -> Option<Vec3> {
        let n = self.u.cross(self.v).normalized()?;
        Some(if self.mirrored { -n } else { n })
    }

    /// The lengths of one repeat along U and V (mm).
    #[must_use]
    pub fn repeat(&self) -> [f64; 2] {
        [self.u.len(), self.v.len()]
    }

    /// How far U is turned from `along` (laid into the plane), anticlockwise, in radians within ±π.
    pub fn turn_from(&self, along: Vec3) -> Result<f64, FrameRefusal> {
        let n = self.normal().ok_or(FrameRefusal::NoPlane)?;
        let x = in_plane(along, n)?;
        Ok(det::atan2(self.u.dot(n.cross(x)), self.u.dot(x)))
    }

    /// A direction in the plane across `normal` to measure a turn from when nothing was picked:
    /// this pattern's own U, or its V where U is square to that plane.
    pub fn along_in(&self, normal: Vec3) -> Result<Vec3, FrameRefusal> {
        in_plane(self.u, normal).or_else(|_| in_plane(self.v, normal))
    }

    /// The far sides of one repeat, which its two lengths move while the origin stays: the one at
    /// the end of U, then the one at the end of V.
    #[must_use]
    pub fn repeat_walls(&self) -> Option<[SizeWall; 2]> {
        let wall = |dir| SizeWall {
            base: self.origin,
            dir,
            share: 1.0,
        };
        Some([wall(self.u.normalized()?), wall(self.v.normalized()?)])
    }

    /// The corners of one repeat, in order round it from the origin.
    #[must_use]
    pub fn corners(&self) -> [Vec3; 4] {
        [
            self.origin,
            self.origin + self.u,
            self.origin + self.u + self.v,
            self.origin + self.v,
        ]
    }
}

#[cfg(test)]
#[path = "texture_frame_tests.rs"]
mod tests;
