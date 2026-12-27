//! Interpolate: move control points of a cage so that its limit surface passes through given
//! places, for one the places where the points are now.
//!
//! A point's place on the limit surface is a weighted mean of control points, so the places are
//! linear in the points. The caller evaluates them, with the evaluator that draws the surface;
//! this module solves for the points. It never sees the cage's faces or creases, so whatever the
//! evaluator knows (rims, creases, sharp points, faces that are no quads) is solved as it is
//! drawn.
//!
//! The solve is the generalized conjugate residual method, restarted (S. C. Eisenstat,
//! H. C. Elman, M. H. Schultz, "Variational iterative methods for nonsymmetric systems of linear
//! equations", SIAM J. Numer. Anal. 20 (1983)). It needs the places to be linear in the points,
//! with weights as a subdivision surface's. The paper shows that the restarted method arrives
//! where the symmetric part of the weights is positive definite; for the weights of a cage that
//! is not shown here, so the reply tells the miss that is left and the caller judges it. A round
//! starts from the measured miss of every target. Each step takes what is still missed as a
//! direction for the points, asks the evaluator how the surface answers it, makes that answer
//! orthogonal to the answers of the round's earlier steps, and takes the share of the direction
//! that leaves the smallest sum of the squares of the misses. So that sum never grows within a
//! round, and a round of `k` steps leaves the smallest sum that any combination of its `k`
//! directions can; the largest single miss, which the reply tells, may not fall in every step.
//! After a round the surface is measured again, which keeps rounding from adding up, and a round
//! that leaves the sum of the squares no smaller ends the solve.
//!
//! Where the evaluator's weights have no answer for a miss (the eight corners of a cube pushed
//! out and in by turns do not move their places on its surface), that part of a miss stays and
//! is reported, and the rest is settled.

use super::projection::bounded;
use super::{bad, finite, MAX_POINTS};
use solidcore_kernel::{Result, Vec3};
use std::collections::BTreeSet;

/// The most times one call asks the evaluator for the surface.
const MAX_LOOKS: usize = 256;
/// The most steps of one round: each keeps two vectors as long as the targets, so the largest
/// cage keeps 64 vectors of 40 000 points.
const ROUND: usize = 32;
/// An answer this small, to a direction whose largest move is 1, changes the surface no more.
const NO_ANSWER: f64 = 1e-12;

/// Where interpolated points end.
#[derive(Clone, Debug, PartialEq)]
pub struct Interpolated {
    /// Each target's point and where it ends, in the order of the targets.
    pub points: Vec<(usize, Vec3)>,
    /// The largest distance left between a target and its point's place on the surface, as the
    /// evaluator last measured it.
    pub deviation: f64,
    /// How often the evaluator was asked.
    pub looks: usize,
}

/// The evaluator, the points it is asked about and how often it was asked.
struct Surface<'a, F> {
    limits: F,
    ids: &'a [usize],
    looks: usize,
    /// A cage of points at the origin, to put a direction in.
    still: Vec<Vec3>,
}

impl<F> Surface<'_, F>
where
    F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
{
    /// The places on the surface of the points asked about, for a cage at `points`.
    fn places(&mut self, points: &[Vec3]) -> Result<Vec<Vec3>> {
        self.looks += 1;
        let all = (self.limits)(points)
            .filter(|all| all.len() == points.len())
            .ok_or_else(|| bad("the surface of the cage could not be evaluated"))?;
        let place = |&id: &usize| all.get(id).copied().filter(|&place| finite(place));
        let places: Option<Vec<Vec3>> = self.ids.iter().map(place).collect();
        places.ok_or_else(|| bad("the surface has no finite place for a point"))
    }

    /// How the places asked about move when each of their points moves by its `direction` and
    /// every other point stays.
    fn answer(&mut self, direction: &[Vec3]) -> Result<Vec<Vec3>> {
        let mut cage = std::mem::take(&mut self.still);
        for (&id, &by) in self.ids.iter().zip(direction) {
            if let Some(point) = cage.get_mut(id) {
                *point = by;
            }
        }
        let answer = self.places(&cage);
        for &id in self.ids {
            if let Some(point) = cage.get_mut(id) {
                *point = Vec3::ZERO;
            }
        }
        self.still = cage;
        answer
    }
}

