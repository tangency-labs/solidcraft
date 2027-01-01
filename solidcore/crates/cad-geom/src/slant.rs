//! A run on a round wall that climbs evenly as it goes round, a helix from one place on the wall to another, and
//! the sections carried along it: a band lying on the wall, a round cap standing off it, a tapering zone under it.

use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::round_dome::{level_rim, sag};
use crate::vec_geom::Vec3Geom;

/// A climbing run on a cylinder's wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slant {
    /// The axis' point level with the start.
    pub centre: Vec3,
    /// The axis' unit direction.
    pub axis: Vec3,
    /// The unit direction from the axis to the start.
    pub out: Vec3,
    /// The wall's radius.
    pub radius: f64,
    /// How far it turns about the axis (radians, positive counter-clockwise about it).
    pub angle: f64,
    /// How far it climbs along the axis.
    pub rise: f64,
}

impl Slant {
    /// The unit direction from the axis to the run, `share` of the way along it.
    #[must_use]
    pub fn out_at(&self, share: f64) -> Vec3 {
        let turn = self.angle * share;
        self.out * turn.det_cos() + self.axis.cross(self.out) * turn.det_sin()
    }

    /// The place `share` of the way along it.
    #[must_use]
    pub fn at(&self, share: f64) -> Vec3 {
        self.centre + self.out_at(share) * self.radius + self.axis * (self.rise * share)
    }

    /// The share of the way along it a place on it lies, by how far that has climbed.
    #[must_use]
    pub fn share(&self, p: Vec3) -> f64 {
        (p - self.centre).dot(self.axis) / self.rise
    }

    /// Points along it from its start to its end, a degree of turn apart at most.
    #[must_use]
    pub fn points(&self) -> Vec<Vec3> {
        let steps = self.angle.abs().to_degrees().ceil().clamp(1.0, 720.0) as u32;
        (0..=steps)
            .map(|k| self.at(f64::from(k) / f64::from(steps)))
            .collect()
    }

    /// How long it is on the wall.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.rise.det_hypot(self.angle * self.radius)
    }

    /// How far it climbs in a whole turn.
    #[must_use]
    pub fn pitch(&self) -> f64 {
        self.rise * TAU / self.angle
    }

    /// How many turns it makes.
    #[must_use]
    pub fn turns(&self) -> f64 {
        self.angle / TAU
    }

    /// How steeply it climbs at the radius `radius`: the sine of its slope there.
    #[must_use]
    pub fn steep(&self, radius: f64) -> f64 {
        self.rise.abs() / self.rise.det_hypot(self.angle * radius)
    }

    /// The unit direction it sets off in at the radius `radius`.
    fn along(&self, radius: f64) -> Option<Vec3> {
        (self.axis.cross(self.out) * (self.angle * radius) + self.axis * self.rise).normalized()
    }

    /// The plane square to its start through `origin`, a point on the line out from the axis there: y the unit
    /// direction `up`, along that line, x to the left of the run seen with `up` upward; and the way the run sets off.
    #[must_use]
    pub fn section(&self, origin: Vec3, up: Vec3) -> Option<(Plane, Vec3)> {
        let along = self.along(self.radius)?;
        let x = up.cross(along).normalized()?;
        Some((Plane { origin, x, y: up }, along))
    }

    /// The section of a band between the radii `skin`, over `span` across the run, and its plane, y outward: its
    /// faces fall away at the sides as the walls do. The band turns and climbs as this run, whatever its radius.
    #[must_use]
    pub fn skin(&self, skin: [f64; 2], [low, high]: [f64; 2]) -> Option<(Plane, Region2)> {
        let radius = skin[0];
        let along = self.along(radius)?;
        let x = self.out.cross(along).normalized()?;
        let plane = Plane {
            origin: self.centre + self.out * radius,
            x,
            y: self.out,
        };
        // the wall's round across the run, by Euler's rule
        let round = radius / (self.steep(radius) * self.steep(radius));
        if !round.is_finite() || low.abs().max(high.abs()) >= round {
            return None;
        }
        let deep = |s: f64| (round * round - s * s).sqrt();
        let at = |s: f64, up: f64| Vec2::new(s, up - s * s / (round + deep(s)));
        let turn = |s: f64| deep(s).det_atan2(s);
        let arc = |from: f64, to: f64, up: f64| Seg2::Arc {
            center: Vec2::new(0.0, up - round),
            radius: round,
            start: turn(from),
            sweep: turn(to) - turn(from),
        };
        let thick = skin[1] - skin[0];
        let segs = vec![
            arc(low, high, 0.0),
            Seg2::Line {
                a: at(high, 0.0),
                b: at(high, thick),
            },
            arc(high, low, thick),
            Seg2::Line {
                a: at(low, thick),
                b: at(low, 0.0),
            },
        ];
        Some((plane, region(segs)))
    }
}

