//! Where a pointer lands on a drawing sheet while a tool places or drags a point: on a point it
//! is near (a line's end or middle, a circle's centre, a view's centre), else on the horizontal or
//! vertical path through a point already placed, at the two paths' crossing when both are near.
//! Paper millimetres in, the point out; the tool gathers the points and draws what was taken.

use cad_values::Vec2;

use crate::aabb2::{Aabb2, EdgeSnap};
use crate::dimension::nearest_within;

/// Where a pointer lands ([`paper_snap`]), and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaperSnap {
    /// The point taken: one of the points, a path's point, two paths' crossing, or the pointer.
    pub at: Vec2,
    /// The point taken, by its place in `points`.
    pub point: Option<usize>,
    /// The points of `paths_from` whose horizontal and whose vertical path `at` lies on, by their
    /// place: `[horizontal, vertical]`. A guide runs from each to `at`.
    pub held: [Option<usize>; 2],
}

/// The pointer `at` snapped: to the nearest of `points` within `point_radius` (the first of equals);
/// else onto the nearest horizontal and the nearest vertical path through `paths_from` within
/// `path_radius` ([`EdgeSnap`]'s rule, the pointer a box of no size), at their crossing when both
/// are near; else `at` unchanged. A pointer that isn't finite, or a radius that isn't a number,
/// snaps to nothing. The work is one look at each point and two at each path.
#[must_use]
pub fn paper_snap(
    at: Vec2,
    points: &[Vec2],
    paths_from: &[Vec2],
    point_radius: f64,
    path_radius: f64,
) -> PaperSnap {
    let free = PaperSnap {
        at,
        point: None,
        held: [None, None],
    };
    if !at.is_finite() {
        return free;
    }
    let near = nearest_within(
        points.iter().map(|p| [p.x, p.y]),
        [at.x, at.y],
        point_radius,
    );
    if let Some((i, p)) = near.and_then(|i| points.get(i).map(|p| (i, *p))) {
        return PaperSnap {
            at: p,
            point: Some(i),
            held: [None, None],
        };
    }
    let paths = EdgeSnap::new(paths_from.iter().map(|&p| Aabb2 { min: p, max: p }));
    let snapped = paths.snap(Aabb2 { min: at, max: at }, Vec2::ZERO, path_radius);
    let [x, y] = snapped.lines;
    // The point a path was taken through: a horizontal path is its y, a vertical one its x.
    let held = [
        y.and_then(|y| paths_from.iter().position(|p| p.y == y)),
        x.and_then(|x| paths_from.iter().position(|p| p.x == x)),
    ];
    PaperSnap {
        at: at + snapped.by,
        point: None,
        held,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// The nearest point within reach is taken, a point exactly at the reach too, and of two as
    /// near the first; a point beyond the reach is not.
    #[test]
    fn the_nearest_point_within_reach_is_taken() {
        let points = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 0.0)];
        let s = paper_snap(v(9.0, 0.5), &points, &[], 2.0, 1.0);
        assert_eq!((s.at, s.point), (v(10.0, 0.0), Some(1)));
        assert_eq!(
            paper_snap(v(0.0, 2.0), &points, &[], 2.0, 1.0).point,
            Some(0),
            "at the reach"
        );
        let far = paper_snap(v(5.0, 5.0), &points, &[], 2.0, 1.0);
        assert_eq!(
            (far.at, far.point, far.held),
            (v(5.0, 5.0), None, [None, None])
        );
    }

    /// Near the horizontal path through a placed point, the pointer goes onto it; near two
    /// points' paths, one horizontal and one vertical, onto their crossing; a point in reach wins
    /// over a path.
    #[test]
    fn a_pointer_near_a_path_goes_onto_it_and_onto_a_crossing() {
        let from = [v(0.0, 0.0), v(10.0, 10.0)];
        let h = paper_snap(v(30.0, 0.4), &[], &from, 2.0, 0.5);
        assert_eq!((h.at, h.held), (v(30.0, 0.0), [Some(0), None]));
        let both = paper_snap(v(9.7, 0.3), &[], &from, 2.0, 0.5);
        assert_eq!((both.at, both.held), (v(10.0, 0.0), [Some(0), Some(1)]));
        let free = paper_snap(v(30.0, 0.6), &[], &from, 2.0, 0.5);
        assert_eq!((free.at, free.held), (v(30.0, 0.6), [None, None]));
        let point = paper_snap(v(30.0, 0.4), &[v(30.0, 1.0)], &from, 2.0, 0.5);
        assert_eq!(
            (point.at, point.point, point.held),
            (v(30.0, 1.0), Some(0), [None, None])
        );
    }

    /// A pointer, a point or a reach that isn't a number snaps to nothing it shouldn't.
    #[test]
    fn what_isnt_a_number_snaps_to_nothing() {
        let nan = f64::NAN;
        let s = paper_snap(v(nan, 0.0), &[v(0.0, 0.0)], &[v(0.0, 0.0)], 2.0, 2.0);
        assert_eq!((s.point, s.held), (None, [None, None]));
        let s = paper_snap(v(0.1, 0.1), &[v(0.0, 0.0)], &[v(0.0, 0.0)], nan, nan);
        assert_eq!((s.at, s.point, s.held), (v(0.1, 0.1), None, [None, None]));
        let s = paper_snap(
            v(0.1, 0.1),
            &[v(nan, 0.0), v(0.0, 0.0)],
            &[v(nan, nan)],
            2.0,
            2.0,
        );
        assert_eq!(
            s.point,
            Some(1),
            "the point that isn't a number is passed over"
        );
    }

    /// Fuzz (#32741): a pointer among points and paths from tiny to huge lands on a point within
    /// its reach, or on paths within theirs (each one held on the point it runs through), or stays;
    /// a pointer that isn't a number stays as it is.
    #[test]
    fn a_pointer_lands_within_reach_of_what_it_takes_or_stays() {
        let mut rng = crate::test_rng::Rng::new(0x3274_1004);
        for case in 0..4000 {
            let spread = rng.wide();
            let pointer = rng.point(spread);
            let points: Vec<Vec2> = (0..rng.pick(8))
                .map(|_| pointer + rng.point(spread))
                .collect();
            let paths: Vec<Vec2> = (0..rng.pick(8))
                .map(|_| pointer + rng.point(spread))
                .collect();
            let (point_radius, path_radius) = (rng.range(0.0, spread), rng.range(0.0, spread));
            let got = paper_snap(pointer, &points, &paths, point_radius, path_radius);
            let dist = |a: Vec2, b: Vec2| (a.x - b.x).hypot(a.y - b.y);
            let tol = 1e-9 * (1.0 + pointer.x.hypot(pointer.y) + spread);
            if let Some(i) = got.point {
                assert_eq!(got.at, points[i], "case {case}: on the point it took");
                assert!(
                    dist(points[i], pointer) <= point_radius + tol,
                    "case {case}: point in reach"
                );
                continue;
            }
            assert!(
                (got.at.x - pointer.x).abs() <= path_radius + tol,
                "case {case}: x within reach"
            );
            assert!(
                (got.at.y - pointer.y).abs() <= path_radius + tol,
                "case {case}: y within reach"
            );
            match got.held[0] {
                Some(j) => assert!(
                    (got.at.y - paths[j].y).abs() <= tol,
                    "case {case}: on the horizontal path"
                ),
                None => assert_eq!(got.at.y, pointer.y, "case {case}: y free"),
            }
            match got.held[1] {
                Some(j) => assert!(
                    (got.at.x - paths[j].x).abs() <= tol,
                    "case {case}: on the vertical path"
                ),
                None => assert_eq!(got.at.x, pointer.x, "case {case}: x free"),
            }
        }
        let lost = v(f64::NAN, 1.0);
        assert_eq!(
            paper_snap(lost, &[v(0.0, 0.0)], &[v(0.0, 0.0)], 5.0, 5.0).point,
            None
        );
    }
}
