//! A rigid motion made of simple motions done together ([`Moves`]): at each instant `t` a
//! point is moved by each step's motion at `t` in turn, so a turn and a slide together roll a
//! wheel, and a turn about a point carried round by another turn is a planet's motion. The paths
//! of such motions are transcendental (trochoids), so a point's path is fitted: cubic pieces
//! through its exact points and velocities, halved until a bound from the motion's fourth
//! derivative, not samples, holds them within the tolerance.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::{add, cross, finite, mul, norm, sub, turn, unit, Motion, Refusal, V};
use crate::eval::geometry::Curve;

/// The pieces a [`Moves`] path is first fitted in.
const FIRST: usize = 8;
/// The most pieces.
const MOST: usize = 8192;

/// A rigid motion made of steps done together, from the body's place (`t = 0`) to its end
/// (`t = 1`): at each instant `t`, a point is moved by the first step's motion at `t`, that by
/// the second step's at `t`, and so on. Each step's angle may be any number of turns.
#[derive(Clone, Debug, PartialEq)]
pub struct Moves {
    /// The steps, first done first.
    pub steps: Vec<Motion>,
}

/// Bounds on a rigid motion over a stretch of it, holding at every instant of the stretch: per
/// unit of the motion's fraction for the speeds, and per its square for the acceleration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The speed of a point.
    pub speed: f64,
    /// The acceleration of a point.
    pub acceleration: f64,
    /// The rate the body turns at, radians.
    pub turn: f64,
}

impl Moves {
    /// Bounds over the stretch from `t0` to `t1` on the points of the body that start within
    /// `radius` of `p` ([`Moves::derivatives`]).
    #[must_use]
    pub fn bounds(&self, p: V, radius: f64, t0: f64, t1: f64) -> Bounds {
        let [speed, acceleration, _, _] = self.derivatives(p, radius, t0, t1);
        let turn = self
            .steps
            .iter()
            .map(|m| match *m {
                Motion::Turn { angle, .. } | Motion::Screw { angle, .. } => angle.abs(),
                Motion::Slide { .. } => 0.0,
            })
            .sum();
        Bounds {
            speed,
            acceleration,
            turn,
        }
    }

