//! A box in the plane cut into equal parts, to see which parts of a flat shape something reached.

use cad_values::Vec2;

use crate::Aabb2;

/// How clear of the parts beside it a place well inside a part is, as a share of a part.
const CLEAR: f64 = 0.01;

/// A box cut into `each` equal parts across and `each` up, numbered from its least corner along x
/// first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxParts {
    bounds: Aabb2,
    each: usize,
}

impl BoxParts {
    /// `bounds` cut into `each` parts each way; `None` for no parts or a box of no size.
    #[must_use]
    pub fn new(bounds: Aabb2, each: usize) -> Option<BoxParts> {
        let size = bounds.size();
        (each > 0 && size.is_finite() && size.x > 0.0 && size.y > 0.0)
            .then_some(BoxParts { bounds, each })
    }

    /// How many parts there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.each * self.each
    }

    /// The part `p` lies in; for a point outside the box, the part nearest along each axis.
    #[must_use]
    pub fn part_at(&self, p: Vec2) -> usize {
        self.part(self.steps(p))
    }

    /// `p` in parts from the box's least corner, as large as its sides are: a box can be smaller
    /// than any length taken for none.
    fn steps(&self, p: Vec2) -> Vec2 {
        let (from, size) = (p - self.bounds.min, self.bounds.size());
        Vec2::new(from.x / size.x, from.y / size.y) * self.each as f64
    }

    /// The part `steps` lie in ([`BoxParts::steps`]).
    fn part(&self, steps: Vec2) -> usize {
        // Steps below zero, or no number, are the first part's.
        let step = |steps: f64| (steps as usize).min(self.each - 1);
        step(steps.y) * self.each + step(steps.x)
    }

    /// Whether `p` lies in part `part` and clear of the parts beside it, by a hundredth of a part. A
    /// shape that ends where two parts meet reaches only one of them.
    #[must_use]
    pub fn well_inside(&self, part: usize, p: Vec2) -> bool {
        let at = self.steps(p);
        [-CLEAR, CLEAR]
            .into_iter()
            .flat_map(|x| [-CLEAR, CLEAR].map(|y| Vec2::new(at.x + x, at.y + y)))
            .all(|at| self.part(at) == part)
    }

    /// The box of the places well inside part `part` ([`BoxParts::well_inside`]): the part itself,
    /// less a hundredth of it along each side it shares with another.
    #[must_use]
    pub fn inside(&self, part: usize) -> Aabb2 {
        let (size, each) = (self.bounds.size(), self.each as f64);
        let step = |i: usize| {
            let low = if i == 0 { 0.0 } else { i as f64 + CLEAR };
            let high = if i + 1 == self.each {
                each
            } else {
                (i + 1) as f64 - CLEAR
            };
            [low / each, high / each]
        };
        let ([left, right], [low, high]) = (step(part % self.each), step(part / self.each));
        let at = |x: f64, y: f64| {
            let min = self.bounds.min;
            Vec2::new(min.x + size.x * x, min.y + size.y * y)
        };
        Aabb2 {
            min: at(left, low),
            max: at(right, high),
        }
    }

    /// `each` by `each` points spread evenly inside part `part`, none on its sides.
    pub fn points_in(&self, part: usize, each: usize) -> impl Iterator<Item = Vec2> + use<> {
        let (size, whole) = (self.bounds.size(), (self.each * each) as f64);
        let (min, first) = (
            self.bounds.min,
            [part % self.each * each, part / self.each * each],
        );
        let at = move |i: usize| (i as f64 + 0.5) / whole;
        (0..each * each).map(move |i| {
            Vec2::new(
                min.x + size.x * at(first[0] + i % each),
                min.y + size.y * at(first[1] + i / each),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 60 by 30 box from (10, 20), cut into 3 by 3: parts of 20 by 10.
    fn parts() -> BoxParts {
        let bounds = Aabb2 {
            min: Vec2::new(10.0, 20.0),
            max: Vec2::new(70.0, 50.0),
        };
        BoxParts::new(bounds, 3).unwrap()
    }

    #[test]
    fn a_point_is_in_the_part_around_it_and_one_outside_in_the_nearest() {
        let parts = parts();
        assert_eq!(parts.count(), 9);
        for (at, part) in [
            ([11.0, 21.0], 0),
            ([40.0, 35.0], 4),
            ([69.0, 21.0], 2),
            ([11.0, 49.0], 6),
            ([70.0, 50.0], 8),
            ([0.0, 100.0], 6),
            ([1e300, -1e300], 2),
        ] {
            assert_eq!(parts.part_at(Vec2::new(at[0], at[1])), part, "{at:?}");
        }
    }

    #[test]
    fn a_parts_points_are_spread_inside_it() {
        // Part 5 is x 50 to 70 and y 30 to 40: its 2 by 2 points are a quarter in from its sides.
        let points: Vec<[f64; 2]> = parts().points_in(5, 2).map(|p| [p.x, p.y]).collect();
        let expected = [[55.0, 32.5], [65.0, 32.5], [55.0, 37.5], [65.0, 37.5]];
        assert_eq!(points.len(), 4);
        for (got, want) in points.iter().zip(expected) {
            assert!(
                (got[0] - want[0]).abs() + (got[1] - want[1]).abs() < 1e-12,
                "{points:?}"
            );
        }
        for part in 0..9 {
            assert!(
                parts()
                    .points_in(part, 5)
                    .all(|p| parts().part_at(p) == part)
            );
        }
    }

    #[test]
    fn a_place_where_two_parts_meet_is_well_inside_neither() {
        // Part 0 is x 10 to 30 and y 20 to 30. The box's own sides are no other part's.
        for (at, well) in [
            ([10.0, 20.0], true),
            ([29.0, 29.0], true),
            ([29.9, 25.0], false),
            ([20.0, 30.0], false),
            ([30.1, 25.0], false),
            ([31.0, 25.0], false),
        ] {
            assert_eq!(
                parts().well_inside(0, Vec2::new(at[0], at[1])),
                well,
                "{at:?}"
            );
        }
        assert!(!parts().well_inside(1, Vec2::new(30.0, 25.0)));
        assert!(parts().well_inside(1, Vec2::new(31.0, 25.0)));
    }

    /// A tolerance zone's face can be of any size: a third of it is a third of it.
    #[test]
    fn a_box_is_cut_the_same_however_small_it_is() {
        for side in [1e-12, 1e-9, 1.0, 1e6] {
            let bounds = Aabb2 {
                min: Vec2::new(0.0, 0.0),
                max: Vec2::new(side, 2.0 * side),
            };
            let parts = BoxParts::new(bounds, 3).unwrap();
            for part in 0..9 {
                let middle = parts.points_in(part, 1).next().unwrap();
                assert_eq!(parts.part_at(middle), part, "{side}: {middle:?}");
                assert!(parts.well_inside(part, middle), "{side}: {middle:?}");
            }
            assert_eq!(parts.part_at(bounds.max), 8, "{side}");
        }
    }

    #[test]
    fn the_box_of_the_places_well_inside_a_part_leaves_out_the_ones_beside_it() {
        // Part 4 is x 30 to 50 and y 30 to 40, part 2 x 50 to 70 and y 20 to 30: the box's own
        // sides are no other part's.
        for (part, min, max) in [
            (4, [30.2, 30.1], [49.8, 39.9]),
            (2, [50.2, 20.0], [70.0, 29.9]),
        ] {
            let inside = parts().inside(part);
            for (got, want) in [(inside.min, min), (inside.max, max)] {
                let off = (got.x - want[0]).abs() + (got.y - want[1]).abs();
                assert!(off < 1e-12, "{part}: {inside:?}");
            }
            let between = |s: f64| inside.min + inside.size() * s;
            assert!(
                [0.001, 0.5, 0.999]
                    .iter()
                    .all(|&s| parts().well_inside(part, between(s)))
            );
        }
    }

    #[test]
    fn a_box_of_no_size_has_no_parts() {
        let line = Aabb2 {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(5.0, 0.0),
        };
        for (bounds, each) in [(line, 3), (Aabb2::EMPTY, 3), (parts().bounds, 0)] {
            assert_eq!(BoxParts::new(bounds, each), None);
        }
    }
}
