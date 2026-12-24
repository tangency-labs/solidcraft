//! A cylinder or cone wall cut by a plane its rulings run on to: where each ruling meets the
//! plane, and the rim the wall gets there. A hole's wall that ended on a deleted boss's top ends
//! on the plate's plane instead, shorter or longer along itself, on the same surface.

use std::f64::consts::TAU;

use cad_geom::forms::{arcs, arcs_between};

use crate::math::{det, Vec3};

/// The sine under which a ruling runs beside a plane and never meets it.
const BESIDE: f64 = 1e-9;

/// Rounding room on a whole turn, as a fraction of it.
const TURN_ROUNDING: f64 = 1e-9;

/// The longest step, radians, between two points of a run [`RoundWall::turn`] can follow: past
/// it the shorter way round may be the wrong one.
const LONGEST_STEP: f64 = 2.0;

/// A cylinder or cone about `x_axis × y_axis` through `origin`: `radius` from its axis at the
/// origin, and `slope` more for each unit along it (0 for a cylinder).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundWall {
    /// A point of the axis.
    pub origin: Vec3,
    /// Unit, square to the axis: the direction angles are measured from.
    pub x_axis: Vec3,
    /// Unit, square to the axis and to `x_axis`: a quarter turn on.
    pub y_axis: Vec3,
    /// The radius at the origin.
    pub radius: f64,
    /// The radius gained for each unit along the axis.
    pub slope: f64,
}

/// The rim [`RoundWall::rim`] gives a wall.
#[derive(Clone, Debug, PartialEq)]
pub enum Rim {
    /// A circle about the axis, on the wall's own axes (angles from `x_axis` towards `y_axis`).
    Circle {
        /// The centre.
        centre: Vec3,
        /// The radius.
        radius: f64,
        /// The angles it runs between, increasing.
        interval: [f64; 2],
        /// Whether the rim asked for runs the way the angles increase.
        forward: bool,
    },
    /// The plane's conic section, a rational quadratic from the rim's start to its end.
    Conic {
        /// Its knots.
        knots: Vec<f64>,
        /// Its control points as `[x w, y w, z w, w]`.
        homogeneous: Vec<[f64; 4]>,
    },
}

impl RoundWall {
    /// A cylinder.
    #[must_use]
    pub fn cylinder(origin: Vec3, x_axis: Vec3, y_axis: Vec3, radius: f64) -> Self {
        Self {
            origin,
            x_axis,
            y_axis,
            radius,
            slope: 0.0,
        }
    }

    /// A cone of half angle `half` (radians), `radius` from its axis at `origin`, widening along
    /// `x_axis × y_axis`.
    #[must_use]
    pub fn cone(origin: Vec3, x_axis: Vec3, y_axis: Vec3, radius: f64, half: f64) -> Self {
        Self {
            origin,
            x_axis,
            y_axis,
            radius,
            slope: det::tan(half),
        }
    }

    fn axis(&self) -> Vec3 {
        self.x_axis.cross(self.y_axis)
    }

    /// The cone's apex; `None` for a cylinder.
    fn apex(&self) -> Option<Vec3> {
        (self.slope != 0.0).then(|| self.origin - self.axis() * (self.radius / self.slope))
    }

    /// The angle of `p` about the axis, from `x_axis`; `None` on the axis.
    fn angle(&self, p: Vec3) -> Option<f64> {
        let w = p - self.origin;
        let (x, y) = (w.dot(self.x_axis), w.dot(self.y_axis));
        (x != 0.0 || y != 0.0).then(|| det::atan2(y, x))
    }

