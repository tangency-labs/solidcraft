//! Where two round things come nearest to each other and where they lie farthest apart: a whole
//! circle or a whole cylinder's wall ([`Round`]) against another about a parallel axis, against a
//! point, a straight line or a plane.
//!
//! Each answer is a pair of points ([`Reach`]), one on either thing, and the distance is the
//! distance between them, so a measured length, its two ends and its components along the axes
//! are all of one geometry.

use std::f64::consts::TAU;

use cad_values::Vec3;

use crate::det;
use crate::vec_geom::{EPS, Vec3Geom};

/// How far (mm) an axis that is not quite parallel to another, or a line or a plane not quite
/// along or square to it, may lead over the whole size of the two things and be rounding. Beyond
/// it an answer here is still a pair of points of the two, but another pair can lie nearer or
/// farther ([`Reach::certain`]).
const LEVEL: f64 = 1e-7;

/// How far (radians) past an arc's end counts as its end.
const TURN_SLACK: f64 = 1e-9;

/// Whether `p`, a point of the circle about `center` with the unit axis `axis`, lies on the arc of
/// it that begins in the unit direction `start` and turns through `angle` about the axis, its ends
/// included.
#[must_use]
pub fn on_arc(center: Vec3, axis: Vec3, start: Vec3, angle: f64, p: Vec3) -> bool {
    let out = p - center;
    let turn = det::atan2(out.dot(axis.cross(start)), out.dot(start));
    let turn = if turn < 0.0 { turn + TAU } else { turn };
    turn <= angle + TURN_SLACK || turn >= TAU - TURN_SLACK
}

/// A whole circle, or a whole cylinder's wall: radius `radius` about the axis through `center`
/// along the unit direction `axis`, from `lo` to `hi` along it (both 0 for a circle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The centre, a point of the axis.
    pub center: Vec3,
    /// The unit direction of the axis.
    pub axis: Vec3,
    /// The radius.
    pub radius: f64,
    /// Where it starts along the axis, from `center`.
    pub lo: f64,
    /// Where it ends along the axis, from `center`.
    pub hi: f64,
}

/// Where else a pair of points lies as far apart ([`Reach::beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Again {
    /// In every direction about the axis through `about` along the unit direction `axis`.
    Turned {
        /// A point of the axis.
        about: Vec3,
        /// Its unit direction.
        axis: Vec3,
    },
    /// Mirrored in the plane through `through` square to the unit direction `normal`.
    Mirrored {
        /// A point of the plane.
        through: Vec3,
        /// Its unit normal.
        normal: Vec3,
    },
}

/// Two points, one on each of two things, that lie nearest or farthest from each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The point on the first thing.
    pub from: Vec3,
    /// The point on the second.
    pub to: Vec3,
    /// The unit direction both may be moved along together with the distance unchanged, and how
    /// far back (not positive) and on (not negative): a cylinder's line nearest a plane along its
    /// axis, or the levels two cylinders both reach.
    pub run: Option<(Vec3, [f64; 2])>,
    /// Where else the two lie as near or as far.
    pub again: Option<Again>,
    /// Whether no other pair of points lies nearer (or farther). Not so where axes are only nearly
    /// parallel: a small tilt decides which of many places about one axis is the nearest.
    pub certain: bool,
}

impl Reach {
    fn new(from: Vec3, to: Vec3) -> Reach {
        Reach {
            from,
            to,
            run: None,
            again: None,
            certain: true,
        }
    }

    /// This, with one point for both where they are no more than rounding apart: two things that
    /// touch or cross meet in one point.
    fn met(self) -> Reach {
        let rounding = 8.0 * f64::EPSILON * (1.0 + self.from.len() + self.to.len());
        if self.distance() <= rounding {
            Reach {
                to: self.from,
                ..self
            }
        } else {
            self
        }
    }

    /// The distance between the two points.
    #[must_use]
    pub fn distance(&self) -> f64 {
        self.from.dist(self.to)
    }

    /// The same distance measured from the second thing to the first.
    #[must_use]
    pub fn swapped(self) -> Reach {
        Reach {
            from: self.to,
            to: self.from,
            ..self
        }
    }

    /// The two points moved along [`Reach::run`] to be level with `p`, as far as it goes.
    #[must_use]
    pub fn level_with(self, p: Vec3) -> Reach {
        let Some((way, [back, on])) = self.run else {
            return self;
        };
        let by = (p - self.from).dot(way).max(back).min(on);
        Reach {
            from: self.from + way * by,
            to: self.to + way * by,
            run: Some((way, [back - by, on - by])),
            ..self
        }
    }

