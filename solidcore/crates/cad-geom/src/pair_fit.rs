//! The rigid motion that best takes points to the points they belong with: least squares over
//! every pair, each with the same weight (B. K. P. Horn, "Closed-form solution of absolute
//! orientation using unit quaternions", J. Opt. Soc. Am. A 4, 1987). The answer comes in one step,
//! without a start value. The scale stays one, and a unit quaternion can only turn, so the motion
//! never mirrors, also when all the points lie in one plane.
//!
//! No pair is left out. [`without_each`] tells what the fit would be without each of them, which
//! shows a wrong pair better than its own distance does: a wrong pair pulls the others along.

use crate::affine::{self, Matrix};
use crate::eigen;
use crate::vector::{self, cross, dot, length, scaled, sub};

type V = [f64; 3];

/// A point of the part that moves and the point of the fixed part it belongs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    /// Where the point is now, on the part that moves.
    pub moving: V,
    /// Where it belongs.
    pub fixed: V,
}

/// Which points of the pairs a refusal is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The points of the part that moves.
    Moving,
    /// The points of the fixed part.
    Fixed,
}

/// Why pairs fix no motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairFitRefused {
    /// Fewer than three pairs.
    TooFew,
    /// A coordinate is not a number, or too large to work with.
    NotFinite,
    /// The points of one side all lie at one place.
    Coincident(Side),
    /// The points of one side lie on one line, or too nearly to say how to turn round it.
    OnOneLine(Side),
    /// Several motions fit as well as each other, as for some mirrored points.
    Ambiguous,
}

/// The best rigid motion for a list of pairs, and how far it leaves each from fitting.
#[derive(Clone, Debug, PartialEq)]
pub struct PairFit {
    /// The motion, to apply to the part that moves.
    pub matrix: Matrix,
    /// The distance between the two points of each pair after the motion, in the pairs' order.
    pub distances: Vec<f64>,
    /// The root mean square of `distances`: what the fit makes least.
    pub rms: f64,
    /// The largest of `distances`.
    pub max: f64,
}

/// The fit without one pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WithoutPair {
    /// The root mean square distance of the other pairs, fitted without this one.
    pub rms: f64,
    /// How far that fit leaves this pair's own points apart.
    pub distance: f64,
}

/// Points say how to turn round the line through them only when one lies farther from it than
/// this share of the line's length. Below, about 0.06 degrees as for [`crate::rigid_match`], the
/// turn would come from the noise of the picks.
const LINE: f64 = 1.0e-3;

/// The two best turns differ by at least this in the matrix whose entries are about one. Pairs
/// that pass [`LINE`] and fit at all differ by about its square.
const GAP: f64 = 1.0e-9;

/// The points about their middle, and how far the farthest lies from it.
struct Centred {
    middle: V,
    points: Vec<V>,
    reach: f64,
}

