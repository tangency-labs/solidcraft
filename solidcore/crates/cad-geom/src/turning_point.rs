//! The step a least-squares solve takes off a turning point of its residuals: where no first-order
//! move lowers the residuals it has not met, but a move along the null space of their Jacobian
//! lowers them to second order.
//!
//! A damped Gauss–Newton (Levenberg–Marquardt) step reads only the residuals `r` and their
//! Jacobian `J`. Where `r` is orthogonal to every column of `J` (`Jᵀr = 0`: the rows it misses
//! depend on one another there), every such step is zero, and the sum of squares is stationary.
//! It may still fall to second order. Along a direction `e` with `J e = 0`,
//! `r(x + t e) = r + ½ t² q + O(t³)`, where `q` holds the residuals' second derivatives along `e`,
//! so `|r|²` changes by `t² r·q + O(t³)`. Where `r·q < 0` the point is a saddle of the sum of
//! squares, not its least value. The direction of the null space along which it falls fastest is
//! the one of the most negative eigenvalue of the form `(a, b) ↦ Σ rᵢ aᵀ∇²rᵢ b` there (a direction
//! of negative curvature, Moré and Sorensen 1979). Along it the model is least at
//! `t² = -2 r·q / q·q`, where it meets the curve of solutions through the turning point
//! (Keller 1977).
//!
//! A sketch is at such a point where an edit starts from a pose at which its constraints only
//! just hold: a point midway between two fixed points, at half their spacing from each, asked to
//! be further from both. No first-order move lengthens both distances; a move off the line
//! between the points lengthens both, to second order.
//!
//! Second derivatives are read as second differences of the residuals ([`difference_step`]).

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Orthonormalize `vecs` (each of length `dim`) via twice-iterated modified Gram–Schmidt,
/// dropping vectors whose remaining norm is below `1e-10`.
pub fn orthonormalize(vecs: &[Vec<f64>], dim: usize) -> Vec<Vec<f64>> {
    let mut out: Vec<Vec<f64>> = Vec::new();
    for v in vecs {
        if v.len() != dim || v.iter().any(|x| !x.is_finite()) {
            continue;
        }
        let mut w = v.clone();
        for _ in 0..2 {
            for q in &out {
                let d = dot(q, &w);
                for (wi, qi) in w.iter_mut().zip(q) {
                    *wi -= d * qi;
                }
            }
        }
        let n = dot(&w, &w).sqrt();
        if n.is_finite() && n > 1e-10 {
            for wi in &mut w {
                *wi /= n;
            }
            out.push(w);
        }
    }
    out
}

/// The directions of a null space that move the coordinates marked in `moved`: the projections of
/// those coordinates' unit moves onto the null space (spanned by `null`, vectors as long as
/// `moved`), made orthonormal. Each is the shortest move for what it does to those coordinates:
/// it holds nothing of the null space's moves that leave them where they are.
pub fn moving(null: &[Vec<f64>], moved: &[bool]) -> Vec<Vec<f64>> {
    let dim = moved.len();
    let basis = orthonormalize(null, dim);
    let projections: Vec<Vec<f64>> = moved
        .iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(c, _)| {
            let mut p = vec![0.0; dim];
            for b in &basis {
                let w = b.get(c).copied().unwrap_or(0.0);
                for (pi, bi) in p.iter_mut().zip(b) {
                    *pi += w * bi;
                }
            }
            p
        })
        .collect();
    orthonormalize(&projections, dim)
}

/// The step `h` of the second differences along a direction of unit length, for residuals
/// computed from coordinates up to `size` (at least 1), the fixed ones they read as well as those
/// that move: the fourth root of the double's precision of it. It balances the rounding of the
/// residuals, which the difference divides by `h²`, against the difference's own error, of order
/// `h²`.
pub fn difference_step(size: f64) -> f64 {
    f64::EPSILON.sqrt().sqrt() * size.max(1.0)
}

/// The second differences `(ahead - here + behind - here) / h²` of residuals read a step `h`
/// ahead of `here` and behind it: their second derivatives along the step's direction, to `O(h²)`.
pub fn second_differences(here: &[f64], ahead: &[f64], behind: &[f64], h: f64) -> Vec<f64> {
    let h2 = h * h;
    here.iter()
        .zip(ahead.iter().zip(behind))
        .map(|(r, (a, b))| ((a - r) + (b - r)) / h2)
        .collect()
}

/// How the sum of squares of the residuals `here` bends along a direction they do not move along
/// to first order, `q` being their second differences along it: `here · q`, half the second
/// derivative of the sum of squares along it.
pub fn bend(here: &[f64], q: &[f64]) -> f64 {
    dot(here, q)
}

