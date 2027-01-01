//! A straight line that runs on round an arc falling away from it, tangent where the two meet: a flat
//! face and the rounding along its edge, seen end on. Measured from the line's start, the origin:
//! where a straight reach from there ends on it, the outline back from that end, and whether a line on
//! from it clears the rounding.

use cad_values::{Seg2, Vec2};

use crate::det::DetMath;
use crate::prelude::*;

/// The line from the origin along the unit `way`, `out` the unit way out of what it bounds, and the
/// arc it runs on in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedLine {
    /// The unit way the line runs from the origin.
    pub way: Vec2,
    /// The unit way out of what it bounds.
    pub out: Vec2,
    /// How long the line is before the arc starts (infinite without one).
    pub flat: f64,
    /// The arc's radius.
    pub radius: f64,
    /// How far round the arc goes (radians).
    pub turn: f64,
}

/// Where a reach ends on a [`RoundedLine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reached {
    /// The point it ends on.
    pub at: Vec2,
    /// The way out there.
    pub out: Vec2,
    /// How far round the arc it is (radians), 0 on the line.
    pub turned: f64,
}

impl RoundedLine {
    /// A line with no arc.
    #[must_use]
    pub fn straight(way: Vec2, out: Vec2) -> Self {
        Self {
            way,
            out,
            flat: f64::INFINITY,
            radius: 0.0,
            turn: 0.0,
        }
    }

    /// The place `reach` from the origin in a straight line. `None` past the arc's end.
    #[must_use]
    pub fn end(&self, reach: f64) -> Option<Reached> {
        if reach <= self.flat {
            return Some(Reached {
                at: self.way * reach,
                out: self.out,
                turned: 0.0,
            });
        }
        // |flat + r sin t, r (1 - cos t)| = reach: flat sin t - r cos t = (reach² - flat²) / 2r - r
        let (flat, r) = (self.flat, self.radius);
        let sine = ((reach * reach - flat * flat) / (2.0 * r) - r) / flat.det_hypot(r);
        if sine.is_nan() || sine.abs() > 1.0 {
            return None;
        }
        let turned = r.det_atan2(flat) + sine.det_asin();
        let (s, c) = turned.det_sin_cos();
        (turned <= self.turn + 1e-9).then(|| Reached {
            at: self.way * (flat + r * s) - self.out * (r * (1.0 - c)),
            out: self.way * s + self.out * c,
            turned,
        })
    }

    /// The outline from `end` back to the origin.
    #[must_use]
    pub fn back(&self, end: &Reached) -> Vec<Seg2> {
        let origin = Vec2::new(0.0, 0.0);
        if end.turned <= 0.0 {
            return vec![Seg2::Line {
                a: end.at,
                b: origin,
            }];
        }
        let foot = self.way * self.flat;
        vec![
            Seg2::Arc {
                center: foot - self.out * self.radius,
                radius: self.radius,
                start: end.out.y.det_atan2(end.out.x),
                sweep: end.out.cross(self.out).det_atan2(end.out.dot(self.out)),
            },
            Seg2::Line { a: foot, b: origin },
        ]
    }
}

impl Reached {
    /// Whether the arc from here to `other` that dips `dip` under their chord starts out clear of what
    /// the line bounds. On the line itself it does.
    #[must_use]
    pub fn clears(&self, other: Vec2, dip: f64) -> bool {
        let chord = other - self.at;
        let long = chord.len();
        // (an arc leaves its chord at twice the angle its middle is seen under)
        let lean = 2.0 * (2.0 * dip).det_atan2(long);
        self.turned <= 0.0 || self.out.dot(chord) > long * lean.det_sin()
    }
}

/// An arc that leaves its tangent by no more than this (mm) is as good as on it.
const HUGS: f64 = 1e-6;

/// A round side that runs on straight, tangent where the two meet: the outside of a sheet's bend and the
/// flat wall over it, seen end on. Angles are about the arc's centre, from x towards y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundSide {
    /// The arc's centre.
    pub centre: Vec2,
    /// The arc's radius.
    pub radius: f64,
    /// The angle the arc ends at and the line starts.
    pub ends: f64,
    /// Which way round the arc runs to that end: 1 from x towards y, -1 the other way.
    pub way: f64,
}

