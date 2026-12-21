//! A rigid motion made of simple motions done together ([`Moves`]): at each instant `t` a
//! point is moved by each step's motion at `t` in turn, so a turn and a slide together roll a
//! wheel, and a turn about a point carried round by another turn is a planet's motion. The paths
//! of such motions are transcendental (trochoids), so a point's path is fitted: a cubic through
//! the exact points, refined until the exact point at the middle and quarters of every span
//! lies within the tolerance of the fit, with the largest distance measured returned.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::traced::{fit, nearest_on_span, parameters};
use super::{add, cross, dot, finite, mul, norm, sub, turn, unit, Motion, Refusal, V};
use crate::eval::geometry::Curve;
use crate::eval::spline::EvalCurve;

/// Samples of a [`Framed`] curve, for its checks and how fast its frame turns.
const FRAME_SAMPLES: usize = 1024;

/// A rigid motion over the fraction `t` from 0 to 1, as the region a polygon sweeps in its
/// plane is built from ([`super::planar`]): [`Moves`], or a [`Framed`] curve.
pub trait Rigid {
    /// `p` moved by the fraction `t` of the motion.
    fn at(&self, p: V, t: f64) -> V;
    /// `p` carried back by the fraction `t`: the point the motion moves onto `p`.
    fn back(&self, p: V, t: f64) -> V;
    /// `p` moved by the fraction `t`, and its velocity there (per unit `t`).
    fn at_with_velocity(&self, p: V, t: f64) -> (V, V);
    /// A bound on how fast it turns, radians per unit `t`.
    fn turn_rate(&self) -> f64;
    /// Whether it keeps every plane square to `n` on itself: every turn about an axis along
    /// `n`, no move along it.
    fn keeps_plane(&self, n: V) -> bool;
}

/// Steps of a [`Moves`] path's first fit.
const FIRST: usize = 32;
/// The most points a path is fitted through.
const MOST: usize = 8192;

/// A rigid motion made of steps done together, from the body's place (`t = 0`) to its end
/// (`t = 1`): at each instant `t`, a point is moved by the first step's motion at `t`, that by
/// the second step's at `t`, and so on. Each step's angle may be any number of turns.
#[derive(Clone, Debug, PartialEq)]
pub struct Moves {
    /// The steps, first done first.
    pub steps: Vec<Motion>,
}

impl Moves {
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