/// The form `(a, b) ↦ Σ rᵢ aᵀ∇²rᵢ b` on `directions`, row by row: [`bend`] along each direction
/// and along the sum of each two, by polarization, `B(a, b) = ½ (B(a + b) - B(a) - B(b))`.
/// `along(d)` gives the bend along `d`; `None` where it gives none.
pub fn bend_form(
    directions: &[Vec<f64>],
    along: &mut dyn FnMut(&[f64]) -> Option<f64>,
) -> Option<Vec<Vec<f64>>> {
    let own: Vec<f64> = directions.iter().map(|d| along(d)).collect::<Option<_>>()?;
    let mut form: Vec<Vec<f64>> = own
        .iter()
        .enumerate()
        .map(|(a, &b)| {
            let mut row = vec![0.0; own.len()];
            if let Some(slot) = row.get_mut(a) {
                *slot = b;
            }
            row
        })
        .collect();
    for (a, (da, ba)) in directions.iter().zip(&own).enumerate() {
        for (b, (db, bb)) in directions.iter().zip(&own).enumerate().skip(a + 1) {
            let sum: Vec<f64> = da.iter().zip(db).map(|(x, y)| x + y).collect();
            let cross = 0.5 * (along(&sum)? - ba - bb);
            for (i, k) in [(a, b), (b, a)] {
                if let Some(slot) = form.get_mut(i).and_then(|row| row.get_mut(k)) {
                    *slot = cross;
                }
            }
        }
    }
    Some(form)
}

/// What rounding can make of [`bend`] for second differences over a step `h` of residuals
/// computed from coordinates up to `size` (as for [`difference_step`], fixed ones included): each
/// residual off by up to `8 ε size` (the few operations of a constraint's residual), the three of
/// a second difference by four times that, divided by `h²`, and weighted by the residuals' sizes.
pub fn bend_rounding(here: &[f64], size: f64, h: f64) -> f64 {
    let rounding = 8.0 * f64::EPSILON * size.max(1.0);
    let weight: f64 = here.iter().map(|r| r.abs()).sum();
    4.0 * rounding / (h * h) * weight
}

/// The unit direction `Σ weights[a] directions[a]`, turned so that its first entry at least half
/// as large as its largest is positive, reading the entries `first` lists before the others: of
/// the two ways along it, which mirror each other to second order, a choice that the rounding of
/// its entries does not change. `None` when it has no length.
pub fn direction(directions: &[Vec<f64>], weights: &[f64], first: &[usize]) -> Option<Vec<f64>> {
    let dim = directions.first()?.len();
    let mut e = vec![0.0; dim];
    for (d, w) in directions.iter().zip(weights) {
        for (ei, di) in e.iter_mut().zip(d) {
            *ei += w * di;
        }
    }
    let length = dot(&e, &e).sqrt();
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    let largest = e.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let lead = first
        .iter()
        .copied()
        .chain(0..dim)
        .filter_map(|i| e.get(i))
        .find(|v| v.abs() >= 0.5 * largest)
        .copied()
        .unwrap_or(1.0);
    let scale = if lead < 0.0 {
        -1.0 / length
    } else {
        1.0 / length
    };
    Some(e.iter().map(|v| v * scale).collect())
}

