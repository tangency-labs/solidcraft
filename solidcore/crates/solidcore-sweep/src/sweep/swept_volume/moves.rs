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

    /// The motion checked ([`Moves::checked`]), as the [`Rigid`] motion the region a polygon
    /// sweeps is built under: only checked moves are one, so its numbers are finite and its
    /// axes unit.
    ///
    /// # Errors
    /// As [`Moves::checked`].
    pub fn rigid(&self) -> Result<CheckedMoves, Refusal> {
        Ok(CheckedMoves(self.checked()?))
    }

    /// `p` moved by the fraction `t` of the motion. Each turn's and screw's axis is taken at
    /// unit length (one of no length is no turn), as [`Moves::back`] and
    /// [`Moves::at_with_velocity`] take it, so the three agree on unchecked moves too.
    #[must_use]
    pub fn at(&self, p: V, t: f64) -> V {
        self.steps.iter().fold(p, |q, m| match *m {
            Motion::Slide { .. } => m.at(q, t),
            Motion::Turn { point, axis, angle } => match unit(axis) {
                Some(axis) => Motion::Turn { point, axis, angle }.at(q, t),
                None => q,
            },
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => match unit(axis) {
                Some(axis) => Motion::Screw {
                    point,
                    axis,
                    angle,
                    rise,
                }
                .at(q, t),
                None => q,
            },
        })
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

/// [`Moves`] checked ([`Moves::rigid`]): its numbers finite, its axes unit. Only these are a
/// [`Rigid`] motion, so unchecked moves never reach the region's build.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckedMoves(Moves);

impl CheckedMoves {
    /// The checked moves.
    #[must_use]
    pub fn moves(&self) -> &Moves {
        &self.0
    }
}

impl Rigid for CheckedMoves {
    fn at(&self, p: V, t: f64) -> V {
        self.0.at(p, t)
    }
    fn back(&self, p: V, t: f64) -> V {
        self.0.back(p, t)
    }
    fn at_with_velocity(&self, p: V, t: f64) -> (V, V) {
        self.0.at_with_velocity(p, t)
    }
    /// Each step turns at its own steady rate, so their sum bounds it.
    fn turn_rate(&self) -> f64 {
        self.0
            .steps
            .iter()
            .map(|m| match *m {
                Motion::Turn { angle, .. } | Motion::Screw { angle, .. } => angle.abs(),
                Motion::Slide { .. } => 0.0,
            })
            .sum()
    }
    fn keeps_plane(&self, n: V) -> bool {
        let along = |a: V| norm(cross(a, n)) <= 1e-12 * norm(a);
        self.0.steps.iter().all(|m| match *m {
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
    /// [`Refusal::Motion`] for a curve that is malformed (its knots decreasing among them), has
    /// a weight not above zero, does not lie in a plane square to `up`, or whose tangent
    /// vanishes anywhere or cannot be shown not to ([`tangent_never_vanishes`]); for an `up` of
    /// no length.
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
        if knots.windows(2).any(|w| matches!(w, [a, b] if b < a)) {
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
        // the tangent never vanishes anywhere, not only at the samples below
        let homogeneous: Vec<[f64; 4]> = points
            .iter()
            .map(|p| {
                let w = p[3];
                [
                    (p[0] - base[0]) * w,
                    (p[1] - base[1]) * w,
                    (p[2] - base[2]) * w,
                    w,
                ]
            })
            .collect();
        if !tangent_never_vanishes(&curve, degree, knots, &homogeneous) {
            return Err(Refusal::Motion);
        }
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

/// The most samples of one knot span [`tangent_never_vanishes`] takes.
const MOST_SPAN_SAMPLES: usize = 4096;

/// Whether the tangent of `curve` (of `degree` on `knots`, its homogeneous control points
/// `homogeneous`, each `[x w, y w, z w, w]` about a point near the curve) is nowhere zero: shown,
/// not sampled. On a knot span, `c′ = g / w²` with `g = w A′ − w′ A` (`A` the curve's homogeneous
/// point), and `g′ = w A″ − w″ A`, so `|g′| ≤ L = max w · max |A″| + max |w″| · max |A|`, each
/// bounded by its control points on the span (a B-spline lies in its control points' hull, its
/// derivatives' control points the scaled differences). Between samples `h` apart where `|g|` is
/// at least `w_min² |c′|`, `|g|` stays above zero when the two sum to more than `h L`; samples are
/// doubled up to [`MOST_SPAN_SAMPLES`] until every pair does. A tangent that vanishes anywhere
/// fails at every count, so the curve is refused rather than carrying the tool unmoved there.
fn tangent_never_vanishes(
    curve: &EvalCurve,
    degree: usize,
    knots: &[f64],
    homogeneous: &[[f64; 4]],
) -> bool {
    let p = degree;
    #[allow(clippy::cast_precision_loss)] // small degrees
    let pf = p as f64;
    let diff = |a: [f64; 4], b: [f64; 4], k: f64| -> [f64; 4] {
        [
            (b[0] - a[0]) * k,
            (b[1] - a[1]) * k,
            (b[2] - a[2]) * k,
            (b[3] - a[3]) * k,
        ]
    };
    // the first derivative's control points, then the second's (zero where a knot interval
    // closes up: no span uses those)
    let derived = |pts: &[[f64; 4]], order: f64, shift: usize| -> Vec<[f64; 4]> {
        pts.windows(2)
            .enumerate()
            .map(|(i, w)| {
                let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                    return [0.0; 4];
                };
                let lo = knots.get(i + shift).copied().unwrap_or(0.0);
                let hi = knots.get(i + p + 1).copied().unwrap_or(0.0);
                if hi > lo {
                    diff(a, b, order / (hi - lo))
                } else {
                    [0.0; 4]
                }
            })
            .collect()
    };
    let first = derived(homogeneous, pf, 1);
    let second = if p >= 2 {
        derived(&first, pf - 1.0, 2)
    } else {
        Vec::new()
    };
    let length = |v: &[f64; 4]| norm([v[0], v[1], v[2]]);
    for j in p..homogeneous.len() {
        let (Some(&a), Some(&b)) = (knots.get(j), knots.get(j + 1)) else {
            return false;
        };
        if b <= a {
            continue;
        }
        let Some(pts) = homogeneous.get(j - p..=j) else {
            return false;
        };
        let w_min = pts.iter().map(|q| q[3]).fold(f64::INFINITY, f64::min);
        let w_max = pts.iter().map(|q| q[3]).fold(0.0, f64::max);
        let a_max = pts.iter().map(length).fold(0.0, f64::max);
        let (a2_max, w2_max) = match second.get(j.saturating_sub(p)..j.saturating_sub(1)) {
            Some(r) if p >= 2 => (
                r.iter().map(length).fold(0.0, f64::max),
                r.iter().map(|q| q[3].abs()).fold(0.0, f64::max),
            ),
            _ if p < 2 => (0.0, 0.0),
            _ => return false,
        };
        let bound = w_max * a2_max + w2_max * a_max;
        if !(bound.is_finite() && w_min > 0.0) {
            return false;
        }
        // |g| from below at `u`: w_min² |c′(u)|, its right end taken just inside the span
        let lower = |u: f64| -> Option<f64> {
            let d = curve.derivatives(u, 1)?;
            let v = d.get(1)?;
            Some(w_min * w_min * norm([v.x, v.y, v.z]))
        };
        let inside = b - 1e-12 * (b - a);
        let mut count = 16usize;
        let shown = loop {
            #[allow(clippy::cast_precision_loss)] // counts far below 2^52
            let h = (b - a) / count as f64;
            #[allow(clippy::cast_precision_loss)]
            let at = |k: usize| if k == count { inside } else { a + h * k as f64 };
            let values: Option<Vec<f64>> = (0..=count).map(|k| lower(at(k))).collect();
            let Some(values) = values else {
                break false;
            };
            let ok = values
                .windows(2)
                .all(|w| matches!(w, [x, y] if x + y > 1.000_001 * h * bound && x + y > 0.0));
            if ok {
                break true;
            }
            if count >= MOST_SPAN_SAMPLES {
                break false;
            }
            count *= 2;
        };
        if !shown {
            return false;
        }
    }
    true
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
        // the tolerance is taken of the checked moves: only they are a rigid motion
        let (long_rigid, unit_rigid) = (
            rolling([0.0, 0.0, 2.0]).rigid().unwrap(),
            rolling([0.0, 0.0, 1.0]).rigid().unwrap(),
        );
        assert_eq!(
            tolerance(&long_rigid, [5.0, 0.0, 0.0], 1.0),
            tolerance(&unit_rigid, [5.0, 0.0, 0.0], 1.0)
        );
    }

    /// Unchecked moves with an axis of length 2: `at` takes the axis at unit length, as `back`
    /// and `at_with_velocity` do, so `back` undoes `at` and they agree with the checked moves.
    #[test]
    fn at_and_back_are_inverses_on_unchecked_moves() {
        let moves = Moves {
            steps: vec![
                Motion::Turn {
                    point: [1.0, 2.0, 0.0],
                    axis: [0.0, 0.0, 2.0],
                    angle: 2.5,
                },
                Motion::Screw {
                    point: [0.0, -1.0, 0.0],
                    axis: [0.0, 0.0, -3.0],
                    angle: 1.25,
                    rise: 0.75,
                },
                Motion::Slide {
                    by: [4.0, -1.0, 0.5],
                },
            ],
        };
        let checked = moves.checked().unwrap();
        let p = [5.0, 0.5, -2.0];
        for t in [0.0, 0.3, 0.5, 0.9, 1.0] {
            let q = moves.at(p, t);
            assert!(norm(sub(q, checked.at(p, t))) <= 1e-12, "{t}");
            assert!(norm(sub(moves.back(q, t), p)) <= 1e-12, "{t}");
            let (qv, _) = moves.at_with_velocity(p, t);
            assert!(norm(sub(qv, q)) <= 1e-12, "{t}");
        }
    }

    /// A quarter circle as a rational quadratic, its middle control point at the corner.
    fn quarter(knots: &[f64]) -> Result<Framed, Refusal> {
        let w = core::f64::consts::FRAC_1_SQRT_2;
        Framed::new(
            2,
            knots,
            &[
                [10.0, 0.0, 0.0, 1.0],
                [10.0, 10.0, 0.0, w],
                [0.0, 10.0, 0.0, 1.0],
            ],
            [0.0, 0.0, 1.0],
        )
    }

    /// Knots that decrease are refused, not evaluated.
    #[test]
    fn decreasing_knots_are_refused() {
        assert!(quarter(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).is_ok());
        assert_eq!(
            quarter(&[0.0, 0.5, 0.0, 1.0, 1.0, 1.0]).err(),
            Some(Refusal::Motion)
        );
        assert_eq!(
            quarter(&[0.0, 0.0, 0.0, 1.0, 1.0, 0.5]).err(),
            Some(Refusal::Motion)
        );
    }

    /// A cubic whose tangent vanishes at a cusp between the samples (at `u = 0.5 + 1/3000`,
    /// no multiple of 1/1024) is refused: the frame would turn half a turn there at once.
    /// The same curve with its cusp smoothed away is carried.
    #[test]
    fn a_tangent_that_vanishes_between_samples_is_refused() {
        // c(u) = (s³, s², 0), s = u − u₀, c′(u₀) = 0: a cusp at u₀
        let u0 = 0.5 + 1.0 / 3000.0;
        // the power form on [0, 1] as Bézier control points: c(u) = Σ B_k(u) P_k
        let bezier = |c: [[f64; 4]; 2]| -> Vec<[f64; 4]> {
            // each coordinate a cubic a + b u + c u² + d u³ in Bézier form
            let cp = |[a, b, c2, d]: [f64; 4]| {
                [a, a + b / 3.0, a + 2.0 * b / 3.0 + c2 / 3.0, a + b + c2 + d]
            };
            let (x, y) = (cp(c[0]), cp(c[1]));
            (0..4).map(|k| [x[k], y[k], 0.0, 1.0]).collect()
        };
        // s³ = −u₀³ + 3u₀² u − 3u₀ u² + u³, s² = u₀² − 2u₀ u + u²
        let cusp = bezier([
            [-u0 * u0 * u0, 3.0 * u0 * u0, -3.0 * u0, 1.0],
            [u0 * u0, -2.0 * u0, 1.0, 0.0],
        ]);
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        assert_eq!(
            Framed::new(3, &knots, &cusp, [0.0, 0.0, 1.0]).err(),
            Some(Refusal::Motion)
        );
        // (s³ + s/10, s², 0): its tangent (3s² + 1/10, 2s, 0) never vanishes
        let smooth = bezier([
            [
                -u0 * u0 * u0 - u0 / 10.0,
                3.0 * u0 * u0 + 0.1,
                -3.0 * u0,
                1.0,
            ],
            [u0 * u0, -2.0 * u0, 1.0, 0.0],
        ]);
        assert!(Framed::new(3, &knots, &smooth, [0.0, 0.0, 1.0]).is_ok());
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