fn region(segs: Vec<Seg2>) -> Region2 {
    Region2 {
        outer: Loop2 { segs },
        holes: Vec::new(),
    }
}

/// A ball's cap `h` high along a run that climbs a wall of radius `r` as `steep` (the sine of its slope), its rim on
/// the wall `a` out: the radius of its round across the run, and how much its ends are drawn out along the run for
/// their rim to lie `a` out there too. `falls`: the wall falls away from it (a rod), or rises (a bore).
#[must_use]
pub fn cap(r: f64, steep: f64, falls: bool, a: f64, h: f64) -> (f64, f64) {
    let off = |share: f64| {
        let sag = sag(r, a * share);
        if falls { sag } else { -sag }
    };
    let full = h + off(steep);
    let ball = (a * a + full * full) / (2.0 * full);
    let ahead = h + off((1.0 - steep * steep).max(0.0).sqrt());
    (ball, a / level_rim(ball, ahead))
}

/// The section of a lens `half` out to each side, `up` over the line between its rims and `down` under it, each side an arc.
#[must_use]
pub fn lens_section(half: f64, down: f64, up: f64) -> Region2 {
    let arc = |top: f64| dome_section(half, 0.0, top).outer.segs.into_iter().skip(1);
    let back = |seg: Seg2| match seg {
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center,
            radius,
            start: start + sweep,
            sweep: -sweep,
        },
        line => line,
    };
    region(arc(up).chain(arc(-down).map(back)).collect())
}

/// The section between the line at the height `base`, `half` out to each side, and the arc from its one end to the
/// other through the height `top` in the middle.
#[must_use]
pub fn dome_section(half: f64, base: f64, top: f64) -> Region2 {
    let high = top - base;
    let radius = (half * half + high * high) / (2.0 * high.abs());
    let middle = top - radius * high.signum();
    let start = (base - middle).det_atan2(half);
    let sweep = PI * high.signum() - 2.0 * start;
    region(vec![
        Seg2::Line {
            a: Vec2::new(-half, base),
            b: Vec2::new(half, base),
        },
        Seg2::Arc {
            center: Vec2::new(0.0, middle),
            radius,
            start,
            sweep,
        },
    ])
}

