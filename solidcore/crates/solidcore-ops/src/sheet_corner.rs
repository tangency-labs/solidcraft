//! Rounding the corners of a flat face's outline, in the face's own plane: at each corner of two
//! straight edges, the arc tangent to both that takes the corner's tip away.
//!
//! [`plan`] works each arc out from the corner, the far ends of its two edges and the radius (the
//! arc is [`cad_geom::constraint::corner_round`]'s), with a point of the tip it cuts off, a point
//! of the face just inside the arc, and the tip's area in closed form. The caller trims the face
//! with the arcs ([`crate::trim::trim_faces_by_curves`]) and confirms the area taken away.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use cad_geom::constraint::values::corner_round;
use cad_geom::det;
use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;

use crate::sweep::Curve;

/// A corner to round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The corner.
    pub at: [f64; 3],
    /// The caller's index of each of its two edges, both straight lines.
    pub edges: [usize; 2],
    /// Each edge's other end.
    pub far: [[f64; 3]; 2],
    /// The radius of the round.
    pub radius: f64,
}

/// A corner's round.
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    /// The arc, tangent to both edges, from the first to the second.
    pub arc: Curve,
    /// A point of the tip between the arc and the corner.
    pub tip: [f64; 3],
    /// A point on the other side of the arc, near it.
    pub kept: [f64; 3],
    /// The tip's area.
    pub area: f64,
}

/// Why the corners are not rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The two edges of the corner here make no corner (one straight line, or one on the other),
    /// or its numbers give no arc.
    NoCorner {
        /// The corner.
        at: [f64; 3],
    },
    /// An edge is too short for the rounds at its ends.
    TooLarge {
        /// The caller's index of the edge.
        edge: usize,
        /// The share of the radii asked for that all the edges have room for, under 1.
        fits: f64,
    },
}

/// The round of each of `corners`, in order. The rounds at the two ends of one edge may meet, but
/// not overlap.
///
/// # Errors
/// [`Refusal`].
pub fn plan(corners: &[Corner]) -> Result<Vec<Round>, Refusal> {
    let mut rounds = Vec::new();
    // each edge's length, and what the rounds at its ends take of it
    let mut taken: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for corner in corners {
        let refused = || Refusal::NoCorner { at: corner.at };
        let at = Vec3::from(corner.at);
        let far = corner.far.map(Vec3::from);
        let ([from, middle, to], setback) =
            corner_round(at, far[0], far[1], corner.radius).map_err(|_| refused())?;
        let inward = (middle - at).normalized().ok_or_else(refused)?;
        let centre = middle + inward * corner.radius;
        let reference = (from - centre).normalized().ok_or_else(refused)?;
        let other = (to - centre).normalized().ok_or_else(refused)?;
        let axis = reference.cross(other).normalized().ok_or_else(refused)?;
        let turn = det::atan2(reference.cross(other).length(), reference.dot(other));
        if !(turn > 0.0 && turn < PI) {
            return Err(refused());
        }
        for (edge, far) in corner.edges.iter().zip(far) {
            let used = taken.entry(*edge).or_insert((at.dist(far), 0.0));
            used.1 += setback;
        }
        rounds.push(Round {
            arc: Curve::Arc {
                center: centre.into(),
                axis: axis.into(),
                reference: reference.into(),
                radius: corner.radius,
                start: 0.0,
                end: turn,
            },
            tip: ((middle + at) * 0.5).into(),
            kept: (middle + inward * (at.dist(middle) * 0.5).min(corner.radius * 0.5)).into(),
            // the kite of the corner, the arc's ends and its centre, without the arc's sector
            area: corner.radius * (setback - 0.5 * corner.radius * turn),
        });
    }
    let tightest = taken
        .iter()
        .map(|(edge, (length, used))| (*edge, length / used))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    match tightest {
        Some((edge, fits)) if fits < 1.0 - 1e-9 => Err(Refusal::TooLarge { edge, fits }),
        _ => Ok(rounds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(at: [f64; 3], far: [[f64; 3]; 2], edges: [usize; 2], radius: f64) -> Corner {
        Corner {
            at,
            edges,
            far,
            radius,
        }
    }

    #[test]
    fn a_square_corner_loses_the_tip_outside_a_quarter_circle() {
        let rounds = plan(&[corner(
            [30.0, 0.0, 20.0],
            [[0.0, 0.0, 20.0], [30.0, 0.0, 0.0]],
            [0, 1],
            4.0,
        )])
        .unwrap();
        let [round] = rounds.as_slice() else {
            panic!("{rounds:?}")
        };
        assert!((round.area - 16.0 * (1.0 - PI / 4.0)).abs() < 1e-12);
        let Curve::Arc {
            center,
            radius,
            start,
            end,
            ..
        } = round.arc
        else {
            panic!("{round:?}")
        };
        assert!(Vec3::from(center).dist(Vec3::new(26.0, 0.0, 16.0)) < 1e-12);
        assert_eq!((radius, start), (4.0, 0.0));
        assert!((end - PI / 2.0).abs() < 1e-12);
        let from_centre = |p: [f64; 3]| Vec3::from(p).dist(Vec3::from(center));
        assert!(from_centre(round.tip) > 4.0 && from_centre(round.kept) < 4.0);
    }

    #[test]
    fn rounds_on_one_edge_may_meet_but_not_overlap() {
        let two = |radius| {
            plan(&[
                corner(
                    [0.0; 3],
                    [[10.0, 0.0, 0.0], [0.0, 30.0, 0.0]],
                    [0, 1],
                    radius,
                ),
                corner(
                    [10.0, 0.0, 0.0],
                    [[0.0; 3], [10.0, 30.0, 0.0]],
                    [0, 2],
                    radius,
                ),
            ])
        };
        assert_eq!(two(5.0).unwrap().len(), 2);
        let Err(Refusal::TooLarge { edge: 0, fits }) = two(8.0) else {
            panic!("{:?}", two(8.0))
        };
        assert!((fits - 5.0 / 8.0).abs() < 1e-12);
    }

    #[test]
    fn a_straight_line_has_no_corner() {
        let at = [5.0, 0.0, 0.0];
        assert_eq!(
            plan(&[corner(at, [[0.0; 3], [10.0, 0.0, 0.0]], [0, 1], 1.0)]),
            Err(Refusal::NoCorner { at })
        );
    }
}
