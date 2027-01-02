//! Boxes laid out side by side in rows, a gap apart: where the parts of an export go so that none
//! lies over another. Each box keeps its size and its turn; only its place is chosen.
//!
//! The boxes are taken deepest first, and each goes into the first row that still has room for it
//! (else into a new one), so a row is as deep as its first box and loses little to the shallower
//! ones after it. The rows are as wide as the side of the square that the boxes and their gaps
//! would fill, or as the widest box, so the whole is about as wide as it is deep, as a print bed is.

use cad_values::{Vec2, Vec3};

use crate::values::Aabb3;

/// One row: where along y it starts, and how far along x it is filled (its next box's start).
struct Row {
    y: f64,
    next: f64,
}

/// Boxes laid out by [`rows`].
#[derive(Clone, Debug, PartialEq)]
pub struct RowLayout {
    /// The centre of each box, in the order the boxes were given.
    pub centres: Vec<Vec2>,
    /// How far the whole reaches along x and y.
    pub size: Vec2,
}

/// The centre of each box of `sizes` (width along x, depth along y), in their order, laid out in
/// rows `gap` apart with the middle of the whole at the origin. The same boxes in the same order
/// give the same places. `None` when a size or the gap is negative or not finite, or the whole is
/// larger than numbers go.
#[must_use]
pub fn rows(sizes: &[Vec2], gap: f64) -> Option<RowLayout> {
    let measures = |v: f64| v.is_finite() && v >= 0.0;
    if !measures(gap) || !sizes.iter().all(|s| measures(s.x) && measures(s.y)) {
        return None;
    }
    let mut order: Vec<(usize, Vec2)> = sizes.iter().copied().enumerate().collect();
    order.sort_by(|(i, a), (j, b)| b.y.total_cmp(&a.y).then(b.x.total_cmp(&a.x)).then(i.cmp(j)));
    let widest = sizes.iter().map(|s| s.x).fold(0.0, f64::max);
    // (a row's last box has no gap after it)
    let width = (side_filled(sizes, gap) - gap).max(widest);
    let mut rows: Vec<Row> = Vec::new();
    let mut placed: Vec<(usize, Vec2)> = Vec::new();
    // how far the boxes reach along x, and where the next row starts along y
    let (mut across, mut next_row) = (0.0_f64, 0.0_f64);
    for (i, size) in order {
        let found = rows.iter().position(|r| r.next + size.x <= width);
        let last = rows.len();
        if found.is_none() {
            rows.push(Row {
                y: next_row,
                next: 0.0,
            });
            next_row += size.y + gap;
        }
        let row = rows.get_mut(found.unwrap_or(last))?;
        placed.push((i, Vec2::new(row.next + 0.5 * size.x, row.y + 0.5 * size.y)));
        across = across.max(row.next + size.x);
        row.next += size.x + gap;
    }
    let middle = Vec2::new(0.5 * across, 0.5 * (next_row - gap).max(0.0));
    placed.sort_by_key(|(i, _)| *i);
    let centres = placed
        .into_iter()
        .map(|(_, at)| Vec2::new(at.x - middle.x, at.y - middle.y))
        .collect();
    let size = Vec2::new(2.0 * middle.x, 2.0 * middle.y);
    let layout = RowLayout { centres, size };
    (size.is_finite() && layout.centres.iter().all(|at| at.is_finite())).then_some(layout)
}

/// The side of the square that boxes of `sizes`, each with a gap along both its sides, would fill. Each
/// area is taken as a share of the largest side's square, as the area itself of a very long box is past
/// the largest number.
fn side_filled(sizes: &[Vec2], gap: f64) -> f64 {
    let longest = sizes.iter().map(|s| s.x.max(s.y) + gap).fold(0.0, f64::max);
    if longest <= 0.0 {
        return 0.0;
    }
    let share = |s: &Vec2| ((s.x + gap) / longest) * ((s.y + gap) / longest);
    longest * sizes.iter().map(share).sum::<f64>().sqrt()
}

