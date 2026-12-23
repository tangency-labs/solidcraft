//! Slide: points of a cage move along the cage edges that lead away from them, each toward the
//! next point on one side. A point with a point behind it, on the other side, follows the curve
//! through the three (the parabola through them, by the lengths of the two edges), so a row of
//! points that samples a curved shape stays on it; where the way turns sharply at the point, or
//! there is no point behind, it follows the straight edge.

use super::projection::bounded;
use super::smooth::CORNER;
use super::{bad, MAX_POINTS};
use solidcore_kernel::{Result, Vec3};
use std::collections::BTreeSet;

/// The nearest a slide comes to its start and to the next point, as a share of the edge: the
/// bound an inserted edge loop has.
const MARGIN: f64 = 1e-6;
/// Two points nearer than this are in one place, and there is no edge to slide along.
const APART: f64 = 1e-9;
/// The halvings that find how far along a curve a point is a given distance from its start:
/// they end at the last bit of the length.
const HALVINGS: usize = 64;

/// One point that slides, and the points that give its way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlideRail {
    /// The point that moves.
    pub point: usize,
    /// The point at the other end of the edge it slides along.
    pub toward: usize,
    /// The point on the other side of it, for a way that follows the curve through the three;
    /// none for the straight edge.
    pub behind: Option<usize>,
}

/// How far the points slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlideAmount {
    /// This share of each point's own way to the next point, above 0 and below 1.
    Fraction(f64),
    /// This far from where each point is, in a straight line, in millimetres: above 0 and
    /// shorter than every edge the points slide along.
    Distance(f64),
}

/// A distance that is not shorter than every edge the points slide along. The text of an error
/// is fixed, so this refusal is a value with its number, for the caller to word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooFar {
    /// The length of the shortest edge the points slide along, in millimetres.
    pub shortest: f64,
}

/// The way of one point.
struct Way {
    from: Vec3,
    /// To the next point, and how long that is.
    step: Vec3,
    length: f64,
    /// From the point behind to `from`, and how long that is, where the way follows the curve.
    back: Option<(Vec3, f64)>,
}

impl Way {
    /// The place this far along the way, from 0 at the start to `length` at the next point. On a
    /// curve it is the parabola through the point behind, the start and the next point, at
    /// `-behind`, 0 and `length`: for three points on a line that is the line itself.
    fn at(&self, along: f64) -> Vec3 {
        match self.back {
            None => self.from + self.step * (along / self.length),
            Some((back, behind)) => {
                let span = behind + self.length;
                self.from
                    + self.step * (along * (along + behind) / (self.length * span))
                    + back * (along * (self.length - along) / (behind * span))
            }
        }
    }

    /// How far along the way the place lies that is `distance` from the start in a straight
    /// line. `distance` is below `length`, and along a curve that turns by 75 degrees at most the
    /// straight distance only grows.
    fn along(&self, distance: f64) -> f64 {
        if self.back.is_none() {
            return distance;
        }
        let (mut low, mut high) = (0.0, self.length);
        for _ in 0..HALVINGS {
            let middle = 0.5 * (low + high);
            if (self.at(middle) - self.from).length() < distance {
                low = middle;
            } else {
                high = middle;
            }
        }
        0.5 * (low + high)
    }
}

