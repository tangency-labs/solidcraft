//! A body carried a way without changing its shape: slid along a straight line, or turned about a
//! fixed axis, so much for each unit of the way. Where it is after some of it, how fast its points
//! go, and a box that holds it all along; [`crate::travel_bound`] tells from these how near it can
//! come to another between two places.
//!
//! In a slide every point goes the same way at the same rate. In a turn a point `r` from the axis
//! goes round it on an arc, `r` times the angle long, so none goes faster than the one farthest
//! from the axis, which [`reach_from_axis`] bounds by a corner of a box around the body.

use cad_values::Vec3;

use crate::affine::{Matrix, concat, rotation, translation_of};
use crate::travel_bound::{
    box_over_slide, box_over_turn, moved_apart, reach_from_axis, slide_apart,
};
use crate::values::Aabb3;
use crate::vec_geom::Vec3Geom;

/// What a body is moved by for each unit of its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// By this much.
    Slide(Vec3),
    /// By `angle` radians, right-handed about the line through `on_axis` along `axis` (of any
    /// length but 0).
    Turn {
        /// A point on the axis.
        on_axis: Vec3,
        /// The direction of the axis.
        axis: Vec3,
        /// The angle in radians.
        angle: f64,
    },
}

impl Way {
    /// The way of a body that stays where it is.
    pub const STILL: Self = Self::Slide(Vec3::ZERO);

    /// The straight way `by`, a unit for each mm, and how long it is. `None` where that is nothing.
    #[must_use]
    pub fn slide(by: Vec3) -> Option<(Self, f64)> {
        Some((Self::Slide(by.normalized()?), by.len()))
    }

    /// The turn about the line through `on_axis` along `axis`, a unit for each degree. `None` where
    /// the axis has no direction.
    #[must_use]
    pub fn turn_by_degrees(on_axis: Vec3, axis: Vec3) -> Option<Self> {
        let (axis, angle) = (axis.normalized()?, 1.0_f64.to_radians());
        Some(Self::Turn {
            on_axis,
            axis,
            angle,
        })
    }

    /// The same way at another pace: one unit of it is `by` units of this one, back along it where
    /// `by` is below 0.
    #[must_use]
    pub fn scaled(&self, by: f64) -> Self {
        match *self {
            Self::Slide(along) => Self::Slide(along * by),
            Self::Turn {
                on_axis,
                axis,
                angle,
            } => Self::Turn {
                on_axis,
                axis,
                angle: angle * by,
            },
        }
    }

    /// The move a body has made after `travel` units. `None` where a number is not finite or the
    /// axis of a turn has no length.
    #[must_use]
    pub fn placement(&self, travel: f64) -> Option<Matrix> {
        let m = match *self {
            Self::Slide(along) => {
                let way = along * travel;
                translation_of([way.x, way.y, way.z])
            }
            Self::Turn {
                on_axis,
                axis,
                angle,
            } => rotation(
                [on_axis.x, on_axis.y, on_axis.z],
                [axis.x, axis.y, axis.z],
                angle * travel,
            )
            .ok()?,
        };
        m.iter().flatten().all(|v| v.is_finite()).then_some(m)
    }

    /// The farthest a point of a body goes for each unit, `held` being a box that holds the body
    /// at any one place of the way: the reach of the box from the axis of a turn is a bound at
    /// that place, and no point comes nearer to the axis or farther from it. `None` where that is
    /// not known: of a turn, without a box.
    #[must_use]
    pub fn rate(&self, held: Option<&Aabb3>) -> Option<f64> {
        let rate = match *self {
            Self::Slide(along) => along.len(),
            Self::Turn {
                on_axis,
                axis,
                angle,
            } => reach_from_axis(held?, on_axis, axis) * angle.abs(),
        };
        rate.is_finite().then_some(rate)
    }

    /// The farthest a point of one body goes past one of another for each unit when each goes its
    /// own way, in its own box ([`Way::rate`]). Two that go the same way keep their places to each
    /// other.
    #[must_use]
    pub fn rate_apart(
        a: &Self,
        in_a: Option<&Aabb3>,
        b: &Self,
        in_b: Option<&Aabb3>,
    ) -> Option<f64> {
        match (a, b) {
            (Self::Slide(a), Self::Slide(b)) => Some(slide_apart(*a, *b)).filter(|r| r.is_finite()),
            _ if a == b => Some(0.0),
            _ => Some(a.rate(in_a)? + b.rate(in_b)?),
        }
    }

