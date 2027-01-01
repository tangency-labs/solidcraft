//! An edge that lies on a cylinder or a cone in no closed form (where another surface cuts it) as a
//! curve of the surface's own parameters, so that it can be laid flat; and a face's holes brought
//! to the turn its outline is on.
//!
//! The curve is cubic Hermite pieces on the edge's parameter, each matching the angle and the height
//! of the edge and their rates at its ends. The pieces break at the edge's joints and are halved
//! until they are within the target at three points between the ends: sampled, not proved, as the
//! edge itself is an intersection known within its tolerance.
//!
//! Upstream: none (not in SMLib).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::eval::{Curve, Curve2, CurveEval, Frame, Surface};
use crate::math::{det, Vec2, Vec3};
use std::f64::consts::TAU;

/// The most pieces of a traced edge.
const PIECES: usize = 4096;
/// How often a piece between two joints of the edge is halved at most.
const HALVED: u32 = 12;

/// A cylinder or a cone, by its radius at height 0 and its half angle's tangent.
struct Round {
    o: Vec3,
    x: Vec3,
    y: Vec3,
    z: Vec3,
    radius: f64,
    tan: f64,
}

/// A place of the edge in (angle, height), with the rates of both.
#[derive(Clone, Copy)]
struct At {
    t: f64,
    p: Vec2,
    d: Vec2,
}

impl Round {
    fn of(surface: &Surface) -> Option<Round> {
        let (frame, radius, tan) = match surface {
            Surface::Cylinder { frame, radius } => (frame, *radius, 0.0),
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => (frame, *radius_at_origin, det::tan(*half_angle)),
            _ => return None,
        };
        let Frame {
            origin,
            x_axis,
            y_axis,
        } = frame;
        let (x, y) = (Vec3::from_array(*x_axis), Vec3::from_array(*y_axis));
        Some(Round {
            o: Vec3::from_array(*origin),
            x,
            y,
            z: x.cross(y),
            radius,
            tan,
        })
    }

    /// The edge at `t`, its angle on the turn nearest `near`; `None` on the axis.
    fn at(&self, edge: &CurveEval, t: f64, below: bool, near: Option<f64>) -> Option<At> {
        let ds = edge.derivatives(t, 1, below)?;
        let (p, d) = (*ds.first()? - self.o, *ds.get(1)?);
        let (px, py, pz) = (p.dot(self.x), p.dot(self.y), p.dot(self.z));
        let (dx, dy, dz) = (d.dot(self.x), d.dot(self.y), d.dot(self.z));
        let rr = px * px + py * py;
        if !(rr > 0.0) {
            return None;
        }
        let r = rr.sqrt();
        // A cone's apex side: behind it the radius runs the other way.
        let side = if self.radius + self.tan * pz < 0.0 {
            -1.0
        } else {
            1.0
        };
        let raw = det::atan2(side * py, side * px);
        let u = near.map_or(raw, |n| raw + ((n - raw) / TAU).round() * TAU);
        // The foot on the generator: the height moved by the radius' miss along the slope.
        let slope = self.tan / (1.0 + self.tan * self.tan);
        let v = pz + slope * (side * r - self.radius - self.tan * pz);
        let dr = side * (px * dx + py * dy) / r;
        let dv = dz + slope * (dr - self.tan * dz);
        let at = At {
            t,
            p: Vec2::new(u, v),
            d: Vec2::new((px * dy - py * dx) / rr, dv),
        };
        (at.p.x.is_finite() && at.p.y.is_finite() && at.d.x.is_finite() && at.d.y.is_finite())
            .then_some(at)
    }

    /// The length on the surface of a small step in (angle, height) at height `v`.
    fn length(&self, step: Vec2, v: f64) -> f64 {
        let across = step.x * (self.radius + self.tan * v);
        let along = step.y * (1.0 + self.tan * self.tan).sqrt();
        det::hypot(across, along)
    }
}

/// The inner control points of the cubic from `a` to `b`.
fn inner(a: &At, b: &At) -> [Vec2; 2] {
    let h = (b.t - a.t) / 3.0;
    [a.p + a.d * h, b.p - b.d * h]
}

/// The cubic from `a` to `b` at the share `f` of the way.
fn cubic(a: &At, b: &At, f: f64) -> Vec2 {
    let [q, r] = inner(a, b);
    let g = 1.0 - f;
    a.p * (g * g * g) + q * (3.0 * g * g * f) + r * (3.0 * g * f * f) + b.p * (f * f * f)
}

