//! Finding given places among many points, in one pass over the points: the point at each place,
//! or the point nearest to it.

/// For each of `wanted`, a place and how far from it its point may be, the index of the point
/// there, `None` when there is none. The nearest wins, and of points equally near the first.
#[must_use]
pub fn points_at(
    points: impl IntoIterator<Item = [f64; 3]>,
    wanted: &[([f64; 3], f64)],
) -> Vec<Option<usize>> {
    let mut order: Vec<(f64, usize)> = wanted
        .iter()
        .enumerate()
        .map(|(i, ([x, _, _], _))| (*x, i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let widest = wanted.iter().fold(0.0_f64, |m, (_, t)| m.max(*t));
    let mut best: Vec<Option<(f64, usize)>> = vec![None; wanted.len()];
    for (index, p) in points.into_iter().enumerate() {
        let [x, _, _] = p;
        let from = order.partition_point(|(w, _)| *w < x - widest);
        for (_, i) in order
            .iter()
            .skip(from)
            .take_while(|(w, _)| *w <= x + widest)
        {
            let (Some((w, tolerance)), Some(best)) = (wanted.get(*i), best.get_mut(*i)) else {
                continue;
            };
            let d = distance_squared(p, *w);
            if d <= tolerance * tolerance && best.is_none_or(|(b, _)| d < b) {
                *best = Some((d, index));
            }
        }
    }
    best.into_iter().map(|b| b.map(|(_, i)| i)).collect()
}

/// For each of `wanted`, the index of the point nearest to it, of points equally near the first;
/// `None` when there are no points. Points without an index of their own (`None`) are passed over.
#[must_use]
pub fn nearest_points(
    points: impl IntoIterator<Item = Option<[f64; 3]>>,
    wanted: &[[f64; 3]],
) -> Vec<Option<usize>> {
    let mut best: Vec<(f64, Option<usize>)> = vec![(f64::INFINITY, None); wanted.len()];
    for (index, p) in points.into_iter().enumerate() {
        let Some(p) = p else { continue };
        for (best, w) in best.iter_mut().zip(wanted) {
            let d = distance_squared(p, *w);
            if d < best.0 {
                *best = (d, Some(index));
            }
        }
    }
    best.into_iter().map(|(_, i)| i).collect()
}

fn distance_squared([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    let (x, y, z) = (ax - bx, ay - by, az - bz);
    x * x + y * y + z * z
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTS: [[f64; 3]; 5] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [1.0, 0.0, 0.0],
        [5.0, 5.0, 5.0],
    ];

    #[test]
    fn a_place_finds_its_point_and_the_first_of_two_the_same() {
        // Each has its own tolerance: the last two are the same place.
        let wanted = [
            ([1.0, 2.0, 0.0], 0.0),
            ([1.0, 0.0, 0.0], 1e-3),
            ([1.0, 1.0, 0.0], 1e-3),
            ([5.0, 5.0, 5.000_5], 1e-3),
            ([5.0, 5.0, 5.000_5], 1e-4),
        ];
        assert_eq!(
            points_at(POINTS, &wanted),
            [Some(2), Some(1), None, Some(4), None]
        );
        assert_eq!(points_at([], &wanted[..1]), [None]);
    }

    #[test]
    fn the_nearest_point_is_found_and_left_out_ones_are_not() {
        let shown = POINTS
            .iter()
            .enumerate()
            .map(|(i, p)| (i != 4).then_some(*p));
        assert_eq!(
            nearest_points(shown, &[[9.0, 9.0, 9.0], [0.4, 0.0, 0.0]]),
            [Some(2), Some(0)]
        );
        assert_eq!(nearest_points([], &[[0.0; 3]]), [None]);
    }
}
