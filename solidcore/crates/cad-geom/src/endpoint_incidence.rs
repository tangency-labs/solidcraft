//! Planar endpoint incidence through a tolerance grid.
//!
//! The grid is only a candidate index: coincidence uses the inclusive Euclidean
//! distance test, not cell identity or transitive clustering.
//!
//! solidcore's (`solidcore::geom::endpoint_incidence`, which re-exports this one), moved here
//! unchanged so an application walks a boundary with the same index and no kernel.

use cad_values::Vec2;
use std::collections::HashMap;

/// An index of labelled edge endpoints for degree-two boundary walks.
///
/// Labels identify edges, so both ends of a closed or very short edge count once.
/// Queries visit cells in coordinate order and endpoints in insertion order;
/// results never depend on hash-table iteration order.
pub struct EndpointIncidence2 {
    tolerance: f64,
    stations: HashMap<(i64, i64), Vec<(usize, Vec2)>>,
}

impl EndpointIncidence2 {
    /// Index the two endpoints of each labelled edge, using `tolerance` as cell
    /// width. Callers supply a positive finite tolerance and finite points.
    /// No endpoint coordinates are rounded for the final distance test.
    pub fn new(edges: impl IntoIterator<Item = (usize, [Vec2; 2])>, tolerance: f64) -> Self {
        let mut index = Self {
            tolerance,
            stations: HashMap::new(),
        };
        for (edge, endpoints) in edges {
            for point in endpoints {
                let cell = index.cell(point);
                index.stations.entry(cell).or_default().push((edge, point));
            }
        }
        index
    }

    fn cell(&self, point: Vec2) -> (i64, i64) {
        (
            (point.x / self.tolerance).floor() as i64,
            (point.y / self.tolerance).floor() as i64,
        )
    }

    /// Return the two distinct incident edge labels, or `None` for any other
    /// degree. A third match stops the query, so a branch is never merged through.
    ///
    /// Coincidence means `hypot(dx, dy) <= tolerance`, preserving its boundary
    /// rounding and behaviour for very small distances. It is not transitive.
    pub fn degree_two(&self, point: Vec2) -> Option<[usize; 2]> {
        let (x, y) = self.cell(point);
        let mut incidence = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let key = (x.saturating_add(dx), y.saturating_add(dy));
                if let Some(candidates) = self.stations.get(&key) {
                    for &(edge, endpoint) in candidates {
                        if crate::det::hypot(endpoint.x - point.x, endpoint.y - point.y)
                            <= self.tolerance
                            && !incidence.contains(&edge)
                        {
                            incidence.push(edge);
                            if incidence.len() == 3 {
                                return None;
                            }
                        }
                    }
                }
            }
        }
        match incidence.as_slice() {
            &[one, two] => Some([one, two]),
            _ => None,
        }
    }
}