    /// Where the ruling through `p`, a point of the wall, meets the plane `n · x = d` (`n` unit).
    /// `None` where it runs beside the plane, or a cone's would meet it within `tol` of the apex
    /// or past it.
    #[must_use]
    pub fn foot(&self, p: Vec3, n: Vec3, d: f64, tol: f64) -> Option<Vec3> {
        let foot = match self.apex() {
            None => {
                let along = n.dot(self.axis());
                if along.abs() <= BESIDE {
                    return None;
                }
                p + self.axis() * ((d - n.dot(p)) / along)
            }
            Some(apex) => {
                let w = p - apex;
                let along = n.dot(w);
                if along.abs() <= BESIDE * w.length() {
                    return None;
                }
                let s = (d - n.dot(apex)) / along;
                if s <= 0.0 || w.length() * s <= tol {
                    return None;
                }
                apex + w * s
            }
        };
        (foot.x.is_finite() && foot.y.is_finite() && foot.z.is_finite()).then_some(foot)
    }

    /// How far the run of points `points` on the wall turns round its axis, radians, positive
    /// from `x_axis` towards `y_axis`: a run that ends within `tol` of its start turns once
    /// round, exactly. `None` for a run that turns by nothing, by more than once, or that has a
    /// step too long to follow.
    #[must_use]
    pub fn turn(&self, points: &[Vec3], tol: f64) -> Option<f64> {
        let (first, last) = (points.first()?, points.last()?);
        let mut total = 0.0;
        let mut before = self.angle(*first)?;
        for p in points.iter().skip(1) {
            let now = self.angle(*p)?;
            let mut step = now - before;
            if step > TAU / 2.0 {
                step -= TAU;
            } else if step < -TAU / 2.0 {
                step += TAU;
            }
            if step.abs() > LONGEST_STEP {
                return None;
            }
            total += step;
            before = now;
        }
        if first.distance(*last) <= tol {
            return ((total.abs() - TAU).abs() <= 1e-6).then(|| TAU.copysign(total));
        }
        (total.abs() > BESIDE && total.abs() < TAU * (1.0 - TURN_ROUNDING)).then_some(total)
    }

    /// The rim the plane `n · x = d` (`n` unit) cuts the wall in, from `start` (on both) through
    /// `turn` radians ([`RoundWall::turn`]): a circle where the plane is square to the axis (its
    /// tilt moves no point of the rim by a tenth of `tol`), else the exact conic. `None` where
    /// part of the rim runs off to infinity or to a cone's other nappe.
    ///
    /// The conic is the image of the circle through `start` along the wall's rulings: parallel
    /// ones for a cylinder (the control points move, the weights stay), through the apex `a` for
    /// a cone (`x` goes to `a + (x - a) / h` with `h = n·(x - a) / (d - n·a)`, so a control point
    /// of weight `w` gets the weight `w h`). Both maps take a rational curve to one of the same
    /// degree, exactly.
    #[must_use]
    pub fn rim(&self, n: Vec3, d: f64, start: Vec3, turn: f64, tol: f64) -> Option<Rim> {
        let sweep = turn.abs().min(TAU);
        if sweep.is_nan() || sweep <= 0.0 {
            return None;
        }
        let whole = sweep >= TAU * (1.0 - TURN_ROUNDING);
        let axis = self.axis();
        let centre = self.origin + axis * (start - self.origin).dot(axis);
        let radius = start.distance(centre);
        if radius.is_nan() || radius <= tol {
            return None;
        }
        // the rim's far side is a diameter from `start`, where the circle meets the plane
        if 2.0 * n.cross(axis).length() * radius * (1.0 + self.slope.abs()) <= 0.1 * tol {
            let at = self.angle(start)?;
            let sweep = if whole { TAU } else { sweep };
            let forward = turn > 0.0;
            let interval = if forward {
                [at, at + sweep]
            } else {
                [at - sweep, at]
            };
            return Some(Rim::Circle {
                centre,
                radius,
                interval,
                forward,
            });
        }
        let x = (start - centre) * (1.0 / radius);
        let y = axis.cross(x) * 1.0_f64.copysign(turn);
        let (knots, points) = if whole {
            arcs(0.0, 4)
        } else {
            arcs_between(0.0, sweep)?
        };
        let apex = self.apex();
        let mut homogeneous = Vec::new();
        for ([c, s], w) in points {
            let q = centre + (x * c + y * s) * radius;
            let (p, weight) = match apex {
                None => {
                    let along = n.dot(axis);
                    if along.abs() <= BESIDE {
                        return None;
                    }
                    (q + axis * ((d - n.dot(q)) / along), w)
                }
                Some(a) => {
                    let (reach, height) = (n.dot(q - a), d - n.dot(a));
                    if height.abs() <= tol {
                        return None;
                    }
                    let h = reach / height;
                    if h.is_nan() || h <= BESIDE {
                        return None;
                    }
                    (a + (q - a) * (1.0 / h), w * h)
                }
            };
            homogeneous.push([p.x * weight, p.y * weight, p.z * weight, weight]);
        }
        Some(Rim::Conic { knots, homogeneous })
    }
}