    /// `p` carried back by the fraction `t` of the motion: the point it moves onto `p`, each
    /// step undone in turn from the last.
    #[must_use]
    pub fn back(&self, p: V, t: f64) -> V {
        self.steps.iter().rev().fold(p, |q, m| match *m {
            Motion::Slide { by } => sub(q, mul(by, t)),
            Motion::Turn { point, axis, angle } => match unit(axis) {
                Some(a) => turn(point, a, -angle * t, q),
                None => q,
            },
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => match unit(axis) {
                Some(a) => turn(point, a, -angle * t, sub(q, mul(a, rise * t))),
                None => q,
            },
        })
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

impl Rigid for Moves {
    fn at(&self, p: V, t: f64) -> V {
        Moves::at(self, p, t)
    }
    fn back(&self, p: V, t: f64) -> V {
        Moves::back(self, p, t)
    }
    fn at_with_velocity(&self, p: V, t: f64) -> (V, V) {
        Moves::at_with_velocity(self, p, t)
    }
    /// Each step turns at its own steady rate, so their sum bounds it.
    fn turn_rate(&self) -> f64 {
        self.steps
            .iter()
            .map(|m| match *m {
                Motion::Turn { angle, .. } | Motion::Screw { angle, .. } => angle.abs(),
                Motion::Slide { .. } => 0.0,
            })
            .sum()
    }
    fn keeps_plane(&self, n: V) -> bool {
        let along = |a: V| norm(cross(a, n)) <= 1e-12 * norm(a);
        self.steps.iter().all(|m| match *m {
            Motion::Slide { by } => dot(by, n).abs() <= 1e-12 * norm(by),
            Motion::Turn { axis, .. } => along(axis),
            Motion::Screw { axis, rise, .. } => along(axis) && rise == 0.0,
        })
    }
}

/// A frame carried along a plane curve, the tool drawn in the frame where the curve starts: at
/// the fraction `t` the frame's origin is the curve's point `c` at that fraction of its
/// parameter range, its x axis the curve's unit tangent there, its z axis `up` (square to the
/// curve's plane) and its y axis `up × x`. A point `p` goes to `c(t) + R(φ(t)) (p − c(0))`, `R`
/// the turn about `up` by the angle `φ` the tangent has turned through since the start; its
/// velocity is `c′ + φ′ up × (p(t) − c(t))`, `φ′ = (c′ × c″) · up / |c′|²`.
#[derive(Clone, Debug)]
pub struct Framed {
    curve: EvalCurve,
    range: [f64; 2],
    up: V,
    start: V,
    tangent: V,
    rate: f64,
}

impl Framed {
    /// The frame along the curve of `degree` on `knots` through `points` (each `[x, y, z, w]`,
    /// its weight `w`), with z axis `up`.
    ///
    /// # Errors
    /// [`Refusal::Motion`] for a curve that is malformed, has a weight not above zero, does not
    /// lie in a plane square to `up`, or whose tangent vanishes at one of its samples; for an
    /// `up` of no length.
    pub fn new(
        degree: usize,
        knots: &[f64],
        points: &[[f64; 4]],
        up: V,
    ) -> Result<Framed, Refusal> {
        let up = unit(up).ok_or(Refusal::Motion)?;
        if points.len() <= degree || knots.len() != points.len() + degree + 1 {
            return Err(Refusal::Motion);
        }
        if knots.iter().any(|k| !k.is_finite())
            || points
                .iter()
                .any(|p| !p.iter().all(|x| x.is_finite()) || p[3] <= 0.0)
        {
            return Err(Refusal::Motion);
        }
        let (Some(&r0), Some(&r1)) = (knots.get(degree), knots.get(points.len())) else {
            return Err(Refusal::Motion);
        };
        if r1 <= r0 {
            return Err(Refusal::Motion);
        }
        // in one plane square to `up`: every control point at one height along it
        let first = points.first().ok_or(Refusal::Motion)?;
        let base = [first[0], first[1], first[2]];
        let size = points
            .iter()
            .map(|p| norm(sub([p[0], p[1], p[2]], base)))
            .fold(1.0, f64::max);
        if points
            .iter()
            .any(|p| dot(sub([p[0], p[1], p[2]], base), up).abs() > 1e-9 * size)
        {
            return Err(Refusal::Motion);
        }
        let ctrl = points
            .iter()
            .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
            .collect();
        let curve = EvalCurve::new(degree, knots.to_vec(), ctrl);
        let mut f = Framed {
            curve,
            range: [r0, r1],
            up,
            start: [0.0; 3],
            tangent: [0.0; 3],
            rate: 0.0,
        };
        let (c, d1, _) = f.frame(0.0).ok_or(Refusal::Motion)?;
        f.start = c;
        f.tangent = unit(d1).ok_or(Refusal::Motion)?;
        // the tangent never vanishes, and how fast the frame turns, from samples
        let mut rate = 0.0f64;
        let mut longest = 0.0f64;
        let mut shortest = f64::INFINITY;
        for k in 0..=FRAME_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = k as f64 / FRAME_SAMPLES as f64;
            let (_, d1, d2) = f.frame(t).ok_or(Refusal::Motion)?;
            let l2 = dot(d1, d1);
            longest = longest.max(l2);
            shortest = shortest.min(l2);
            if l2 > 0.0 {
                rate = rate.max(dot(cross(d1, d2), up).abs() / l2);
            }
        }
        if !shortest.is_finite() || shortest <= 1e-18 * longest || !rate.is_finite() {
            return Err(Refusal::Motion);
        }
        f.rate = rate;
        Ok(f)
    }

    /// The curve's point and its first two derivatives per unit `t` at the fraction `t`.
    fn frame(&self, t: f64) -> Option<(V, V, V)> {
        let [r0, r1] = self.range;
        let span = r1 - r0;
        let d = self.curve.derivatives(r0 + span * t.clamp(0.0, 1.0), 2)?;
        let v = |k: usize| d.get(k).map(|p| [p.x, p.y, p.z]);
        Some((v(0)?, mul(v(1)?, span), mul(v(2)?, span * span)))
    }

    /// The cosine and sine of the angle the tangent `d1` has turned through about `up` since
    /// the start.
    fn turned(&self, d1: V) -> Option<(f64, f64)> {
        let x = unit(d1)?;
        Some((dot(self.tangent, x), dot(cross(self.tangent, x), self.up)))
    }

    /// `v` turned about `up` by the angle of cosine `c` and sine `s`.
    fn rotate(&self, v: V, c: f64, s: f64) -> V {
        add(
            add(mul(v, c), mul(cross(self.up, v), s)),
            mul(self.up, dot(self.up, v) * (1.0 - c)),
        )
    }
}

impl Rigid for Framed {
    fn at(&self, p: V, t: f64) -> V {
        let Some((c, d1, _)) = self.frame(t) else {
            return p;
        };
        let Some((cs, sn)) = self.turned(d1) else {
            return p;
        };
        add(c, self.rotate(sub(p, self.start), cs, sn))
    }
    fn back(&self, p: V, t: f64) -> V {
        let Some((c, d1, _)) = self.frame(t) else {
            return p;
        };
        let Some((cs, sn)) = self.turned(d1) else {
            return p;
        };
        add(self.start, self.rotate(sub(p, c), cs, -sn))
    }
    fn at_with_velocity(&self, p: V, t: f64) -> (V, V) {
        let Some((c, d1, d2)) = self.frame(t) else {
            return (p, [0.0; 3]);
        };
        let Some((cs, sn)) = self.turned(d1) else {
            return (p, [0.0; 3]);
        };
        let q = add(c, self.rotate(sub(p, self.start), cs, sn));
        let l2 = dot(d1, d1);
        let omega = if l2 > 0.0 {
            dot(cross(d1, d2), self.up) / l2
        } else {
            0.0
        };
        (q, add(d1, mul(cross(self.up, sub(q, c)), omega)))
    }
    fn turn_rate(&self) -> f64 {
        self.rate
    }
    fn keeps_plane(&self, n: V) -> bool {
        norm(cross(n, self.up)) <= 1e-12 * norm(n)
    }
}

/// The tolerance a body's path under `moves` is fitted to: a ten-millionth of the larger of the
/// body's size (`radius` about `p`) and how far `p` gets from where it starts (its ends and the
/// middle of the motion), and at least a ten-millionth.
#[must_use]
pub fn tolerance(moves: &dyn Rigid, p: V, radius: f64) -> f64 {
    let mut size = radius;
    for t in [0.25, 0.5, 0.75, 1.0] {
        size = size.max(norm(sub(moves.at(p, t), p)));
    }
    1e-7 * size.max(1.0)
}

/// The path of `p` under `moves`, fitted: a cubic through the exact points at even fractions of
/// the motion, doubled until the exact point at the middle and both quarters of every span lies
/// within `tolerance` of the fit's span. The curve and the largest distance measured.
///
/// # Errors
/// [`Refusal::Motion`] for a motion that does not move `p` or whose path does not fit within
/// the tolerance on [`MOST`] points.
pub fn path(moves: &Moves, p: V, tolerance: f64) -> Result<(Curve, f64), Refusal> {
    let moves = moves.checked()?;
    if norm(sub(moves.at(p, 1.0), p)) <= tolerance && norm(sub(moves.at(p, 0.5), p)) <= tolerance {
        return Err(Refusal::Motion);
    }
    let mut n = FIRST;
    while n <= MOST {
        #[allow(clippy::cast_precision_loss)] // counts far below 2^52
        let at = |k: f64| moves.at(p, k / n as f64);
        #[allow(clippy::cast_precision_loss)]
        let pts: Vec<V> = (0..=n).map(|k| at(k as f64)).collect();
        let (knots, ctrl) = fit(&pts).ok_or(Refusal::Motion)?;
        let params = parameters(&pts).ok_or(Refusal::Motion)?;
        let mut worst = 0.0f64;
        for k in 0..n {
            let span = [
                *params.get(k).ok_or(Refusal::Motion)?,
                *params.get(k + 1).ok_or(Refusal::Motion)?,
            ];
            for f in [0.25, 0.5, 0.75] {
                #[allow(clippy::cast_precision_loss)]
                let q = at(k as f64 + f);
                let e = nearest_on_span(&knots, &ctrl, span, q).ok_or(Refusal::Motion)?;
                worst = worst.max(e);
            }
        }
        if worst <= tolerance {
            return Ok((
                Curve::Spline {
                    knots,
                    points: ctrl,
                },
                worst,
            ));
        }
        n = n.saturating_mul(2);
    }
    Err(Refusal::Motion)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // the tolerance is taken of the checked moves, as every caller checks them first
        assert_eq!(
            tolerance(&long, [5.0, 0.0, 0.0], 1.0),
            tolerance(&unit_moves, [5.0, 0.0, 0.0], 1.0)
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
