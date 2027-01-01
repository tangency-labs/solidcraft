//! Inset: the inner points of a border inside some faces of a cage. Each starts at a point on the
//! outline of those faces and goes a little way in. Where a cage edge leads inwards from the point
//! the new point lies on that edge; in the corner of a four-sided face it lies the width in from
//! both sides of the corner, on the bilinear patch through the face's four corners.

use super::projection::bounded;
use super::{bad, MAX_FACES, MAX_POINTS};
use solidcore_kernel::{Result, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// How far below its limit a width stays, as a share of the limit, and the smallest width, a
/// share or millimetres: the bound an inserted edge loop has.
const MARGIN: f64 = 1e-6;
/// The most new points: one for each corner of the largest cage's faces, at 32 per face.
const MAX_CUTS: usize = 32 * MAX_FACES;
/// Two points nearer than this are in one place, and there is no edge to move along.
const APART: f64 = 1e-9;

/// Where a new point goes from the point it is cut from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InsetWay {
    /// Along the cage edge to this point.
    Along(usize),
    /// Into the four-sided face whose corner the point is: the corner after it, the opposite one
    /// and the one before it.
    Into([usize; 3]),
}

/// One new point: the point it is cut from, and where it goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InsetCut {
    /// The point of the cage it starts at.
    pub point: usize,
    /// Where it goes from there.
    pub way: InsetWay,
}

/// How far each new point moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InsetWidth {
    /// This share of every edge it moves along, above 0.
    Share(f64),
    /// This far along every edge it moves along, in millimetres, above 0.
    Length(f64),
}

/// A width that leaves no room: two new points would meet on an edge, or one would reach the
/// edge's other end. The text of an error is fixed, so this refusal is a value with its number,
/// for the caller to word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoRoom {
    /// The width that would close the narrowest place, a share or millimetres as the width was
    /// given. A width fits when it is below this, by a millionth of it at least.
    pub limit: f64,
}