/// The section that is `half` wide to each side at each of the two heights `at`.
#[must_use]
pub fn zone_section(half: [f64; 2], at: [f64; 2]) -> Region2 {
    let ([lower, upper], [bottom, top]) = (half, at);
    Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(-lower, bottom),
            Vec2::new(lower, bottom),
            Vec2::new(upper, top),
            Vec2::new(-upper, top),
        ]),
        holes: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Region2Geom, Seg2Geom};
    use crate::vec_geom::Vec2Geom;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-9
    }

    /// A quarter turn on a wall of radius 80 / pi, 40 round, and 30 up: a 3-4-5 slope.
    fn quarter() -> Slant {
        Slant {
            centre: Vec3::new(0.0, 0.0, 5.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            out: Vec3::new(1.0, 0.0, 0.0),
            radius: 80.0 / PI,
            angle: PI / 2.0,
            rise: 30.0,
        }
    }

    #[test]
    fn a_run_climbs_evenly_from_its_start_to_its_end() {
        let run = quarter();
        let r = run.radius;
        assert!(near(run.at(0.0), Vec3::new(r, 0.0, 5.0)));
        assert!(near(run.at(1.0), Vec3::new(0.0, r, 35.0)));
        assert!((run.share(run.at(0.3)) - 0.3).abs() < 1e-12);
        assert!((run.steep(r) - 0.6).abs() < 1e-12);
        assert!((run.pitch() - 120.0).abs() < 1e-9 && (run.turns() - 0.25).abs() < 1e-12);
        let points = run.points();
        let long: f64 = points.windows(2).map(|p| (p[1] - p[0]).len()).sum();
        assert!(
            (90..=92).contains(&points.len()) && (long - 50.0).abs() < 1e-3,
            "{long}"
        );
        // in from the wall: y inward, x to the left of the run, whose way is x cross y
        let (plane, along) = run.section(run.at(0.0), -run.out).unwrap();
        assert!(near(along, Vec3::new(0.0, 0.8, 0.6)));
        assert!(near(plane.x.cross(plane.y), along));
    }

    /// The band's inner corners lie on the wall, 3 to each side of a run of slope 0.6: 1.8 round it.
    #[test]
    fn a_band_lies_on_the_wall() {
        let run = quarter();
        let (plane, section) = run
            .skin([run.radius, run.radius + 0.5], [-3.0, 3.0])
            .unwrap();
        assert!(near(plane.x.cross(plane.y), Vec3::new(0.0, 0.8, 0.6)));
        let segs = &section.outer.segs;
        for (k, seg) in segs.iter().enumerate() {
            let next = segs[(k + 1) % segs.len()].point_at(0.0);
            assert!((seg.point_at(1.0) - next).len() < 1e-9, "closed at {k}");
        }
        for t in [0.0, 0.3, 0.5, 1.0] {
            let q = segs[0].point_at(t);
            let p = plane.origin + plane.x * q.x + plane.y * q.y;
            assert!((p.x.det_hypot(p.y) - run.radius).abs() < 1e-4, "{t}");
        }
        assert!((section.area().abs() - 3.0).abs() < 1e-6);
    }

    /// A lens 1.5 out, 1 up and 1 down: two arcs of radius (2.25 + 1) / 2 = 1.625 over 2 x 1.17601 rad, each side
    /// 1.625^2 x 1.17601 - 1.5 x 0.625 = 2.16790.
    #[test]
    fn a_lens_closes_over_both_its_sides() {
        let section = lens_section(1.5, 1.0, 1.0);
        let [over, under] = &section.outer.segs[..] else {
            panic!("two arcs")
        };
        let ends = [
            over.point_at(0.0),
            over.point_at(0.5),
            over.point_at(1.0),
            under.point_at(0.0),
            under.point_at(0.5),
            under.point_at(1.0),
        ];
        let want = [
            (1.5, 0.0),
            (0.0, 1.0),
            (-1.5, 0.0),
            (-1.5, 0.0),
            (0.0, -1.0),
            (1.5, 0.0),
        ];
        assert!(
            ends.iter()
                .zip(want)
                .all(|(p, (x, y))| (*p - Vec2::new(x, y)).len() < 1e-9),
            "{ends:?}"
        );
        assert!(
            (section.area().abs() - 4.33580).abs() < 1e-4,
            "{}",
            section.area()
        );
    }

    /// On walls of radius 25 with a cap 7 out and 2 high, across the axis the wall is 1 off its level (7-24-25).
    #[test]
    fn a_cap_s_rim_lies_on_the_wall_across_the_run_and_at_its_ends() {
        for (falls, off) in [(true, 1.0), (false, -1.0)] {
            // straight up the wall: 7 across it the round is 2 + off under its top, 7 ahead 2
            let (ball, drawn) = cap(25.0, 1.0, falls, 7.0, 2.0);
            assert!((ball - (ball * ball - 49.0).sqrt() - 2.0 - off).abs() < 1e-9);
            let ahead = 7.0 / drawn;
            assert!((ball - (ball * ball - ahead * ahead).sqrt() - 2.0).abs() < 1e-9);
        }
        // a half circle of 3 under a line at 1, and a cap of the round of 5 over it, 3 out and 1 high
        for top in [-2.0, 2.0] {
            let section = dome_section(3.0, 1.0, top);
            let arc = &section.outer.segs[1];
            let ends = [arc.point_at(0.0), arc.point_at(0.5), arc.point_at(1.0)];
            let want = [
                Vec2::new(3.0, 1.0),
                Vec2::new(0.0, top),
                Vec2::new(-3.0, 1.0),
            ];
            assert!(
                ends.iter().zip(want).all(|(p, q)| (*p - q).len() < 1e-9),
                "{ends:?}"
            );
        }
    }
}