    /// Of the places where the two lie as near or as far ([`Reach::again`], [`Reach::run`]), the one
    /// whose first point is beside `p`.
    #[must_use]
    pub fn beside(self, p: Vec3) -> Reach {
        let moved = match self.again {
            None => self,
            Some(Again::Turned { about, axis }) => {
                let out = |v: Vec3| (v - about) - axis * (v - about).dot(axis);
                let (Some(old), Some(new)) = (out(self.from).normalized(), out(p).normalized())
                else {
                    return self.level_with(p);
                };
                // Both points lie on one line through the axis, so each keeps its place along it.
                let turn = |v: Vec3| v - out(v) + new * out(v).dot(old);
                Reach {
                    from: turn(self.from),
                    to: turn(self.to),
                    ..self
                }
            }
            Some(Again::Mirrored { through, normal }) => {
                let side = |v: Vec3| (v - through).dot(normal);
                if side(self.from) * side(p) >= 0.0 {
                    self
                } else {
                    let mirror = |v: Vec3| v - normal * (2.0 * side(v));
                    Reach {
                        from: mirror(self.from),
                        to: mirror(self.to),
                        ..self
                    }
                }
            }
        };
        moved.level_with(p)
    }
}

impl Round {
    /// The same round thing with its axis the other way.
    fn turned(self) -> Round {
        Round {
            axis: self.axis * -1.0,
            lo: -self.hi,
            hi: -self.lo,
            ..self
        }
    }

    /// The point `level` along the axis from the centre that `way` points to from the axis
    /// (any direction square to the axis where `way` runs along it).
    fn point(&self, way: Vec3, level: f64) -> Vec3 {
        let out = (way - self.axis * way.dot(self.axis))
            .normalized()
            .unwrap_or_else(|| self.axis.any_perp());
        self.center + self.axis * level + out * self.radius
    }

    /// The sine of the angle between the direction of `v` and the plane square to the axis (0 where
    /// `v` has no length).
    fn tilt(&self, v: Vec3) -> f64 {
        v.normalized().map_or(0.0, |way| way.dot(self.axis).abs())
    }

    /// How far a point of this lies from the centre at most, along the axis and out from it.
    fn size(&self) -> f64 {
        self.radius + self.lo.abs().max(self.hi.abs())
    }

    /// The nearest and the farthest points of a circle from the point `p`. From a point on its
    /// axis every point of the circle is as far: one of them is given.
    #[must_use]
    pub fn to_point(&self, p: Vec3) -> [Reach; 2] {
        let way = p - self.center;
        let on_axis = (way - self.axis * way.dot(self.axis))
            .normalized()
            .is_none();
        let again = on_axis.then_some(Again::Turned {
            about: self.center,
            axis: self.axis,
        });
        [way, way * -1.0].map(|way| {
            Reach {
                again,
                ..Reach::new(self.point(way, 0.0), p)
            }
            .met()
        })
    }

    /// The point of this round thing nearest `to`, a point outside it, where `on_axis` is the point
    /// of its axis level with `to`: the nearest point of a line square to the axis, say, and the
    /// axis's nearest to it. Past an end of a cylinder it is a point of that end's circle.
    #[must_use]
    pub fn towards(&self, on_axis: Vec3, to: Vec3) -> Reach {
        let level = (on_axis - self.center)
            .dot(self.axis)
            .max(self.lo)
            .min(self.hi);
        Reach::new(self.point(to - on_axis, level), to)
    }

    /// The nearest and the farthest points of a circle from the straight line from `start` to `end`,
    /// which runs along the circle's plane or beside it. A line that crosses the circle, or passes
    /// straight above it, is nearest there: of two such places the one further along the line is
    /// taken, going the way its first component other than 0 grows.
    #[must_use]
    pub fn to_segment(&self, start: Vec3, end: Vec3) -> [Reach; 2] {
        let off = |p: Vec3| {
            let from = p - self.center;
            from - self.axis * from.dot(self.axis)
        };
        let far_end = if off(start).len() >= off(end).len() {
            start
        } else {
            end
        };
        let rise = (end - start).dot(self.axis).abs() + self.radius * self.tilt(end - start);
        let certain = rise <= LEVEL;
        let far = Reach {
            certain,
            ..Reach::new(self.point(off(far_end) * -1.0, 0.0), far_end)
        };
        let Some(way) = (end - start).normalized().map(one_way) else {
            return [Reach::new(self.point(off(start), 0.0), start), far];
        };
        let (mut levels, middle) = (
            [start.dot(way), end.dot(way)],
            start - way * start.dot(way) + way * self.center.dot(way),
        );
        levels.sort_by(f64::total_cmp);
        let [lo, hi] = levels.map(|level| level - self.center.dot(way));
        // The line is `beside` the centre at its nearest, and inside the circle for `half` on
        // either side of that.
        let beside = off(middle).len();
        let half = det::sqrt(((self.radius - beside) * (self.radius + beside)).max(0.0));
        let crossing = [half, -half]
            .into_iter()
            .find(|t| beside < self.radius && *t >= lo && *t <= hi);
        let near = match crossing {
            Some(t) => middle + way * t,
            // Outside the circle all along, or within it all along.
            None if beside >= self.radius || lo > half || hi < -half => {
                middle + way * 0.0_f64.max(lo).min(hi)
            }
            None => far_end,
        };
        // The other crossing lies straight across the point of the line beside the centre.
        let other = crossing.filter(|t| *t > 0.0 && -*t >= lo && -*t <= hi);
        let near = Reach {
            certain,
            again: other.map(|_| Again::Mirrored {
                through: middle,
                normal: way,
            }),
            ..Reach::new(self.point(off(near), 0.0), near)
        };
        [near.met(), far]
    }

