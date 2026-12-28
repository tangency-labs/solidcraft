//! A cone's wall read by the distance from its apex along it: places on it and beside it, the way out of it, and the runs a
//! section is carried along on it, level round the axis, straight along the wall, or climbing askew.

use std::f64::consts::TAU;

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::about_line::{Swing, lean, off_line, same_line};
use crate::det::DetMath;
use crate::over_face::Place;
use crate::vec_geom::Vec3Geom;

/// How far a run askew turns between two of its sections (rad): 5 degrees.
const STEP: f64 = 0.0873;

/// A cone's wall, on the side of its apex the axis points to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taper {
    /// Where its straight lines meet.
    pub apex: Vec3,
    /// The axis' unit direction, from the apex into the cone.
    pub axis: Vec3,
    /// The angle between the axis and the wall (radians, between 0 and a quarter turn).
    pub half: f64,
}

/// A run on a cone's wall from a place on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Course {
    /// Level round the axis, by this angle (radians, positive counter-clockwise about it).
    Round(f64),
    /// Straight along the wall, by this length: positive away from the apex.
    Along(f64),
    /// Climbing evenly as it turns.
    Askew {
        /// How far it turns, as [`Course::Round`].
        angle: f64,
        /// How far it goes along the wall, as [`Course::Along`].
        along: f64,
    },
}

impl Course {
    /// `share` of the way along it.
    #[must_use]
    pub fn part(self, share: f64) -> Course {
        match self {
            Course::Round(angle) => Course::Round(angle * share),
            Course::Along(length) => Course::Along(length * share),
            Course::Askew { angle, along } => Course::Askew {
                angle: angle * share,
                along: along * share,
            },
        }
    }

    /// How far it goes round the axis (rad), and along the wall.
    #[must_use]
    pub fn goes(self) -> (f64, f64) {
        match self {
            Course::Round(angle) => (angle, 0.0),
            Course::Along(length) => (0.0, length),
            Course::Askew { angle, along } => (angle, along),
        }
    }
}

impl Taper {
    /// How far `p`, a place on the wall, is from the apex.
    #[must_use]
    pub fn along(&self, p: Vec3) -> f64 {
        (p - self.apex).len()
    }

    /// How far along the wall the level of `p`, a place on the axis, is from the apex.
    #[must_use]
    pub fn along_at_level(&self, p: Vec3) -> f64 {
        lean(p - self.apex, self.axis) / self.half.det_cos()
    }

    /// The unit direction from the axis to `p`, square to it; `None` for a place on the axis.
    #[must_use]
    pub fn way(&self, p: Vec3) -> Option<Vec3> {
        off_line(p, self.apex, self.axis).normalized()
    }

    /// The place on the axis level with `p`.
    #[must_use]
    pub fn foot(&self, p: Vec3) -> Vec3 {
        p - off_line(p, self.apex, self.axis)
    }

    /// How far the wall is from the axis `along` from the apex.
    #[must_use]
    pub fn radius(&self, along: f64) -> f64 {
        along * self.half.det_sin()
    }

    /// The way from the axis to the edge `ends`, where that runs straight along the wall within `off`.
    #[must_use]
    pub fn straight(&self, [a, b]: [Vec3; 2], off: f64) -> Option<Vec3> {
        // (one of them may be the apex)
        let far = if self.along(a) < self.along(b) { b } else { a };
        let way = self.way(far)?;
        let on = |p: Vec3| (self.at(way, self.along(p)) - p).len() <= off;
        (on(a) && on(b)).then_some(way)
    }

    /// The radius the wall curves with at `p`, square to its straight lines: as far as the axis is from there, square to the wall.
    #[must_use]
    pub fn round(&self, p: Vec3) -> f64 {
        self.along(p) * self.half.det_tan()
    }

    /// The two unit directions square to the axis' turn at the way `way` from it: up the wall away from the apex, and out of it.
    fn axes(&self, way: Vec3) -> [Vec3; 2] {
        let (sin, cos) = (self.half.det_sin(), self.half.det_cos());
        [self.axis * cos + way * sin, way * cos - self.axis * sin]
    }

    /// The unit direction out of the wall at `p`, away from the axis.
    #[must_use]
    pub fn out(&self, p: Vec3) -> Option<Vec3> {
        self.way(p).map(|way| self.axes(way)[1])
    }

    /// The place on the wall `along` from the apex, the way `way` from the axis.
    #[must_use]
    pub fn at(&self, way: Vec3, along: f64) -> Vec3 {
        self.apex + self.axes(way)[0] * along
    }