/// The curve in the (angle, height) of the cylinder or cone `surface` of the part `[t0, t1]` of
/// `edge`, on the edge's own parameter, within `target` along the surface. `None` for another
/// surface, an edge through the axis, or one that takes too many pieces.
#[must_use]
pub fn trace(surface: &Surface, edge: &Curve, [t0, t1]: [f64; 2], target: f64) -> Option<Curve2> {
    if !(t0 < t1 && target > 0.0) {
        return None;
    }
    let round = Round::of(surface)?;
    let mut ends = vec![t0];
    if let Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. } = edge {
        ends.extend(knots.iter().copied().filter(|k| *k > t0 && *k < t1));
        ends.dedup();
    }
    ends.push(t1);
    let edge = CurveEval::new(edge).ok()?;
    let mut pieces: Vec<(At, At)> = Vec::new();
    let mut near = None;
    for w in ends.windows(2) {
        let &[a, b] = w else { return None };
        let mut from = round.at(&edge, a, false, near)?;
        // The parts still to do, the nearest last, each with how often it was halved.
        let mut todo = vec![(b, 0)];
        while let Some((to, level)) = todo.pop() {
            let mid = round.at(&edge, 0.5 * (from.t + to), false, Some(from.p.x))?;
            let end = round.at(&edge, to, true, Some(mid.p.x))?;
            let near_enough = [0.25, 0.5, 0.75].into_iter().try_fold(true, |ok, f| {
                let t = from.t + f * (to - from.t);
                let on = round.at(&edge, t, false, Some(mid.p.x))?;
                let miss = round.length(cubic(&from, &end, f) - on.p, on.p.y);
                Some(ok && miss <= target)
            })?;
            // A quarter turn at least once: further, the nearest turn is a guess.
            if near_enough && (end.p.x - from.p.x).abs() < 0.25 * TAU {
                pieces.push((from, end));
                near = Some(end.p.x);
                from = round.at(&edge, to, false, near)?;
            } else if level < HALVED && pieces.len() + todo.len() < PIECES {
                todo.push((to, level + 1));
                todo.push((mid.t, level + 1));
            } else {
                return None;
            }
        }
    }
    let first = pieces.first()?.0;
    let mut knots = vec![first.t; 4];
    let mut points = vec![first.p.to_array()];
    for (a, b) in &pieces {
        let [q, r] = inner(a, b);
        points.extend([q, r, b.p].map(Vec2::to_array));
        knots.extend([b.t; 3]);
    }
    knots.push(pieces.last()?.1.t);
    Some(Curve2::Spline { knots, points })
}

/// The control points of a curve of a face's parameters, as points.
fn controls(c: &Curve2) -> Vec<[f64; 2]> {
    match c {
        Curve2::Spline { points, .. } => points.clone(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .map(|h| [h[0] / h[2], h[1] / h[2]])
            .collect(),
    }
}

/// The curve moved by `by` in its first parameter.
fn turned(c: &Curve2, by: f64) -> Curve2 {
    match c {
        Curve2::Spline { knots, points } => Curve2::Spline {
            knots: knots.clone(),
            points: points.iter().map(|p| [p[0] + by, p[1]]).collect(),
        },
        Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous
                .iter()
                .map(|h| [h[0] + by * h[2], h[1], h[2]])
                .collect(),
        },
    }
}