/// The narrowest gap, at most `within` wide, between two of the `loose` ends that closes an
/// outline: its width and one of its ends.
///
/// `curves` are drawn as polylines and join where their ends meet. A gap closes an outline when
/// those curves, with other such gaps, lead from one side of it back to the other, round a shape
/// wider (twice its area over its perimeter) than any gap on the way. So a short line, two marks
/// in a row and two lines side by side close nothing.
pub fn gap_closing_an_outline(
    curves: &[Vec<Vec2>],
    loose: &[Vec2],
    within: f64,
) -> Option<(f64, Vec2)> {
    // Curve ends this close are one place.
    const JOINED: f64 = 1e-5;
    let mut ends: Vec<Vec2> = curves
        .iter()
        .flat_map(|c| [c.first(), c.last()])
        .flatten()
        .copied()
        .collect();
    ends.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut places: Vec<Vec2> = Vec::new();
    for p in ends {
        if place(&places, p, JOINED).is_none() {
            places.push(p);
        }
    }
    let mut edges: Vec<(usize, usize, Vec<Vec2>)> = curves
        .iter()
        .filter_map(|c| {
            Some((
                place(&places, *c.first()?, JOINED)?,
                place(&places, *c.last()?, JOINED)?,
                c.clone(),
            ))
        })
        .collect();
    let drawn = edges.len();

    let mut sorted = loose.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut gaps: Vec<(f64, Vec2, Vec2)> = sorted
        .iter()
        .enumerate()
        .flat_map(|(i, &a)| {
            sorted
                .iter()
                .skip(i + 1)
                .take_while(move |b| b.x - a.x <= within)
                .map(move |&b| (crate::det::hypot(a.x - b.x, a.y - b.y), a, b))
        })
        .filter(|g| g.0 <= within)
        .collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Places were gathered along x, so they are in that order for the search.
    let mut widths = Vec::new();
    for &(width, a, b) in &gaps {
        if let (Some(u), Some(v)) = (place(&places, a, JOINED), place(&places, b, JOINED)) {
            edges.push((u, v, vec![a, b]));
            widths.push(width);
        }
    }
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); places.len()];
    for (e, (u, v, _)) in edges.iter().enumerate() {
        for at in [*u, *v] {
            if let Some(list) = near.get_mut(at) {
                list.push(e);
            }
        }
    }

    (drawn..edges.len()).find_map(|gap| {
        let (from, to, across) = edges.get(gap)?;
        // The shortest way, in curves, from the gap's far side back to its near one.
        let mut came: Vec<Option<(usize, usize)>> = vec![None; places.len()];
        let mut queue = std::collections::VecDeque::from([*to]);
        while let Some(at) = queue.pop_front() {
            if at == *from {
                break;
            }
            for &e in near.get(at)?.iter().filter(|&&e| e != gap) {
                let (u, v, _) = edges.get(e)?;
                let next = if *u == at { *v } else { *u };
                if next != *to && came.get(next)?.is_none() {
                    *came.get_mut(next)? = Some((at, e));
                    queue.push_back(next);
                }
            }
        }
        let width = *widths.get(gap - drawn)?;
        let mut widest = width;
        let mut outline = Vec::new();
        let mut at = *from;
        while at != *to {
            let (before, e) = (*came.get(at)?)?;
            let (u, _, points) = edges.get(e)?;
            if *u == at {
                outline.extend(points.iter().copied());
            } else {
                outline.extend(points.iter().rev().copied());
            }
            if let Some(&w) = e.checked_sub(drawn).and_then(|g| widths.get(g)) {
                widest = widest.max(w);
            }
            at = before;
        }
        let (mut area, mut perimeter) = (0.0, 0.0);
        for (p, q) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            area += p.x * q.y - q.x * p.y;
            perimeter += crate::det::hypot(q.x - p.x, q.y - p.y);
        }
        (area.abs() > widest * perimeter).then_some((width, *across.first()?))
    })
}