impl RoundSide {
    /// The side whose arc runs on from the angle `start` the way `way` to the line that starts at `at`,
    /// `normal` its unit way out. `None` where the two are not tangent there, or that end is not more than
    /// `least` along the arc, or more than half a turn.
    #[must_use]
    pub fn new(
        (centre, radius): (Vec2, f64),
        (at, normal): (Vec2, Vec2),
        [start, way]: [f64; 2],
        least: f64,
    ) -> Option<Self> {
        let out = (at - centre).normalized()?;
        let side = Self {
            centre,
            radius,
            ends: out.angle(),
            way,
        };
        let turned = side.turned(start);
        let tangent = (at.dist(centre) - radius).abs() <= least && out.dot(normal) > 1.0 - 1e-6;
        (tangent && turned * radius > least && turned <= std::f64::consts::PI).then_some(side)
    }

    /// How far round the arc goes from the angle `start` to its end (radians).
    #[must_use]
    pub fn turned(&self, start: f64) -> f64 {
        ((self.ends - start) * self.way).rem_euclid(std::f64::consts::TAU)
    }

    /// The unit way out of the line.
    #[must_use]
    pub fn out(&self) -> Vec2 {
        Vec2::from_angle(self.ends)
    }

    /// The place `reach` along the line from the arc's end.
    #[must_use]
    pub fn at(&self, reach: f64) -> Vec2 {
        self.centre + self.out() * self.radius + self.out().perp() * (self.way * reach)
    }

    /// How far along the line it is `high` (y) up. `None` where that is still on the arc, or no farther than
    /// where the arc carried on hugs the line, and for a line that does not rise.
    #[must_use]
    pub fn reach_up(&self, high: f64) -> Option<f64> {
        let rise = self.out().perp().y * self.way;
        if rise <= 1e-6 {
            return None;
        }
        self.past((high - self.at(0.0).y) / rise)
    }

    /// How far along the line a length `long` from the angle `start` along the side ends. `None` as
    /// [`Self::reach_up`]'s.
    #[must_use]
    pub fn reach_along(&self, start: f64, long: f64) -> Option<f64> {
        self.past(long - self.radius * self.turned(start))
    }

    fn past(&self, reach: f64) -> Option<f64> {
        (reach > 0.0 && reach * reach > 2.0 * self.radius * HUGS).then_some(reach)
    }

    /// The outline from `reach` along the line back to the arc and round it to the angle `start`.
    #[must_use]
    pub fn back(&self, reach: f64, start: f64) -> Vec<Seg2> {
        vec![
            Seg2::Line {
                a: self.at(reach),
                b: self.at(0.0),
            },
            Seg2::Arc {
                center: self.centre,
                radius: self.radius,
                start: self.ends,
                sweep: -self.way * self.turned(start),
            },
        ]
    }

    /// Whether `p` lies more than `by` behind the line, past the arc's end.
    #[must_use]
    pub fn behind(&self, p: Vec2, by: f64) -> bool {
        let off = p - self.at(0.0);
        off.dot(self.out().perp()) * self.way > 0.0 && off.dot(self.out()) < -by
    }
}

/// Where `reaches` end on two lines from one origin, the arc between the ends, `dip` under their
/// chord, clear of both. `None` where a reach is past its line or that arc runs into one.
#[must_use]
pub fn both_ends(lines: &[RoundedLine; 2], reaches: [f64; 2], dip: f64) -> Option<[Reached; 2]> {
    let ends = [lines[0].end(reaches[0])?, lines[1].end(reaches[1])?];
    (ends[0].clears(ends[1].at, dip) && ends[1].clears(ends[0].at, dip)).then_some(ends)
}