/// The new point of each of `cuts`, in their order.
///
/// Two cuts that move toward each other on one edge, or from opposite corners of one face, share
/// that edge or the sides of that face, so a width stays below half of them; on any other edge
/// it stays below the whole edge.
///
/// # Errors
/// - No points, more points than a cage takes, or a point that is not finite or lies outside
///   the Form coordinate budget.
/// - No cut, or more than the largest cage has corners.
/// - A cut that names a point the cage does not have, or one point twice.
/// - A cut along an edge without length.
/// - A width that is not finite, or below a millionth.
pub fn inset_points(
    points: &[Vec3],
    cuts: &[InsetCut],
    width: InsetWidth,
) -> Result<std::result::Result<Vec<Vec3>, NoRoom>> {
    if points.is_empty() || points.len() > MAX_POINTS || points.iter().any(|&point| !bounded(point))
    {
        return Err(bad(
            "an inset needs finite points within the Form coordinate budget",
        ));
    }
    if cuts.is_empty() || cuts.len() > MAX_CUTS {
        return Err(bad(
            "an inset takes at least one new point, and no more than a cage has corners",
        ));
    }
    let at = |id: usize| {
        points
            .get(id)
            .copied()
            .ok_or_else(|| bad("an inset names a point the cage does not have"))
    };
    // The length of every edge a new point moves along, by the edge's start and end.
    let mut lengths = BTreeMap::new();
    for cut in cuts {
        let (ends, opposite) = match cut.way {
            InsetWay::Along(end) => ([end, end], None),
            InsetWay::Into([next, opposite, before]) => ([next, before], Some(opposite)),
        };
        let distinct = opposite.is_none_or(|opposite| {
            ends[0] != ends[1] && opposite != cut.point && !ends.contains(&opposite)
        });
        if !distinct || ends.contains(&cut.point) {
            return Err(bad("an inset needs edges and faces with distinct corners"));
        }
        opposite.map(at).transpose()?;
        for end in ends {
            let length = (at(end)? - at(cut.point)?).length();
            if length <= APART {
                return Err(bad(
                    "a point on the outline lies on the next point, so there is no edge to move along",
                ));
            }
            lengths.insert((cut.point, end), length);
        }
    }
    // The corners of a face that a new point goes into from the corner opposite.
    let into: BTreeSet<_> = cuts
        .iter()
        .filter_map(|cut| match cut.way {
            InsetWay::Into([_, opposite, _]) => Some((cut.point, opposite)),
            InsetWay::Along(_) => None,
        })
        .collect();
    let facing: BTreeSet<_> = cuts
        .iter()
        .filter_map(|cut| match cut.way {
            InsetWay::Into([next, opposite, before]) if into.contains(&(opposite, cut.point)) => {
                Some([(cut.point, next), (cut.point, before)])
            }
            _ => None,
        })
        .flatten()
        .collect();
    let room = |(&(from, to), &length): (&(usize, usize), &f64)| {
        let share = if lengths.contains_key(&(to, from)) || facing.contains(&(from, to)) {
            0.5
        } else {
            1.0
        };
        match width {
            InsetWidth::Share(_) => share,
            InsetWidth::Length(_) => share * length,
        }
    };
    let limit = lengths.iter().map(room).fold(f64::INFINITY, f64::min);
    let (InsetWidth::Share(asked) | InsetWidth::Length(asked)) = width;
    if !(asked.is_finite() && asked >= MARGIN) {
        return Err(bad("the width of an inset must be above 0"));
    }
    if asked > limit * (1.0 - MARGIN) {
        return Ok(Err(NoRoom { limit }));
    }
    let share = |from: usize, to: usize| match width {
        InsetWidth::Share(share) => Ok(share),
        InsetWidth::Length(length) => lengths
            .get(&(from, to))
            .map(|edge| length / edge)
            .ok_or_else(|| bad("an inset names a point the cage does not have")),
    };
    let mut placed = Vec::new();
    for cut in cuts {
        let from = at(cut.point)?;
        placed.push(match cut.way {
            InsetWay::Along(end) => from + (at(end)? - from) * share(cut.point, end)?,
            InsetWay::Into([next, opposite, before]) => {
                let (u, v) = (share(cut.point, next)?, share(cut.point, before)?);
                // Side by side, so that a coordinate the four corners share stays exactly that.
                let (one, other) = (from, at(before)?);
                let one = one + (at(next)? - one) * u;
                let other = other + (at(opposite)? - other) * u;
                one + (other - one) * v
            }
        });
    }
    Ok(Ok(placed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn along(point: usize, end: usize) -> InsetCut {
        InsetCut {
            point,
            way: InsetWay::Along(end),
        }
    }

    fn into(point: usize, corners: [usize; 3]) -> InsetCut {
        InsetCut {
            point,
            way: InsetWay::Into(corners),
        }
    }

    /// A rectangle of 40 by 10 mm, its corners anticlockwise from the origin.
    fn rectangle() -> Vec<Vec3> {
        [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [0.0, 10.0]]
            .map(|[x, y]| Vec3::from_array([x, y, 0.0]))
            .to_vec()
    }

    fn placed(cuts: &[InsetCut], width: InsetWidth) -> Vec<[f64; 3]> {
        let points = inset_points(&rectangle(), cuts, width).unwrap().unwrap();
        points
            .iter()
            .map(|p| [p.x, p.y, p.z].map(|v| (v * 1e9).round() / 1e9))
            .collect()
    }

    fn limit(cuts: &[InsetCut], width: InsetWidth) -> f64 {
        inset_points(&rectangle(), cuts, width)
            .unwrap()
            .unwrap_err()
            .limit
    }

    #[test]
    fn a_new_point_lies_a_share_or_a_length_along_its_edge() {
        let cut = [along(0, 1)];
        assert_eq!(
            placed(&cut, InsetWidth::Share(0.25)),
            [[10.0, 0.0, 0.0]],
            "a quarter of 40 mm"
        );
        assert_eq!(placed(&cut, InsetWidth::Length(3.0)), [[3.0, 0.0, 0.0]]);
    }

    #[test]
    fn a_new_point_in_a_corner_lies_the_width_in_from_both_sides() {
        let cut = [into(0, [1, 2, 3])];
        assert_eq!(
            placed(&cut, InsetWidth::Length(3.0)),
            [[3.0, 3.0, 0.0]],
            "3 mm from both sides, whatever their lengths"
        );
        assert_eq!(placed(&cut, InsetWidth::Share(0.25)), [[10.0, 2.5, 0.0]]);
        // The four corners of one face together are its inset.
        let inset = [
            into(0, [1, 2, 3]),
            into(1, [2, 3, 0]),
            into(2, [3, 0, 1]),
            into(3, [0, 1, 2]),
        ];
        assert_eq!(
            placed(&inset, InsetWidth::Length(3.0)),
            [
                [3.0, 3.0, 0.0],
                [37.0, 3.0, 0.0],
                [37.0, 7.0, 0.0],
                [3.0, 7.0, 0.0]
            ]
        );
    }

    #[test]
    fn a_new_point_stays_exactly_in_the_plane_of_its_face() {
        // At the edge of the Form coordinate budget the last digit would be too much.
        let points: Vec<_> = rectangle()
            .iter()
            .map(|p| Vec3::from_array([100_000.0, p.x, p.y]))
            .collect();
        for percent in 1..100 {
            let width = InsetWidth::Share(f64::from(percent) / 100.0);
            let placed = inset_points(&points, &[into(0, [1, 2, 3])], width).unwrap();
            assert_eq!(placed.unwrap()[0].x, 100_000.0, "{percent} %");
        }
    }

    #[test]
    fn a_width_that_leaves_no_room_names_the_limit() {
        // One point on the edge has all of it; two that move toward each other have half each.
        let one = [along(0, 1)];
        let two = [along(0, 1), along(1, 0)];
        assert_eq!(limit(&one, InsetWidth::Share(1.0)), 1.0);
        assert_eq!(limit(&one, InsetWidth::Length(40.0)), 40.0);
        assert_eq!(limit(&two, InsetWidth::Share(0.5)), 0.5);
        assert_eq!(limit(&two, InsetWidth::Length(25.0)), 20.0);
        assert_eq!(placed(&one, InsetWidth::Share(0.75)), [[30.0, 0.0, 0.0]]);
        assert_eq!(
            placed(&two, InsetWidth::Length(19.0)),
            [[19.0, 0.0, 0.0], [21.0, 0.0, 0.0]]
        );
        // In the corner of a face the shorter side decides.
        assert_eq!(limit(&[into(0, [1, 2, 3])], InsetWidth::Length(12.0)), 10.0);
    }

    #[test]
    fn points_from_opposite_corners_of_a_face_share_its_sides() {
        // Corners 0 and 2 go into the face toward each other: past half of the 10 mm sides they
        // would pass, and the face between them would turn over. One alone may go further.
        let two = [into(0, [1, 2, 3]), into(2, [3, 0, 1])];
        assert_eq!(limit(&two, InsetWidth::Length(6.0)), 5.0);
        assert_eq!(limit(&two, InsetWidth::Share(0.55)), 0.5);
        assert_eq!(
            placed(&two, InsetWidth::Length(4.0)),
            [[4.0, 4.0, 0.0], [36.0, 6.0, 0.0]]
        );
        assert_eq!(
            placed(&two[..1], InsetWidth::Length(6.0)),
            [[6.0, 6.0, 0.0]]
        );
    }

    #[test]
    fn widths_and_cuts_that_make_no_sense_are_refused() {
        let points = rectangle();
        for width in [0.0, 1e-300, 1e-7, -1.0, f64::NAN, f64::INFINITY] {
            assert!(inset_points(&points, &[along(0, 1)], InsetWidth::Share(width)).is_err());
            assert!(inset_points(&points, &[along(0, 1)], InsetWidth::Length(width)).is_err());
        }
        let width = InsetWidth::Share(0.25);
        for cuts in [
            vec![],
            vec![along(0, 0)],
            vec![along(0, 9)],
            vec![along(9, 0)],
            vec![into(0, [1, 1, 3])],
            vec![into(0, [1, 2, 1])],
            vec![into(0, [1, 0, 3])],
            vec![into(0, [1, 9, 3])],
            vec![along(0, 1); MAX_CUTS + 1],
        ] {
            assert!(inset_points(&points, &cuts, width).is_err());
        }
        assert!(inset_points(&[], &[along(0, 1)], width).is_err());
        let mut folded = rectangle();
        folded[1] = folded[0];
        assert!(inset_points(&folded, &[along(0, 1)], width).is_err());
        folded[1] = Vec3::from_array([f64::NAN, 0.0, 0.0]);
        assert!(inset_points(&folded, &[along(0, 3)], width).is_err());
    }
}