/// The place of `places`, in order along x, within `reach` of `p`.
fn place(places: &[Vec2], p: Vec2, reach: f64) -> Option<usize> {
    let first = places.partition_point(|q| q.x < p.x - reach);
    places
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, q)| q.x <= p.x + reach)
        .find(|(_, q)| crate::det::hypot(q.x - p.x, q.y - p.y) <= reach)
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::EndpointIncidence2;

    #[test]
    fn endpoint_incidence_preserves_tolerance_and_distinct_edge_degree() {
        use cad_values::Vec2;
        let p = |x, y| Vec2::new(x, y);
        let edge = |id, point| (id, [point, point]);
        // Negative and positive cells meet across zero. Coincidence is inclusive,
        // but not transitive: the third edge is near the second, not the query.
        let index = EndpointIncidence2::new(
            [
                edge(7, p(-0.5, 0.)),
                edge(8, p(0.5, 0.)),
                edge(9, p(1.5, 0.)),
            ],
            1.,
        );
        assert_eq!(index.degree_two(p(-0.5, 0.)), Some([7, 8]));
        assert_eq!(index.degree_two(p(0.5, 0.)), None); // Three distinct edges.
        assert_eq!(index.degree_two(p(10., 0.)), None); // No edges.
        assert_eq!(index.degree_two(p(-1.5, 0.)), None); // One edge, two ends.

        // Sharing a cell does not imply coincidence: its diagonal is longer than
        // the tolerance. Closed edges still count once at the query.
        let index = EndpointIncidence2::new(
            [
                edge(1, p(0., 0.)),
                edge(2, p(0.5, 0.)),
                edge(3, p(0.9, 0.9)),
            ],
            1.,
        );
        assert_eq!(index.degree_two(p(0., 0.)), Some([1, 2]));

        // Keep hypot semantics: squared distance would underflow to zero here.
        let index =
            EndpointIncidence2::new([edge(1, p(0., 0.)), edge(2, p(0.8e-200, 0.8e-200))], 1e-200);
        assert_eq!(index.degree_two(p(0., 0.)), None);
    }

    #[test]
    fn endpoint_incidence_matches_pairwise_distance_queries() {
        use cad_values::Vec2;
        // Distinct labelled edges with nearby endpoints.
        // Check the index against the original scan, including grid boundaries.
        let edges: Vec<_> = (0..1200)
            .map(|i| {
                let a = Vec2::new((i % 40) as f64 * 2. - 40., (i / 40) as f64 * 4. - 60.);
                (i, [a, Vec2::new(a.x + 0.75, a.y + 0.25)])
            })
            .collect();
        let index = EndpointIncidence2::new(edges.iter().copied(), 1.);
        for (_, endpoints) in &edges {
            for point in endpoints {
                for offset in [-1., -0.25, 0., 0.25, 1.] {
                    let point = Vec2::new(point.x + offset, point.y);
                    let expected: Vec<_> = edges
                        .iter()
                        .filter(|(_, ends)| {
                            ends.iter()
                                .any(|p| crate::det::hypot(p.x - point.x, p.y - point.y) <= 1.)
                        })
                        .map(|(id, _)| *id)
                        .collect();
                    let actual = index.degree_two(point).map(|mut ids| {
                        ids.sort_unstable();
                        ids
                    });
                    let expected = match expected.as_slice() {
                        &[a, b] => Some([a, b]),
                        _ => None,
                    };
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    #[test]
    fn a_gap_is_told_only_where_closing_it_makes_an_outline() {
        use super::gap_closing_an_outline;
        use cad_values::Vec2;
        let p = |x, y| Vec2::new(x, y);
        let lines = |ends: &[[f64; 4]]| -> Vec<Vec<Vec2>> {
            ends.iter()
                .map(|l| vec![p(l[0], l[1]), p(l[2], l[3])])
                .collect()
        };
        let told = |curves: &[Vec<Vec2>]| {
            let loose: Vec<Vec2> = curves
                .iter()
                .flat_map(|c| [c.first(), c.last()])
                .flatten()
                .copied()
                .collect();
            gap_closing_an_outline(curves, &loose, 1.)
        };
        // One short line, two marks in a row, two score lines side by side, hatching.
        assert_eq!(told(&lines(&[[0., 0., 0.7, 0.]])), None);
        assert_eq!(told(&lines(&[[0., 0., 5., 0.], [5.6, 0., 9., 0.]])), None);
        assert_eq!(
            told(&lines(&[[0., 0., 10., 0.], [0., 0.8, 10., 0.8]])),
            None
        );
        assert_eq!(
            told(&lines(&[
                [0., 0., 10., 0.],
                [0., 0.5, 10., 0.5],
                [0., 1., 10., 1.]
            ])),
            None
        );
        // Two halves of a square, a small gap at each end of them.
        let halves = vec![
            vec![p(0., 0.), p(10., 0.), p(10., 10.)],
            vec![p(9.99, 10.), p(0., 10.), p(0., 0.01)],
        ];
        let loose: Vec<Vec2> = halves
            .iter()
            .flat_map(|c| [c.first(), c.last()])
            .flatten()
            .copied()
            .collect();
        assert!(
            gap_closing_an_outline(&halves, &loose, 1.)
                .is_some_and(|(w, _)| (w - 0.01).abs() < 1e-9)
        );
        // One curve that stops short of its own start.
        let open = vec![vec![
            p(0., 0.),
            p(10., 0.),
            p(10., 10.),
            p(0., 10.),
            p(0., 0.2),
        ]];
        assert!(told(&open).is_some_and(|(w, _)| (w - 0.2).abs() < 1e-9));
    }
}
