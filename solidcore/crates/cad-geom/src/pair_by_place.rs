//! Which of one group of shapes goes with which of another, by where they lie: the letters of a
//! text and of the same text further on.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// The most shapes a group may have: the search takes the cube of their number.
pub const MAX_PAIRED: usize = 512;

/// For each point of `from`, the index of the point of `to` that goes with it, each used once: the
/// pairing whose squared distances add up to the least when the middle of one group is laid over
/// the middle of the other. So a group that is only moved, or grown evenly, keeps its order, however
/// its shapes come to be numbered. Pairings as good as each other to a billionth of the largest
/// squared distance are told apart by the order given: the one nearest to first with first,
/// second with second.
///
/// `None` for groups of different sizes, empty ones, ones over [`MAX_PAIRED`] and points that are
/// not finite.
#[must_use]
pub fn pair_by_place(from: &[Vec3], to: &[Vec3]) -> Option<Vec<usize>> {
    let n = from.len();
    if n == 0 || n != to.len() || n > MAX_PAIRED {
        return None;
    }
    let middle = |group: &[Vec3]| group.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / n as f64);
    let shift = middle(to) - middle(from);
    let mut costs: Vec<Vec<f64>> = from
        .iter()
        .map(|a| to.iter().map(|b| (*b - *a - shift).len2()).collect())
        .collect();
    let largest = costs.iter().flatten().copied().fold(0.0, f64::max);
    if !costs.iter().flatten().all(|c| c.is_finite()) {
        return None;
    }
    // Whole numbers, so that a tie stays one wherever the groups lie, and less than one in all for
    // leaving the order given.
    let square = (n * n) as f64;
    for (i, row) in costs.iter_mut().enumerate() {
        for (j, cost) in row.iter_mut().enumerate() {
            // Divided first: the inverse of a very small largest one is past what a number holds.
            let share = if largest > 0.0 { *cost / largest } else { 0.0 };
            *cost = (share * 1e9).round() + i.abs_diff(j) as f64 / square;
        }
    }
    least_assignment(&costs)
}

