//! A box in the plane cut into equal parts, to see which parts of a flat shape something reached.

use cad_values::Vec2;

use crate::Aabb2;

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
        let (at, last) = (self.bounds.relative(p), self.each - 1);
        // A share below zero, or none at all, is the first part's.
        let step = |share: f64| ((share * self.each as f64) as usize).min(last);
        step(at.y) * self.each + step(at.x)
    }

    /// Whether `p` lies in part `part` and clear of the parts beside it, by a hundredth of a part. A
    /// shape that ends where two parts meet reaches only one of them.
    #[must_use]
    pub fn well_inside(&self, part: usize, p: Vec2) -> bool {
        let clear = self.bounds.size() * (0.01 / self.each as f64);
        [-1.0, 1.0]
            .into_iter()
            .flat_map(|x| [-1.0, 1.0].map(|y| Vec2::new(p.x + x * clear.x, p.y + y * clear.y)))
            .all(|p| self.part_at(p) == part)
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