    /// The most the first four derivatives, by the motion's fraction, of the place of any point
    /// of the body that starts within `radius` of `p` come to over the stretch from `t0` to `t1`.
    ///
    /// Step by step, for a disc that holds where the steps so far have brought those points at
    /// any instant of the stretch: a slide adds its velocity to the first; a turn at the rate `w`
    /// about an axis at most `r` from the disc's points carries the `m`th derivative so far into
    /// the `n`th `C(n, m) wⁿ⁻ᵐ` times over, and the point itself, `r` from the axis, `wⁿ` times
    /// over. The disc's centre is where `p` is at the stretch's middle, so over half the stretch
    /// `h` a turn widens it by `w h` times the centre's distance from the axis, and a slide by
    /// the slide's length times `h`.
    #[must_use]
    pub fn derivatives(&self, p: V, radius: f64, t0: f64, t1: f64) -> [f64; 4] {
        let (m, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0).abs());
        let (mut q, mut r) = (p, radius);
        let mut d = [0.0f64; 4];
        for step in &self.steps {
            if let Motion::Turn { point, axis, angle }
            | Motion::Screw {
                point, axis, angle, ..
            } = *step
            {
                if let Some(a) = unit(axis) {
                    let w = angle.abs();
                    let arm = norm(cross(a, sub(q, point)));
                    let (far, [d1, d2, d3, d4]) = (arm + r, d);
                    let (w2, w3) = (w * w, w * w * w);
                    d = [
                        d1 + w * far,
                        d2 + 2.0 * w * d1 + w2 * far,
                        d3 + 3.0 * w * d2 + 3.0 * w2 * d1 + w3 * far,
                        d4 + 4.0 * w * d3 + 6.0 * w2 * d2 + 4.0 * w3 * d1 + w3 * w * far,
                    ];
                    r += w * h * arm;
                }
            }
            let along = match *step {
                Motion::Slide { by } => norm(by),
                Motion::Screw { rise, .. } => rise.abs(),
                Motion::Turn { .. } => 0.0,
            };
            d[0] += along;
            r += along * h;
            q = step.at(q, m);
        }
        d
    }

    /// The motion, its numbers finite and each turn's and screw's axis made unit length (an
    /// axis may be given at any length but zero, as for [`Motion`]: [`Motion::at`] turns about
    /// a unit axis, and a screw's rise is along it).
    ///
    /// # Errors
    /// [`Refusal::Motion`] for no steps, a number not finite or an axis of no length.
    pub fn checked(&self) -> Result<Moves, Refusal> {
        if self.steps.is_empty() {
            return Err(Refusal::Motion);
        }
        let steps = self
            .steps
            .iter()
            .map(|m| match *m {
                Motion::Slide { by } => finite(by).then_some(Motion::Slide { by }),
                Motion::Turn { point, axis, angle } => {
                    let axis = unit(axis).filter(|_| finite(point) && angle.is_finite())?;
                    Some(Motion::Turn { point, axis, angle })
                }
                Motion::Screw {
                    point,
                    axis,
                    angle,
                    rise,
                } => {
                    let axis = unit(axis)
                        .filter(|_| finite(point) && angle.is_finite() && rise.is_finite())?;
                    Some(Motion::Screw {
                        point,
                        axis,
                        angle,
                        rise,
                    })
                }
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(Refusal::Motion)?;
        Ok(Moves { steps })
    }

    /// `p` moved by the fraction `t` of the motion.
    #[must_use]
    pub fn at(&self, p: V, t: f64) -> V {
        self.steps.iter().fold(p, |q, m| m.at(q, t))
    }

    /// The largest number the steps are given by: how far their axes and slides reach, together.
    pub(super) fn largest(&self) -> f64 {
        self.steps
            .iter()
            .map(|m| match *m {
                Motion::Slide { by } => norm(by),
                Motion::Turn { point, .. } => norm(point),
                Motion::Screw { point, rise, .. } => norm(point) + rise.abs(),
            })
            .sum()
    }

    /// `p` moved by the fraction `t` of the motion, and its velocity there (per unit `t`): each
    /// step carries the velocity so far by its turn and adds its own.
    #[must_use]
    pub fn at_with_velocity(&self, p: V, t: f64) -> (V, V) {
        let mut q = p;
        let mut dq = [0.0; 3];
        for m in &self.steps {
            match *m {
                Motion::Slide { by } => {
                    q = add(q, mul(by, t));
                    dq = add(dq, by);
                }
                Motion::Turn { point, axis, angle } => {
                    let Some(a) = unit(axis) else {
                        continue;
                    };
                    q = turn(point, a, angle * t, q);
                    dq = add(
                        turn([0.0; 3], a, angle * t, dq),
                        mul(cross(a, sub(q, point)), angle),
                    );
                }
                Motion::Screw {
                    point,
                    axis,
                    angle,
                    rise,
                } => {
                    let Some(a) = unit(axis) else {
                        continue;
                    };
                    q = add(turn(point, a, angle * t, q), mul(a, rise * t));
                    dq = add(
                        add(
                            turn([0.0; 3], a, angle * t, dq),
                            mul(cross(a, sub(q, point)), angle),
                        ),
                        mul(a, rise),
                    );
                }
            }
        }
        (q, dq)
    }
}

/// The tolerance a body's path under `moves` is fitted to: a ten-millionth of the larger of the
/// body's size (`radius` about `p`) and how far `p` gets from where it starts (its ends and the
/// middle of the motion), and at least a ten-millionth.
#[must_use]
pub fn tolerance(moves: &Moves, p: V, radius: f64) -> f64 {
    // unchecked moves are refused where they are used; their tolerance is the least
    let Ok(moves) = moves.checked() else {
        return 1e-7 * radius.max(1.0);
    };
    let mut size = radius;
    for t in [0.25, 0.5, 0.75, 1.0] {
        size = size.max(norm(sub(moves.at(p, t), p)));
    }
    1e-7 * size.max(1.0)
}

/// The path of `p` under `moves`, fitted: cubic pieces that meet with one tangent, each through
/// the exact points and velocities at the ends of its stretch of the motion. The curve, by the
/// motion's fraction, and a bound on its distance from the exact path at the same fraction: a
/// cubic through the ends and end velocities of a stretch `h` long is nowhere further from the
/// path than `h⁴ / 384` times the most its fourth derivative comes to there
/// ([`Moves::derivatives`]). Each stretch is halved until that is within `tolerance`.
///
/// # Errors
/// [`Refusal::Motion`] for a motion that moves `p` nowhere further than `tolerance` or whose path
/// does not fit within it on [`MOST`] pieces.
pub fn path(moves: &Moves, p: V, tolerance: f64) -> Result<(Curve, f64), Refusal> {
    let moves = moves.checked()?;
    let (first, _) = moves.at_with_velocity(p, 0.0);
    let mut knots = vec![0.0; 4];
    let mut points = vec![first];
    let mut last = first;
    let mut worst = 0.0f64;
    #[allow(clippy::cast_precision_loss)] // a small count
    let mut todo: Vec<[f64; 2]> = (0..FIRST)
        .rev()
        .map(|k| [k as f64 / FIRST as f64, (k + 1) as f64 / FIRST as f64])
        .collect();
    while let Some([a, b]) = todo.pop() {
        let h = b - a;
        let [_, _, _, fourth] = moves.derivatives(p, 0.0, a, b);
        let off = fourth * h * h * h * h / 384.0;
        // not `off > tolerance`: a bound that is not a number is not within it
        let fits = off <= tolerance;
        if !fits {
            if points.len() + 2 * todo.len() > 2 * MOST {
                return Err(Refusal::Motion);
            }
            let m = 0.5 * (a + b);
            todo.push([m, b]);
            todo.push([a, m]);
            continue;
        }
        worst = worst.max(off);
        let ((qa, va), (qb, vb)) = (moves.at_with_velocity(p, a), moves.at_with_velocity(p, b));
        // the point two pieces meet at is the mean of those either side, not a control point
        points.push(add(qa, mul(va, h / 3.0)));
        points.push(sub(qb, mul(vb, h / 3.0)));
        knots.extend([b, b]);
        last = qb;
    }
    points.push(last);
    knots.extend([1.0, 1.0]);
    // the curve lies among its control points
    if points.iter().all(|q| norm(sub(*q, first)) <= tolerance) {
        return Err(Refusal::Motion);
    }
    Ok((Curve::Spline { knots, points }, worst))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// The bounds over a stretch hold at every instant of it for points anywhere within the
    /// radius: the first four derivatives by differences of the points' places, for a slide, a
    /// screw and two turns done together.
    #[test]
    fn the_bounds_hold_over_the_stretch() {
        let moves = Moves {
            steps: vec![
                Motion::Turn {
                    point: [1.0, 2.0, 0.0],
                    axis: [0.0, 0.0, 1.0],
                    angle: -9.0,
                },
                Motion::Slide {
                    by: [3.0, -1.0, 2.0],
                },
                Motion::Screw {
                    point: [0.0, -4.0, 1.0],
                    axis: [0.0, 1.0, 0.0],
                    angle: 5.0,
                    rise: 2.0,
                },
                Motion::Turn {
                    point: [-3.0, 0.0, 0.0],
                    axis: [0.6, 0.0, 0.8],
                    angle: 4.0,
                },
            ],
        }
        .checked()
        .unwrap();
        let p = [0.5, 1.0, -1.0];
        for radius in [0.0, 1.5] {
            for (t0, t1) in [(0.0, 1.0), (0.2, 0.3), (0.7, 0.701)] {
                let of = moves.bounds(p, radius, t0, t1);
                let ds = moves.derivatives(p, radius, t0, t1);
                assert_eq!([of.speed, of.acceleration], [ds[0], ds[1]]);
                let mut most = [0.0f64; 4];
                for k in 0..=40 {
                    let t = t0 + (t1 - t0) * f64::from(k) / 40.0;
                    for a in 0..12 {
                        let a = f64::from(a) * 0.55;
                        let d = [det::cos(a) * 0.6, det::sin(a), det::cos(a) * 0.8];
                        let q = add(p, mul(d, radius));
                        let h = 1e-3;
                        // central differences at five places, each good to some h² of itself
                        let x = |j: i32| moves.at(q, t + h * f64::from(j));
                        let sum = |w: [f64; 5]| {
                            (-2..=2)
                                .zip(w)
                                .fold([0.0; 3], |s, (j, w)| add(s, mul(x(j), w)))
                        };
                        for (m, (w, by)) in most.iter_mut().zip([
                            ([0.0, -0.5, 0.0, 0.5, 0.0], h),
                            ([0.0, 1.0, -2.0, 1.0, 0.0], h * h),
                            ([-0.5, 1.0, 0.0, -1.0, 0.5], h * h * h),
                            ([1.0, -4.0, 6.0, -4.0, 1.0], h * h * h * h),
                        ]) {
                            *m = m.max(norm(sum(w)) / by);
                        }
                    }
                }
                for (m, d) in most.iter().zip(ds) {
                    assert!(*m <= d * (1.0 + 1e-3), "{most:?} {ds:?}");
                }
                assert!((of.turn - 18.0).abs() <= 1e-12);
            }
        }
    }

    /// A point turned 128 whole turns, 0.2 from the axis, while slid 25 along it or
    /// square to it: a tight curl.
    /// Every 1/128 of the motion it is back on a straight line, which a path judged by points
    /// at even fractions once took for the whole of it. At every instant the fit is within its
    /// tolerance of the point.
    #[test]
    fn a_tight_curl_is_not_taken_for_a_line() {
        for by in [[0.0, 0.0, 25.0], [25.0, 0.0, 0.0]] {
            let moves = Moves {
                steps: vec![
                    Motion::Turn {
                        point: [0.0; 3],
                        axis: [0.0, 0.0, 1.0],
                        angle: 256.0 * core::f64::consts::PI,
                    },
                    Motion::Slide { by },
                ],
            };
            let (curve, error) = path(&moves, [0.2, 0.0, 0.0], 1e-6).unwrap();
            assert!(error <= 1e-6, "{error}");
            let Curve::Spline { knots, points } = &curve else {
                panic!("a spline");
            };
            for k in 0..=20_011 {
                let t = f64::from(k) / 20_011.0;
                let q = super::super::traced::spline_at(knots, points, t).unwrap();
                let off = norm(sub(q, moves.at([0.2, 0.0, 0.0], t)));
                assert!(off <= error + 1e-12, "{t}: {off} {error}");
            }
        }
    }

    /// Two whole turns bring a point back to where it was at the start, the middle and the end:
    /// it is moved all the same. One on the axis is not.
    #[test]
    fn two_whole_turns_move_a_point_off_the_axis_only() {
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: 4.0 * core::f64::consts::PI,
            }],
        };
        assert!(path(&moves, [3.0, 0.0, 0.0], 1e-7).is_ok());
        assert_eq!(
            path(&moves, [0.0, 0.0, 2.0], 1e-7).err(),
            Some(Refusal::Motion)
        );
    }

    /// A point turned half a turn about z while slid 25 along x (brep-bench
    /// swept/ball-turned-while-slid's centre): a curtate trochoid, fitted within its tolerance,
    /// its ends exact, and its length the bench's `∫₀¹ √(625 − 250π sin πt + 25π²) dt`.
    #[test]
    fn a_rolling_point_s_path_fits_its_trochoid() {
        let moves = Moves {
            steps: vec![
                Motion::Turn {
                    point: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    angle: core::f64::consts::PI,
                },
                Motion::Slide {
                    by: [25.0, 0.0, 0.0],
                },
            ],
        };
        let (curve, error) = path(&moves, [5.0, 0.0, 0.0], 1e-7).unwrap();
        assert!(error <= 1e-7, "{error}");
        let Curve::Spline { knots, points } = &curve else {
            panic!("a spline");
        };
        let first = points[0];
        let last = points[points.len() - 1];
        assert!(norm(sub(first, [5.0, 0.0, 0.0])) <= 1e-12, "{first:?}");
        assert!(norm(sub(last, [20.0, 0.0, 0.0])) <= 1e-9, "{last:?}");
        // its length by dense chords
        let (a, b) = (knots[0], knots[knots.len() - 1]);
        let mut length = 0.0;
        let mut prev = first;
        for i in 1..=200_000 {
            let s = a + (b - a) * f64::from(i) / 200_000.0;
            let q = super::super::traced::spline_at(knots, points, s).unwrap();
            length += norm(sub(q, prev));
            prev = q;
        }
        assert!((length - 18.187_140_112_880_417).abs() <= 1e-6, "{length}");
    }

    /// The rolling point's moves with the turn's axis given at length 2: checked, the axis is
    /// unit, so (5, 0, 0) is half turned (a quarter turn) and half slid at t = 0.5, (12.5, 5, 0),
    /// not turned twice as far; and the path is the unit axis's, point for point.
    #[test]
    fn an_axis_of_any_length_turns_as_its_unit_axis() {
        let rolling = |axis: V| Moves {
            steps: vec![
                Motion::Turn {
                    point: [0.0; 3],
                    axis,
                    angle: core::f64::consts::PI,
                },
                Motion::Slide {
                    by: [25.0, 0.0, 0.0],
                },
            ],
        };
        let long = rolling([0.0, 0.0, 2.0]).checked().unwrap();
        let q = long.at([5.0, 0.0, 0.0], 0.5);
        assert!(norm(sub(q, [12.5, 5.0, 0.0])) <= 1e-12, "{q:?}");
        let unit_moves = rolling([0.0, 0.0, 1.0]).checked().unwrap();
        assert_eq!(long, unit_moves);
        let (a, _) = path(&rolling([0.0, 0.0, 2.0]), [5.0, 0.0, 0.0], 1e-7).unwrap();
        let (b, _) = path(&rolling([0.0, 0.0, 1.0]), [5.0, 0.0, 0.0], 1e-7).unwrap();
        assert_eq!(a, b);
        assert_eq!(
            tolerance(&rolling([0.0, 0.0, 2.0]), [5.0, 0.0, 0.0], 1.0),
            tolerance(&rolling([0.0, 0.0, 1.0]), [5.0, 0.0, 0.0], 1.0)
        );
    }

    /// A screw's axis is made unit too, so its rise is along the unit axis.
    #[test]
    fn a_screw_s_axis_of_any_length_rises_as_its_unit_axis() {
        let screw = |axis: V| Moves {
            steps: vec![Motion::Screw {
                point: [0.0; 3],
                axis,
                angle: core::f64::consts::PI,
                rise: 3.0,
            }],
        };
        let long = screw([0.0, 0.0, 5.0]).checked().unwrap();
        assert_eq!(long, screw([0.0, 0.0, 1.0]).checked().unwrap());
    }

    /// An axis of no length, or not finite, is refused, as is a number not finite.
    #[test]
    fn an_axis_of_no_length_or_not_finite_is_refused() {
        for axis in [[0.0; 3], [f64::NAN, 0.0, 1.0], [0.0, f64::INFINITY, 1.0]] {
            let turn = Moves {
                steps: vec![Motion::Turn {
                    point: [0.0; 3],
                    axis,
                    angle: 1.0,
                }],
            };
            assert_eq!(turn.checked(), Err(Refusal::Motion), "{axis:?}");
            let screw = Moves {
                steps: vec![Motion::Screw {
                    point: [0.0; 3],
                    axis,
                    angle: 1.0,
                    rise: 1.0,
                }],
            };
            assert_eq!(screw.checked(), Err(Refusal::Motion), "{axis:?}");
        }
        let nan_angle = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: f64::NAN,
            }],
        };
        assert_eq!(nan_angle.checked(), Err(Refusal::Motion));
    }
}