/// The ways of `rails`, in their order.
fn ways(points: &[Vec3], rails: &[SlideRail]) -> Result<Vec<Way>> {
    if points.is_empty() || points.len() > MAX_POINTS || points.iter().any(|&point| !bounded(point))
    {
        return Err(bad(
            "sliding needs finite points within the Form coordinate budget",
        ));
    }
    if rails.is_empty() || rails.len() > points.len() {
        return Err(bad("give each point to slide once, and at least one"));
    }
    let at = |id: usize| {
        points
            .get(id)
            .copied()
            .ok_or_else(|| bad("invalid sliding point"))
    };
    let mut listed = BTreeSet::new();
    let mut ways = Vec::with_capacity(rails.len());
    for rail in rails {
        if !listed.insert(rail.point) {
            return Err(bad("give each point to slide once, and at least one"));
        }
        if rail.toward == rail.point
            || rail
                .behind
                .is_some_and(|behind| behind == rail.point || behind == rail.toward)
        {
            return Err(bad(
                "a point slides toward another point, with a third behind it",
            ));
        }
        let from = at(rail.point)?;
        let step = at(rail.toward)? - from;
        let length = step.length();
        if length <= APART {
            return Err(bad(
                "a point to slide lies on the point it would slide toward",
            ));
        }
        let mut back = None;
        if let Some(behind) = rail.behind {
            let before = from - at(behind)?;
            let behind = before.length();
            // A way that turns by more than 75 degrees at the point has a corner there, as a rim
            // has for Smooth: no curve leads through it.
            if behind > APART && before.dot(step) >= CORNER * behind * length {
                back = Some((before, behind));
            }
        }
        ways.push(Way {
            from,
            step,
            length,
            back,
        });
    }
    Ok(ways)
}