    /// The nearest and the farthest points of this round thing from the plane through `on_plane`
    /// square to the unit direction `normal`, which its axis runs along, and the points of the
    /// plane straight across from them. The nearest is of a plane that doesn't cut it.
    #[must_use]
    pub fn to_plane(&self, on_plane: Vec3, normal: Vec3) -> [Reach; 2] {
        let height = (self.center - on_plane).dot(normal);
        let down = if height >= 0.0 { normal * -1.0 } else { normal };
        let certain = self.axis.dot(normal).abs() * self.lo.abs().max(self.hi.abs()) <= LEVEL;
        [down, down * -1.0].map(|way| {
            let from = self.point(way, 0.0);
            let to = from - normal * (from - on_plane).dot(normal);
            Reach {
                run: certain.then_some((self.axis, [self.lo, self.hi])),
                certain,
                ..Reach::new(from, to)
            }
        })
    }
}

/// Whether the first component of `v` that isn't 0 is positive: of a vector and its reverse, one.
fn leads(v: Vec3) -> bool {
    [v.x, v.y, v.z].into_iter().find(|c| *c != 0.0) > Some(0.0)
}

/// `v` or its reverse: the one whose first component that isn't 0 is positive.
fn one_way(v: Vec3) -> Vec3 {
    let first = [v.x, v.y, v.z].into_iter().find(|c| c.abs() > EPS);
    if first.is_some_and(|c| c < 0.0) {
        v * -1.0
    } else {
        v
    }
}