    /// A box that holds the body in `b` all the way from `from` to `to` units.
    #[must_use]
    pub fn box_over(&self, b: &Aabb3, from: f64, to: f64) -> Aabb3 {
        match *self {
            Self::Slide(along) => box_over_slide(b, along, from, to),
            Self::Turn {
                on_axis,
                axis,
                angle,
            } => box_over_turn(b, on_axis, axis, angle * from, angle * to),
        }
    }

    /// How far a body in the box `b` is at most from where the way has it after `travel` units,
    /// `back` being the way back from its first place and `now` its place there. Infinite where
    /// the way leads nowhere.
    #[must_use]
    pub fn off(&self, b: &Aabb3, back: &Matrix, now: &Matrix, travel: f64) -> f64 {
        self.placement(travel).map_or(f64::INFINITY, |expected| {
            moved_apart(b, &concat(back, now), &expected)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::*;
    use crate::affine::{IDENTITY, apply_point};

    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// A quarter turn about z for each unit.
    const QUARTER: Way = Way::Turn {
        on_axis: Vec3::ZERO,
        axis: Z,
        angle: FRAC_PI_2,
    };

    fn bar() -> Aabb3 {
        // 30 x 8 x 2 about the z axis: its corners are 15 and 4 from it, √(225 + 16) = √241 off.
        Aabb3 {
            min: Vec3::new(-15.0, -4.0, 8.0),
            max: Vec3::new(15.0, 4.0, 10.0),
        }
    }

    fn at(m: &Matrix, p: [f64; 3]) -> Vec3 {
        let [x, y, z] = apply_point(m, p);
        Vec3::new(x, y, z)
    }

    /// Three units of (0, 0, -2) take a point 6 down; one of a quarter turn takes (15, 4, 8) to
    /// (-4, 15, 8), and one back to (4, -15, 8).
    #[test]
    fn a_body_is_where_its_way_has_it() {
        let down = Way::Slide(Vec3::new(0.0, 0.0, -2.0));
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-12;
        let m = down.placement(3.0).unwrap();
        assert!(near(at(&m, [15.0, 4.0, 8.0]), Vec3::new(15.0, 4.0, 2.0)));
        let m = QUARTER.placement(1.0).unwrap();
        assert!(near(at(&m, [15.0, 4.0, 8.0]), Vec3::new(-4.0, 15.0, 8.0)));
        let m = QUARTER.placement(-1.0).unwrap();
        assert!(near(at(&m, [15.0, 4.0, 8.0]), Vec3::new(4.0, -15.0, 8.0)));
        assert_eq!(Way::STILL.placement(7.0), Some(IDENTITY));
    }

    /// 3 and 4 along x and y are 5 mm, and a quarter turn about an axis of any length takes x to y.
    #[test]
    fn a_way_is_made_from_a_move_or_an_axis() {
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-12;
        let at = |way: Way, travel: f64, [x, y, z]: [f64; 3]| {
            let [x, y, z] = apply_point(&way.placement(travel).unwrap(), [x, y, z]);
            Vec3::new(x, y, z)
        };
        let (way, length) = Way::slide(Vec3::new(3.0, 4.0, 0.0)).unwrap();
        assert!((length - 5.0).abs() < 1e-12);
        assert!(near(
            at(way, length, [1.0, 0.0, 0.0]),
            Vec3::new(4.0, 4.0, 0.0)
        ));
        assert!(near(at(way, 1.0, [0.0; 3]), Vec3::new(0.6, 0.8, 0.0)));
        let on_axis = Vec3::new(1.0, 0.0, 0.0);
        let way = Way::turn_by_degrees(on_axis, Vec3::new(0.0, 0.0, 7.0)).unwrap();
        assert!(near(
            at(way, 90.0, [3.0, 0.0, 0.0]),
            Vec3::new(1.0, 2.0, 0.0)
        ));
        assert!(near(
            at(way, -90.0, [3.0, 0.0, 0.0]),
            Vec3::new(1.0, -2.0, 0.0)
        ));
        assert_eq!(Way::slide(Vec3::ZERO), None);
        assert_eq!(Way::turn_by_degrees(on_axis, Vec3::ZERO), None);
    }

    /// At three times the pace a third of the way leads to the same place, and backwards it leads
    /// back.
    #[test]
    fn a_way_at_another_pace_leads_to_the_same_places() {
        let turn = Way::turn_by_degrees(Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        for way in [Way::Slide(Vec3::new(1.0, -2.0, 3.0)), turn.unwrap()] {
            let there = way.placement(6.0).unwrap();
            assert!(near(&way.scaled(3.0).placement(2.0).unwrap(), &there));
            let back = concat(&there, &way.scaled(-0.5).placement(12.0).unwrap());
            assert!(near(&back, &translation_of([0.0; 3])));
        }
        fn near(a: &Matrix, b: &Matrix) -> bool {
            let entries = |m: &Matrix| m.iter().flatten().copied().collect::<Vec<f64>>();
            entries(a)
                .iter()
                .zip(entries(b))
                .all(|(a, b)| (a - b).abs() < 1e-12)
        }
    }

    #[test]
    fn a_way_that_leads_nowhere_has_no_place() {
        let about = |axis, angle| Way::Turn {
            on_axis: Vec3::ZERO,
            axis,
            angle,
        };
        for way in [
            about(Vec3::ZERO, 1.0),
            about(Z, f64::NAN),
            Way::Slide(Vec3::new(f64::INFINITY, 0.0, 0.0)),
        ] {
            assert_eq!(way.placement(1.0), None, "{way:?}");
            assert_eq!(way.off(&bar(), &IDENTITY, &IDENTITY, 1.0), f64::INFINITY);
        }
        assert_eq!(about(Z, f64::NAN).rate(Some(&bar())), None);
        assert_eq!(QUARTER.rate(None), None);
    }

    /// The bar's corners, √241 from the axis, go √241·π/2 for each quarter turn, whichever way it
    /// goes, and as fast once it is turned: its box is then 8 x 30. A slide takes every point as
    /// far, 3-4-5.
    #[test]
    fn the_farthest_corner_goes_fastest() {
        let expected = 241.0_f64.sqrt() * FRAC_PI_2;
        let turned = QUARTER.box_over(&bar(), 1.0, 1.0);
        for held in [bar(), turned] {
            let rate = QUARTER.rate(Some(&held)).unwrap();
            assert!((rate - expected).abs() < 1e-9, "{rate}");
        }
        let slide = Way::Slide(Vec3::new(0.0, 3.0, -4.0));
        assert_eq!(slide.rate(None), Some(5.0));
    }

    /// No corner of the bar goes farther between two of 1000 places than the rate says, nor
    /// leaves the box over the way.
    #[test]
    fn no_point_outruns_the_rate_or_leaves_the_box() {
        let way = Way::Turn {
            on_axis: Vec3::new(3.0, -2.0, 0.0),
            axis: Vec3::new(1.0, 2.0, 2.0),
            angle: -PI / 3.0,
        };
        let (from, to) = (-1.0, 2.5);
        let rate = way.rate(Some(&bar())).unwrap();
        let over = way.box_over(&bar(), from, to);
        let _ = bar().image_bounds(|p| {
            let place = |k: u32| {
                let travel = from + (to - from) * f64::from(k) / 1000.0;
                at(&way.placement(travel).unwrap(), [p.x, p.y, p.z])
            };
            for k in 0..=1000 {
                let q = place(k);
                assert!(
                    over.inflated(1e-9).contains(q),
                    "{q:?} at {k} is outside {over:?}"
                );
                let step = place(k + 1).distance(q);
                assert!(step <= rate * (to - from) / 1000.0 + 1e-12, "{step}");
            }
            p
        });
    }

    /// The bar, turning, against a body that stands still: as fast as its farthest corner. Two
    /// turning together keep their places, also where neither has a box, and two ways at right
    /// angles, 3 and 4 for each unit, part by 5.
    #[test]
    fn two_ways_part_by_no_more_than_both_go() {
        let alone = QUARTER.rate(Some(&bar())).unwrap();
        let still = Way::STILL;
        let apart = Way::rate_apart(&QUARTER, Some(&bar()), &still, None);
        assert_eq!(apart, Some(alone));
        assert_eq!(Way::rate_apart(&still, None, &QUARTER, None), None);
        assert_eq!(Way::rate_apart(&QUARTER, None, &QUARTER, None), Some(0.0));
        let slide = |x, y| Way::Slide(Vec3::new(x, y, 0.0));
        let parted = Way::rate_apart(&slide(3.0, 0.0), None, &slide(0.0, 4.0), None);
        assert_eq!(parted, Some(5.0));
    }

    /// A bar placed 5 along x, then turned a quarter about z: it is where the way has it after one
    /// unit. After none the way still has it at its start, and its corner (15, 4) is √241·√2 off.
    #[test]
    fn a_body_is_held_against_its_way() {
        let first = translation_of([5.0, 0.0, 0.0]);
        let back = translation_of([-5.0, 0.0, 0.0]);
        let now = concat(&first, &QUARTER.placement(1.0).unwrap());
        assert!(QUARTER.off(&bar(), &back, &now, 1.0) < 1e-12);
        let off = QUARTER.off(&bar(), &back, &now, 0.0);
        assert!((off - 482.0_f64.sqrt()).abs() < 1e-9, "{off}");
    }
}