    /// Whether `other` is a wall about the same axis (its direction to `lean`, its place to `off`), its apex to the same side.
    #[must_use]
    pub fn about_same(&self, other: &Taper, lean: f64, off: f64) -> bool {
        self.axis.dot(other.axis) > 0.0
            && same_line((other.apex, other.axis), (self.apex, self.axis), lean, off)
    }

    /// How fast the room between this wall and `other`, about the same axis, opens or closes along them: 0 for two as steep.
    #[must_use]
    pub fn opens(&self, other: &Taper) -> f64 {
        (self.half - other.half).abs().det_tan()
    }

    /// The unit direction a `course` goes on in at `p`, a place on it.
    #[must_use]
    pub fn sets_off(&self, p: Vec3, course: Course) -> Option<Vec3> {
        let way = self.way(p)?;
        let (angle, along) = course.goes();
        let round = self.axis.cross(way) * (angle * self.radius(self.along(p)));
        (round + self.axes(way)[0] * along).normalized()
    }

    /// How steeply a `course` climbs the wall at `p`: the sine of its slope, 0 round the axis and 1 straight along the wall.
    #[must_use]
    pub fn steep(&self, p: Vec3, course: Course) -> f64 {
        let (angle, along) = course.goes();
        along.abs() / along.det_hypot(angle * self.radius(self.along(p)))
    }

    /// How long a `course` from `p` is, as steep all along as in its middle.
    #[must_use]
    pub fn length(&self, p: Vec3, course: Course) -> f64 {
        let (angle, along) = course.goes();
        along.det_hypot(angle * self.radius(self.along(p) + along / 2.0))
    }

    /// Points along a `course` from `p` to its end, a degree of turn apart at most.
    #[must_use]
    pub fn points(&self, p: Vec3, course: Course) -> Vec<Vec3> {
        let steps = course.goes().0.abs().to_degrees().ceil().clamp(1.0, 720.0) as u32;
        (0..=steps)
            .filter_map(|k| self.ends(p, course.part(f64::from(k) / f64::from(steps))))
            .collect()
    }

    /// Where the two `ends` of a short line between points of a `course` askew from `p` lie on it, as shares of the way: `near` it, and
    /// where the wall is wide as far off as such a line cuts its round. `None` for another course or another line.
    #[must_use]
    pub fn shares(&self, p: Vec3, course: Course, ends: [Vec3; 2], near: f64) -> Option<[f64; 2]> {
        let Course::Askew { along, .. } = course else {
            return None;
        };
        let share = |q: Vec3| {
            let share = ((self.along_at_level(q) - self.along(p)) / along).clamp(0.0, 1.0);
            let on = self.ends(p, course.part(share))?;
            ((on - q).len() <= near + 1e-4 * self.radius(self.along(on))).then_some(share)
        };
        Some([share(ends[0])?, share(ends[1])?])
    }

    /// The places the sections of a `course` from `p` stand at, its two ends and between them, each with the unit direction the run
    /// goes on in there; `side`: 1 for the ways out of the wall, -1 for those towards the axis.
    #[must_use]
    pub fn stations(&self, p: Vec3, course: Course, side: f64) -> Option<Vec<(Place, Vec3)>> {
        let steps = (course.goes().0.abs() / STEP).ceil().min(TAU / STEP) as u32 + 1;
        (0..=steps)
            .map(|k| {
                let at = self.ends(p, course.part(f64::from(k) / f64::from(steps)))?;
                let out = self.out(at)? * side;
                Some((Place { at, out }, self.sets_off(at, course)?))
            })
            .collect()
    }

    /// The sections of a column over a `course` from `p`, `tall` over the wall and under it, over `span` across the run.
    #[must_use]
    pub fn column(
        &self,
        p: Vec3,
        course: Course,
        [low, high]: [f64; 2],
        tall: f64,
    ) -> Option<Vec<(Plane, Region2)>> {
        let corners = [(low, -tall), (high, -tall), (high, tall), (low, tall)];
        let section = |(place, along): (Place, Vec3)| {
            let region = Region2 {
                outer: Loop2::polygon(&corners.map(|(s, z)| Vec2::new(s, z))),
                holes: Vec::new(),
            };
            (place.section(along, place.out), region)
        };
        Some(
            self.stations(p, course, 1.0)?
                .into_iter()
                .map(section)
                .collect(),
        )
    }

    /// How far a run turns at `p`, from the way of the course `before` to that of `after` (radians): to its left, seen from outside
    /// the wall, more than 0.
    #[must_use]
    pub fn corner(&self, p: Vec3, before: Course, after: Course) -> Option<f64> {
        let (one, other) = (self.sets_off(p, before)?, self.sets_off(p, after)?);
        Some(one.cross(other).dot(self.out(p)?).det_atan2(one.dot(other)))
    }

