//! How a point stands over its foot: the point of a surface nearest to it, with the unit normals
//! of the faces that meet there. The side it is on and how square it stands over the surface say
//! whether that surface lies opposite the point, or ends beside it.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// How near a normal's reading of the side is to none, as a share of the distance: the rounding
/// of a point square to one face and level with the next one at their shared edge.
const LEVEL: f64 = 1e-9;

/// How a point stands over its foot ([`stand_over`]). Lengths in the points' own unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    /// The distance from the foot to the point, never below zero.
    pub distance: f64,
    /// How far the point is from the foot along the normal it stands most nearly square to:
    /// positive on the side that normal points to.
    pub height: f64,
    /// How far the point lies to the side of that normal, across it. Next to nothing over the
    /// inside of a smooth surface, whose nearest point is square below.
    pub aside: f64,
    /// Whether the point is on the side the normals point to, by their sum: at an edge of two
    /// faces, the side of the pair. A point in the surface counts as on that side.
    pub outward: bool,
    /// Whether no two normals put the point on different sides. Where they do, the sum tells an
    /// edge's side but not always a corner's.
    pub agreed: bool,
}

impl Stand {
    /// The distance with its side: positive on the side the normals point to.
    #[must_use]
    pub fn signed(&self) -> f64 {
        if self.outward {
            self.distance
        } else {
            -self.distance
        }
    }
}

/// How `point` stands over `foot`, where the faces of unit normals `normals` meet; `None` without
/// a normal, or for a coordinate that is not finite.
#[must_use]
pub fn stand_over(point: Vec3, foot: Vec3, normals: &[Vec3]) -> Option<Stand> {
    let off = point - foot;
    let distance = off.len();
    if !distance.is_finite() || !normals.iter().all(|n| n.is_finite()) {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    let mut sum = Vec3::ZERO;
    let (mut over, mut under) = (false, false);
    for &n in normals {
        let height = off.dot(n);
        let aside = (off - n * height).len();
        if best.is_none_or(|(_, least)| aside < least) {
            best = Some((height, aside));
        }
        sum = sum + n;
        over |= height > LEVEL * distance;
        under |= height < -LEVEL * distance;
    }
    let (height, aside) = best?;
    Some(Stand {
        distance,
        height,
        aside,
        outward: off.dot(sum) >= 0.0,
        agreed: !(over && under),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// Over the inside of a plane: the distance along the normal, on either side of it, and
    /// nothing to the side.
    #[test]
    fn a_point_over_a_plane_stands_square_on_its_side() {
        let up = stand_over(Vec3::new(3.0, 4.0, 0.3), Vec3::new(3.0, 4.0, 0.0), &[Z]).unwrap();
        assert_eq!(
            (up.height, up.aside, up.outward, up.agreed),
            (0.3, 0.0, true, true)
        );
        let down = stand_over(Vec3::new(3.0, 4.0, -0.3), Vec3::new(3.0, 4.0, 0.0), &[Z]).unwrap();
        assert_eq!(
            (down.height, down.outward, down.distance),
            (-0.3, false, 0.3)
        );
        assert_eq!((up.signed(), down.signed()), (0.3, -0.3));
    }

    /// Past the end of a sheet the foot is on its edge and the point lies to the side: 3 across
    /// and 4 up is 5 away.
    #[test]
    fn a_point_past_the_end_of_a_sheet_lies_aside() {
        let s = stand_over(Vec3::new(43.0, 0.0, 4.0), Vec3::new(40.0, 0.0, 0.0), &[Z]).unwrap();
        assert_eq!((s.distance, s.height, s.aside), (5.0, 4.0, 3.0));
    }

    /// Outside a block's edge both faces see the point outside. Past a sharp edge, whose normals
    /// are more than a right angle apart, one face alone sees it below its plane, and the sum of
    /// the two still tells the outside.
    #[test]
    fn an_edges_side_is_the_side_of_its_two_faces_together() {
        let out = stand_over(Vec3::new(1.0, 1.0, 0.0), Vec3::ZERO, &[X, Y]).unwrap();
        assert!(out.outward && out.agreed);
        let inside = stand_over(Vec3::new(-1.0, -1.0, 0.0), Vec3::ZERO, &[X, Y]).unwrap();
        assert!(!inside.outward && inside.agreed);
        // normals 143.13° apart: (1, 0) and (-0.8, 0.6); the point square over the first one
        let sharp = stand_over(X, Vec3::ZERO, &[X, Vec3::new(-0.8, 0.6, 0.0)]).unwrap();
        assert!(sharp.outward && !sharp.agreed);
        assert_eq!((sharp.height, sharp.aside), (1.0, 0.0));
    }

    /// Square over one face where it meets the next, level with that one: rounding of the level
    /// height is not a second opinion on the side.
    #[test]
    fn a_level_face_has_no_say_in_the_side() {
        let s = stand_over(Vec3::new(1.0, -1e-17, 0.0), Vec3::ZERO, &[X, Y]).unwrap();
        assert!(s.outward && s.agreed);
    }

    #[test]
    fn no_normal_or_a_coordinate_that_is_no_number_has_no_stand() {
        assert_eq!(stand_over(X, Y, &[]), None);
        assert_eq!(stand_over(Vec3::new(f64::NAN, 0.0, 0.0), Y, &[Z]), None);
        assert_eq!(
            stand_over(X, Y, &[Vec3::new(f64::INFINITY, 0.0, 0.0)]),
            None
        );
    }
}
