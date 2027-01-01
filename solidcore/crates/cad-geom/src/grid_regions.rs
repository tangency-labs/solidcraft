//! The filled squares of a grid as regions with outlines of their own, so neighbours are painted as
//! one shape with no seam between them: a two-dimensional code's dark modules, on paper.

use cad_values::{Loop2, Region2, Vec2};

/// The regions the filled squares of a grid of `columns` by `rows` cover, squares that share a side in
/// one region, each with the holes left in it. The grid's lower-left corner is at `corner`, its squares
/// are `side` on a side, and `filled` says whether square `(column, row)`, counted from there, is
/// filled. Outer loops run counter-clockwise and holes clockwise, with a corner only where the outline
/// turns. Two regions, or a region and a hole's other side, can touch at a corner, never along a side.
pub fn grid_regions(
    columns: usize,
    rows: usize,
    corner: Vec2,
    side: f64,
    filled: impl Fn(usize, usize) -> bool,
) -> Vec<Region2> {
    let place =
        |(x, y): (i64, i64)| Vec2::new(corner.x + x as f64 * side, corner.y + y as f64 * side);
    let is_filled = |x: i64, y: i64| {
        let at = |v: i64, count: usize| usize::try_from(v).ok().filter(|v| *v < count);
        at(x, columns)
            .zip(at(y, rows))
            .is_some_and(|(x, y)| filled(x, y))
    };
    let (width, height) = (columns as i64, rows as i64);
    // Whether a loop has passed the lower side of each filled square with nothing below it: every
    // loop, outer or hole, has such a side, and starts at its first in reading order.
    let mut region_of = std::collections::BTreeMap::new();
    let mut passed = std::collections::BTreeSet::new();
    let mut out: Vec<Region2> = Vec::new();
    for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
        if !is_filled(x, y) {
            continue;
        }
        if !region_of.contains_key(&(x, y)) {
            // The first square of its region in reading order: the side below it is on the outer loop.
            let outer = around((x, y), &is_filled, &place, &mut passed);
            let region = out.len();
            out.push(Region2 {
                outer,
                holes: Vec::new(),
            });
            let mut reached = vec![(x, y)];
            while let Some((x, y)) = reached.pop() {
                if is_filled(x, y) && region_of.insert((x, y), region).is_none() {
                    reached.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
                }
            }
        }
        if !is_filled(x, y - 1) && !passed.contains(&(x, y)) {
            let hole = around((x, y), &is_filled, &place, &mut passed);
            if let Some(region) = region_of
                .get(&(x, y))
                .and_then(|region| out.get_mut(*region))
            {
                region.holes.push(hole);
            }
        }
    }
    out
}

/// The loop along the lower side of square `from`, its corners where `place` puts them, with the filled
/// squares on its left, noting in `passed` each square whose lower side it runs along.
fn around(
    from: (i64, i64),
    filled: &impl Fn(i64, i64) -> bool,
    place: &impl Fn((i64, i64)) -> Vec2,
    passed: &mut std::collections::BTreeSet<(i64, i64)>,
) -> Loop2 {
    let mut corners = Vec::new();
    // Where it is and which way it runs. The square on its left starts as `from`.
    let (mut at, mut way) = (from, (1, 0));
    loop {
        if way == (1, 0) && !passed.insert(at) {
            break;
        }
        at = (at.0 + way.0, at.1 + way.1);
        // The squares past the corner it reached, on its left and on its right.
        let ahead = |side: (i64, i64)| {
            (
                at.0 + (way.0 + side.0 - 1) / 2,
                at.1 + (way.1 + side.1 - 1) / 2,
            )
        };
        let (left, right) = ((-way.1, way.0), (way.1, -way.0));
        let next = if !filled(ahead(left).0, ahead(left).1) {
            // Nothing further: round the square it runs along, also where another touches at the corner.
            left
        } else if filled(ahead(right).0, ahead(right).1) {
            right
        } else {
            way
        };
        if next != way {
            corners.push(place(at));
            way = next;
        }
    }
    Loop2::polygon(&corners)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    /// The regions of a picture whose first row is its top one, `#` filled.
    fn regions(picture: &[&str]) -> Vec<Region2> {
        let rows = picture.len();
        grid_regions(picture[0].len(), rows, Vec2::ZERO, 1.0, |x, y| {
            picture[rows - 1 - y].as_bytes()[x] == b'#'
        })
    }

    fn area(l: &Loop2) -> f64 {
        l.segs
            .iter()
            .map(|s| (s.start().x * s.end().y - s.end().x * s.start().y) / 2.0)
            .sum()
    }

    #[test]
    fn squares_that_share_a_side_are_one_region_with_corners_only_where_it_turns() {
        let one = regions(&["##.", "###"]);
        assert_eq!(one.len(), 1);
        assert_eq!(
            (
                area(&one[0].outer),
                one[0].outer.segs.len(),
                one[0].holes.len()
            ),
            (5.0, 6, 0)
        );
        assert!(regions(&["...", "..."]).is_empty());
        assert!(grid_regions(0, 0, Vec2::ZERO, 1.0, |_, _| true).is_empty());
        let placed = grid_regions(2, 1, Vec2::new(10.0, 20.0), 0.5, |_, _| true);
        let corners: Vec<Vec2> = placed[0].outer.segs.iter().map(Seg2Geom::start).collect();
        assert_eq!(
            corners,
            [[11.0, 20.0], [11.0, 20.5], [10.0, 20.5], [10.0, 20.0]].map(|[x, y]| Vec2::new(x, y))
        );
    }

    #[test]
    fn a_ring_has_a_hole_and_what_is_in_it_is_a_region_of_its_own() {
        // A position pattern of a code: a ring round a block.
        let r = regions(&[
            "#######", "#.....#", "#.###.#", "#.###.#", "#.###.#", "#.....#", "#######",
        ]);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (area(&r[0].outer), r[0].holes.len(), area(&r[0].holes[0])),
            (49.0, 1, -25.0)
        );
        assert_eq!((area(&r[1].outer), r[1].holes.len()), (9.0, 0));
    }

    #[test]
    fn squares_that_touch_at_a_corner_are_apart_and_every_square_is_covered_once() {
        assert_eq!(regions(&[".#", "#."]).len(), 2);
        // The empty square in the middle reaches the outside only over a corner.
        let r = regions(&["##.", "#.#", "###"]);
        assert_eq!(
            r.iter()
                .map(|r| r.loops().map(area).sum::<f64>())
                .sum::<f64>(),
            7.0
        );
        // Many pictures: the areas add up to the filled squares, and loops close.
        let mut state = 25100_u64;
        for _ in 0..200 {
            let mut cells = vec![false; 81];
            for c in &mut cells {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                *c = state >> 63 == 1;
            }
            let r = grid_regions(9, 9, Vec2::ZERO, 1.0, |x, y| cells[y * 9 + x]);
            let covered: f64 = r.iter().map(|r| r.loops().map(area).sum::<f64>()).sum();
            assert_eq!(covered, cells.iter().filter(|c| **c).count() as f64);
            assert!(
                r.iter()
                    .all(|r| area(&r.outer) > 0.0 && r.holes.iter().all(|h| area(h) < 0.0))
            );
        }
    }
}