/// How far each part goes, given its box, so that all of them stand on z = 0, seen from above in
/// [`rows`] `gap` apart. `None` when a box is empty or not finite, along any axis, or a place is past
/// the largest number.
#[must_use]
pub fn on_the_bed(boxes: &[Aabb3], gap: f64) -> Option<Vec<Vec3>> {
    let real = |b: &Aabb3| {
        let ends = [(b.min.x, b.max.x), (b.min.y, b.max.y), (b.min.z, b.max.z)];
        ends.iter()
            .all(|(least, most)| least.is_finite() && most.is_finite() && least <= most)
    };
    if !boxes.iter().all(real) {
        return None;
    }
    let sizes: Vec<Vec2> = boxes.iter().map(footprint).collect();
    let layout = rows(&sizes, gap)?;
    let to = boxes.iter().zip(layout.centres).map(|(b, at)| {
        // each end halved first: the sum of two very large ends is past the largest number
        let (x, y) = (0.5 * b.min.x + 0.5 * b.max.x, 0.5 * b.min.y + 0.5 * b.max.y);
        Vec3::new(at.x - x, at.y - y, -b.min.z)
    });
    let to: Vec<Vec3> = to.collect();
    to.iter().all(|by| by.is_finite()).then_some(to)
}

/// `b` moved `by`.
#[must_use]
pub fn moved(b: &Aabb3, by: Vec3) -> Aabb3 {
    Aabb3 {
        min: b.min + by,
        max: b.max + by,
    }
}