/// The `loops` of a face that is periodic in its first parameter, each run head to tail, with every
/// hole on the turn the outline is on: one that lies beside it is moved by whole turns, any other
/// kept bit for bit. The outline is the loop with the most area. `None` where a hole lies within the
/// outline's extent on no turn, or on several (a strip that runs round more than once).
#[must_use]
pub fn on_one_turn(loops: &[Vec<Curve2>], period: f64) -> Option<Vec<Vec<Curve2>>> {
    if loops.len() < 2 {
        return Some(loops.to_vec());
    }
    let extents: Vec<([f64; 2], f64)> = loops
        .iter()
        .map(|l| {
            let points: Vec<_> = l.iter().flat_map(controls).collect();
            let [lo, hi] = points
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                    [lo.min(p[0]), hi.max(p[0])]
                });
            let around = points.iter().zip(points.iter().cycle().skip(1));
            let area: f64 = around.map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
            ([lo, hi], area.abs())
        })
        .collect();
    let outline = (0..loops.len()).max_by(|a, b| {
        let area = |i: &usize| extents.get(*i).map_or(0.0, |e| e.1);
        area(a).total_cmp(&area(b))
    })?;
    let [lo, hi] = extents.get(outline)?.0;
    loops
        .iter()
        .zip(&extents)
        .enumerate()
        .map(|(i, (l, ([a, b], _)))| {
            let mid = 0.5 * (a + b);
            if i == outline || (lo..=hi).contains(&mid) && hi - lo <= period * 1.000_001 {
                return Some(l.clone());
            }
            let by = ((lo - mid) / period).ceil() * period;
            (mid + by <= hi && mid + by + period > hi)
                .then(|| l.iter().map(|c| turned(c, by)).collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 2], b: [f64; 2]) -> Curve2 {
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![a, b],
        }
    }

    fn rectangle([a, b]: [f64; 2], [c, d]: [f64; 2]) -> Vec<Curve2> {
        vec![
            line([a, c], [b, c]),
            line([b, c], [b, d]),
            line([b, d], [a, d]),
            line([a, d], [a, c]),
        ]
    }

    #[test]
    fn a_hole_a_turn_off_is_brought_back_and_others_stay() {
        let wall = rectangle([0.0, TAU], [0.0, 40.0]);
        let inside = rectangle([1.0, 2.0], [10.0, 20.0]);
        let off = rectangle([1.0 - TAU, 2.0 - TAU], [10.0, 20.0]);
        let got = on_one_turn(&[off, wall.clone(), inside.clone()], TAU).unwrap();
        assert_eq!((&got[1], &got[2]), (&wall, &inside));
        for (g, w) in got[0]
            .iter()
            .flat_map(controls)
            .zip(inside.iter().flat_map(controls))
        {
            assert!((g[0] - w[0]).abs() < 1e-12 && g[1] == w[1]);
        }
        let twice = rectangle([0.0, 3.0 * TAU], [0.0, 1.0]);
        assert!(on_one_turn(&[twice, inside], TAU).is_none());
    }

    /// A curve that winds on a cone comes out at its own angle and height, across the half turn
    /// where the angle's principal value jumps.
    #[test]
    fn a_winding_edge_on_a_cone_is_traced() {
        let frame = Frame {
            origin: [1.0, 2.0, 3.0],
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        };
        let cone = Surface::Cone {
            frame,
            radius_at_origin: 5.0,
            half_angle: 0.3,
        };
        let on = |s: f64| {
            let (u, v) = (2.0 + 2.5 * s, 4.0 * s * s);
            let r = 5.0 + v * det::tan(0.3);
            let (sin, cos) = det::sin_cos(u);
            [1.0 + v, 2.0 + r * cos, 3.0 + r * sin]
        };
        // The curve as a chain of short chords' cubic pieces: its own points are exact.
        let n = 200;
        let mut points = vec![on(0.0)];
        let mut knots = vec![0.0; 4];
        for i in 0..n {
            let at = |k: f64| on((f64::from(i) + k) / f64::from(n));
            let (a, b) = (at(0.0), at(1.0));
            // The cubic through the points at 0, 1/3, 2/3 and 1.
            let (p, q) = (at(1.0 / 3.0), at(2.0 / 3.0));
            let c1 = std::array::from_fn(|k| {
                (-5.0 * a[k] + 18.0 * p[k] - 9.0 * q[k] + 2.0 * b[k]) / 6.0
            });
            let c2 =
                std::array::from_fn(|k| (2.0 * a[k] - 9.0 * p[k] + 18.0 * q[k] - 5.0 * b[k]) / 6.0);
            points.extend([c1, c2, b]);
            knots.extend([f64::from(i + 1) / f64::from(n); 3]);
        }
        knots.push(1.0);
        let edge = Curve::Spline { knots, points };
        let got = trace(&cone, &edge, [0.0, 1.0], 1e-6).unwrap();
        let points = controls(&got);
        let (first, last) = (points[0], points[points.len() - 1]);
        assert!(
            (first[0] - 2.0).abs() < 1e-9 && first[1].abs() < 1e-9,
            "{first:?}"
        );
        assert!(
            (last[0] - 4.5).abs() < 1e-9 && (last[1] - 4.0).abs() < 1e-9,
            "{last:?}"
        );
        assert!(trace(&cone, &edge, [1.0, 0.0], 1e-6).is_none());
    }
}