/// Whether the straight edge from `far` to `end` stays an edge with its end moved to `moved`: on
/// the same line within `tol`, still the same way from `far`, and longer than `tol`.
#[must_use]
pub fn slides_along(far: Vec3, end: Vec3, moved: Vec3, tol: f64) -> bool {
    let (was, now) = (end - far, moved - far);
    let (long, left) = (was.length(), now.length());
    long > tol && left > tol && was.dot(now) > 0.0 && was.cross(now).length() <= tol * long
}

/// The least and most height of `points` over the plane `n · x = d` (`n` unit); `None` without
/// points.
#[must_use]
pub fn heights(points: &[Vec3], n: Vec3, d: f64) -> Option<[f64; 2]> {
    let mut over = points.iter().map(|p| n.dot(*p) - d);
    let first = over.next()?;
    Some(over.fold([first, first], |[lo, hi], h| [lo.min(h), hi.max(h)]))
}

/// Four points to look at a face from, the nearest point of the face to each telling how far it
/// goes over and under a plane of unit normal `n` near the box from `low` to `high`: two far off
/// straight over and under the box, which find the face's highest and lowest point, and two near,
/// each off to one side, so that no two of them stand opposite each other about a ball's centre.
#[must_use]
pub fn lookouts(low: Vec3, high: Vec3, n: Vec3) -> [Vec3; 4] {
    let centre = (low + high) * 0.5;
    let size = low.distance(high);
    let square = n.cross(if n.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    });
    // `n` is within 0.9 of square to that axis, so this length is over 0.4.
    let aside = square * (0.5 * size / square.length());
    let (near, far) = (n * size, n * (100.0 * size));
    [
        centre + far,
        centre - far,
        centre + near + aside,
        centre - near + aside,
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers
    use super::*;

    const X: Vec3 = Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    const Y: Vec3 = Vec3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    const Z: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    fn hole() -> RoundWall {
        RoundWall::cylinder(Vec3::new(1.0, 2.0, 0.0), X, Y, 10.0)
    }

    /// The cone `x² + y² = z²`, given 5 above its apex.
    fn cone() -> RoundWall {
        RoundWall::cone(
            Vec3::new(0.0, 0.0, 5.0),
            X,
            Y,
            5.0,
            std::f64::consts::FRAC_PI_4,
        )
    }

    /// 9 points of each quadratic piece of a conic rim.
    fn points(rim: &Rim) -> Vec<Vec3> {
        let Rim::Conic { knots, homogeneous } = rim else {
            panic!("a conic: {rim:?}")
        };
        assert_eq!(knots.len(), homogeneous.len() + 3);
        let mut out = Vec::new();
        for piece in homogeneous.windows(3).step_by(2) {
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let basis = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
                let mut hom = [0.0; 4];
                for (row, b) in piece.iter().zip(basis) {
                    for (h, x) in hom.iter_mut().zip(row) {
                        *h += b * x;
                    }
                }
                out.push(Vec3::new(hom[0] / hom[3], hom[1] / hom[3], hom[2] / hom[3]));
            }
        }
        out
    }

    /// A ruling of the hole meets z = 8 straight below its end at z = 12, and never a plane
    /// along the axis; the cone's through (3, 4, 5) meets z = 2 at two fifths of the way from
    /// the apex, (1.2, 1.6, 2), and not z = -2, on the other nappe.
    #[test]
    fn a_ruling_meets_the_plane_on_the_wall() {
        let p = Vec3::new(11.0, 2.0, 12.0);
        let foot = hole().foot(p, Z, 8.0, 1e-9).unwrap();
        assert!(foot.distance(Vec3::new(11.0, 2.0, 8.0)) < 1e-12, "{foot:?}");
        assert!(hole().foot(p, X, 50.0, 1e-9).is_none());
        let p = Vec3::new(3.0, 4.0, 5.0);
        let foot = cone().foot(p, Z, 2.0, 1e-9).unwrap();
        assert!(foot.distance(Vec3::new(1.2, 1.6, 2.0)) < 1e-12, "{foot:?}");
        assert!(cone().foot(p, Z, -2.0, 1e-9).is_none());
        assert!(cone().foot(p, Z, 0.0, 1e-9).is_none(), "the apex");
    }

    /// Points round the hole: once round is a whole turn either way, half is half of one, and a
    /// run there and back turns by nothing.
    #[test]
    fn a_run_of_points_turns_as_it_goes() {
        let at = |a: f64| {
            let (s, c) = det::sin_cos(a);
            Vec3::new(1.0 + 10.0 * c, 2.0 + 10.0 * s, 12.0)
        };
        let run = |from: f64, to: f64| -> Vec<Vec3> {
            (0..=16)
                .map(|i| at(from + (to - from) * f64::from(i) / 16.0))
                .collect()
        };
        assert_eq!(hole().turn(&run(0.3, 0.3 + TAU), 1e-9), Some(TAU));
        assert_eq!(hole().turn(&run(0.3, 0.3 - TAU), 1e-9), Some(-TAU));
        let half = hole().turn(&run(2.0, 2.0 + TAU / 2.0), 1e-9).unwrap();
        assert!((half - TAU / 2.0).abs() < 1e-12, "{half}");
        let mut back = run(0.0, 1.0);
        back.extend(run(1.0, 0.0));
        assert_eq!(hole().turn(&back, 1e-9), None);
        assert_eq!(
            hole().turn(&[at(0.0), at(2.5)], 1e-9),
            None,
            "too far apart"
        );
    }

    /// Square to the axis the rim is the wall's circle, its angles increasing whichever way the
    /// rim runs.
    #[test]
    fn a_square_plane_cuts_a_circle_on_the_walls_own_axes() {
        let start = Vec3::new(1.0, 12.0, 8.0);
        for (turn, interval) in [
            (TAU, [TAU / 4.0, TAU / 4.0 + TAU]),
            (-1.0, [TAU / 4.0 - 1.0, TAU / 4.0]),
        ] {
            let Some(Rim::Circle {
                centre,
                radius,
                interval: got,
                forward,
            }) = hole().rim(Z, 8.0, start, turn, 1e-6)
            else {
                panic!("a circle for {turn}")
            };
            assert!(centre.distance(Vec3::new(1.0, 2.0, 8.0)) < 1e-12);
            assert!((radius - 10.0).abs() < 1e-12);
            assert_eq!(forward, turn > 0.0);
            assert!(
                (got[0] - interval[0]).abs() < 1e-12 && (got[1] - interval[1]).abs() < 1e-12,
                "{got:?}"
            );
        }
    }

    /// The plane z = 8 + x / 2 cuts the hole in an ellipse, whole or in part: every point is on
    /// both, and it runs from the start through the turn asked for.
    #[test]
    fn a_leaning_plane_cuts_a_cylinder_in_its_ellipse() {
        let len = 1.25_f64.sqrt();
        let (n, d) = (Vec3::new(-0.5 / len, 0.0, 1.0 / len), 8.0 / len);
        let start = Vec3::new(11.0, 2.0, 13.5);
        for turn in [TAU, -TAU, 4.0, -1.0] {
            let rim = hole().rim(n, d, start, turn, 1e-6).unwrap();
            let pts = points(&rim);
            for p in &pts {
                let off = Vec3::new(p.x - 1.0, p.y - 2.0, 0.0).length();
                assert!((off - 10.0).abs() < 1e-9, "{turn}: {p:?}");
                assert!((p.z - 8.0 - p.x / 2.0).abs() < 1e-9, "{turn}: {p:?}");
            }
            let (first, last) = (pts[0], pts[pts.len() - 1]);
            assert!(first.distance(start) < 1e-9, "{turn}: {first:?}");
            let (s, c) = det::sin_cos(turn);
            let end = (1.0 + 10.0 * c, 2.0 + 10.0 * s);
            assert!(
                (last.x - end.0).abs() < 1e-9 && (last.y - end.1).abs() < 1e-9,
                "{turn}: {last:?}"
            );
        }
    }

    /// The plane z = 3 + x / 2 leans less than the cone's side (slope 1), so it cuts the cone in
    /// an ellipse; z = 3 + 2 x leans more, and a whole turn of it runs off to infinity.
    #[test]
    fn a_leaning_plane_cuts_a_cone_in_its_conic() {
        let plane = |slope: f64| {
            let len = (1.0 + slope * slope).sqrt();
            (Vec3::new(-slope / len, 0.0, 1.0 / len), 3.0 / len)
        };
        let (n, d) = plane(0.5);
        // On the cone at y = 0: x = z = 3 + x / 2.
        let start = Vec3::new(6.0, 0.0, 6.0);
        for p in points(&cone().rim(n, d, start, TAU, 1e-6).unwrap()) {
            assert!((p.x * p.x + p.y * p.y - p.z * p.z).abs() < 1e-8, "{p:?}");
            assert!(p.z > 0.0 && (p.z - 3.0 - p.x / 2.0).abs() < 1e-9, "{p:?}");
        }
        let (n, d) = plane(2.0);
        // At x < 0: -x = 3 + 2 x.
        let start = Vec3::new(-1.0, 0.0, 1.0);
        assert!(cone().rim(n, d, start, TAU, 1e-6).is_none());
    }

    #[test]
    fn an_edge_slides_only_along_itself_and_not_past_its_far_end() {
        let at = |z: f64| Vec3::new(3.0, 1.0, z);
        assert!(slides_along(at(0.0), at(12.0), at(8.0), 1e-6));
        assert!(slides_along(at(0.0), at(6.0), at(8.0), 1e-6));
        assert!(!slides_along(at(10.0), at(12.0), at(8.0), 1e-6), "past it");
        assert!(!slides_along(at(8.0), at(12.0), at(8.0), 1e-6), "onto it");
        let aside = Vec3::new(3.1, 1.0, 8.0);
        assert!(!slides_along(at(0.0), at(12.0), aside, 1e-6), "off it");
    }

    #[test]
    fn points_reach_from_their_lowest_to_their_highest_over_a_plane() {
        let at = |z: f64| Vec3::new(5.0, -1.0, z);
        let pts = [at(9.0), at(6.0), at(12.0)];
        assert_eq!(heights(&pts, Z, 8.0), Some([-2.0, 4.0]));
        assert_eq!(heights(&[], Z, 8.0), None);
    }

    /// Round a box 3 x 4 x 12, 13 across: 1300 over and under its middle, and 13 over and under
    /// it, 6.5 aside.
    #[test]
    fn a_face_is_looked_at_from_over_and_under_a_box() {
        for n in [X, Y, Z] {
            let (low, high) = (Vec3::new(1.0, 1.0, 1.0), Vec3::new(4.0, 5.0, 13.0));
            let centre = Vec3::new(2.5, 3.0, 7.0);
            let off = lookouts(low, high, n).map(|p| {
                let w = p - centre;
                (n.dot(w), w.cross(n).length())
            });
            for ((up, aside), (want_up, want_aside)) in
                off.into_iter()
                    .zip([(1300.0, 0.0), (-1300.0, 0.0), (13.0, 6.5), (-13.0, 6.5)])
            {
                assert!((up - want_up).abs() < 1e-9 && (aside - want_aside).abs() < 1e-9);
            }
        }
    }
}
