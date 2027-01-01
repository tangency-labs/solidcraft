//! Whether a point of a surface and the nearest point of another surface lie across from one another
//! ([`Across`]), as a part's face and a scan of that face do. Nearness alone does not tell: what is
//! scanned of one side of a thin plate is about as near to its other side.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// A point of a surface, the point of another one nearest to it, and the way back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Across {
    /// The point of the surface.
    pub point: Vec3,
    /// The surface's unit normal there, of either sense; `None` where it has none, as at an apex.
    pub normal: Option<Vec3>,
    /// The other surface's point nearest to `point`.
    pub other: Vec3,
    /// The surface's point nearest to `other`.
    pub back: Vec3,
}

impl Across {
    /// Whether `other` faces `point`: it is at most `lean` times as far from `point` as from the
    /// surface, in a direction that leans no more than that from the normal at `point`, and `point`
    /// and `back` lie on one side of it. `lean` is 1 / cos of the steepest lean, and `slack` what
    /// rounding may add to a length; closer than it the two are one place.
    ///
    /// Says nothing of what lies between the two points ([`Across::sight`]).
    #[must_use]
    pub fn opposite(&self, lean: f64, slack: f64) -> bool {
        let to_point = self.point - self.other;
        let to_back = self.back - self.other;
        let distance = to_point.len();
        if distance <= slack {
            return true;
        }
        let Some(normal) = self.normal else {
            return false;
        };
        distance <= to_back.len() * lean + slack
            && distance <= to_point.dot(normal).abs() * lean + slack
            && to_point.dot(to_back) >= -slack * distance
    }

    /// The ray from `other` to `point`, its direction of length 1, to see what lies between them;
    /// `None` where they are one place.
    #[must_use]
    pub fn sight(&self) -> Option<(Vec3, Vec3)> {
        Some((self.other, (self.point - self.other).normalized()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAN: f64 = 1.1;

    fn opposite(
        point: [f64; 3],
        normal: Option<[f64; 3]>,
        other: [f64; 3],
        back: [f64; 3],
    ) -> bool {
        Across {
            point: Vec3::from(point),
            normal: normal.map(Vec3::from),
            other: Vec3::from(other),
            back: Vec3::from(back),
        }
        .opposite(LEAN, 1e-6)
    }

    /// A plate from z = 0 to 0.4 whose top is scanned 5 mm above it, and 0.2 mm into it, where the
    /// scan is as near to the bottom as to the top.
    #[test]
    fn a_plate_side_and_wall_do_not_face_a_scan_of_its_top() {
        let up = Some([0.0, 0.0, 1.0]);
        assert!(opposite(
            [0.0, 0.0, 0.4],
            up,
            [0.0, 0.0, 5.4],
            [0.0, 0.0, 0.4]
        ));
        // Its wall at x = 1, under the scan's rim: near enough, and square to the way there.
        let wall = ([1.0, 0.0, 0.2], [1.0, 0.0, 5.4], [1.0, 0.0, 0.4]);
        assert!(!opposite(wall.0, Some([1.0, 0.0, 0.0]), wall.1, wall.2));
        assert!(
            opposite(wall.0, up, wall.1, wall.2),
            "only the normal tells it"
        );
        // Half way in, the top is the way back: the bottom is on the other side.
        let middle = [0.0, 0.0, 0.2];
        assert!(opposite([0.0, 0.0, 0.4], up, middle, [0.0, 0.0, 0.4]));
        assert!(!opposite(
            [0.0, 0.0, 0.0],
            Some([0.0, 0.0, -1.0]),
            middle,
            [0.0, 0.0, 0.4]
        ));
    }

    /// The lean is the same whether the distances or the normal say it. A lean of cosine 12/13 makes
    /// a length 1.083 times as long, below 1.1, and one of 15/17 makes it 1.133 times.
    #[test]
    fn a_leaning_surface_faces_up_to_its_lean() {
        let up = Some([0.0, 0.0, 1.0]);
        for (across, off, faces) in [
            (0.0, 1.0, true),
            (5.0, 12.0, true),
            (8.0, 15.0, false),
            (1.0, 0.0, false),
        ] {
            assert_eq!(
                opposite([0.0; 3], up, [across, 0.0, off], [across, 0.0, 0.0]),
                faces,
                "{across}/{off}"
            );
        }
    }

    /// Where the surface has no normal only a point on it counts, and a place has no direction.
    #[test]
    fn a_point_without_a_normal_faces_only_what_touches_it() {
        assert!(opposite([0.0; 3], None, [0.0, 0.0, 1e-7], [0.0; 3]));
        assert!(!opposite([0.0; 3], None, [0.0, 0.0, 0.1], [0.0; 3]));
        let at = |other: [f64; 3]| Across {
            point: Vec3::ZERO,
            normal: None,
            other: Vec3::from(other),
            back: Vec3::ZERO,
        };
        assert_eq!(at([0.0; 3]).sight(), None);
        assert_eq!(
            at([0.0, 0.0, 4.0]).sight(),
            Some((Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, -1.0)))
        );
    }
}
