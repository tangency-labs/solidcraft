//! Boxes in a plane, and a packed tree of them that finds the few meeting a given box, so that
//! curves are compared with their neighbours only and not with every other curve of a section.
//!
//! Not upstream, as [`super::section`]. Deviations: none (no upstream counterpart). No recursion.

use super::profile::{point_of, H2};
use crate::math::Point2;

/// How many boxes one box of the next level holds.
const FAN: usize = 8;

/// An axis-aligned box of the plane, its sides included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlaneBox {
    lo: Point2,
    hi: Point2,
}

impl PlaneBox {
    /// The whole plane: the box of what has no known one.
    const EVERYWHERE: Self = Self {
        lo: Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        hi: Point2::new(f64::INFINITY, f64::INFINITY),
    };

    /// The box holding every point within `reach` of `p`.
    pub fn around(p: Point2, reach: f64) -> Self {
        if !(p.x.is_finite() && p.y.is_finite() && reach.is_finite()) {
            return Self::EVERYWHERE;
        }
        Self {
            lo: Point2::new(p.x - reach, p.y - reach),
            hi: Point2::new(p.x + reach, p.y + reach),
        }
    }

    /// The box of the control points of `spans`, which holds their curves: a rational Bézier span
    /// of positive weights lies in the hull of its control points. The whole plane where a point
    /// is not finite, a weight is not positive, or there is no point.
    pub fn of_spans(spans: &[Vec<H2>]) -> Self {
        let mut all: Option<Self> = None;
        for &q in spans.iter().flatten() {
            if !q.last().is_some_and(|w| *w > 0.0) {
                return Self::EVERYWHERE;
            }
            let here = Self::around(point_of(q), 0.0);
            all = Some(all.map_or(here, |have| have.joined(&here)));
        }
        all.unwrap_or(Self::EVERYWHERE)
    }

    /// The box with each side `by` farther out.
    pub fn grown(self, by: f64) -> Self {
        Self {
            lo: Point2::new(self.lo.x - by, self.lo.y - by),
            hi: Point2::new(self.hi.x + by, self.hi.y + by),
        }
    }

    /// The smallest box holding both.
    pub fn joined(&self, other: &Self) -> Self {
        Self {
            lo: Point2::new(self.lo.x.min(other.lo.x), self.lo.y.min(other.lo.y)),
            hi: Point2::new(self.hi.x.max(other.hi.x), self.hi.y.max(other.hi.y)),
        }
    }

    /// Whether the two boxes share a point.
    pub fn meets(&self, other: &Self) -> bool {
        let apart = self.hi.x < other.lo.x
            || other.hi.x < self.lo.x
            || self.hi.y < other.lo.y
            || other.hi.y < self.lo.y;
        !apart
    }
}

/// A packed tree of boxes: the boxes in strips along x, each strip in order along y, and over
/// every [`FAN`] of them the box holding them, level by level up to one.
pub(super) struct BoxTree {
    /// Which box of the caller's each one of the lowest level is.
    order: Vec<usize>,
    levels: Vec<Vec<PlaneBox>>,
}

impl BoxTree {
    /// The tree of `boxes`.
    pub fn new(boxes: &[PlaneBox]) -> Self {
        let middle = |i: &usize| {
            boxes.get(*i).map_or(Point2::ZERO, |b| {
                Point2::new((b.lo.x + b.hi.x) * 0.5, (b.lo.y + b.hi.y) * 0.5)
            })
        };
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by(|i, j| middle(i).x.total_cmp(&middle(j).x));
        let strip = FAN * ((boxes.len() / FAN).isqrt() + 1);
        for part in order.chunks_mut(strip) {
            part.sort_by(|i, j| middle(i).y.total_cmp(&middle(j).y));
        }
        let mut level: Vec<PlaneBox> = order
            .iter()
            .filter_map(|&i| boxes.get(i))
            .copied()
            .collect();
        let mut levels = Vec::new();
        while level.len() > 1 {
            let next = level
                .chunks(FAN)
                .filter_map(|c| c.iter().copied().reduce(|a, b| a.joined(&b)))
                .collect();
            levels.push(std::mem::replace(&mut level, next));
        }
        levels.push(level);
        Self { order, levels }
    }

    /// The boxes that meet `place`, by their places in the caller's list, in its order.
    pub fn meeting(&self, place: &PlaneBox) -> Vec<usize> {
        let mut out = Vec::new();
        let mut todo = vec![(self.levels.len().saturating_sub(1), 0_usize)];
        while let Some((level, i)) = todo.pop() {
            let Some(here) = self.levels.get(level).and_then(|l| l.get(i)) else {
                continue;
            };
            if !here.meets(place) {
                continue;
            }
            match level.checked_sub(1) {
                Some(below) => todo.extend((i * FAN..(i + 1) * FAN).map(|c| (below, c))),
                None => out.extend(self.order.get(i)),
            }
        }
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree finds what comparing with every box finds, in the same order, among boxes of all
    /// sizes, a few long ones and one without bounds, for up to three levels.
    #[test]
    fn a_box_tree_finds_the_boxes_a_full_search_finds() {
        let mut state = 7_u32;
        let mut next = |span: f64| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state >> 12) / f64::from(1_u32 << 20) * span
        };
        for count in [0_usize, 1, 7, 8, 9, 65, 400] {
            let mut boxes: Vec<PlaneBox> = (0..count)
                .map(|i| {
                    let lo = Point2::new(next(100.0), next(100.0));
                    let wide = if i % 29 == 3 { 90.0 } else { 3.0 };
                    let hi = Point2::new(lo.x + next(wide), lo.y + next(3.0));
                    PlaneBox { lo, hi }
                })
                .collect();
            if let Some(b) = boxes.get_mut(5) {
                *b = PlaneBox::EVERYWHERE;
            }
            let tree = BoxTree::new(&boxes);
            for _ in 0..50 {
                let place = PlaneBox::around(Point2::new(next(100.0), next(100.0)), next(9.0));
                let all: Vec<usize> = boxes
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.meets(&place))
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(tree.meeting(&place), all, "{count}");
            }
        }
    }

    /// Boxes that only touch meet, a point without a place is everywhere, and so is a curve with
    /// a weight that is not positive.
    #[test]
    fn a_box_without_bounds_meets_everything() {
        let unit = PlaneBox::around(Point2::new(0.5, 0.5), 0.5);
        assert!(unit.meets(&PlaneBox::around(Point2::new(1.5, 0.5), 0.5)));
        assert!(!unit.meets(&PlaneBox::around(Point2::new(1.75, 0.5), 0.5)));
        let nowhere = PlaneBox::around(Point2::new(f64::NAN, 0.0), 1.0);
        assert!(nowhere.meets(&unit));
        let malformed = PlaneBox::of_spans(&[vec![[0.0, 0.0, 1.0], [40.0, 0.0, -1.0]]]);
        assert!(malformed.meets(&PlaneBox::around(Point2::new(-90.0, 70.0), 1.0)));
        assert!(PlaneBox::of_spans(&[]).meets(&unit));
    }
}