/// How far to go along a direction of unit length that the residuals `here` do not move along
/// to first order, `q` being their second differences along it: the `t > 0` at which the model
/// `here + ½ t² q` has its least sum of squares, `t² = -2 here·q / q·q`. `None` unless the sum
/// of squares falls along it, by more than `rounding` can make of `here · q` ([`bend_rounding`]).
pub fn curved_step(here: &[f64], q: &[f64], rounding: f64) -> Option<f64> {
    let (bend, square) = (dot(here, q), dot(q, q));
    if !(bend < -rounding && square > 0.0) {
        return None;
    }
    let t = (-2.0 * bend / square).sqrt();
    t.is_finite().then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The residuals of a point at (x, y) held at `d` from (-12, 0) and from (12, 0).
    fn two_distances(x: f64, y: f64, d: f64) -> Vec<f64> {
        let far = |cx: f64| ((x - cx) * (x - cx) + y * y).sqrt() - d;
        vec![far(-12.0), far(12.0)]
    }

    /// Midway between the two points, at 12 from both and asked for `d`: along y the distances
    /// grow as `√(144 + y²)`, whose second derivative at y = 0 is 1/12, so the step's model is
    /// least at `y² = 2 (d - 12) / (1/12) = 24 (d - 12)`. The solutions are at
    /// `y² = d² - 144 = (d - 12)(d + 12)`: the model's step is short of them by the share
    /// `(d - 12) / 24` of their square, to first order.
    #[test]
    fn a_point_midway_between_two_points_steps_off_their_line() {
        for d in [12.001, 12.1, 13.0] {
            let here = two_distances(0.0, 0.0, d);
            let h = difference_step(12.0);
            let q = second_differences(
                &here,
                &two_distances(0.0, h, d),
                &two_distances(0.0, -h, d),
                h,
            );
            for qi in &q {
                assert!((qi - 1.0 / 12.0).abs() < 1e-6, "{d}: {q:?}");
            }
            let t = curved_step(&here, &q, bend_rounding(&here, 12.0, h)).unwrap();
            let model = (24.0 * (d - 12.0)).sqrt();
            assert!((t - model).abs() < 1e-6 * model, "{d}: {t} against {model}");
            let exact = (d * d - 144.0).sqrt();
            assert!(
                t < exact && t > exact * (1.0 - (d - 12.0) / 24.0),
                "{d}: {t} against {exact}"
            );
        }
    }

    /// Asked for less than 12, the point is at the least sum of squares there is: moving off the
    /// line lengthens both distances, which are too long already. No step.
    #[test]
    fn no_step_where_the_sum_of_squares_is_least() {
        let here = two_distances(0.0, 0.0, 11.999);
        let h = difference_step(12.0);
        let q = second_differences(
            &here,
            &two_distances(0.0, h, 11.999),
            &two_distances(0.0, -h, 11.999),
            h,
        );
        assert_eq!(curved_step(&here, &q, bend_rounding(&here, 12.0, h)), None);
    }

    /// Along a direction the residuals do not bend in (a free point's move: they stay as they
    /// are but for rounding), there is no step, however the rounding falls.
    #[test]
    fn no_step_along_a_move_the_residuals_do_not_bend_in() {
        let here = [-1e-3, -1e-3];
        let h = difference_step(12.0);
        let rounding = 8.0 * f64::EPSILON * 12.0;
        for (a, b) in [
            (rounding, -rounding),
            (-rounding, rounding),
            (rounding, rounding),
        ] {
            let ahead = [here[0] + a, here[1] + b];
            let behind = [here[0] + b, here[1] + a];
            let q = second_differences(&here, &ahead, &behind, h);
            assert_eq!(
                curved_step(&here, &q, bend_rounding(&here, 12.0, h)),
                None,
                "{q:?}"
            );
        }
        assert_eq!(curved_step(&here, &[0.0, 0.0], 0.0), None);
    }

    /// The null space spanned by (1, 0, 0) and (0, 1, 1): of it, what moves the second
    /// coordinate is (0, 1, 1)/√2, with nothing of the first coordinate's move, which leaves it
    /// alone. Nothing moves a coordinate the null space holds still.
    #[test]
    fn the_moves_of_chosen_coordinates_are_their_shortest() {
        let null = vec![vec![1.0, 0.0, 0.0], vec![0.0, 2.0, 2.0]];
        let found = moving(&null, &[false, true, false]);
        let half = 0.5_f64.sqrt();
        assert_eq!(found.len(), 1, "{found:?}");
        for (f, e) in found[0].iter().zip([0.0, half, half]) {
            assert!((f - e).abs() < 1e-15, "{found:?}");
        }
        assert!(moving(&[vec![1.0, 0.0, 0.0]], &[false, true, true]).is_empty());
    }

    /// A bend of `x² - y²` along (x, y), the form diag(1, -1), read by polarization along the
    /// directions (1, 1)/√2 and (1, -1)/√2: there the form is [[0, 1], [1, 0]].
    #[test]
    fn the_form_is_read_by_polarization() {
        let half = 0.5_f64.sqrt();
        let directions = vec![vec![half, half], vec![half, -half]];
        let mut along = |d: &[f64]| Some(d[0] * d[0] - d[1] * d[1]);
        let form = bend_form(&directions, &mut along).unwrap();
        let expected = [[0.0, 1.0], [1.0, 0.0]];
        for (row, e) in form.iter().zip(expected) {
            for (f, e) in row.iter().zip(e) {
                assert!((f - e).abs() < 1e-15, "{form:?}");
            }
        }
        let mut none = |_: &[f64]| None;
        assert_eq!(bend_form(&directions, &mut none), None);
    }

    /// The way along a direction is the one in which its first entry at least half as large as
    /// its largest grows: (0, -1) turns to (0, 1), (-1, 0.6) to (1, -0.6), and (0.7, -0.7) keeps
    /// its way, its first entry being as large as its second. Read second entry first, (-1, 0.6)
    /// keeps its way and (0.7, -0.7) turns; (-1, 1e-17) turns all the same, its second entry being
    /// too small. A combination is of unit length.
    #[test]
    fn a_direction_has_one_way() {
        let check = |d: Vec<f64>, first: &[usize], expected: [f64; 2]| {
            let found = direction(&[d], &[2.0], first).unwrap();
            let length = (expected[0] * expected[0] + expected[1] * expected[1]).sqrt();
            for (f, e) in found.iter().zip(expected) {
                assert!((f - e / length).abs() < 1e-15, "{found:?}");
            }
        };
        check(vec![1e-17, -1.0], &[], [-1e-17, 1.0]);
        check(vec![-1.0, 0.6], &[], [1.0, -0.6]);
        check(vec![0.7, -0.7], &[], [0.7, -0.7]);
        check(vec![-1.0, 0.6], &[1], [-1.0, 0.6]);
        check(vec![0.7, -0.7], &[1], [-0.7, 0.7]);
        check(vec![-1.0, 1e-17], &[1], [1.0, -1e-17]);
        assert_eq!(direction(&[vec![0.0, 0.0]], &[1.0], &[]), None);
        assert_eq!(direction(&[], &[], &[]), None);
    }
}