    /// Where a `course` from `p` ends.
    #[must_use]
    pub fn ends(&self, p: Vec3, course: Course) -> Option<Vec3> {
        let way = self.way(p)?;
        Some(match course {
            Course::Round(angle) | Course::Askew { angle, .. } => {
                let to = way * angle.det_cos() + self.axis.cross(way) * angle.det_sin();
                self.at(to, self.along(p) + course.goes().1)
            }
            Course::Along(length) => p + self.axes(way)[0] * length,
        })
    }

    /// The course from `a` to `b`, both on the wall, level or straight along it where it is that to the slope `hand`, and how far `b`
    /// is off that; else askew, the shorter way round. `None` for one place twice (`near`).
    #[must_use]
    pub fn between(&self, a: Vec3, b: Vec3, hand: f64, near: f64) -> Option<(Course, f64)> {
        let [one, other] = [a, b].map(|p| off_line(p, self.apex, self.axis));
        let angle = Swing::between(self.axis, one, other)?.angle;
        let up = self.along(b) - self.along(a);
        let (round, high) = (angle.abs() * one.len(), up.abs());
        if round.max(high) <= near {
            None
        } else if high <= near.max(hand * round) {
            Some((Course::Round(angle), high))
        } else if round <= near.max(hand * high) {
            Some((Course::Along(up), round))
        } else {
            Some((Course::Askew { angle, along: up }, 0.0))
        }
    }

    /// The corners of a band beside the wall, in the plane through the axis on the way `way` from it: over the stretch `along` from
    /// the apex, between the two heights `off` out of the wall.
    #[must_use]
    pub fn band(&self, way: Vec3, [low, high]: [f64; 2], [under, over]: [f64; 2]) -> [Vec3; 4] {
        let out = self.axes(way)[1];
        let at = |along: f64, off: f64| self.at(way, along) + out * off;
        [
            at(low, under),
            at(high, under),
            at(high, over),
            at(low, over),
        ]
    }

    /// The corners of all within the wall over the stretch `along` from the apex, in the plane through the axis on the way `way`
    /// from it: from the axis to the wall and back; three where it starts at the apex.
    #[must_use]
    pub fn within(&self, way: Vec3, [low, high]: [f64; 2]) -> Vec<Vec3> {
        let (from, to) = (self.at(way, low.max(0.0)), self.at(way, high));
        if low <= 0.0 {
            vec![self.apex, to, self.foot(to)]
        } else {
            vec![self.foot(from), from, to, self.foot(to)]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-9
    }

    /// A 3-4-5 cone standing on its apex: 50 up its wall is 30 out and 40 high, and curves with 50 x 3/4 = 37.5.
    fn cone() -> Taper {
        Taper {
            apex: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            half: 0.6_f64.det_atan2(0.8),
        }
    }

    #[test]
    fn a_wall_is_read_by_the_distance_from_its_apex() {
        let (wall, p) = (cone(), Vec3::new(30.0, 0.0, 40.0));
        assert!(near(wall.at(X, 50.0), p));
        assert!(near(wall.foot(p), Vec3::new(0.0, 0.0, 40.0)));
        assert!((wall.along(p) - 50.0).abs() < 1e-9);
        assert!((wall.round(p) - 37.5).abs() < 1e-9);
        assert!((wall.along_at_level(wall.foot(p)) - 50.0).abs() < 1e-9);
        assert!(near(wall.out(p).unwrap(), Vec3::new(0.8, 0.0, -0.6)));
        // 2 out of the wall, from 50 to 60 along it
        let band = wall.band(X, [50.0, 60.0], [0.0, 2.0]);
        let want = [[30.0, 40.0], [36.0, 48.0], [37.6, 46.8], [31.6, 38.8]];
        for (p, [x, z]) in band.into_iter().zip(want) {
            assert!(near(p, Vec3::new(x, 0.0, z)), "{band:?}");
        }
        assert_eq!(wall.within(X, [-5.0, 50.0]).len(), 3);
        assert_eq!(wall.within(X, [5.0, 50.0]).len(), 4);
        assert!((wall.radius(50.0) - 30.0).abs() < 1e-9);
    }

    /// The edge of half a cone runs along its wall, from its apex too; a chord over it does not. A wall 45 degrees off the axis
    /// beside this one of 36.87 opens by tan 8.13 = 1 / 7.
    #[test]
    fn an_edge_along_a_wall_and_a_wall_less_steep() {
        let (wall, p) = (cone(), Vec3::new(30.0, 0.0, 40.0));
        for low in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(12.0, 0.0, 16.0)] {
            assert!(
                wall.straight([low, p], 1e-6)
                    .is_some_and(|way| near(way, X))
            );
            assert!(
                wall.straight([p, low], 1e-6)
                    .is_some_and(|way| near(way, X))
            );
        }
        assert_eq!(wall.straight([Vec3::new(0.0, 12.0, 16.0), p], 1e-6), None);
        let flatter = Taper {
            half: std::f64::consts::FRAC_PI_4,
            apex: Vec3::new(0.0, 0.0, 8.0),
            ..wall
        };
        assert!((wall.opens(&flatter) - 1.0 / 7.0).abs() < 1e-9);
        assert!(wall.opens(&wall) < 1e-12);
        assert!(wall.about_same(&flatter, 1e-6, 1e-6));
        let turned = Taper {
            axis: Vec3::new(0.0, 0.0, -1.0),
            ..wall
        };
        assert!(!wall.about_same(&turned, 1e-6, 1e-6));
    }