/// Slide each point of `rails` toward the next point on its way, all from where the points are
/// now. A rail with a point behind follows the curve through the three points; one without, or
/// one whose way turns by more than 75 degrees at the point, follows the straight edge.
///
/// Returns each point with where it ends, in the order of `rails`; or, for a distance that is
/// not shorter than every edge the points slide along (by a millionth of the edge at least),
/// [`TooFar`] with the length of the shortest of them, and nothing has moved.
///
/// # Errors
/// - No points, more points than a cage takes, or a point that is not finite or lies outside
///   the Form coordinate budget; a slid point that would leave that budget.
/// - No rail, more rails than points, or a point that is listed twice.
/// - A rail that names a point the cage does not have, or one point twice: the point itself as
///   the point it slides toward, or the point behind as either of the two.
/// - A point in the place of the point it would slide toward.
/// - A fraction that is not above 0 and below 1, by a millionth at least.
/// - A distance that is not finite and above 0.
pub fn slide_points(
    points: &[Vec3],
    rails: &[SlideRail],
    amount: SlideAmount,
) -> Result<std::result::Result<Vec<(usize, Vec3)>, TooFar>> {
    let ways = ways(points, rails)?;
    match amount {
        SlideAmount::Fraction(fraction) => {
            if !(MARGIN..=1.0 - MARGIN).contains(&fraction) {
                return Err(bad("the fraction to slide by must be above 0 and below 1"));
            }
        }
        SlideAmount::Distance(distance) => {
            if !(distance.is_finite() && distance > 0.0) {
                return Err(bad("the distance to slide by must be above 0"));
            }
            let shortest = ways
                .iter()
                .fold(f64::INFINITY, |shortest, way| shortest.min(way.length));
            if distance > shortest * (1.0 - MARGIN) {
                return Ok(Err(TooFar { shortest }));
            }
        }
    }
    let mut moved = Vec::with_capacity(ways.len());
    for (rail, way) in rails.iter().zip(&ways) {
        let along = match amount {
            SlideAmount::Fraction(fraction) => fraction * way.length,
            SlideAmount::Distance(distance) => way.along(distance),
        };
        let place = way.at(along);
        if !bounded(place) {
            return Err(bad("slid points exceed the Form coordinate budget"));
        }
        moved.push((rail.point, place));
    }
    Ok(Ok(moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rail(point: usize, toward: usize, behind: Option<usize>) -> SlideRail {
        SlideRail {
            point,
            toward,
            behind,
        }
    }

    fn points(given: &[[f64; 3]]) -> Vec<Vec3> {
        given.iter().copied().map(Vec3::from_array).collect()
    }

    /// Where the one rail from point 1 toward point 2 ends, with point 0 behind it or not.
    fn slid(given: &[[f64; 3]], curve: bool, amount: SlideAmount) -> Vec3 {
        let rails = [rail(1, 2, curve.then_some(0))];
        let moved = slide_points(&points(given), &rails, amount)
            .unwrap()
            .unwrap();
        assert_eq!((moved.len(), moved[0].0), (1, 1));
        moved[0].1
    }

    fn close(actual: Vec3, expected: [f64; 3]) {
        assert!(
            (actual - Vec3::from_array(expected)).length() < 1e-12,
            "{actual:?} is not {expected:?}"
        );
    }

    #[test]
    fn a_point_slides_along_its_straight_edge_by_a_share_or_by_a_length() {
        // From the origin toward (3, 4, 0), 5 mm away; the point behind is not asked for.
        let edge = [[-7.0, 2.0, 1.0], [0.0, 0.0, 0.0], [3.0, 4.0, 0.0]];
        close(
            slid(&edge, false, SlideAmount::Fraction(0.5)),
            [1.5, 2.0, 0.0],
        );
        close(
            slid(&edge, false, SlideAmount::Fraction(0.1)),
            [0.3, 0.4, 0.0],
        );
        // 2 mm of the 5 are 2/5 of the edge.
        close(
            slid(&edge, false, SlideAmount::Distance(2.0)),
            [1.2, 1.6, 0.0],
        );
    }

    #[test]
    fn three_points_on_a_line_give_the_line_whatever_their_spacing() {
        // 1 mm behind and 10 mm ahead: the curve through them is the line, and a share of the
        // way is that share of the 10 mm.
        let line = [[-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        for curve in [false, true] {
            close(
                slid(&line, curve, SlideAmount::Fraction(0.5)),
                [5.0, 0.0, 0.0],
            );
            close(
                slid(&line, curve, SlideAmount::Fraction(0.05)),
                [0.5, 0.0, 0.0],
            );
            close(
                slid(&line, curve, SlideAmount::Distance(7.5)),
                [7.5, 0.0, 0.0],
            );
        }
    }

    #[test]
    fn a_point_with_a_point_behind_follows_the_parabola_through_the_three() {
        // (-10, -1), (0, 0) and (10, -1) lie on y = -x²/100, with equal edges: a share t of the
        // way is x = 10 t. The straight edge would end at y = -t.
        let arc = [[-10.0, -1.0, 0.0], [0.0, 0.0, 0.0], [10.0, -1.0, 0.0]];
        close(
            slid(&arc, true, SlideAmount::Fraction(0.5)),
            [5.0, -0.25, 0.0],
        );
        close(
            slid(&arc, true, SlideAmount::Fraction(0.2)),
            [2.0, -0.04, 0.0],
        );
        close(
            slid(&arc, false, SlideAmount::Fraction(0.5)),
            [5.0, -0.5, 0.0],
        );
        // A distance is the straight line from the start: (5, -0.25) is √25.0625 mm from it,
        // and (2, -0.04) √4.0016 mm.
        let [far, near] = [25.0625_f64, 4.0016].map(f64::sqrt);
        close(
            slid(&arc, true, SlideAmount::Distance(far)),
            [5.0, -0.25, 0.0],
        );
        close(
            slid(&arc, true, SlideAmount::Distance(near)),
            [2.0, -0.04, 0.0],
        );
        // Along the straight edge of √101 mm, 2 mm are 2/√101 of (10, -1).
        let edge = 101.0_f64.sqrt();
        close(
            slid(&arc, false, SlideAmount::Distance(2.0)),
            [20.0 / edge, -2.0 / edge, 0.0],
        );
    }

    #[test]
    fn edges_of_unequal_length_bend_the_curve_by_their_lengths() {
        // 5 mm behind, at (-3, -4), and 10 mm ahead, at (8, 6): the parabola through the three
        // at -5, 0 and 10. Halfway, at 5, it weighs the point behind by 5·(5-10)/(5·15) = -1/3,
        // the start by 1 and the next point by 5·(5+5)/(10·15) = 1/3: (3, 4)/3 + (8, 6)/3.
        let bent = [[-3.0, -4.0, 0.0], [0.0, 0.0, 0.0], [8.0, 6.0, 0.0]];
        close(
            slid(&bent, true, SlideAmount::Fraction(0.5)),
            [11.0 / 3.0, 10.0 / 3.0, 0.0],
        );
        // At 1/10 of the way, 1 mm: -1·9/75 behind and 1·6/150 ahead, so 0.12·(3, 4) and
        // 0.04·(8, 6).
        close(
            slid(&bent, true, SlideAmount::Fraction(0.1)),
            [0.68, 0.72, 0.0],
        );
        close(
            slid(&bent, false, SlideAmount::Fraction(0.5)),
            [4.0, 3.0, 0.0],
        );
    }

    #[test]
    fn a_way_that_turns_by_more_than_75_degrees_is_followed_straight() {
        // (3, 4) in and (8, -6) out: a right angle at the point. The curve is not taken.
        let corner = [[-3.0, -4.0, 0.0], [0.0, 0.0, 0.0], [8.0, -6.0, 0.0]];
        close(
            slid(&corner, true, SlideAmount::Fraction(0.5)),
            [4.0, -3.0, 0.0],
        );
        close(
            slid(&corner, true, SlideAmount::Distance(5.0)),
            [4.0, -3.0, 0.0],
        );
        // (8, 6) in and (8, -6) out turn by 73.7 degrees (the cosine is 28/100): that is still a
        // curve, y = -6 t² at x = 8 t.
        let turn = [[-8.0, -6.0, 0.0], [0.0, 0.0, 0.0], [8.0, -6.0, 0.0]];
        close(
            slid(&turn, true, SlideAmount::Fraction(0.5)),
            [4.0, -1.5, 0.0],
        );
        // A point behind in the place of the point itself gives no curve either.
        let none = [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [8.0, -6.0, 0.0]];
        close(
            slid(&none, true, SlideAmount::Fraction(0.5)),
            [4.0, -3.0, 0.0],
        );
    }

    #[test]
    fn every_point_slides_from_where_the_points_were_and_a_distance_stays_below_the_shortest_edge()
    {
        // Three points 10 and 4 mm apart along X: the first slides toward the second while the
        // second slides toward the third.
        let row = points(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [14.0, 0.0, 0.0]]);
        let rails = [rail(1, 2, None), rail(0, 1, None)];
        let slide = |rails: &[SlideRail], amount| slide_points(&row, rails, amount).unwrap();
        let moved = slide(&rails, SlideAmount::Fraction(0.5)).unwrap();
        assert_eq!(moved.iter().map(|&(id, _)| id).collect::<Vec<_>>(), [1, 0]);
        close(moved[0].1, [12.0, 0.0, 0.0]);
        close(moved[1].1, [5.0, 0.0, 0.0]);
        let moved = slide(&rails, SlideAmount::Distance(3.0)).unwrap();
        close(moved[0].1, [13.0, 0.0, 0.0]);
        close(moved[1].1, [3.0, 0.0, 0.0]);
        // The shortest edge is the 4 mm one. A distance of that length or more is too far, and so
        // is one within a millionth of it: that is 4 nm here, and 3.999 999 mm is 1 nm short.
        // 3.9999 mm, 100 nm short, slides.
        for distance in [4.0, 9.0, 3.999_999] {
            assert_eq!(
                slide(&rails, SlideAmount::Distance(distance)),
                Err(TooFar { shortest: 4.0 })
            );
        }
        let moved = slide(&rails, SlideAmount::Distance(3.9999)).unwrap();
        close(moved[0].1, [13.9999, 0.0, 0.0]);
        // Whichever rail comes first.
        assert_eq!(
            slide(&[rails[1], rails[0]], SlideAmount::Distance(9.0)),
            Err(TooFar { shortest: 4.0 })
        );
        // The first point alone has the 10 mm edge.
        let moved = slide(&rails[1..], SlideAmount::Distance(9.0)).unwrap();
        close(moved[0].1, [9.0, 0.0, 0.0]);
        assert_eq!(
            slide(&rails[1..], SlideAmount::Distance(10.0)),
            Err(TooFar { shortest: 10.0 })
        );
    }

    #[test]
    fn hostile_input_is_refused() {
        let row = points(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [14.0, 0.0, 0.0]]);
        let half = SlideAmount::Fraction(0.5);
        let run = |points: &[Vec3], rails: &[SlideRail], amount: SlideAmount| {
            slide_points(points, rails, amount)
                .map(|slid| slid.map(|_| ()).unwrap())
                .map_err(|error| error.to_string())
        };
        let refused = |reason: &str| Err(format!("form cage: invalid input: {reason}"));
        assert_eq!(run(&row, &[rail(0, 1, Some(2))], half), Ok(()));
        let budget = refused("sliding needs finite points within the Form coordinate budget");
        assert_eq!(run(&[], &[rail(0, 1, None)], half), budget);
        for bad in [f64::NAN, f64::INFINITY, 1e9] {
            let mut far = row.clone();
            far[2].y = bad;
            assert_eq!(run(&far, &[rail(0, 1, None)], half), budget);
        }
        assert_eq!(
            run(&vec![Vec3::ZERO; MAX_POINTS + 1], &[rail(0, 1, None)], half),
            budget
        );
        let once = refused("give each point to slide once, and at least one");
        assert_eq!(run(&row, &[], half), once);
        assert_eq!(run(&row, &[rail(0, 1, None), rail(0, 2, None)], half), once);
        assert_eq!(run(&row, &[rail(0, 1, None); 4], half), once);
        let three = refused("a point slides toward another point, with a third behind it");
        for rails in [rail(0, 0, None), rail(0, 1, Some(0)), rail(0, 1, Some(1))] {
            assert_eq!(run(&row, &[rails], half), three);
        }
        let invalid = refused("invalid sliding point");
        for rails in [
            rail(3, 1, None),
            rail(0, 3, None),
            rail(0, 1, Some(usize::MAX)),
        ] {
            assert_eq!(run(&row, &[rails], half), invalid);
        }
        let stacked = points(&[[1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [14.0, 0.0, 0.0]]);
        assert_eq!(
            run(&stacked, &[rail(0, 1, None)], half),
            refused("a point to slide lies on the point it would slide toward")
        );
        let fraction = refused("the fraction to slide by must be above 0 and below 1");
        for bad in [0.0, 1.0, -0.5, 1.5, 1e-7, f64::NAN, f64::INFINITY] {
            assert_eq!(
                run(&row, &[rail(0, 1, None)], SlideAmount::Fraction(bad)),
                fraction
            );
        }
        let distance = refused("the distance to slide by must be above 0");
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                run(&row, &[rail(0, 1, None)], SlideAmount::Distance(bad)),
                distance
            );
        }
    }

    #[test]
    fn a_slide_that_leaves_the_coordinate_budget_is_refused() {
        // The budget ends at 100 000 mm. From (99 999, 0, 0) toward (100 000, 2, 2), 3 mm away,
        // with a point 1 mm behind along X: the curve goes on along X before it turns. At `s` mm
        // of the way its x is s·(s+1)/12 + s·(3-s)/4 = s·(5-s)/6 past the start, and y and z are
        // s·(s+1)/6. That is 2/3 at s = 1, and at s = 2.5 it is 25/24, past the budget.
        let rim = points(&[
            [99_998.0, 0.0, 0.0],
            [99_999.0, 0.0, 0.0],
            [100_000.0, 2.0, 2.0],
        ]);
        let third = 1.0 / 3.0;
        let moved = slide_points(&rim, &[rail(1, 2, Some(0))], SlideAmount::Fraction(third));
        close(
            moved.unwrap().unwrap()[0].1,
            [99_999.0 + 2.0 * third, third, third],
        );
        assert_eq!(
            slide_points(
                &rim,
                &[rail(1, 2, Some(0))],
                SlideAmount::Fraction(2.5 / 3.0)
            )
            .map_err(|error| error.to_string()),
            Err("form cage: invalid input: slid points exceed the Form coordinate budget".into())
        );
        // The straight edge stays inside.
        let moved = slide_points(&rim, &[rail(1, 2, None)], SlideAmount::Fraction(2.5 / 3.0));
        close(
            moved.unwrap().unwrap()[0].1,
            [99_999.0 + 2.5 / 3.0, 5.0 / 3.0, 5.0 / 3.0],
        );
    }
}