/// How far `b` reaches along x and y.
#[must_use]
pub fn footprint(b: &Aabb3) -> Vec2 {
    Vec2::new(b.max.x - b.min.x, b.max.y - b.min.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clear distance between two boxes: along x or along y, whichever parts them more
    /// (negative where they lie over each other).
    fn clear(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> f64 {
        let along = |p: f64, q: f64, sp: f64, sq: f64| (p - q).abs() - 0.5 * (sp + sq);
        along(a.0.x, b.0.x, a.1.x, b.1.x).max(along(a.0.y, b.0.y, a.1.y, b.1.y))
    }

    /// Lays `sizes` out and returns how far the whole reaches along x and y, after checking what
    /// holds for every layout: each box is at least `gap` clear of every other, and the whole
    /// has its middle at the origin.
    fn laid(sizes: &[Vec2], gap: f64) -> (Vec<Vec2>, Vec2) {
        let RowLayout { centres: at, size } = rows(sizes, gap).expect("sizes that can be laid out");
        assert_eq!(at.len(), sizes.len());
        let boxes: Vec<(Vec2, Vec2)> = at.iter().copied().zip(sizes.iter().copied()).collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in boxes.iter().skip(i + 1) {
                assert!(
                    clear(*a, *b) >= gap - 1e-9,
                    "{a:?} and {b:?} are {} apart",
                    clear(*a, *b)
                );
            }
        }
        let end = |side: f64, pick: fn(Vec2) -> f64| {
            boxes
                .iter()
                .map(|(c, s)| side * pick(*c) + 0.5 * pick(*s))
                .fold(f64::MIN, f64::max)
        };
        let (right, left) = (end(1.0, |v| v.x), end(-1.0, |v| v.x));
        let (back, front) = (end(1.0, |v| v.y), end(-1.0, |v| v.y));
        assert!(
            (right - left).abs() < 1e-9 && (back - front).abs() < 1e-9,
            "{right} {left} {back} {front}"
        );
        assert!(
            (right + left - size.x).abs() < 1e-9 && (back + front - size.y).abs() < 1e-9,
            "{size:?} for {right} {left} {back} {front}"
        );
        (at, size)
    }

    /// Parts anywhere in space come to stand on z = 0 in the rows their boxes give, each moved
    /// without a turn; one without a box places none.
    #[test]
    fn parts_from_anywhere_stand_on_the_bed_in_their_rows() {
        let of = |x: f64, y: f64, z: f64, w: f64, d: f64| Aabb3 {
            min: Vec3::new(x, y, z),
            max: Vec3::new(x + w, y + d, z + 7.0),
        };
        let boxes = [
            of(1000.0, -700.0, 300.0, 30.0, 8.0),
            of(0.0, 0.0, 0.0, 20.0, 10.0),
            of(5.0, 5.0, -40.0, 6.0, 30.0),
        ];
        let by = on_the_bed(&boxes, 5.0).expect("boxes that can be laid out");
        let there: Vec<Aabb3> = boxes.iter().zip(&by).map(|(b, by)| moved(b, *by)).collect();
        let sizes: Vec<Vec2> = boxes.iter().map(footprint).collect();
        let RowLayout { centres, size } = rows(&sizes, 5.0).expect("the same boxes from above");
        for ((b, from), at) in there.iter().zip(&boxes).zip(&centres) {
            assert!(
                b.min.z.abs() < 1e-12 && (b.max.z - 7.0).abs() < 1e-9,
                "{b:?}"
            );
            assert!(
                (b.min.x + b.max.x - 2.0 * at.x).abs() < 1e-9,
                "{b:?} {at:?}"
            );
            assert!(
                (b.min.y + b.max.y - 2.0 * at.y).abs() < 1e-9,
                "{b:?} {at:?}"
            );
            let (now, was) = (footprint(b), footprint(from));
            assert!((now.x - was.x).abs() < 1e-9 && (now.y - was.y).abs() < 1e-9);
        }
        let whole = there.iter().fold(Aabb3::EMPTY, |all, b| all.union(b));
        let reach = footprint(&whole);
        assert!((reach.x - size.x).abs() < 1e-9 && (reach.y - size.y).abs() < 1e-9);
        // a box is refused for any axis it has no length along, up as well as from above
        assert_eq!(on_the_bed(&[Aabb3::EMPTY], 5.0), None);
        let one = |min: Vec3, max: Vec3| on_the_bed(&[boxes[1], Aabb3 { min, max }], 5.0);
        let (o, far) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
        assert!(one(o, far).is_some());
        for z in [f64::NAN, f64::INFINITY, 2.0] {
            assert_eq!(one(Vec3::new(0.0, 0.0, z), far), None, "from z = {z}");
        }
        assert_eq!(one(o, Vec3::new(1.0, 1.0, f64::NAN)), None);
        // the sum of the ends is past the largest number here; their middle is not
        let huge = on_the_bed(
            &[Aabb3 {
                min: Vec3::new(9e307, 0.0, 0.0),
                max: Vec3::new(1e308, 1.0, 1.0),
            }],
            5.0,
        );
        let by = huge.expect("a box with finite ends")[0];
        assert!((by.x / -9.5e307 - 1.0).abs() < 1e-12, "{by:?}");
    }

    /// Four equal squares go two by two: a 2 x 2 square of 10 mm boxes and one 5 mm gap is
    /// 25 mm each way, in the order they were given.
    #[test]
    fn equal_boxes_fill_a_square() {
        let (at, whole) = laid(&[Vec2::new(10.0, 10.0); 4], 5.0);
        assert_eq!(whole, Vec2::new(25.0, 25.0));
        let want =
            [(-7.5, -7.5), (7.5, -7.5), (-7.5, 7.5), (7.5, 7.5)].map(|(x, y)| Vec2::new(x, y));
        assert_eq!(at, want);
    }

    /// Many boxes of mixed sizes, long ones, flat ones and points among them: none nearer than
    /// the gap to another, and the whole stays near the square its boxes and gaps would fill (at
    /// most twice as long either way). The same boxes in another order take the same places.
    #[test]
    fn mixed_boxes_stay_apart_and_near_a_square() {
        let sizes: Vec<Vec2> = (0..120_u32)
            .map(|i| {
                let size = |k: u32, most: u32| f64::from((i * k + 7) % most);
                match i % 10 {
                    0 => Vec2::new(size(13, 90) + 60.0, 3.0),
                    1 => Vec2::new(4.0, size(11, 60) + 30.0),
                    2 => Vec2::new(0.0, 0.0),
                    _ => Vec2::new(size(17, 40) + 0.25 * f64::from(i % 4), size(29, 35) + 1.0),
                }
            })
            .collect();
        let (_, whole) = laid(&sizes, 2.5);
        let side = sizes
            .iter()
            .map(|s| (s.x + 2.5) * (s.y + 2.5))
            .sum::<f64>()
            .sqrt();
        assert!(
            whole.x <= side + 1e-9 && whole.y <= 2.0 * side,
            "{whole:?} for a square of {side}"
        );
        let turned: Vec<Vec2> = sizes.iter().rev().copied().collect();
        assert_eq!(laid(&turned, 2.5).1, whole);
    }

    /// One long box among small ones: the rows are as wide as it, and the small ones share one.
    #[test]
    fn a_long_box_sets_the_width() {
        let sizes = [
            Vec2::new(5.0, 5.0),
            Vec2::new(200.0, 8.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(5.0, 4.0),
        ];
        let (at, whole) = laid(&sizes, 5.0);
        assert_eq!(whole, Vec2::new(200.0, 18.0));
        let (y, long) = (at.iter().map(|p| p.y).collect::<Vec<_>>(), 1);
        assert!(
            y.iter().enumerate().all(|(i, y)| i == long || *y > 0.0),
            "{at:?}"
        );
    }

    /// Two boxes so long that their areas, and both in one row, are past the largest number: they take a
    /// row each. Two that no layout can hold are not laid out, and neither is one whose place is too far
    /// to reach.
    #[test]
    fn very_large_boxes_are_laid_out_in_numbers_or_not_at_all() {
        let long = Vec2::new(1e308, 1.0);
        let RowLayout { centres, size } = rows(&[long, long], 5.0).expect("two rows");
        assert_eq!(
            centres,
            vec![Vec2::new(0.0, -3.0), Vec2::new(0.0, 3.0)],
            "one row for both ran past the largest number"
        );
        assert_eq!(size, Vec2::new(1e308, 7.0));
        assert_eq!(rows(&[Vec2::new(1e308, 1e308); 2], 5.0), None);
        let far = |least: f64, most: f64| Aabb3 {
            min: Vec3::new(least, 0.0, 0.0),
            max: Vec3::new(most, 1.0, 1.0),
        };
        assert_eq!(
            on_the_bed(&[far(1.78e308, 1.79e308), far(0.0, 1e307)], 5.0),
            None
        );
        assert!(on_the_bed(&[far(1.6e308, 1.61e308), far(0.0, 1e307)], 5.0).is_some());
        assert_eq!(
            rows(&[Vec2::new(0.0, 0.0); 3], 0.0).map(|l| l.size),
            Some(Vec2::new(0.0, 0.0))
        );
    }

    /// One box stays in the middle, none gives nothing, and a size or a gap that is no length is
    /// not laid out.
    #[test]
    fn nothing_to_lay_out_and_sizes_that_are_no_lengths() {
        let laid = |sizes: &[Vec2]| rows(sizes, 5.0).map(|l| (l.centres, l.size));
        let alone = Vec2::new(30.0, 20.0);
        assert_eq!(laid(&[alone]), Some((vec![Vec2::new(0.0, 0.0)], alone)));
        assert_eq!(laid(&[]), Some((Vec::new(), Vec2::new(0.0, 0.0))));
        let one = Vec2::new(1.0, 1.0);
        for bad in [
            Vec2::new(-1.0, 1.0),
            Vec2::new(1.0, f64::NAN),
            Vec2::new(f64::INFINITY, 1.0),
        ] {
            assert_eq!(rows(&[one, bad], 5.0), None, "{bad:?}");
        }
        assert_eq!(rows(&[one], -1.0), None);
    }
}