/// The longest of `vectors`.
fn longest(vectors: &[Vec3]) -> f64 {
    vectors.iter().fold(0.0_f64, |most, v| most.max(v.length()))
}

/// The sum of the products of `a` and `b`, vector by vector.
fn product(a: &[Vec3], b: &[Vec3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum()
}

/// `vectors` less `share` of `others`.
fn take(vectors: &mut [Vec3], others: &[Vec3], share: f64) {
    for (vector, &other) in vectors.iter_mut().zip(others) {
        *vector -= other * share;
    }
}

/// Move the points named in `targets` so that each one's place on the limit surface comes to
/// its target; every other point of the cage stays where it is. `limits` gives, for the cage
/// with its points at the places it is handed, the place of every point on the limit surface in
/// the same order, or nothing where it cannot. It must be linear in the points, with weights as
/// a subdivision surface's; it is also asked about cages that hold only a direction, most of
/// whose points lie at the origin.
///
/// The solve ends when no target is farther than `tolerance` from its place, when a round leaves
/// the sum of the squares of the misses no smaller, or after 256 questions (`MAX_LOOKS`). The
/// reply tells where the points end and how far the surface is still off, so the caller judges a
/// solve that did not arrive.
///
/// # Errors
/// No targets, a target named twice or not in the cage, points or targets outside the Form
/// coordinate budget, a tolerance that is not above 0, an evaluator without an answer or with
/// one that is not finite, and points that would leave the Form coordinate budget.
pub fn interpolate<F>(
    points: &[Vec3],
    targets: &[(usize, Vec3)],
    tolerance: f64,
    limits: F,
) -> Result<Interpolated>
where
    F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
{
    solve(points, targets, tolerance, MAX_LOOKS, limits)
}

/// [`interpolate`] with its limit of questions given.
fn solve<F>(
    points: &[Vec3],
    targets: &[(usize, Vec3)],
    tolerance: f64,
    most: usize,
    limits: F,
) -> Result<Interpolated>
where
    F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
{
    if points.len() > MAX_POINTS || points.iter().any(|&point| !bounded(point)) {
        return Err(bad(
            "interpolation needs finite points within the Form coordinate budget",
        ));
    }
    if tolerance.is_nan() || tolerance <= 0.0 {
        return Err(bad("the interpolation tolerance must be above 0"));
    }
    let mut named = BTreeSet::new();
    let known = |&(id, to): &(usize, Vec3)| id < points.len() && bounded(to);
    if targets.is_empty()
        || !targets
            .iter()
            .all(|target| known(target) && named.insert(target.0))
    {
        return Err(bad(
            "give each point of the cage once at most, with a finite target within the Form coordinate budget",
        ));
    }
    let ids: Vec<usize> = targets.iter().map(|&(id, _)| id).collect();
    let mut surface = Surface {
        limits,
        ids: &ids,
        looks: 0,
        still: vec![Vec3::ZERO; points.len()],
    };
    let missed = |places: &[Vec3]| -> Vec<Vec3> {
        let wanted = targets.iter().map(|&(_, to)| to);
        wanted.zip(places).map(|(to, &place)| to - place).collect()
    };
    let mut cage = points.to_vec();
    let mut miss = missed(&surface.places(&cage)?);
    let mut deviation = longest(&miss);
    while deviation > tolerance && surface.looks < most {
        // The round's directions with the surface's answers to them, and each answer's square.
        let mut kept: Vec<(Vec<Vec3>, Vec<Vec3>, f64)> = Vec::new();
        let mut moved = vec![Vec3::ZERO; ids.len()];
        let mut left = miss.clone();
        // One question is kept for measuring the round's result.
        while kept.len() < ROUND && surface.looks + 1 < most {
            let size = longest(&left);
            if size <= 0.0 {
                break;
            }
            // Asked at a largest move of 1, so that the evaluator's own tolerances see a
            // direction as they see a cage.
            let mut direction: Vec<Vec3> = left.iter().map(|&by| by / size).collect();
            let mut answer = surface.answer(&direction)?;
            for (earlier, answered, square) in &kept {
                let share = product(&answer, answered) / square;
                take(&mut direction, earlier, share);
                take(&mut answer, answered, share);
            }
            let square = product(&answer, &answer);
            if square.is_nan() || square <= NO_ANSWER * NO_ANSWER {
                break;
            }
            let share = product(&left, &answer) / square;
            take(&mut moved, &direction, -share);
            take(&mut left, &answer, share);
            kept.push((direction, answer, square));
            if longest(&left) <= tolerance {
                break;
            }
        }
        if kept.is_empty() {
            break;
        }
        let mut next = cage.clone();
        for (&id, &by) in ids.iter().zip(&moved) {
            let point = next
                .get_mut(id)
                .ok_or_else(|| bad("invalid interpolation point"))?;
            *point += by;
            if !bounded(*point) {
                return Err(bad("interpolated points exceed the Form coordinate budget"));
            }
        }
        let measured = missed(&surface.places(&next)?);
        // A round that leaves the sum of the squares no smaller is not kept: for an evaluator
        // that is linear, with weights as a subdivision surface's, what is left has no answer.
        if product(&measured, &measured) >= product(&miss, &miss) {
            break;
        }
        // The next round starts from what was measured, not from what this one reckoned.
        (cage, deviation, miss) = (next, longest(&measured), measured);
    }
    let ended = |&id: &usize| cage.get(id).map(|&point| (id, point));
    let ended: Option<Vec<(usize, Vec3)>> = ids.iter().map(ended).collect();
    Ok(Interpolated {
        points: ended.ok_or_else(|| bad("invalid interpolation point"))?,
        deviation,
        looks: surface.looks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form_cage::grid;
    use crate::form_subdivision::{crease_limit, smooth_limit};
    use std::collections::BTreeMap;

    /// The evaluator of a cage of quads without creases, from the kernel's own limit rules: a
    /// point on a rim lies on the rim's curve, any other on the smooth surface.
    fn limits(faces: &[Vec<usize>]) -> impl FnMut(&[Vec3]) -> Option<Vec<Vec3>> + '_ {
        move |points| {
            let mut out = Vec::new();
            for (v, &point) in points.iter().enumerate() {
                // Each neighbour along an edge with the number of faces the edge has, and the
                // point across each face.
                let mut beside: BTreeMap<usize, usize> = BTreeMap::new();
                let mut across = Vec::new();
                for face in faces {
                    let Some(at) = face.iter().position(|&corner| corner == v) else {
                        continue;
                    };
                    for step in [1, 3] {
                        *beside.entry(face[(at + step) % 4]).or_insert(0) += 1;
                    }
                    across.push(points[face[(at + 2) % 4]]);
                }
                let rim: Vec<Vec3> = beside
                    .iter()
                    .filter(|&(_, &uses)| uses == 1)
                    .map(|(&id, _)| points[id])
                    .collect();
                out.push(match rim.as_slice() {
                    [a, b] => crease_limit(point, [*a, *b]),
                    _ => smooth_limit(
                        point,
                        beside.keys().map(|&id| points[id]),
                        across,
                        beside.len(),
                    ),
                });
            }
            Some(out)
        }
    }

    /// The Box primitive with one face a side: a cube with its corners at `half` from the
    /// origin along each axis.
    fn cube(half: f64) -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let cage = crate::form_cage::box_grid([2.0 * half; 3], [1; 3], false);
        assert_eq!(cage.points.len(), 8);
        (cage.points, cage.faces)
    }

    /// The corner of a cube on the positive side of every axis.
    fn far(points: &[Vec3]) -> usize {
        let far = |point: &Vec3| point.x > 0.0 && point.y > 0.0 && point.z > 0.0;
        points.iter().position(far).unwrap()
    }

    /// Every point of `points` with itself as its target.
    fn own(points: &[Vec3]) -> Vec<(usize, Vec3)> {
        points.iter().copied().enumerate().collect()
    }

    /// `points` with the `moved` ones where they ended.
    fn after(points: &[Vec3], moved: &[(usize, Vec3)]) -> Vec<Vec3> {
        let mut points = points.to_vec();
        for &(id, to) in moved {
            points[id] = to;
        }
        points
    }

    fn close(actual: Vec3, expected: [f64; 3]) {
        assert!(
            (actual - Vec3::from_array(expected)).length() < 1e-9,
            "{actual:?} is not {expected:?}"
        );
    }

    const TOLERANCE: f64 = 1e-10;

    #[test]
    fn a_cube_grows_to_twice_its_size_and_its_surface_passes_through_the_old_corners() {
        // A corner of a cube has three neighbours and three points across its faces. Its place
        // is (9 p + 4 (sum of neighbours) + (sum across)) / 24. For the corner (a, a, a) the
        // neighbours add up to (a, a, a) and the points across to (-a, -a, -a): the place is
        // (9 + 4 - 1) / 24 = 1/2 of the corner. So the cube of twice the size passes through.
        let (points, faces) = cube(10.0);
        let mut asked = 0;
        let mut evaluator = limits(&faces);
        let counted = |points: &[Vec3]| {
            asked += 1;
            evaluator(points)
        };
        let solved = interpolate(&points, &own(&points), TOLERANCE, counted).unwrap();
        assert_eq!(solved.points.len(), 8);
        for (corner, (&(id, to), &from)) in solved.points.iter().zip(&points).enumerate() {
            assert_eq!(id, corner);
            close(to, (from * 2.0).to_array());
        }
        assert!(solved.deviation <= TOLERANCE, "{}", solved.deviation);
        // The evaluator agrees, asked on its own.
        let places = limits(&faces)(&after(&points, &solved.points)).unwrap();
        for (place, corner) in places.iter().zip(&points) {
            close(*place, corner.to_array());
        }
        // One look at the cube, one at the direction (all corners outward, which the surface
        // answers with half of it) and one at the result.
        assert_eq!((solved.looks, asked), (3, 3));
    }

    #[test]
    fn only_the_named_points_move_and_the_others_keep_their_place() {
        // One corner of the cube of half size 3: its place is half the corner plus 9/24 of its
        // own move d, so d = (24/9) (3/2) = 4 along each axis, and it ends at (7, 7, 7).
        let (points, faces) = cube(3.0);
        let corner = far(&points);
        let target = [(corner, points[corner])];
        let solved = interpolate(&points, &target, TOLERANCE, limits(&faces)).unwrap();
        assert_eq!(solved.points.len(), 1);
        assert_eq!(solved.points[0].0, corner);
        close(solved.points[0].1, [7.0, 7.0, 7.0]);
        assert!(solved.deviation <= TOLERANCE);
        // The four upper corners of the cube of half size 6. Moved by (u x, u y, w) each, a
        // corner's place moves by (9 u - 4 u + 4 u - u) / 24 = u / 3 of its x and y (one upper
        // neighbour has the other x, the upper corner across has the other x and y) and by
        // (9 + 8 + 1) w / 24 = 3 w / 4 along z. The place has to move by half the corner: u = 3/2
        // and w = 6 (1/2) / (3/4) = 4. The corners end at (15, 15, 10), and the lower ones stay.
        let (points, faces) = cube(6.0);
        let upper: Vec<_> = own(&points)
            .into_iter()
            .filter(|(_, point)| point.z > 0.0)
            .collect();
        assert_eq!(upper.len(), 4);
        let solved = interpolate(&points, &upper, TOLERANCE, limits(&faces)).unwrap();
        assert_eq!(solved.points.len(), 4);
        for (&(id, to), &(asked, from)) in solved.points.iter().zip(&upper) {
            assert_eq!(id, asked);
            close(to, [2.5 * from.x, 2.5 * from.y, 10.0]);
        }
        let places = limits(&faces)(&after(&points, &solved.points)).unwrap();
        for &(id, from) in &upper {
            close(places[id], from.to_array());
        }
        // The lower corners were no targets: their places follow the upper corners.
        let lower = points.iter().position(|point| point.z < 0.0).unwrap();
        assert!((places[lower] - points[lower] * 0.5).length() > 1.0);
    }

    #[test]
    fn a_target_can_be_any_place_not_only_where_the_point_is() {
        // The corner (10, 10, 10) has its place at (5, 5, 5). To bring the place 3 mm along x
        // the corner moves 24/9 of that, 8 mm.
        let (points, faces) = cube(10.0);
        let target = [(far(&points), Vec3::new(8.0, 5.0, 5.0))];
        let solved = interpolate(&points, &target, TOLERANCE, limits(&faces)).unwrap();
        close(solved.points[0].1, [18.0, 10.0, 10.0]);
    }

    #[test]
    fn the_corners_of_a_sheet_move_out_until_its_rim_passes_through_them() {
        // One square face with its corners 10 mm from the origin along x and y. A corner's
        // place on the rim is (4 p + a + b) / 6 with its two neighbours a and b: for (10, 10)
        // that is (40 - 10 + 10) / 6 = 20/3 along each axis, 2/3 of the corner. The sheet of
        // 3/2 the size passes through.
        let (points, faces) = (
            [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]]
                .map(|[x, y]| Vec3::new(x, y, 0.0)),
            vec![vec![0, 1, 2, 3]],
        );
        let solved = interpolate(&points, &own(&points), TOLERANCE, limits(&faces)).unwrap();
        for (&(_, to), &from) in solved.points.iter().zip(&points) {
            close(to, (from * 1.5).to_array());
        }
    }

    #[test]
    fn points_that_lie_on_the_surface_already_stay_without_a_solve() {
        // On a flat, even grid the place of a point inside is the point itself, and so is that
        // of a point on a straight side. Only the four corners of the sheet lie off the rim.
        let (points, faces) = grid(5, 5);
        let inside: Vec<_> = [6, 7, 8, 11, 12, 13, 16, 17, 18, 2, 10]
            .map(|id| (id, points[id]))
            .into();
        let solved = interpolate(&points, &inside, TOLERANCE, limits(&faces)).unwrap();
        assert_eq!(solved.points, inside);
        assert!(solved.deviation < 1e-12);
        assert_eq!(solved.looks, 1);
        // With every point a target the corners move out, and the points beside them with
        // them. The sheet stays flat, exactly, and the surface passes through all 25 places.
        let solved = interpolate(&points, &own(&points), TOLERANCE, limits(&faces)).unwrap();
        assert!(solved.deviation <= TOLERANCE, "{}", solved.deviation);
        let ended = after(&points, &solved.points);
        assert!(ended.iter().all(|point| point.z == 0.0));
        // The rim is a curve of its own: a rim point's place is (4 p + a + b) / 6 with its
        // neighbours a and b on the rim, so the 16 rim points are solved among themselves.
        // Along x, measured from the middle of the sheet and with its mirror images alike: the
        // corner at c, the rim points beside it at a (on the side across x) and b (on the side
        // along which x stays 20), the next one on that side at d, and the middle of the other
        // side stays at 0. Their places are to stay at 10, 20, 20 and 20:
        //   (0 + 4 a + c) / 6 = 10,  (a + 4 c + b) / 6 = 20,  (c + 4 b + d) / 6 = 20,
        //   (b + 4 d + b) / 6 = 20.
        // So a = (60 - c) / 4, d = 30 - b / 2, b = 2 (90 - c) / 7, and
        // 7 (60 - c) + 112 c + 8 (90 - c) = 3360: c = 2220 / 97, which is 280 / 97 = 2.887 mm
        // outside the corner. The corner at the origin ends that far out along x and y.
        close(ended[0], [-280.0 / 97.0, -280.0 / 97.0, 0.0]);
        // The sheet and its targets turn onto themselves by a quarter about the middle point,
        // so that point has no way to go.
        assert!((ended[12] - points[12]).length() < 1e-9, "{:?}", ended[12]);
        let places = limits(&faces)(&ended).unwrap();
        for (place, point) in places.iter().zip(&points) {
            close(*place, point.to_array());
        }
    }

    #[test]
    fn a_ball_of_quads_grows_until_its_surface_passes_through_its_points() {
        // The points of a cube of 3 by 3 faces a side pushed onto a sphere of radius 20.
        let cage = crate::form_cage::radial_box(40.0, 3).unwrap();
        let (points, faces) = (cage.points, cage.faces);
        assert_eq!(points.len(), 56);
        let before = limits(&faces)(&points).unwrap();
        let inside = before
            .iter()
            .map(|place| place.length())
            .fold(0.0, f64::max);
        assert!(inside < 19.0, "{inside}");
        let solved = interpolate(&points, &own(&points), TOLERANCE, limits(&faces)).unwrap();
        assert!(solved.deviation <= TOLERANCE, "{}", solved.deviation);
        // 56 points, with fewer different answers than that: far fewer steps than points.
        assert!(solved.looks <= 24, "{}", solved.looks);
        let ended = after(&points, &solved.points);
        let places = limits(&faces)(&ended).unwrap();
        for (place, point) in places.iter().zip(&points) {
            close(*place, point.to_array());
            assert!((point.length() - 20.0).abs() < 1e-9);
        }
        // A place is a weighted mean of points with weights that are not negative, and a mean of
        // points within the sphere lies on it only if all of them are one point: the cage
        // reaches outside the sphere its surface now touches.
        let outside = ended.iter().map(|end| end.length()).fold(0.0, f64::max);
        assert!(outside > 20.0, "{outside}");
    }

    #[test]
    fn a_miss_the_surface_has_no_answer_for_stays_and_is_reported() {
        // The corners of a cube moved out and in by turns (each the other way than its three
        // neighbours) leave every place where it is: 9 - 4 * 3 + 3 = 0. So targets that differ
        // from the corners by 0.5 mm of that pattern along x cannot be met: the surface comes
        // to pass through the corners themselves, and 0.5 mm is left.
        let (points, faces) = cube(10.0);
        // A corner and each of its three neighbours differ in the sign of one coordinate.
        let turn = |point: Vec3| 0.5 * (point.x * point.y * point.z).signum();
        let targets: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(id, &point)| (id, point + Vec3::X * turn(point)))
            .collect();
        let solved = interpolate(&points, &targets, TOLERANCE, limits(&faces)).unwrap();
        assert!(
            (solved.deviation - 0.5).abs() < 1e-9,
            "{}",
            solved.deviation
        );
        let places = limits(&faces)(&after(&points, &solved.points)).unwrap();
        for (place, corner) in places.iter().zip(&points) {
            close(*place, corner.to_array());
        }
        assert!(solved.looks <= 8, "{}", solved.looks);
        // A surface that answers no move at all: the points stay, and the whole miss is told.
        let still = |points: &[Vec3]| Some(vec![Vec3::ZERO; points.len()]);
        let solved = interpolate(&points, &own(&points), TOLERANCE, still).unwrap();
        assert_eq!(solved.points, own(&points));
        assert!((solved.deviation - 300f64.sqrt()).abs() < 1e-12);
        assert_eq!(solved.looks, 2);
    }

    #[test]
    fn a_round_that_brings_the_surface_no_nearer_is_not_kept() {
        // An evaluator that is not linear: asked about a direction (points within 1 of the
        // origin) the surface follows by half of it, but the cage itself moves the other way.
        // The places of the cube are half its corners, so every miss is half a corner; the
        // round moves each corner out by itself, and the surface, measured, is then at the
        // origin: twice as far off. The points stay as they were, with the miss they had,
        // after three questions: the cage, the direction and the result.
        let (points, _) = cube(10.0);
        let start = points.clone();
        let contrary = |cage: &[Vec3]| {
            let direction = cage.iter().all(|point| point.length() <= 1.0 + 1e-12);
            let place = |(&point, &from): (&Vec3, &Vec3)| {
                if direction {
                    point * 0.5
                } else {
                    from * 0.5 - (point - from) * 0.5
                }
            };
            Some(cage.iter().zip(&start).map(place).collect())
        };
        let solved = interpolate(&points, &own(&points), TOLERANCE, contrary).unwrap();
        assert_eq!(solved.points, own(&points));
        assert!((solved.deviation - 75f64.sqrt()).abs() < 1e-12);
        assert_eq!(solved.looks, 3);
    }

    #[test]
    fn a_solve_of_more_steps_than_a_round_starts_each_round_from_what_was_measured() {
        // A hundred points, each with its place at its own share of it: 0.01, 0.02, ... 1.
        // Every share is an answer of its own, so one round of `ROUND` steps does not settle
        // them all, and the solve goes on from the miss it measures after each round. The
        // place of point k comes to its target when the point stands at the target over its
        // share: for the share 0.01 at a hundred times the target.
        let share = |k: usize| (k + 1) as f64 / 100.0;
        let target = Vec3::new(3.0, -2.0, 1.0);
        let points = vec![Vec3::ZERO; 100];
        let targets: Vec<_> = (0..100).map(|k| (k, target)).collect();
        let shared = |cage: &[Vec3]| {
            let place = |(k, &point): (usize, &Vec3)| point * share(k);
            Some(cage.iter().enumerate().map(place).collect())
        };
        let solved = interpolate(&points, &targets, TOLERANCE, shared).unwrap();
        assert!(solved.looks > 2 * ROUND, "{}", solved.looks);
        assert!(solved.deviation <= TOLERANCE, "{}", solved.deviation);
        for (k, &(id, to)) in solved.points.iter().enumerate() {
            assert_eq!(id, k);
            let wanted = target / share(k);
            assert!((to - wanted).length() < 1e-7, "{to:?} is not {wanted:?}");
        }
    }

    #[test]
    fn the_solve_ends_at_its_limit_of_questions_with_what_it_has() {
        let cage = crate::form_cage::radial_box(40.0, 3).unwrap();
        let (points, faces) = (cage.points, cage.faces);
        let start = interpolate(&points, &own(&points), 1e3, limits(&faces)).unwrap();
        assert_eq!((start.looks, start.points), (1, own(&points)));
        // Four questions: the cage, two directions and the result. Nearer, not there.
        let some = solve(&points, &own(&points), TOLERANCE, 4, limits(&faces)).unwrap();
        assert_eq!(some.looks, 4);
        assert!(some.deviation > 1e-6 && some.deviation < start.deviation / 4.0);
        // The deviation told is the one of the points told.
        let places = limits(&faces)(&after(&points, &some.points)).unwrap();
        let off = places
            .iter()
            .zip(&points)
            .map(|(place, point)| (*place - *point).length());
        assert!((off.fold(0.0, f64::max) - some.deviation).abs() < 1e-12);
        // Two questions leave none for a step: the cage, and nothing kept.
        let none = solve(&points, &own(&points), TOLERANCE, 2, limits(&faces)).unwrap();
        assert_eq!((none.looks, none.points), (1, own(&points)));
        assert_eq!(none.deviation, start.deviation);
    }

    #[test]
    fn hostile_input_is_refused() {
        let (points, faces) = cube(10.0);
        let refused = |points: &[Vec3], targets: &[(usize, Vec3)], tolerance: f64| {
            interpolate(points, targets, tolerance, limits(&faces)).is_err()
        };
        assert!(!refused(&points, &own(&points), TOLERANCE));
        assert!(refused(&points, &[], TOLERANCE));
        assert!(refused(&points, &[(8, Vec3::ZERO)], TOLERANCE));
        assert!(refused(
            &points,
            &[(1, points[1]), (1, points[1])],
            TOLERANCE
        ));
        for bad in [f64::NAN, f64::INFINITY, 100_000.5] {
            assert!(refused(
                &points,
                &[(1, Vec3::new(bad, 0.0, 0.0))],
                TOLERANCE
            ));
            let mut off = points.clone();
            off[3].y = bad;
            assert!(refused(&off, &[(1, points[1])], TOLERANCE));
        }
        for tolerance in [0.0, -1.0, f64::NAN] {
            assert!(refused(&points, &own(&points), tolerance));
        }
        let many = vec![Vec3::ZERO; MAX_POINTS + 1];
        assert!(
            interpolate(&many, &[(0, Vec3::X)], TOLERANCE, |p: &[Vec3]| Some(
                p.to_vec()
            ))
            .is_err()
        );
        // An evaluator without an answer, with too few places, or with one that is no number.
        let own = own(&points);
        assert!(interpolate(&points, &own, TOLERANCE, |_: &[Vec3]| None).is_err());
        assert!(interpolate(&points, &own, TOLERANCE, |p: &[Vec3]| Some(p[1..].to_vec())).is_err());
        let broken = |p: &[Vec3]| Some(vec![Vec3::new(f64::NAN, 0.0, 0.0); p.len()]);
        assert!(interpolate(&points, &own, TOLERANCE, broken).is_err());
        // An evaluator that fails after its first answer ends the solve with its refusal.
        let mut asked = 0;
        let once = |p: &[Vec3]| {
            asked += 1;
            (asked == 1).then(|| p.iter().map(|&point| point * 0.5).collect())
        };
        assert!(interpolate(&points, &own, TOLERANCE, once).is_err());
        // Points that would leave the coordinate budget: a surface that answers a thousandth
        // of every move needs a thousand times the miss.
        let faint = |p: &[Vec3]| Some(p.iter().map(|&point| point * 1e-3).collect());
        let far = vec![Vec3::new(90_000.0, 0.0, 0.0)];
        assert!(interpolate(&far, &[(0, far[0])], TOLERANCE, faint).is_err());
    }
}
