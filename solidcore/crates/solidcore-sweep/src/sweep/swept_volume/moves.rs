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
use super::{add, cross, finite, mul, norm, sub, turn, unit, Motion, Refusal, V};
use crate::eval::geometry::Curve;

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