fn centred(points: impl Iterator<Item = V> + Clone, side: Side) -> Result<Centred, PairFitRefused> {
    let middle = vector::mean_point(points.clone());
    let points: Vec<V> = points.map(|p| sub(p, middle)).collect();
    let farthest = |from: V| {
        points
            .iter()
            .map(|&p| (length(sub(p, from)), p))
            .fold((0.0, from), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (reach, a) = farthest([0.0; 3]);
    let (span, b) = farthest(a);
    if !(reach.is_finite() && span.is_finite() && middle.iter().all(|x| x.is_finite())) {
        return Err(PairFitRefused::NotFinite);
    }
    // Points far from the origin differ by rounding alone.
    if span <= 16.0 * f64::EPSILON * length(middle) {
        return Err(PairFitRefused::Coincident(side));
    }
    let Some((_, along)) = vector::length_and_unit(sub(b, a)) else {
        return Err(PairFitRefused::Coincident(side));
    };
    let beside = points
        .iter()
        .map(|&p| length(cross(sub(p, a), along)))
        .fold(0.0, f64::max);
    if beside <= LINE * span {
        return Err(PairFitRefused::OnOneLine(side));
    }
    Ok(Centred {
        middle,
        points,
        reach,
    })
}

/// The turn, as the images of the axes, that makes the sum of `turned a · b` largest: the unit
/// quaternion along the largest eigenvalue of Horn's 4×4 matrix.
fn best_turn(a: &Centred, b: &Centred) -> Result<[V; 3], PairFitRefused> {
    // s[i][j]: the sum of a's coordinate i times b's coordinate j, with both sets scaled to a
    // reach of one so that the solver's fixed tolerance suits every size of part.
    let mut s = [[0.0_f64; 3]; 3];
    let share = 1.0 / a.points.len() as f64;
    for (p, q) in a.points.iter().zip(&b.points) {
        let p = scaled(*p, 1.0 / a.reach);
        let q = scaled(*q, share / b.reach);
        for (row, x) in s.iter_mut().zip(p) {
            for (entry, y) in row.iter_mut().zip(q) {
                *entry += x * y;
            }
        }
    }
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = s;
    let n = [
        [xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, yy - xx - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, zz - xx - yy],
    ];
    let e = eigen::symmetric(n).map_err(|_| PairFitRefused::NotFinite)?;
    let [_, _, second, best] = e.values;
    if best - second <= GAP {
        return Err(PairFitRefused::Ambiguous);
    }
    let q = e.vectors.map(|[_, _, _, last]| last);
    let size = vector::non_negative_sqrt(q.iter().map(|x| x * x).sum());
    let [w, x, y, z] = q.map(|c| c / size);
    Ok([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ])
}

fn turned([x, y, z]: &[V; 3], [a, b, c]: V) -> V {
    vector::add(vector::add(scaled(*x, a), scaled(*y, b)), scaled(*z, c))
}

/// The rigid motion that makes the sum of the squared distances between the two points of each
/// pair least. Every pair counts the same and none is left out.
///
/// # Errors
///
/// [`PairFitRefused`] when the pairs fix no single motion.
pub fn fit_pairs(pairs: &[Pair]) -> Result<PairFit, PairFitRefused> {
    if pairs.len() < 3 {
        return Err(PairFitRefused::TooFew);
    }
    let moving = centred(pairs.iter().map(|p| p.moving), Side::Moving)?;
    let fixed = centred(pairs.iter().map(|p| p.fixed), Side::Fixed)?;
    let turn = best_turn(&moving, &fixed)?;
    let matrix = affine::from_axes(turn, sub(fixed.middle, turned(&turn, moving.middle)));
    if !matrix.iter().flatten().all(|x| x.is_finite()) {
        return Err(PairFitRefused::NotFinite);
    }
    // Measured with the motion as it is given, its rounding included: what a caller will find.
    let distances: Vec<f64> = pairs
        .iter()
        .map(|pair| length(sub(affine::apply_point(&matrix, pair.moving), pair.fixed)))
        .collect();
    let max = distances.iter().copied().fold(0.0, f64::max);
    Ok(PairFit {
        matrix,
        rms: root_mean_square(&distances, max),
        max,
        distances,
    })
}

/// The root mean square of `values`, none of which is larger than `max`.
fn root_mean_square(values: &[f64], max: f64) -> f64 {
    if values.is_empty() || max <= 0.0 {
        return 0.0;
    }
    let sum: f64 = values.iter().map(|d| (d / max) * (d / max)).sum();
    max * vector::non_negative_sqrt(sum / values.len() as f64)
}

/// For each pair, the fit of all the others. `None` for a pair the others need: without it they
/// are fewer than three, or lie on one line.
#[must_use]
pub fn without_each(pairs: &[Pair]) -> Vec<Option<WithoutPair>> {
    let mut others: Vec<Pair> = Vec::with_capacity(pairs.len());
    pairs
        .iter()
        .enumerate()
        .map(|(left_out, pair)| {
            others.clear();
            others.extend(
                pairs
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k != left_out)
                    .map(|(_, p)| *p),
            );
            let fit = fit_pairs(&others).ok()?;
            let placed = affine::apply_point(&fit.matrix, pair.moving);
            Some(WithoutPair {
                rms: fit.rms,
                distance: length(sub(placed, pair.fixed)),
            })
        })
        .collect()
}

/// The largest entry of `RᵀR − I` for a motion's turn `R`: how far it is from only turning.
#[must_use]
pub fn turn_error(m: &Matrix) -> f64 {
    let [x, y, z, _] = m.map(|[a, b, c, _]| [a, b, c]);
    let mut worst = 0.0_f64;
    for (i, a) in [x, y, z].into_iter().enumerate() {
        for (j, b) in [x, y, z].into_iter().enumerate() {
            worst = worst.max((dot(a, b) - if i == j { 1.0 } else { 0.0 }).abs());
        }
    }
    worst
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::affine::{apply_point, linear_determinant, rotation};

    const FIXED: [V; 4] = [
        [0.0, 0.0, 0.0],
        [40.0, 0.0, 0.0],
        [40.0, 24.0, 0.0],
        [0.0, 0.0, 10.0],
    ];

    fn pairs(moving: &[V], fixed: &[V]) -> Vec<Pair> {
        assert_eq!(moving.len(), fixed.len());
        moving
            .iter()
            .zip(fixed)
            .map(|(&moving, &fixed)| Pair { moving, fixed })
            .collect()
    }

    /// The issue's scan (#14354): the part turned by 30 degrees about Z, then moved by
    /// (100, 50, 20).
    fn scan() -> [V; 4] {
        let turn = rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_6).unwrap();
        FIXED.map(|p| vector::add(apply_point(&turn, p), [100.0, 50.0, 20.0]))
    }

    fn close(got: impl IntoIterator<Item = f64>, want: &[f64], tol: f64) {
        let got: Vec<f64> = got.into_iter().collect();
        assert_eq!(got.len(), want.len());
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() <= tol),
            "{got:?} against {want:?}"
        );
    }

    #[test]
    fn exact_pairs_give_the_motion_back() {
        let scan = scan();
        let fit = fit_pairs(&pairs(&scan, &FIXED)).unwrap();
        assert!(fit.max < 1e-10, "{fit:?}");
        // The turn back by 30 degrees, and the scan's (100, 50, 20) on the origin.
        let (s, c) = (0.5, 0.75_f64.sqrt());
        let want = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        for (row, want) in fit.matrix.iter().zip(want) {
            close(row.iter().copied().take(3), &want, 1e-12);
        }
        close(apply_point(&fit.matrix, scan[0]), &[0.0; 3], 1e-10);
        // Any turn, and the three pairs in one plane alone.
        for (axis, angle) in [
            ([1.0, 2.0, -0.5], 3.1),
            ([0.0, 1.0, 0.0], std::f64::consts::PI),
            ([-3.0, 0.2, 1.0], -1.3),
        ] {
            let m = rotation([5.0, -70.0, 900.0], axis, angle).unwrap();
            let moved = FIXED.map(|p| apply_point(&m, p));
            for n in [3, 4] {
                let fit = fit_pairs(&pairs(&moved[..n], &FIXED[..n])).unwrap();
                assert!(fit.max < 1e-9, "{axis:?} {angle}: {fit:?}");
                assert!((linear_determinant(&fit.matrix) - 1.0).abs() < 1e-12);
                assert!(turn_error(&fit.matrix) < 1e-12);
                close(apply_point(&fit.matrix, moved[3]), &FIXED[3], 1e-9);
            }
        }
    }

    /// The issue's table: pair 3 picked 1 mm off in X. Its own distance hardly stands out, the fit
    /// without it does.
    #[test]
    fn a_wrong_pair_shows_in_the_fit_without_it() {
        let mut scan = scan();
        scan[2][0] += 1.0;
        let p = pairs(&scan, &FIXED);
        let fit = fit_pairs(&p).unwrap();
        close(
            fit.distances.iter().copied(),
            &[0.198, 0.399, 0.441, 0.181],
            5.1e-4,
        );
        assert!(
            (fit.rms - 0.326).abs() < 5.1e-4 && fit.max == fit.distances[2],
            "{fit:?}"
        );
        let without: Vec<WithoutPair> = without_each(&p).into_iter().map(Option::unwrap).collect();
        close(
            without.iter().map(|w| w.rms),
            &[0.349, 0.231, 0.0, 0.355],
            5.1e-4,
        );
        close(
            without.iter().map(|w| w.distance),
            &[0.310, 0.673, 1.0, 0.276],
            5.1e-4,
        );
    }

    /// The least sum of squares, checked without the solver: no small turn or shift of the answer
    /// makes it less, and the pairs' middles meet.
    #[test]
    fn no_small_motion_fits_noisy_pairs_better() {
        let fixed = [
            [0., 0., 0.],
            [40., 3., 1.],
            [38., 24., -2.],
            [2., 1., 10.],
            [15., -9., 30.],
            [-20., 7., 5.],
        ];
        let noise = [
            [0.3, -0.1, 0.2],
            [-0.2, 0.4, 0.1],
            [0.1, 0.1, -0.5],
            [-0.4, 0.0, 0.2],
            [0.2, -0.3, 0.1],
            [0.0, 0.2, -0.1],
        ];
        let m = rotation([1.0, 2.0, 3.0], [1.0, 1.0, 0.3], 2.0).unwrap();
        let moving: Vec<V> = fixed
            .iter()
            .zip(noise)
            .map(|(&p, d)| vector::add(apply_point(&m, p), d))
            .collect();
        let fit = fit_pairs(&pairs(&moving, &fixed)).unwrap();
        let placed: Vec<V> = moving
            .iter()
            .map(|&p| apply_point(&fit.matrix, p))
            .collect();
        close(
            vector::mean_point(placed.iter().copied()),
            &vector::mean_point(fixed),
            1e-10,
        );
        let sum = |m: &Matrix| -> f64 {
            placed
                .iter()
                .zip(&fixed)
                .map(|(&p, &q)| vector::length_squared(sub(apply_point(m, p), q)))
                .sum()
        };
        let least = sum(&affine::IDENTITY);
        assert!((fit.rms - (least / 6.0).sqrt()).abs() < 1e-10);
        for axis in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, -1.0, 2.0],
        ] {
            for step in [-1e-3, 1e-3] {
                assert!(sum(&rotation(vector::mean_point(fixed), axis, step).unwrap()) > least);
                assert!(sum(&affine::translation_of(scaled(axis, step))) > least);
            }
        }
    }

    /// Mirrored points off one plane can't be reached by turning, so the fit says how far off
    /// they stay. In one plane a mirror image is also a turn, and fits.
    #[test]
    fn mirrored_points_are_never_mirrored_back() {
        let mirrored = FIXED.map(|[x, y, z]| [-x, y, z]);
        let fit = fit_pairs(&pairs(&mirrored, &FIXED)).unwrap();
        assert!((linear_determinant(&fit.matrix) - 1.0).abs() < 1e-12);
        assert!(fit.rms > 1.0, "{fit:?}");
        let flat = fit_pairs(&pairs(&mirrored[..3], &FIXED[..3])).unwrap();
        assert!((linear_determinant(&flat.matrix) - 1.0).abs() < 1e-12);
        assert!(flat.max < 1e-10);
        // The corner of a cube through its centre: every turn that maps one axis well fits alike.
        let axes = [
            [1., 0., 0.],
            [-1., 0., 0.],
            [0., 1., 0.],
            [0., -1., 0.],
            [0., 0., 1.],
            [0., 0., -1.],
        ];
        let through = axes.map(|p| scaled(p, -1.0));
        assert_eq!(
            fit_pairs(&pairs(&through, &axes)),
            Err(PairFitRefused::Ambiguous)
        );
    }

    #[test]
    fn pairs_that_fix_no_motion_are_refused() {
        let line = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [25.0, 0.01, 0.0]];
        let bent = [[0.0, 0.0, 0.0], [10.0, 5.0, 0.0], [25.0, 0.0, 0.0]];
        let same = [[7.0, 8.0, 9.0]; 3];
        let refused = |a: &[V], b: &[V]| fit_pairs(&pairs(a, b)).unwrap_err();
        assert_eq!(refused(&bent[..2], &bent[..2]), PairFitRefused::TooFew);
        assert_eq!(
            refused(&line, &bent),
            PairFitRefused::OnOneLine(Side::Moving)
        );
        assert_eq!(
            refused(&bent, &line),
            PairFitRefused::OnOneLine(Side::Fixed)
        );
        assert_eq!(
            refused(&same, &bent),
            PairFitRefused::Coincident(Side::Moving)
        );
        assert_eq!(
            refused(&bent, &same),
            PairFitRefused::Coincident(Side::Fixed)
        );
        for bad in [f64::NAN, f64::INFINITY, f64::MAX] {
            let mut far = bent;
            far[1][2] = bad;
            far[2][2] = -bad;
            assert_eq!(refused(&far, &bent), PairFitRefused::NotFinite, "{bad}");
        }
        // Two pairs at one place leave a line between two points; the rest still fits.
        let four = [bent[0], bent[1], bent[2], bent[1]];
        assert!(without_each(&pairs(&four, &four))[0].is_none());
        assert!(without_each(&pairs(&four, &four))[1].is_some());
        assert_eq!(without_each(&pairs(&bent, &bent)), vec![None; 3]);
    }

    /// The same part, a thousandth and a million times as large, and far from the origin.
    #[test]
    fn the_size_and_place_of_the_part_do_not_matter() {
        for size in [1e-3, 1.0, 1e6] {
            let m = rotation([0.0; 3], [0.3, 1.0, -0.7], 2.2).unwrap();
            let fixed = FIXED.map(|p| scaled(p, size));
            let moving =
                fixed.map(|p| vector::add(apply_point(&m, p), scaled([1e4, -3e3, 2e3], size)));
            let fit = fit_pairs(&pairs(&moving, &fixed)).unwrap();
            assert!(fit.max < 1e-9 * size, "{size}: {fit:?}");
        }
    }

    #[test]
    fn distances_are_those_of_the_motion_as_given() {
        // So far out the coordinates round to about 1.5e-8, and the shift does too.
        let far = [1.0e8, -7.3e7, 3.1e7];
        let pairs: Vec<Pair> = [
            [0.0, 0.0, 0.0],
            [40.3, 1.1, 0.0],
            [7.0, 24.7, 3.0],
            [1.0, 5.0, 10.9],
        ]
        .into_iter()
        .map(|p| Pair {
            moving: vector::add(p, far),
            fixed: [p[1] + 3.0, -p[0], p[2] - 0.1 * p[1]],
        })
        .collect();
        let fit = fit_pairs(&pairs).unwrap();
        for (pair, distance) in pairs.iter().zip(&fit.distances) {
            let left = length(sub(apply_point(&fit.matrix, pair.moving), pair.fixed));
            assert_eq!(left.to_bits(), distance.to_bits());
        }
    }
}