/// The column taken for each row of the square table `costs`, each column once, with the least sum
/// (shortest augmenting paths, one row after another, as in the Hungarian method).
fn least_assignment(costs: &[Vec<f64>]) -> Option<Vec<usize>> {
    let n = costs.len();
    let mut row_price = vec![0.0; n];
    let mut column_price = vec![0.0; n];
    let mut row_of: Vec<Option<usize>> = vec![None; n];
    for start in 0..n {
        // The cheapest way from `start` to each column so far, and the column before it on the way.
        let mut way = vec![(f64::INFINITY, None::<usize>); n];
        let mut seen = vec![false; n];
        let (mut row, mut last, mut so_far) = (start, None, 0.0);
        let free = loop {
            let price = *row_price.get(row)?;
            let columns = costs
                .get(row)?
                .iter()
                .zip(&column_price)
                .zip(way.iter_mut().zip(&seen));
            let mut next: Option<(f64, usize)> = None;
            for (j, ((cost, column), (best, done))) in columns.enumerate() {
                if *done {
                    continue;
                }
                let through = so_far + cost - price - column;
                if through < best.0 {
                    *best = (through, last);
                }
                if next.is_none_or(|(least, _)| best.0 < least) {
                    next = Some((best.0, j));
                }
            }
            let (least, column) = next?;
            *seen.get_mut(column)? = true;
            so_far = least;
            last = Some(column);
            match *row_of.get(column)? {
                Some(taken) => row = taken,
                None => break column,
            }
        };
        // New prices keep every pair taken at no cost over them.
        *row_price.get_mut(start)? += so_far;
        for ((j, done), (length, _)) in seen.iter().enumerate().zip(&way) {
            if *done && j != free {
                *column_price.get_mut(j)? += length - so_far;
                let taken = (*row_of.get(j)?)?;
                *row_price.get_mut(taken)? += so_far - length;
            }
        }
        // Each column on the way passes to the row of the one before it.
        let mut column = free;
        while let Some(before) = way.get(column)?.1 {
            let row = *row_of.get(before)?;
            *row_of.get_mut(column)? = row;
            column = before;
        }
        *row_of.get_mut(column)? = Some(start);
    }
    let mut column_of = vec![0; n];
    for (column, row) in row_of.into_iter().enumerate() {
        *column_of.get_mut(row?)? = column;
    }
    Some(column_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(at: &[[f64; 2]]) -> Vec<Vec3> {
        at.iter().map(|p| Vec3::new(p[0], p[1], 0.0)).collect()
    }

    /// The sum of every way to take each column once: the least one by trying them all.
    fn by_trying(costs: &[Vec<f64>], row: usize, used: &mut Vec<bool>) -> f64 {
        if row == costs.len() {
            return 0.0;
        }
        let mut least = f64::INFINITY;
        for j in 0..costs.len() {
            if !used[j] {
                used[j] = true;
                least = least.min(costs[row][j] + by_trying(costs, row + 1, used));
                used[j] = false;
            }
        }
        least
    }

    #[test]
    fn a_group_moved_grown_or_numbered_another_way_keeps_its_pairs() {
        let letters = points(&[[0.0, 0.0], [10.0, 1.0], [19.0, 0.0], [31.0, 1.5]]);
        let order = [2, 0, 3, 1];
        for (scale, shift) in [
            (1.0, [0.0, 0.0]),
            (1.0, [11.0, 40.0]),
            (2.5, [-70.0, 3.0]),
            (0.2, [5.0, 5.0]),
        ] {
            let to: Vec<Vec3> = order
                .iter()
                .map(|&i| letters[i] * scale + Vec3::new(shift[0], shift[1], 20.0))
                .collect();
            let paired = pair_by_place(&letters, &to).unwrap();
            assert_eq!(
                paired.iter().map(|&j| order[j]).collect::<Vec<_>>(),
                [0, 1, 2, 3],
                "{scale} {shift:?}"
            );
        }
    }

    #[test]
    fn a_tie_takes_the_order_given() {
        // Two beside each other to two above each other: either way is as far.
        let (across, up) = (
            points(&[[-5.0, 0.0], [5.0, 0.0]]),
            points(&[[0.0, 5.0], [0.0, -5.0]]),
        );
        for turn in [0.0, 1e-13, -1e-13] {
            let to: Vec<Vec3> = up
                .iter()
                .map(|p| *p + Vec3::new(turn * p.y, 0.0, 0.0))
                .collect();
            assert_eq!(pair_by_place(&across, &to), Some(vec![0, 1]));
        }
        // All in one place.
        assert_eq!(
            pair_by_place(&points(&[[1.0, 1.0]; 5]), &points(&[[2.0, 3.0]; 5])),
            Some(vec![0, 1, 2, 3, 4])
        );
    }

    #[test]
    fn a_group_of_any_size_is_paired_alike() {
        for size in [1e-150, 1e-9, 1.0, 1e9, 1e150] {
            let from = points(&[[0.0, 0.0], [size, 0.0]]);
            let to = points(&[[size, 0.0], [0.0, 0.0]]);
            assert_eq!(pair_by_place(&from, &to), Some(vec![1, 0]), "{size:e}");
        }
    }

    #[test]
    fn the_least_sum_is_the_one_found_by_trying_every_pairing() {
        let mut seed = 7_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f64 / 1e4
        };
        for n in 1..=7 {
            for _ in 0..40 {
                let costs: Vec<Vec<f64>> =
                    (0..n).map(|_| (0..n).map(|_| next()).collect()).collect();
                let taken = least_assignment(&costs).unwrap();
                let mut once = taken.clone();
                once.sort_unstable();
                assert_eq!(once, (0..n).collect::<Vec<_>>());
                let sum: f64 = taken.iter().enumerate().map(|(i, &j)| costs[i][j]).sum();
                let least = by_trying(&costs, 0, &mut vec![false; n]);
                assert!((sum - least).abs() < 1e-6, "{n}: {sum}, {least}");
            }
        }
    }

    #[test]
    fn groups_that_cannot_be_paired_are_refused() {
        let two = points(&[[0.0, 0.0], [1.0, 0.0]]);
        assert_eq!(pair_by_place(&two, &two[..1]), None);
        assert_eq!(pair_by_place(&[], &[]), None);
        assert_eq!(
            pair_by_place(&two, &points(&[[f64::NAN, 0.0], [1.0, 0.0]])),
            None
        );
        assert_eq!(
            pair_by_place(&two, &points(&[[1e300, 0.0], [-1e300, 0.0]])),
            None
        );
        let many = vec![Vec3::ZERO; MAX_PAIRED + 1];
        assert_eq!(pair_by_place(&many, &many), None);
    }
}