/// The unit way from the origin halfway between those to `ends`. `None` where they look opposite ways.
#[must_use]
pub fn halfway(ends: &[Reached; 2]) -> Option<Vec2> {
    (ends[0].at.normalized()? + ends[1].at.normalized()?).normalized()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounded(flat: f64, radius: f64) -> [RoundedLine; 2] {
        let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        let floor = RoundedLine {
            way: x,
            out: y,
            flat,
            radius,
            turn: std::f64::consts::FRAC_PI_2,
        };
        [floor, RoundedLine::straight(y, x)]
    }

    /// 2 of flat, then a rounding of 8: the reach √50 ends 37.538 degrees round it, at (2 + 8 sin,
    /// 8 (cos - 1)) = (6.8743, -1.6564), and the outline runs back over the arc to the flat's end.
    #[test]
    fn a_reach_past_the_flat_ends_on_the_rounding() {
        let [floor, _] = rounded(2.0, 8.0);
        let end = floor.end(50.0_f64.sqrt()).expect("on the arc");
        assert!((end.turned.to_degrees() - 37.538).abs() < 1e-3);
        assert!(end.at.dist(Vec2::new(6.8743, -1.6564)) < 1e-4);
        assert!((end.at.len() - 50.0_f64.sqrt()).abs() < 1e-12);
        let back = floor.back(&end);
        assert_eq!(back.len(), 2);
        assert!(back[0].start().dist(end.at) < 1e-12);
        assert!(back[0].end().dist(Vec2::new(2.0, 0.0)) < 1e-12);
        assert_eq!(floor.end(2.0).map(|e| e.at), Some(Vec2::new(2.0, 0.0)));
        // (the arc ends at (10, -8), 12.8 off)
        assert!(floor.end(12.9).is_none());
    }

    /// A bend of 4 on the floor (its centre 4 up) under an upright wall, on either side: 7.0711 up is 3.0711
    /// along the wall, straight over the bend's end at (4, 4), and the outline runs back down the wall and a
    /// quarter turn round to the floor. A length of 7 from there is a quarter turn (6.2832) and 0.7168 of wall.
    /// The circle carried on would be at x 2.563 there, 1.437 behind the wall.
    #[test]
    fn a_reach_past_a_bend_goes_up_the_wall() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let centre = Vec2::new(0.0, 4.0);
        for (way, ends) in [(1.0, 0.0), (-1.0, PI)] {
            let (at, out) = (Vec2::new(4.0 * way, 4.0), Vec2::new(way, 0.0));
            let new = |out: Vec2| RoundSide::new((centre, 4.0), (at, out), [-FRAC_PI_2, way], 0.05);
            let side = new(out).expect("tangent");
            assert!((side.ends.abs() - ends).abs() < 1e-12);
            assert!((side.turned(-FRAC_PI_2) - FRAC_PI_2).abs() < 1e-12);
            let reach = side.reach_up(50.0_f64.sqrt()).expect("on the wall");
            assert!((reach - 3.071_067_8).abs() < 1e-7);
            assert!(side.at(reach).dist(Vec2::new(4.0 * way, 50.0_f64.sqrt())) < 1e-12);
            let back = side.back(reach, -FRAC_PI_2);
            assert!(back[0].end().dist(at) < 1e-12 && back[1].start().dist(at) < 1e-12);
            assert!(back[1].end().dist(Vec2::new(0.0, 0.0)) < 1e-12);
            let along = side.reach_along(-FRAC_PI_2, 7.0).expect("on the wall");
            assert!((along - 0.716_814_7).abs() < 1e-7);
            // (on the bend; so little past it that the bend's circle is on the wall still; not tangent)
            assert_eq!(side.reach_up(3.9), None);
            assert_eq!(side.reach_up(4.002), None);
            assert_eq!(new(Vec2::new(0.0, 1.0)), None);
            assert!(side.behind(Vec2::new(2.563 * way, 7.0711), 1e-6));
            assert!(!side.behind(Vec2::new(4.1 * way, 7.0711), 1e-6));
            assert!(!side.behind(Vec2::new(2.0 * way, 1.0), 1e-6));
        }
    }

    /// 3 of flat, then a rounding of 3: equal reaches clear it up to 5.4408, where the line between
    /// their ends is tangent to it; an arc that dips under that line stops clearing it sooner.
    #[test]
    fn a_line_from_end_to_end_clears_the_rounding_up_to_its_tangent() {
        let lines = rounded(3.0, 3.0);
        assert!(both_ends(&lines, [5.43; 2], 0.0).is_some());
        assert!(both_ends(&lines, [5.45; 2], 0.0).is_none());
        assert!(both_ends(&lines, [5.43; 2], 0.5).is_none());
        // (on the flat nothing is in the way)
        assert!(both_ends(&lines, [2.9; 2], 0.5).is_some());
    }
}