/// Where two round things about parallel axes come nearest and where they lie farthest apart.
///
/// Across the axes the two are circles with their centres `d` apart. The farthest points lie on
/// the line through the centres, on the far sides. The nearest lie on it too, on the facing sides
/// of circles side by side (`d - ra - rb`) or on the same side of one circle within the other
/// (`|ra - rb| - d`); circles that cross are nearest at a crossing. Along the axes the nearest
/// points are level where the two reach the same level, and the farthest at the ends farthest
/// apart.
///
/// Circles about one axis have no line through their centres and are as near all the way round:
/// one direction is taken for both points. Of the two crossings one is taken. Either choice is the
/// same whichever thing comes first, so exchanging two different things exchanges the points.
#[must_use]
pub fn between_rounds(a: Round, b: Round) -> [Reach; 2] {
    let a = if one_way(a.axis) == a.axis {
        a
    } else {
        a.turned()
    };
    let b = if a.axis.dot(b.axis) >= 0.0 {
        b
    } else {
        b.turned()
    };
    let (ra, rb) = (a.radius, b.radius);
    let apart = b.center - a.center;
    let along = apart.dot(a.axis);
    let across = apart - a.axis * along;
    // Whether `a` comes first by a rule that doesn't ask which was given first: the smaller does,
    // else the lower one along the axis, else the one that starts (or then ends) lower, else the
    // one from whose centre the other's lies in the direction that `leads`: two centres that differ
    // at all are told apart, however close they are.
    let first = if ra != rb {
        ra < rb
    } else if along.abs() > EPS {
        along > 0.0
    } else if (a.lo, a.hi) != (b.lo, b.hi) {
        (a.lo, a.hi) < (b.lo, b.hi)
    } else {
        leads(apart)
    };
    let (d, way) = if let Some(way) = across.normalized() {
        (across.len(), way)
    } else {
        let way = a.axis.any_perp();
        (0.0, if first { way } else { way * -1.0 })
    };

    // Levels along the axis from `a`'s centre.
    let (b_lo, b_hi) = (along + b.lo, along + b.hi);
    let between = (a.lo.max(b_lo) + a.hi.min(b_hi)) * 0.5;
    let near = (between.max(a.lo).min(a.hi), between.max(b_lo).min(b_hi));
    let (up, down) = (b_hi - a.lo, a.hi - b_lo);
    let ends_tie = (up - down).abs() <= EPS;
    let far = if (up > down && !ends_tie) || (ends_tie && first) {
        (a.lo, b_hi)
    } else {
        (a.hi, b_lo)
    };
    let tilt = a.axis.cross(b.axis).len();
    let certain = tilt * (a.size() + b.size() + along.abs()) <= LEVEL;
    // About one axis every direction is as good.
    let again = (d == 0.0).then_some(Again::Turned {
        about: a.center,
        axis: a.axis,
    });
    let pair = |out_a: Vec3, out_b: Vec3, (level_a, level_b): (f64, f64)| Reach {
        again,
        certain,
        ..Reach::new(a.point(out_a, level_a), b.point(out_b, level_b - along))
    };

    let back = way * -1.0;
    let nearest = if d >= ra + rb {
        pair(way, back, near)
    } else if d <= ra - rb && (ra != rb || !first) {
        // Of one radius and about one axis, each lies within the other, and `way` is turned round
        // when the two are exchanged: the one that comes first takes the branch below, which names
        // the same side.
        pair(way, way, near)
    } else if d <= rb - ra {
        pair(back, back, near)
    } else {
        // Where the circles cross: `x` from the smaller one's centre along the line through the
        // centres, and `y` off it. Each difference is of the lengths that lie closest together, so a
        // tiny circle across the edge of a huge one keeps its own size's precision.
        let (large, small) = (ra.max(rb), ra.min(rb));
        let inside = ((large - d) + small) * ((large - small) + d);
        let outside = (d - (large - small)) * (d + large + small);
        let x = (outside - inside) / (4.0 * d);
        let y = det::sqrt((inside * outside).max(0.0)) / (2.0 * d);
        let off = one_way(a.axis.cross(way));
        let (from_a, from_b) = if ra <= rb { (x, x - d) } else { (d - x, -x) };
        Reach {
            again: Some(Again::Mirrored {
                through: a.center,
                normal: off,
            }),
            ..pair(way * from_a + off * y, way * from_b + off * y, near)
        }
    };
    // Cylinders are as near at every level both reach.
    let (low, high) = (a.lo.max(b_lo), a.hi.min(b_hi));
    let nearest = Reach {
        run: (certain && low < high).then_some((a.axis, [low - between, high - between])),
        ..nearest
    };
    [nearest.met(), pair(back, way, far)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(center: [f64; 3], radius: f64) -> Round {
        let [x, y, z] = center;
        Round {
            center: Vec3::new(x, y, z),
            axis: Vec3::Z,
            radius,
            lo: 0.0,
            hi: 0.0,
        }
    }

    fn at(p: Vec3, want: [f64; 3]) -> bool {
        p.dist(Vec3::new(want[0], want[1], want[2])) < 1e-12
    }

    /// Whether `p` lies on `r`.
    fn on(r: &Round, p: Vec3) -> bool {
        let level = (p - r.center).dot(r.axis);
        let out = (p - r.center - r.axis * level).len();
        (out - r.radius).abs() < 1e-9 && level > r.lo - 1e-9 && level < r.hi + 1e-9
    }

    /// Both answers, checked to have their ends on the two things, and exchanged with them.
    fn checked(a: Round, b: Round) -> [Reach; 2] {
        let found = between_rounds(a, b);
        for (one, two) in found.iter().zip(between_rounds(b, a)) {
            assert!(on(&a, one.from) && on(&b, one.to), "{a:?} {b:?}: {one:?}");
            let two = two.swapped();
            assert!(
                one.from.dist(two.from) < 1e-7 && one.to.dist(two.to) < 1e-7,
                "{a:?} {b:?}: {one:?}, the other way {two:?}"
            );
        }
        found
    }

    /// Centres 50 apart on the direction (0.6, 0.8), radii 3 and 5 (#41441): nearest from
    /// (1.8, 2.4) to (27, 36), 42 apart by (25.2, 33.6); farthest from (-1.8, -2.4) to (33, 44),
    /// 58 apart by (34.8, 46.4).
    #[test]
    fn circles_side_by_side_reach_along_the_line_through_their_centres() {
        let [near, far] = checked(circle([0.0, 0.0, 0.0], 3.0), circle([30.0, 40.0, 0.0], 5.0));
        assert!(at(near.from, [1.8, 2.4, 0.0]) && at(near.to, [27.0, 36.0, 0.0]));
        assert!(at(far.from, [-1.8, -2.4, 0.0]) && at(far.to, [33.0, 44.0, 0.0]));
        assert!((near.distance() - 42.0).abs() < 1e-12 && (far.distance() - 58.0).abs() < 1e-12);
    }

    /// Centres (3, 4) apart, 5: the circle of radius 5 inside the one of radius 20 comes nearest
    /// on the side it leans to, 20 - 5 - 5 = 10, and lies farthest 20 + 5 + 5 = 30.
    #[test]
    fn a_circle_inside_another_is_nearest_on_the_side_it_leans_to() {
        let (large, small) = (circle([0.0, 0.0, 0.0], 20.0), circle([3.0, 4.0, 0.0], 5.0));
        let [near, far] = checked(large, small);
        assert!(at(near.from, [12.0, 16.0, 0.0]) && at(near.to, [6.0, 8.0, 0.0]));
        assert!(at(far.from, [-12.0, -16.0, 0.0]) && at(far.to, [6.0, 8.0, 0.0]));
    }

    /// Radii 10 and 17, centres 21 apart: they cross at x = (21² + 10² - 17²) / 42 = 6,
    /// y = ±8. At heights 12 apart the crossings lie straight above each other.
    #[test]
    fn circles_that_cross_are_nearest_at_a_crossing() {
        for height in [0.0, 12.0] {
            let [near, far] = checked(circle([0.0; 3], 10.0), circle([21.0, 0.0, height], 17.0));
            let y = near.from.y.signum() * 8.0;
            assert!(
                at(near.from, [6.0, y, 0.0]) && at(near.to, [6.0, y, height]),
                "{near:?}"
            );
            assert!(at(far.from, [-10.0, 0.0, 0.0]) && at(far.to, [38.0, 0.0, height]));
            assert!(height > 0.0 || near.from == near.to, "one point: {near:?}");
        }
    }

    /// A circle of radius 0.0001 centred on the edge of one of radius 10000 crosses it at
    /// x = 10000 less 0.0000000000005, y = ±0.0001; and one of radius 0.0003, 0.0002 further out, at
    /// y = ±√(0.0003² - 0.0002²).
    #[test]
    fn a_tiny_circle_crosses_a_huge_one() {
        for (r, out) in [(1e-4, 0.0), (3e-4, 2e-4), (3e-4, -2e-4)] {
            let (huge, tiny) = (circle([0.0; 3], 1e4), circle([1e4 + out, 0.0, 0.0], r));
            for (a, b) in [(huge, tiny), (tiny, huge)] {
                let [near, _] = checked(a, b);
                assert_eq!(near.distance(), 0.0, "{near:?}");
                let y = det::sqrt(r * r - out * out);
                assert!((near.from.y.abs() - y).abs() < 1e-10, "{near:?}");
            }
        }
    }

    /// Radius 1000 about z and about an axis 0.0000005 rad off it, 1 above: the nearest points are
    /// 0.0005 less than 1 apart, on the side the second leans to. The pair given is of the two
    /// circles but not surely the nearest, and says so; about one direction it is.
    #[test]
    fn a_small_tilt_makes_the_pair_uncertain() {
        let (a, up) = (circle([0.0; 3], 1000.0), circle([0.0, 0.0, 1.0], 1000.0));
        let tilted = |by: f64| Round {
            axis: Vec3::new(by, 0.0, 1.0).normalized().unwrap(),
            ..up
        };
        for (b, certain) in [(up, true), (tilted(1e-15), true), (tilted(5e-7), false)] {
            for reach in between_rounds(a, b).into_iter().chain(between_rounds(b, a)) {
                assert_eq!(reach.certain, certain, "{reach:?}");
            }
        }
        // A wall 1000 high that leans 0.0000005 rad to a plane, and a line that rises as much.
        let wall = Round {
            lo: -500.0,
            hi: 500.0,
            ..a
        };
        let lean = |by: f64| Vec3::new(1.0, 0.0, by).normalized().unwrap();
        for (by, certain) in [(0.0, true), (5e-7, false)] {
            let away = Vec3::new(-2000.0, 0.0, 0.0);
            for reach in wall.to_plane(away, lean(by)) {
                assert_eq!((reach.certain, reach.run.is_some()), (certain, certain));
            }
            for reach in a.to_segment(away, away + lean(by) * 4000.0) {
                assert_eq!(reach.certain, certain, "{reach:?}");
            }
        }
    }

    /// Where the two are as near in many places, the one beside a point is as far apart and on
    /// both: about one axis the side of (5, 100), of two crossings the one below, of a line's two
    /// crossings the one before the centre, and of two walls 0..10 and 4..30 high the level 6, or
    /// 4 where the point is lower than both reach.
    #[test]
    fn the_same_distance_is_found_beside_a_point() {
        let (a, b) = (circle([5.0, 7.0, 0.0], 3.0), circle([5.0, 7.0, 0.0], 8.0));
        let [near, far] = between_rounds(a, b).map(|r| r.beside(Vec3::new(5.0, 100.0, 4.0)));
        assert!(at(near.from, [5.0, 10.0, 0.0]) && at(near.to, [5.0, 15.0, 0.0]));
        assert!(at(far.from, [5.0, 10.0, 0.0]) && at(far.to, [5.0, -1.0, 0.0]));
        let c = circle([0.0; 3], 10.0);
        for y in [8.0, -8.0] {
            let [near, _] = between_rounds(c, circle([21.0, 0.0, 0.0], 17.0));
            let near = near.beside(Vec3::new(5.0, y, 0.0));
            assert!(at(near.from, [6.0, y, 0.0]) && at(near.to, [6.0, y, 0.0]));
        }
        for x in [8.0, -8.0] {
            let line = [Vec3::new(-40.0, 6.0, 0.0), Vec3::new(30.0, 6.0, 0.0)];
            let [near, _] = c.to_segment(line[0], line[1]);
            let near = near.beside(Vec3::new(x, 5.0, 0.0));
            assert!(at(near.from, [x, 6.0, 0.0]) && at(near.to, [x, 6.0, 0.0]));
        }
        let [centre, _] = c.to_point(Vec3::ZERO);
        let side = centre.beside(Vec3::new(0.0, -2.0, 0.0));
        assert!(at(side.from, [0.0, -10.0, 0.0]) && at(side.to, [0.0; 3]));
        let wall = |x: f64, lo: f64, hi: f64| Round {
            lo,
            hi,
            ..circle([x, 0.0, 0.0], 3.0)
        };
        let [near, _] = between_rounds(wall(0.0, 0.0, 10.0), wall(50.0, 4.0, 30.0));
        for (z, level) in [(6.0, 6.0), (1.0, 4.0)] {
            let near = near.beside(Vec3::new(3.0, 0.0, z));
            assert!(at(near.from, [3.0, 0.0, level]) && at(near.to, [47.0, 0.0, level]));
        }
    }

    /// An arc of radius 1000 that leaves out 0.00025 rad on either side of the x axis, 0.25 long: the
    /// point on the axis isn't on it, its ends and every other point are.
    #[test]
    fn an_arc_ends_where_it_ends() {
        let gap = 0.00025;
        let way = |t: f64| Vec3::new(det::cos(t), det::sin(t), 0.0);
        let center = Vec3::new(5.0, 7.0, 9.0);
        for (turn, lies) in [
            (0.0, false),
            (0.9 * gap, false),
            (-0.9 * gap, false),
            (gap, true),
            (-gap, true),
            (3.0, true),
        ] {
            let p = center + way(turn) * 1000.0;
            let arc = on_arc(center, Vec3::Z, way(gap), TAU - 2.0 * gap, p);
            assert_eq!(arc, lies, "{turn}");
        }
        // A quarter turn about the axis the other way runs from x to -y.
        let quarter = |p: Vec3| on_arc(Vec3::ZERO, Vec3::Z * -1.0, Vec3::X, 0.25 * TAU, p);
        assert!(quarter(way(-0.7)) && !quarter(way(0.7)) && quarter(Vec3::Y * -1.0));
    }

    /// About one axis every direction is as near: 8 - 3 = 5 across, and 11 the far way, with
    /// both points on one line through the axis.
    #[test]
    fn circles_about_one_axis_take_one_direction() {
        for (r, height, near_far) in [
            (8.0, 0.0, [5.0, 11.0]),
            (8.0, 12.0, [13.0, det::sqrt(121.0 + 144.0)]),
            (3.0, 8.0, [8.0, 10.0]),
        ] {
            let found = checked(circle([5.0, 7.0, 0.0], 3.0), circle([5.0, 7.0, height], r));
            for (reach, want) in found.iter().zip(near_far) {
                assert!(
                    (reach.distance() - want).abs() < 1e-12,
                    "{r} {height}: {reach:?}"
                );
            }
        }
    }

    /// Two of radius 3 about one axis: the nearest points lie straight above each other, the
    /// farthest across the axis, `√(6² + h²)` apart over the height `h` between the far ends, and
    /// exchanging the two exchanges both pairs. Circles 9 apart; cylinders 0..10 and 4..30 high
    /// (level where they overlap, 30 between the ends), 0..10 and 20..30 (10 and 30), and two about
    /// one centre, 0..10 and -5..15 (15 either way), and circles 0.0000000005 apart, closer than
    /// two points are told apart elsewhere. A circle and itself: one point, and 6.
    #[test]
    fn two_of_one_radius_about_one_axis_are_nearest_on_one_side() {
        let about = |center: f64, lo: f64, hi: f64| Round {
            lo: lo - center,
            hi: hi - center,
            ..circle([5.0, 7.0, center], 3.0)
        };
        for (a, b, near_by, height) in [
            (about(0.0, 0.0, 0.0), about(9.0, 9.0, 9.0), 9.0, 9.0),
            (about(5.0, 0.0, 10.0), about(17.0, 4.0, 30.0), 0.0, 30.0),
            (about(5.0, 0.0, 10.0), about(25.0, 20.0, 30.0), 10.0, 30.0),
            (about(5.0, 0.0, 10.0), about(5.0, -5.0, 15.0), 0.0, 15.0),
            (
                about(0.0, 0.0, 0.0),
                about(5e-10, 5e-10, 5e-10),
                5e-10,
                5e-10,
            ),
        ] {
            for (a, b) in [(a, b), (b, a), (a, b.turned()), (a.turned(), b)] {
                let [near, far] = checked(a, b);
                let side = near.to - near.from;
                assert!(side.x.abs() < 1e-12 && side.y.abs() < 1e-12, "{near:?}");
                assert!((near.distance() - near_by).abs() < 1e-12, "{near:?}");
                let want = det::hypot(6.0, height);
                assert!((far.distance() - want).abs() < 1e-12, "{far:?}");
            }
        }
        let c = about(0.0, 0.0, 0.0);
        let [near, far] = between_rounds(c, c);
        assert!(near.from == near.to && on(&c, near.from), "{near:?}");
        assert!((far.distance() - 6.0).abs() < 1e-12 && on(&c, far.from) && on(&c, far.to));
    }

    /// Two cylinders, 0..10 and 4..30 high, the second's axis the other way, 50 apart, radii 3
    /// and 5: nearest 42 at a level both reach, farthest √(58² + 30²) from the floor of the first
    /// to the top of the second. One 20..30 high starts 10 above the first: √(42² + 10²).
    #[test]
    fn cylinders_reach_along_their_axes_too() {
        let wall = |x: f64, axis: Vec3, lo: f64, hi: f64, radius: f64| Round {
            center: Vec3::new(x, 0.0, 0.5 * (lo + hi)),
            axis,
            radius,
            lo: -0.5 * (hi - lo),
            hi: 0.5 * (hi - lo),
        };
        let a = wall(0.0, Vec3::Z, 0.0, 10.0, 3.0);
        let [near, far] = checked(a, wall(50.0, Vec3::Z * -1.0, 4.0, 30.0, 5.0));
        assert!(
            (near.distance() - 42.0).abs() < 1e-12 && near.from.z >= 4.0 && near.from.z <= 10.0
        );
        assert!(at(far.from, [-3.0, 0.0, 0.0]) && at(far.to, [55.0, 0.0, 30.0]));
        let [near, _] = checked(a, wall(50.0, Vec3::Z, 20.0, 30.0, 5.0));
        assert!(at(near.from, [3.0, 0.0, 10.0]) && at(near.to, [45.0, 0.0, 20.0]));
        // Two of one size, side by side: across from the top of the one to the floor of the other.
        let [_, far] = checked(a, wall(50.0, Vec3::Z, 0.0, 10.0, 3.0));
        assert!((far.distance() - det::hypot(56.0, 10.0)).abs() < 1e-12);
    }

    /// A circle of radius 3 from (7, 24, 0), 25 off its centre: 22 and 28; from 60 above that
    /// point √(22² + 60²) and √(28² + 60²); from its own centre 3 all the way round.
    #[test]
    fn a_circle_reaches_to_a_point() {
        let c = circle([0.0; 3], 3.0);
        for height in [0.0, 60.0] {
            let [near, far] = c.to_point(Vec3::new(7.0, 24.0, height));
            assert!(at(near.from, [0.84, 2.88, 0.0]) && at(far.from, [-0.84, -2.88, 0.0]));
            assert!((near.distance() - det::hypot(22.0, height)).abs() < 1e-12);
            assert!((far.distance() - det::hypot(28.0, height)).abs() < 1e-12);
        }
        for reach in c.to_point(Vec3::ZERO) {
            assert!(on(&c, reach.from) && (reach.distance() - 3.0).abs() < 1e-12);
        }
    }

    /// Lines along x beside, across, within and past the end of a circle of radius 5 about the
    /// origin, in its plane and 12 above it (across, how far, then with the 12 beside it):
    /// - 9 to the side, from -40 to 30: 4 at (0, 5), and 5 + √(40² + 9²) = 46 from the end;
    /// - 3 to the side, the same run: 0 where it crosses at (4, 3);
    /// - 3 to the side, from -40 to 0: it crosses at (-4, 3) only;
    /// - 3 to the side, from 0 to 1: within, 5 - √10 from its end;
    /// - 3 to the side, from 27.25 on: past it, √(27.25² + 3²) - 5 from its start.
    #[test]
    fn a_circle_reaches_to_a_line_along_its_plane() {
        let c = circle([0.0; 3], 5.0);
        let past = det::hypot(27.25, 3.0);
        for (side, x0, x1, near_to, near_by, far_to) in [
            (9.0, -40.0, 30.0, 0.0, 4.0, -40.0),
            (3.0, -40.0, 30.0, 4.0, 0.0, -40.0),
            (3.0, -40.0, 0.0, -4.0, 0.0, -40.0),
            (3.0, 0.0, 1.0, 1.0, 5.0 - det::sqrt(10.0), 1.0),
            (3.0, 27.25, 40.0, 27.25, past - 5.0, 40.0),
        ] {
            for height in [0.0, 12.0] {
                let (a, b) = (Vec3::new(x0, side, height), Vec3::new(x1, side, height));
                for (a, b) in [(a, b), (b, a)] {
                    let [near, far] = c.to_segment(a, b);
                    let label = format!("{side} {x0} {x1} {height}: {near:?} {far:?}");
                    assert!(at(near.to, [near_to, side, height]), "{label}");
                    assert!(at(far.to, [far_to, side, height]), "{label}");
                    assert!(on(&c, near.from) && on(&c, far.from), "{label}");
                    let want = det::hypot(near_by, height);
                    assert!((near.distance() - want).abs() < 1e-9, "{label}");
                    let want = det::hypot(5.0 + det::hypot(far_to, side), height);
                    assert!((far.distance() - want).abs() < 1e-9, "{label}");
                }
            }
        }
    }

    /// A cylinder of radius 2.5 whose axis runs 10 above a plane: 7.5 and 12.5 straight across,
    /// at any level of the cylinder and no further.
    #[test]
    fn a_cylinder_reaches_straight_across_to_a_plane_beside_it() {
        let c = Round {
            center: Vec3::new(10.0, 15.0, 5.0),
            axis: Vec3::Z,
            radius: 2.5,
            lo: -5.0,
            hi: 5.0,
        };
        for normal in [Vec3::X, Vec3::X * -1.0] {
            let [near, far] = c.to_plane(Vec3::ZERO, normal);
            assert!(at(near.from, [7.5, 15.0, 5.0]) && at(near.to, [0.0, 15.0, 5.0]));
            assert!(at(far.from, [12.5, 15.0, 5.0]) && at(far.to, [0.0, 15.0, 5.0]));
            let low = near.level_with(Vec3::new(7.0, 14.0, 2.0));
            assert!(at(low.from, [7.5, 15.0, 2.0]) && at(low.to, [0.0, 15.0, 2.0]));
            let end = low.level_with(Vec3::new(7.0, 14.0, 40.0));
            assert!(at(end.from, [7.5, 15.0, 10.0]) && at(end.to, [0.0, 15.0, 10.0]));
        }
    }

    /// A cylinder of radius 3 from 0 to 10 high, and lines that pass 13 from its axis: 10 off the
    /// wall at a height of 4, and √(10² + 0.3²) from the top's circle at 10.3.
    #[test]
    fn a_cylinder_reaches_to_a_line_beside_it_or_past_its_end() {
        let c = Round {
            center: Vec3::new(0.0, 0.0, 5.0),
            axis: Vec3::Z,
            radius: 3.0,
            lo: -5.0,
            hi: 5.0,
        };
        for (height, level) in [(4.0, 4.0), (10.3, 10.0), (-0.3, 0.0)] {
            let reach = c.towards(Vec3::new(0.0, 0.0, height), Vec3::new(0.0, 13.0, height));
            assert!(at(reach.from, [0.0, 3.0, level]), "{reach:?}");
            assert!(at(reach.to, [0.0, 13.0, height]), "{reach:?}");
        }
    }
}