    #[test]
    fn a_run_on_a_cone_is_level_or_along_it() {
        let (wall, p) = (cone(), Vec3::new(30.0, 0.0, 40.0));
        let to = |x: f64, y: f64, z: f64| wall.between(p, Vec3::new(x, y, z), 0.0875, 0.05);
        let Some((Course::Round(angle), off)) = to(0.0, 30.0, 40.0) else {
            panic!("no level run")
        };
        assert!((angle - FRAC_PI_2).abs() < 1e-9 && off < 1e-9);
        let Some((Course::Along(length), _)) = to(24.0, 0.0, 32.0) else {
            panic!("no run along the wall")
        };
        assert!((length + 10.0).abs() < 1e-9);
        assert_eq!(to(30.0, 0.0, 40.0), None, "one place");
        let Some((Course::Askew { angle, along }, _)) = to(0.0, 36.0, 48.0) else {
            panic!("no run askew")
        };
        assert!((angle - FRAC_PI_2).abs() < 1e-9 && (along - 10.0).abs() < 1e-9);
        let end = wall.ends(p, Course::Round(FRAC_PI_2)).unwrap();
        assert!(near(end, Vec3::new(0.0, 30.0, 40.0)));
        let back = wall.sets_off(p, Course::Round(-1.0)).unwrap();
        assert!(near(back, Vec3::new(0.0, -1.0, 0.0)));
        let down = wall.sets_off(p, Course::Along(-1.0)).unwrap();
        assert!(near(down, Vec3::new(-0.6, 0.0, -0.8)));
    }

    /// A quarter round and 10 up from 50: at its start 47.124 round for 10 up, a slope of sine 10 / 48.173; 33 out in its middle, and so
    /// hypot(51.836, 10) = 52.792 long. Sections 5 degrees apart are 20. From level to up the wall it turns a quarter to the left.
    #[test]
    fn a_run_askew_over_a_cone() {
        let (wall, p) = (cone(), Vec3::new(30.0, 0.0, 40.0));
        let run = Course::Askew {
            angle: FRAC_PI_2,
            along: 10.0,
        };
        assert!(near(wall.ends(p, run).unwrap(), Vec3::new(0.0, 36.0, 48.0)));
        assert!((wall.steep(p, run) - 0.207_58).abs() < 1e-5);
        assert!((wall.length(p, run) - 52.792).abs() < 1e-3);
        let along = wall.sets_off(p, run).unwrap();
        assert!((along - Vec3::new(0.124_55, 0.978_22, 0.166_07)).len() < 1e-4);
        let places = wall.stations(p, run, -1.0).unwrap();
        assert_eq!(places.len(), 20);
        assert!(near(places[0].0.out, Vec3::new(-0.8, 0.0, 0.6)));
        assert!(
            places
                .iter()
                .all(|(place, along)| place.out.dot(*along).abs() < 1e-12)
        );
        let points = wall.points(p, run);
        assert_eq!(points.len(), 91);
        // half of the first of those lines and all of the next
        let cut = [(points[0] + points[1]) * 0.5, points[2]];
        let [from, to] = wall.shares(p, run, cut, 0.05).unwrap();
        assert!((from - 0.5 / 90.0).abs() < 1e-9 && (to - 2.0 / 90.0).abs() < 1e-9);
        assert_eq!(
            wall.shares(p, run, [p, Vec3::new(0.0, 30.0, 40.0)], 0.05),
            None
        );
        let turn = wall
            .corner(p, Course::Round(1.0), Course::Along(1.0))
            .unwrap();
        assert!((turn - FRAC_PI_2).abs() < 1e-9);
        let column = wall.column(p, run, [-1.0, 2.0], 3.0).unwrap();
        assert!(column.len() == 20 && near(column[19].0.origin, Vec3::new(0.0, 36.0, 48.0)));
    }
}
