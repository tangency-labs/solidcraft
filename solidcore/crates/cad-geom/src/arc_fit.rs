//! Tangent circular arcs through given points and directions, as sweep path spans
//! ([`PathSpan`]): the arc that leaves a point along a direction and passes through another
//! ([`arc_leaving`]), and the biarc, two such arcs joined tangent, from a point and direction to
//! another point and direction ([`biarc`]). A cable or hose laid through points it must pass,
//! each with its direction there, is swept along these: they keep its tangent continuous, and a
//! sweep along arcs and lines builds where it bends a few radii tight.
//!
//! A free curve in space ([`SpaceBezier`], rational or not) is followed by such biarcs within a
//! tolerance, proved and not sampled ([`fit_arcs`]). In the frame of an arc (origin at its start,
//! `u` outward from its centre, `v` along it, `h` along its axis) the curve's homogeneous Bernstein
//! coefficients `U, V, H, W` give polynomials whose coefficients bound them over a whole stretch:
//! - `H / W`, how far it lies off the arc's plane;
//! - `(U^2 + V^2 + 2 r U W) / W^2`, which is `rho^2 - r^2` for its distance `rho` from the axis:
//!   how far it lies off the arc's cylinder;
//! - `V` and the same for the arc's end, how far it strays past either end;
//! - `P V' - V P'` with `P = U + r W`, the sign of its turn about the axis: never negative, the
//!   curve runs along the arc from end to end without turning back.
//!
//! So each point of the curve lies near the arc, and, the curve's angle about the axis running from
//! the arc's one end to its other, each point of the arc has a point of the curve near it.

use cad_values::Vec3;

use crate::bezier::{HPoint, SpaceBezier, split};
use crate::path::PathSpan;
use crate::profile::binom;
use crate::vec_geom::Vec3Geom;

/// The least turn [`arc_leaving`] makes an arc of, radians: less is a line.
pub const MIN_ARC_TURN: f64 = 1e-9;

/// The span from `a` leaving along `t` (unit) to `b`: the circular arc tangent to `t` at `a`
/// through `b`, turning by twice the angle between `t` and the chord, or the line from `a` to `b`
/// where `b` is straight ahead (the arc would turn by less than [`MIN_ARC_TURN`]), where `b` is
/// straight behind (no one circle), or where the points coincide.
#[must_use]
pub fn arc_leaving(a: Vec3, t: Vec3, b: Vec3) -> PathSpan {
    let line = PathSpan::Line { a, b };
    let c = b - a;
    let ahead = t.dot(c);
    let side = c - t * ahead;
    let off = side.len();
    if off <= 1e-9 * c.len().max(1e-300) && ahead >= 0.0 {
        return line;
    }
    let Some(normal) = side.normalized() else {
        return line;
    };
    let radius = c.dot(c) / (2.0 * c.dot(normal));
    let center = a + normal * radius;
    let axis = t
        .cross(normal)
        .normalized()
        .unwrap_or(Vec3::new(0.0, 0.0, 1.0));
    // The tangent–chord angle, doubled.
    let angle = 2.0 * crate::det::atan2(off, ahead);
    if angle.is_nan() || angle < MIN_ARC_TURN {
        return line;
    }
    PathSpan::Arc {
        a,
        center,
        axis,
        angle,
    }
}

/// The direction at `b` of the arc from `a` leaving along `t` (unit) through `b`: `t` mirrored
/// in the chord's normal plane (`t` itself where the points coincide).
fn arriving(a: Vec3, t: Vec3, b: Vec3) -> Vec3 {
    match (b - a).normalized() {
        Some(c) => c * (2.0 * t.dot(c)) - t,
        None => t,
    }
}

/// The biarc from `p0` leaving along `t0` to `p1` arriving along `t1` (both unit): two arcs
/// ([`arc_leaving`], so a line where one is straight) meeting tangent at the joint, their tangent
/// lengths equal. Directions alike give a line or an S where they lead to `p1` (or across the
/// chord). `None` where the points coincide, where alike directions lead back from `p1` (no
/// biarc joins them), where the joint collapses onto an endpoint (such as collinear opposing
/// directions), or for numbers that are not finite.
#[must_use]
pub fn biarc(p0: Vec3, t0: Vec3, p1: Vec3, t1: Vec3) -> Option<[PathSpan; 2]> {
    let v = p1 - p0;
    let vv = v.dot(v);
    if !(vv > 0.0 && vv.is_finite()) {
        return None;
    }
    let chord = crate::det::sqrt(vv);
    let denominator = 2.0 * (1.0 - t0.dot(t1));
    let d = if denominator.abs() < 1e-12 {
        // Alike directions: a straight line or an S where they lead to the next point (or across
        // it); none where they lead back from it.
        let along = v.dot(t1);
        if along.abs() < 1e-12 * chord {
            chord / 2.0
        } else if along > 0.0 {
            vv / (4.0 * along)
        } else {
            return None;
        }
    } else {
        let b = v.dot(t0 + t1);
        (-b + crate::det::sqrt(b * b + denominator * vv)) / denominator
    };
    if !(d.is_finite() && d > 0.0) {
        return None;
    }
    let joint = (p0 + t0 * d + p1 - t1 * d) * 0.5;
    // Refuse when the joint collapses onto either endpoint (e.g. collinear opposing tangents, or
    // any chord aligned with `t0 - t1`), which would otherwise produce a zero-length line and a
    // reversed tangent.
    let min_span = MIN_ARC_TURN * chord;
    let first_len = (joint - p0).len();
    let second_len = (p1 - joint).len();
    if !(first_len > min_span
        && first_len.is_finite()
        && second_len > min_span
        && second_len.is_finite())
    {
        return None;
    }
    // The second arc leaves the joint as the first arrives there.
    Some([
        arc_leaving(p0, t0, joint),
        arc_leaving(joint, arriving(p0, t0, joint), p1),
    ])
}

/// The largest radius (mm) of an arc [`fit_arcs`] gives: a wider one is its chord.
const MAX_ARC_RADIUS: f64 = 1e7;
/// Deepest halving of a span while it is fitted.
const MAX_FIT_DEPTH: u32 = 30;
/// Most stretches of a span tried before it is given up.
const MAX_FIT_STEPS: usize = 1 << 16;
/// Deepest halving of a stretch while one piece is proved to follow it.
const MAX_CELL_DEPTH: u32 = 12;
/// A stretch no larger than this (mm) is a point.
const POINT: f64 = 1e-9;
/// The rounding allowed for, as a share of the size of the terms a bound is formed from.
const SLACK: f64 = 1.0 / (1u64 << 40) as f64;

/// The lines and circular arcs (each of at most half a turn), end to end, that follow `span`
/// within `tol`, both ways: every point of the span lies within `tol` of them, and every point of
/// theirs within `tol` of the span, proved over the whole of it (see the module notes). The first
/// starts where the span does and the last ends where it does; they join tangent, but where the
/// span itself turns back (a cusp) or a wide arc is taken as its chord. Stretches of the span no
/// larger than a picometre are passed over. `None` for a tolerance that is not finite
/// and positive, a span of no length, or one no pieces were proved to follow.
#[must_use]
pub fn fit_arcs(span: &SpaceBezier, tol: f64) -> Option<Vec<PathSpan>> {
    if !(tol.is_finite() && tol > 0.0) {
        return None;
    }
    let mut out = Vec::new();
    // Stretches still to fit, the next one last.
    let mut todo = vec![(span.ctrl().to_vec(), 0u32)];
    for _ in 0..MAX_FIT_STEPS {
        let Some((ctrl, depth)) = todo.pop() else {
            return (!out.is_empty()).then_some(out);
        };
        let points: Vec<Vec3> = ctrl.iter().map(|q| q.project()).collect::<Option<_>>()?;
        let (&p0, &p1) = (points.first()?, points.last()?);
        if points.iter().all(|p| p.dist(p0) <= POINT) {
            continue;
        }
        let pieces = leaving(points.iter())
            .zip(leaving(points.iter().rev()))
            .and_then(|(t0, back)| biarc(p0, t0, p1, back * -1.0))
            .map(|[first, second]| {
                let joint = second.start();
                match (chord_if_wide(&first, joint), chord_if_wide(&second, p1)) {
                    (PathSpan::Line { a, .. }, PathSpan::Line { b, .. }) => {
                        vec![PathSpan::Line { a, b }]
                    }
                    (first, second) => vec![first, second],
                }
            });
        match pieces.filter(|pieces| followed(&ctrl, pieces, tol)) {
            Some(pieces) => out.extend(pieces),
            None if depth < MAX_FIT_DEPTH => {
                let (left, right) = split(&ctrl, 0.5);
                todo.push((right, depth + 1));
                todo.push((left, depth + 1));
            }
            None => return None,
        }
    }
    None
}

/// The direction a Bézier of these points leaves its first one in.
fn leaving<'a>(mut points: impl Iterator<Item = &'a Vec3>) -> Option<Vec3> {
    let from = *points.next()?;
    points.find_map(|p| (*p - from).normalized())
}

/// `piece`, or its chord to `end` (where it ends) for an arc wider than [`MAX_ARC_RADIUS`].
fn chord_if_wide(piece: &PathSpan, end: Vec3) -> PathSpan {
    match *piece {
        PathSpan::Arc { a, center, .. } if a.dist(center) > MAX_ARC_RADIUS => {
            PathSpan::Line { a, b: end }
        }
        _ => *piece,
    }
}

/// Whether `pieces` (one, or two joined tangent) are proved to follow the stretch of homogeneous
/// controls `ctrl` within `tol`, both ways. The stretch is cut where it crosses the plane square to
/// two pieces at their joint, and each part proved against its own piece.
fn followed(ctrl: &[HPoint], pieces: &[PathSpan], tol: f64) -> bool {
    match pieces {
        [only] => follows(ctrl, only, tol),
        [first, second] => {
            let cut = first
                .tangents()
                .and_then(|(_, along)| crossing(ctrl, second.start(), along));
            cut.is_some_and(|t| {
                let (before, after) = split(ctrl, t);
                follows(&before, first, tol) && follows(&after, second, tol)
            })
        }
        _ => false,
    }
}

/// Where the stretch `ctrl` crosses the plane through `joint` square to `along`, from behind it to
/// ahead of it; `None` where it does not start behind and end ahead.
fn crossing(ctrl: &[HPoint], joint: Vec3, along: Vec3) -> Option<f64> {
    let ahead: Vec<f64> = ctrl
        .iter()
        .map(|q| (q.xyz() - joint * q.w).dot(along))
        .collect();
    if !(*ahead.first()? < 0.0 && *ahead.last()? > 0.0) {
        return None;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..50 {
        let t = 0.5 * (low + high);
        if *cut(&ahead, t).1.first()? < 0.0 {
            low = t;
        } else {
            high = t;
        }
    }
    Some(0.5 * (low + high))
}

/// Whether the one `piece` is proved to follow the stretch `ctrl` within `tol`, both ways. The
/// stretch must start and end at the piece's ends, within a thousandth of `tol` along it; what of
/// the piece is past the curve's own ends is that short, and the room left for it is ten times that.
fn follows(ctrl: &[HPoint], piece: &PathSpan, tol: f64) -> bool {
    let Some(track) = Track::of(piece) else {
        return false;
    };
    let Some(points) = ctrl
        .iter()
        .map(|q| q.project())
        .collect::<Option<Vec<Vec3>>>()
    else {
        return false;
    };
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    let size = points
        .iter()
        .chain([&track.a])
        .fold(0.0, |m: f64, p| m.max(p.len()));
    let room = 0.99 * tol - SLACK * size;
    let cell = track.cell(ctrl);
    let ends = |at: Option<[f64; 3]>, past: Vec3| {
        at.is_some_and(|[u, v, _]| (past.x * u + past.y * v + past.z).abs() <= 1e-3 * tol)
    };
    first.dist(piece.start()) <= room
        && last.dist(piece.end()) <= room
        && ends(cell.start(), Vec3::new(0.0, 1.0, 0.0))
        && ends(cell.end(), track.past)
        && track.holds(&cell, room, 0)
}

/// The frame a piece is compared in: origin at its start, `y` along its direction there, `x` away
/// from its centre (any direction square to a line), `k` square to both.
struct Track {
    a: Vec3,
    x: Vec3,
    y: Vec3,
    k: Vec3,
    /// An arc's radius; none for a line.
    radius: Option<f64>,
    /// `past.x u + past.y v + past.z` is how far the point `(u, v)` lies short of the piece's end:
    /// off the line from an arc's centre through its end, or along a line.
    past: Vec3,
}

impl Track {
    /// Of a line, or an arc of at most half a turn (what lies between its two end rays is then
    /// what lies on the right side of both).
    fn of(piece: &PathSpan) -> Option<Track> {
        match *piece {
            PathSpan::Line { a, b } => {
                let y = (b - a).normalized()?;
                let x = y.any_perp();
                Some(Track {
                    a,
                    x,
                    y,
                    k: x.cross(y),
                    radius: None,
                    past: Vec3::new(0.0, -1.0, (b - a).len()),
                })
            }
            PathSpan::Arc {
                a,
                center,
                axis,
                angle,
            } if angle > 0.0 && angle <= std::f64::consts::PI => {
                let (x, k) = ((a - center).normalized()?, axis.normalized()?);
                let radius = (a - center).len();
                let (sin, cos) = crate::det::sin_cos(angle);
                Some(Track {
                    a,
                    x,
                    y: k.cross(x),
                    k,
                    radius: Some(radius),
                    past: Vec3::new(sin, -cos, radius * sin),
                })
            }
            _ => None,
        }
    }

    /// The stretch `ctrl` in this frame.
    fn cell(&self, ctrl: &[HPoint]) -> Cell {
        let along = |d: Vec3| -> Vec<f64> {
            ctrl.iter()
                .map(|q| (q.xyz() - self.a * q.w).dot(d))
                .collect()
        };
        Cell {
            u: along(self.x),
            v: along(self.y),
            h: along(self.k),
            w: ctrl.iter().map(|q| q.w).collect(),
        }
    }

    /// Whether `cell` is proved to lie within `room` of the piece and to run along it without
    /// turning back, halved as often as it takes; not once a point of it lies further off.
    fn holds(&self, cell: &Cell, room: f64, depth: u32) -> bool {
        if self.bound(cell) <= room && self.advances(cell) {
            return true;
        }
        if depth >= MAX_CELL_DEPTH {
            return false;
        }
        let (left, right) = cell.halves();
        left.end().is_some_and(|p| self.off(p) <= room)
            && self.holds(&left, room, depth + 1)
            && self.holds(&right, room, depth + 1)
    }

    /// How far the point `(u, v, h)` lies off the piece's whole circle or line.
    fn off(&self, [u, v, h]: [f64; 3]) -> f64 {
        let across = match self.radius {
            Some(r) => {
                let f = u * u + v * v + 2.0 * r * u;
                f.abs() / (r + crate::det::sqrt((r * r + f).max(0.0)))
            }
            None => u.abs(),
        };
        crate::det::hypot(across, h)
    }

    /// A bound on how far any point of `cell` lies from the piece: its distance off the circle (or
    /// line) in the piece's plane, how far it strays past an end (and that stray squared over the
    /// radius left, what the circle falls away over it), and its height off the plane.
    fn bound(&self, cell: &Cell) -> f64 {
        let w_min = least(&cell.w);
        if !(w_min.is_finite() && w_min > 0.0) {
            return f64::INFINITY;
        }
        let (mu, mv, mw) = (most(&cell.u), most(&cell.v), most(&cell.w));
        let past = self.past;
        let short: Vec<f64> = cell
            .u
            .iter()
            .zip(&cell.v)
            .zip(&cell.w)
            .map(|((u, v), w)| past.x * u + past.y * v + past.z * w)
            .collect();
        let terms = past.x.abs() * mu + past.y.abs() * mv + past.z.abs() * mw + mv;
        let stray = ((-least(&cell.v)).max(-least(&short)).max(0.0) + SLACK * terms) / w_min;
        let across = match self.radius {
            Some(r) => {
                let (uu, vv, uw) = (
                    product(&cell.u, &cell.u),
                    product(&cell.v, &cell.v),
                    product(&cell.u, &cell.w),
                );
                let f: Vec<f64> = uu
                    .iter()
                    .zip(&vv)
                    .zip(&uw)
                    .map(|((uu, vv), uw)| uu + vv + 2.0 * r * uw)
                    .collect();
                // |rho^2 - r^2| <= gap, so rho is at least the root of r^2 - gap, and |rho - r| =
                // |rho^2 - r^2| / (rho + r) at most this.
                let gap =
                    (most(&f) + SLACK * (mu * mu + mv * mv + 2.0 * r * mu * mw)) / (w_min * w_min);
                let radial = gap / (r + crate::det::sqrt((r * r - gap).max(0.0)));
                radial + stray + stray * stray / (r - radial).max(0.5 * r)
            }
            None => mu / w_min + stray,
        };
        crate::det::hypot(across, most(&cell.h) / w_min)
    }

    /// Whether `cell` never turns back along the piece: the numerator of its turn about the arc's
    /// axis (of its speed along a line) has no coefficient below zero but for rounding.
    fn advances(&self, cell: &Cell) -> bool {
        let p: Vec<f64> = match self.radius {
            Some(r) => cell.u.iter().zip(&cell.w).map(|(u, w)| u + r * w).collect(),
            None => cell.w.clone(),
        };
        let (dp, dv) = (steps(&p), steps(&cell.v));
        let (ahead, back) = (product(&p, &dv), product(&cell.v, &dp));
        let turn: Vec<f64> = ahead.iter().zip(&back).map(|(a, b)| a - b).collect();
        least(&turn) >= -SLACK * (most(&p) * most(&dv) + most(&cell.v) * most(&dp))
    }
}

/// A stretch of a curve in a [`Track`]'s frame: the Bernstein coefficients of its homogeneous
/// coordinates and its weight.
struct Cell {
    u: Vec<f64>,
    v: Vec<f64>,
    h: Vec<f64>,
    w: Vec<f64>,
}

impl Cell {
    fn start(&self) -> Option<[f64; 3]> {
        let w = self.w.first()?;
        Some([
            self.u.first()? / w,
            self.v.first()? / w,
            self.h.first()? / w,
        ])
    }

    fn end(&self) -> Option<[f64; 3]> {
        let w = self.w.last()?;
        Some([self.u.last()? / w, self.v.last()? / w, self.h.last()? / w])
    }

    fn halves(&self) -> (Cell, Cell) {
        let ((u0, u1), (v0, v1)) = (cut(&self.u, 0.5), cut(&self.v, 0.5));
        let ((h0, h1), (w0, w1)) = (cut(&self.h, 0.5), cut(&self.w, 0.5));
        (
            Cell {
                u: u0,
                v: v0,
                h: h0,
                w: w0,
            },
            Cell {
                u: u1,
                v: v1,
                h: h1,
                w: w1,
            },
        )
    }
}

/// De Casteljau on Bernstein coefficients: those of the parts before and after `t`.
fn cut(c: &[f64], t: f64) -> (Vec<f64>, Vec<f64>) {
    let (mut left, mut right) = (Vec::with_capacity(c.len()), Vec::with_capacity(c.len()));
    let mut rest = c.to_vec();
    while let (Some(&first), Some(&last)) = (rest.first(), rest.last()) {
        left.push(first);
        right.push(last);
        rest = rest
            .iter()
            .zip(rest.iter().skip(1))
            .map(|(a, b)| a + (b - a) * t)
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The Bernstein coefficients of the product of two Bernstein polynomials (Farouki and Rajan,
/// "Algorithms for polynomials in Bernstein form", CAGD 5, 1988).
fn product(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (m, n) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    (0..=m + n)
        .map(|l| {
            let sum: f64 = a
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let j = l.checked_sub(i)?;
                    Some(binom(m, i) * binom(n, j) * p * b.get(j)?)
                })
                .sum();
            sum / binom(m + n, l)
        })
        .collect()
}

/// The derivative's Bernstein coefficients, over the degree.
fn steps(c: &[f64]) -> Vec<f64> {
    c.iter().zip(c.iter().skip(1)).map(|(a, b)| b - a).collect()
}

/// The largest coefficient size (a bound on the polynomial's).
fn most(c: &[f64]) -> f64 {
    c.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The least coefficient (the polynomial is never below it).
fn least(c: &[f64]) -> f64 {
    c.iter().copied().fold(f64::INFINITY, f64::min)
}

/// How far a circular arc rounding the corner at `at`, between the straights from `prev` and to
/// `next`, sets back from the corner along each straight, per unit of its radius: tan(θ/2) of
/// the turn θ, in a form that keeps its precision on both sides of a right angle. `None` where
/// the path runs straight on (a turn of no more than [`MIN_ARC_TURN`]) or `at` sits on a
/// neighbour; infinite at a fold-back, which no arc rounds.
#[must_use]
pub fn corner_setback(prev: Vec3, at: Vec3, next: Vec3) -> Option<f64> {
    let (a, b) = (at - prev, next - at);
    let turn = crate::vector::angle_between(a.into(), b.into(), crate::vector::EFF_ZERO_SQ)?;
    if turn <= MIN_ARC_TURN {
        return None;
    }
    let (u, v) = (a / a.len(), b / b.len());
    let (sin, cos) = (u.cross(v).len(), u.dot(v));
    Some(if sin == 0.0 {
        f64::INFINITY
    } else if cos >= 0.0 {
        sin / (1.0 + cos)
    } else {
        (1.0 - cos) / sin
    })
}

/// The least a chamfer `distance` back along one face, at `angle` (radians) to it, can reach along
/// the other, whatever angle θ the faces meet at. The law of sines gives `distance sin(angle) /
/// sin(θ + angle)`, never below `distance sin(angle)`, which is no more than `distance` either.
#[must_use]
pub fn chamfer_least_setback(distance: f64, angle: f64) -> f64 {
    distance * crate::det::sin(angle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::{asin, cos, sin};

    /// 30° sets back at least half the distance; at 45° between square faces it is the distance,
    /// above the bound of 1/√2 of it.
    #[test]
    fn a_chamfer_sets_back_at_least_the_sine_of_its_angle() {
        let half = chamfer_least_setback(2.0, std::f64::consts::FRAC_PI_6);
        assert!((half - 1.0).abs() < 1e-15, "{half}");
        let square = chamfer_least_setback(2.0, std::f64::consts::FRAC_PI_4);
        assert!((square - 2.0f64.sqrt()).abs() < 1e-15, "{square}");
    }

    /// A right angle sets back one radius (tan 45°), 60° a third of √3, 120° √3; straight on
    /// and an anchor on its neighbour give none, a fold-back an infinite setback.
    #[test]
    fn a_corner_sets_back_tan_half_its_turn() {
        let o = v(0.0, 0.0, 0.0);
        let at = v(10.0, 0.0, 0.0);
        let right = corner_setback(o, at, v(10.0, 5.0, 0.0)).unwrap();
        assert!((right - 1.0).abs() < 1e-15, "{right}");
        let sixty = corner_setback(o, at, at + v(0.5, 0.75f64.sqrt(), 0.0)).unwrap();
        assert!((sixty - 3.0f64.sqrt() / 3.0).abs() < 1e-15, "{sixty}");
        let wide = corner_setback(o, at, at + v(-0.5, 0.75f64.sqrt(), 0.0)).unwrap();
        assert!((wide - 3.0f64.sqrt()).abs() < 1e-14, "{wide}");
        assert_eq!(corner_setback(o, at, v(20.0, 0.0, 0.0)), None);
        assert_eq!(corner_setback(o, at, at), None);
        assert_eq!(corner_setback(o, at, v(5.0, 0.0, 0.0)), Some(f64::INFINITY));
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-9
    }

    /// Each biarc starts at its point along its direction, ends at the next along that one, and
    /// its two spans meet tangent: checked by the spans' own ends and tangents.
    #[test]
    fn a_biarc_joins_tangent_and_ends_where_and_as_asked() {
        let s = 0.5f64.sqrt();
        let cases = [
            (
                v(0.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0),
                v(10.0, 4.0, 1.0),
                v(s, s, 0.0),
            ),
            (
                v(10.0, 4.0, 1.0),
                v(s, s, 0.0),
                v(12.0, 15.0, -3.0),
                v(0.0, 1.0, 0.0),
            ),
            (
                v(12.0, 15.0, -3.0),
                v(0.0, 1.0, 0.0),
                v(0.0, 20.0, 0.0),
                v(-1.0, 0.0, 0.0),
            ),
            // Alike directions across the chord: an S.
            (
                v(0.0, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(0.0, 1.0, 0.0),
            ),
        ];
        for (p0, t0, p1, t1) in cases {
            let [first, second] = biarc(p0, t0, p1, t1).unwrap();
            let (leaving, _) = first.tangents().unwrap();
            let (_, at_joint) = first.tangents().unwrap();
            let (from_joint, arriving) = second.tangents().unwrap();
            assert!(close(first.start(), p0) && close(leaving, t0), "{first:?}");
            assert!(
                close(first.end(), second.start()) && close(at_joint, from_joint),
                "{first:?} {second:?}"
            );
            assert!(close(second.end(), p1) && close(arriving, t1), "{second:?}");
        }
    }

    /// Points on one circle, each along it: every arc of their biarcs lies on that circle.
    #[test]
    fn biarcs_through_points_on_a_circle_are_that_circle() {
        let z = v(0.0, 0.0, 1.0);
        let on = |angle: f64| {
            PathSpan::Arc {
                a: v(7.0, 0.0, 0.0),
                center: Vec3::ZERO,
                axis: z,
                angle,
            }
            .along(1.0)
            .unwrap()
        };
        for (from, to) in [(0.0, 0.7), (0.7, 1.5), (1.5, 2.6)] {
            let ((p0, t0), (p1, t1)) = (on(from), on(to));
            for span in biarc(p0, t0, p1, t1).unwrap() {
                let PathSpan::Arc { a, center, .. } = span else {
                    panic!("{span:?}")
                };
                assert!(
                    ((a - center).len() - 7.0).abs() < 1e-9 && center.len() < 1e-9,
                    "{span:?}"
                );
            }
        }
    }

    /// Straight ahead is two lines; alike directions leading back, or coincident points, have
    /// no biarc; a point straight behind is a line.
    #[test]
    fn straight_backward_and_coincident_cases() {
        let (o, e, x) = (Vec3::ZERO, v(10.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let half = v(5.0, 0.0, 0.0);
        assert_eq!(
            biarc(o, x, e, x),
            Some([
                PathSpan::Line { a: o, b: half },
                PathSpan::Line { a: half, b: e }
            ])
        );
        assert_eq!(biarc(o, x * -1.0, e, x * -1.0), None);
        assert_eq!(biarc(o, x, o, x), None);
        assert_eq!(biarc(o, x, v(f64::NAN, 0.0, 0.0), x), None);
        assert_eq!(arc_leaving(e, x, o), PathSpan::Line { a: e, b: o });
        // A quarter circle: leaving along x, through (5, 5) from the origin.
        let PathSpan::Arc {
            center,
            axis,
            angle,
            ..
        } = arc_leaving(o, x, v(5.0, 5.0, 0.0))
        else {
            panic!()
        };
        assert!(
            close(center, v(0.0, 5.0, 0.0)) && close(axis, v(0.0, 0.0, 1.0)),
            "{center:?} {axis:?}"
        );
        assert!(
            (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
            "{angle}"
        );
    }

    /// When the joint collapses onto an endpoint — collinear opposing tangents along the chord
    /// (both head-on and tail-on), near-collinear opposing tangents, or orthogonal tangents
    /// whose equal-tangent joint falls on an endpoint — `biarc` returns `None` instead of a
    /// zero-length line with a reversed tangent. Non-collinear opposing tangents (a semicircle)
    /// still build a valid tangent-continuous biarc.
    #[test]
    fn biarc_refuses_collapsed_joint_and_keeps_semicircle() {
        let o = Vec3::ZERO;
        let e = v(10.0, 0.0, 0.0);
        let x = v(1.0, 0.0, 0.0);
        let y = v(0.0, 1.0, 0.0);

        // Collinear anti-parallel tangents: joint collapses onto p1 or p0.
        assert_eq!(biarc(o, x, e, x * -1.0), None);
        assert_eq!(biarc(o, x * -1.0, e, x), None);

        // Near-collinear anti-parallel tangents within the collapse tolerance.
        let nearly_neg_x = v(-1.0, 1e-12, 0.0).normalized().unwrap();
        assert_eq!(biarc(o, x, e, nearly_neg_x), None);
        assert_eq!(biarc(o, nearly_neg_x, e, x), None);

        // Non-antiparallel tangents whose equal-tangent joint still collapses onto p0 or p1.
        assert_eq!(biarc(o, y, v(10.0, -10.0, 0.0), x), None);
        assert_eq!(biarc(o, y, v(-10.0, 10.0, 0.0), x), None);

        // Control: perpendicular anti-parallel tangents form a valid semicircle biarc.
        let [first, second] = biarc(o, y, e, y * -1.0).unwrap();
        let (leaving, at_joint) = first.tangents().unwrap();
        let (from_joint, arriving) = second.tangents().unwrap();
        assert!(close(first.start(), o) && close(leaving, y), "{first:?}");
        assert!(
            close(first.end(), second.start()) && close(at_joint, from_joint),
            "{first:?} {second:?}"
        );
        assert!(
            close(second.end(), e) && close(arriving, y * -1.0),
            "{second:?}"
        );
    }

    /// The cubic that leaves and arrives as the helix of radius `r` and `pitch` about z does at
    /// `from` and `to` (radians).
    fn helix(r: f64, pitch: f64, from: f64, to: f64) -> SpaceBezier {
        let rise = pitch / std::f64::consts::TAU;
        let at = |s: f64| v(r * cos(s), r * sin(s), rise * s);
        let way = |s: f64| v(-r * sin(s), r * cos(s), rise);
        let third = (to - from) / 3.0;
        SpaceBezier::cubic([
            at(from),
            at(from) + way(from) * third,
            at(to) - way(to) * third,
            at(to),
        ])
        .unwrap()
    }

    /// How far `p` is from the nearest of `points`' chords.
    fn off(points: &[Vec3], p: Vec3) -> f64 {
        points
            .windows(2)
            .map(|w| p.dist_to_segment(w[0], w[1]))
            .fold(f64::INFINITY, f64::min)
    }

    /// A helix's turn, a twisted cubic, a rational quintic and a cubic with a doubled control point
    /// are each followed by arcs end to end, tangent, from the curve's start to its end, and
    /// within the tolerance both ways: here by dense samples, which the proof does not use. Ten
    /// times closer takes more pieces, about the cube root of ten times as many.
    #[test]
    fn a_curve_in_space_is_followed_by_tangent_arcs_both_ways() {
        let h = |x: f64, y: f64, z: f64, w: f64| HPoint::weighted(v(x, y, z), w);
        let rational = SpaceBezier::new(&[
            h(0.0, 0.0, 0.0, 1.0),
            h(20.0, 5.0, 0.0, 2.0),
            h(40.0, 40.0, 10.0, 0.7),
            h(60.0, 40.0, 30.0, 1.5),
            h(80.0, 10.0, 40.0, 1.0),
            h(120.0, 0.0, 30.0, 0.5),
        ])
        .unwrap();
        let twisted = |p1: Vec3| {
            let ends = (v(0.0, 0.0, 0.0), v(60.0, 0.0, 0.0));
            SpaceBezier::cubic([ends.0, p1, v(40.0, -20.0, 30.0), ends.1]).unwrap()
        };
        let curves = [
            helix(50.0, 80.0, 0.0, 1.5),
            twisted(v(20.0, 20.0, 10.0)),
            twisted(Vec3::ZERO),
            rational,
        ];
        for span in curves {
            let mut counts = Vec::new();
            for tol in [1e-2, 1e-3] {
                let pieces = fit_arcs(&span, tol).unwrap();
                counts.push(pieces.len());
                assert!(close(pieces[0].start(), span.start()), "{pieces:?}");
                assert!(close(pieces[pieces.len() - 1].end(), span.end()));
                for pair in pieces.windows(2) {
                    let (ends, starts) =
                        (pair[0].tangents().unwrap().1, pair[1].tangents().unwrap().0);
                    assert!(close(pair[0].end(), pair[1].start()), "{pair:?}");
                    assert!(ends.dist(starts) < 1e-6, "{ends:?} {starts:?}");
                }
                let curve: Vec<Vec3> = (0..=20_000)
                    .map(|i| span.point(f64::from(i) / 20_000.0).unwrap())
                    .collect();
                let mut arcs = vec![span.start()];
                for piece in &pieces {
                    arcs.extend((1..=400).map(|i| piece.along(f64::from(i) / 400.0).unwrap().0));
                }
                // (a hundredth of the tolerance for the chords between the samples)
                for p in arcs.iter().step_by(41) {
                    assert!(off(&curve, *p) <= 1.01 * tol, "{p:?} off the curve");
                }
                for p in curve.iter().step_by(97) {
                    assert!(off(&arcs, *p) <= 1.01 * tol, "{p:?} off the arcs");
                }
            }
            assert!(
                counts[1] > counts[0] && counts[1] < 5 * counts[0],
                "{counts:?}"
            );
        }
    }

    /// The rational quadratic that is a quarter circle of radius 50 in a tilted plane is followed
    /// by arcs of that circle; a straight cubic by one line.
    #[test]
    fn a_circle_and_a_line_are_followed_by_themselves() {
        let (x, y) = (v(0.6, 0.0, 0.8), v(0.0, 1.0, 0.0));
        let at = |a: f64, b: f64, w: f64| HPoint::weighted(x * a + y * b, w);
        let quarter = SpaceBezier::new(&[
            at(50.0, 0.0, 1.0),
            at(50.0, 50.0, std::f64::consts::FRAC_1_SQRT_2),
            at(0.0, 50.0, 1.0),
        ])
        .unwrap();
        let mut turned = 0.0;
        for piece in fit_arcs(&quarter, 1e-3).unwrap() {
            let PathSpan::Arc {
                a, center, angle, ..
            } = piece
            else {
                panic!("{piece:?}")
            };
            assert!(center.len() < 1e-9 && (a.len() - 50.0).abs() < 1e-9);
            turned += angle;
        }
        assert!((turned - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        let (a, b) = (v(1.0, 2.0, 3.0), v(10.0, -7.0, 21.0));
        let straight = SpaceBezier::cubic([a, a.lerp(b, 0.2), a.lerp(b, 0.7), b]).unwrap();
        let line = fit_arcs(&straight, 1e-3).unwrap();
        assert!(
            matches!(line[..], [PathSpan::Line { a: p, b: q }] if p == a && q == b),
            "{line:?}"
        );
    }

    /// The proof refuses an arc that does not follow the curve: bulged by twice the tolerance,
    /// turned out of the curve's plane about its chord, run on past the curve's end or stopped short of
    /// it, and one turning the other way; it takes the arc itself, and one off by half the tolerance.
    /// A line is refused for a curve that lies on it but turns back on the way.
    #[test]
    fn the_proof_refuses_an_arc_that_is_off() {
        let tol = 1e-3;
        let z = v(0.0, 0.0, 1.0);
        // A 0.4 rad arc of radius 50 as a rational quadratic, and the arcs through its ends whose
        // middle is `bulge` further out, their plane turned by `tilt` about the chord.
        let half = 0.2f64;
        let on = |s: f64, r: f64| v(r * cos(s), r * sin(s), 0.0);
        let (from, to) = (on(-half, 50.0), on(half, 50.0));
        let curve = [
            HPoint::weighted(from, 1.0),
            HPoint::weighted(v(50.0 / cos(half), 0.0, 0.0), cos(half)),
            HPoint::weighted(to, 1.0),
        ];
        let arc = |bulge: f64, tilt: f64| {
            let sagitta = 50.0 * (1.0 - cos(half)) + bulge;
            let reach = 50.0 * sin(half);
            let radius = (reach * reach + sagitta * sagitta) / (2.0 * sagitta);
            let out = v(cos(tilt), 0.0, sin(tilt));
            let middle = (from + to) * 0.5;
            PathSpan::Arc {
                a: from,
                center: middle + out * (sagitta - radius),
                axis: v(-sin(tilt), 0.0, cos(tilt)),
                angle: 2.0 * asin(reach / radius),
            }
        };
        assert!(follows(&curve, &arc(0.0, 0.0), tol), "the arc itself");
        assert!(follows(&curve, &arc(0.5 * tol, 0.0), tol), "half off");
        assert!(!follows(&curve, &arc(2.0 * tol, 0.0), tol), "bulged");
        assert!(!follows(&curve, &arc(-2.0 * tol, 0.0), tol), "flattened");
        // Its middle stands 0.997 out from its chord: 5e-4 of that is half the tolerance.
        assert!(follows(&curve, &arc(0.0, 5e-4), tol), "tilted a little");
        assert!(!follows(&curve, &arc(0.0, 3e-3), tol), "tilted");
        let turned = |angle: f64| PathSpan::Arc {
            a: from,
            center: Vec3::ZERO,
            axis: z,
            angle,
        };
        assert!(!follows(&curve, &turned(0.41), tol), "past its end");
        assert!(!follows(&curve, &turned(0.39), tol), "short of its end");
        let other = PathSpan::Arc {
            a: from,
            center: Vec3::ZERO,
            axis: z * -1.0,
            angle: 0.4,
        };
        assert!(!follows(&curve, &other, tol), "the other way round");
        let back = [0.0, 20.0, -10.0, 10.0].map(|x| HPoint::weighted(v(x, 0.0, 0.0), 1.0));
        let line = PathSpan::Line {
            a: Vec3::ZERO,
            b: v(10.0, 0.0, 0.0),
        };
        assert!(!follows(&back, &line, tol), "turning back");
        let on = [0.0, 2.0, 3.0, 10.0].map(|x| HPoint::weighted(v(x, 0.0, 0.0), 1.0));
        assert!(follows(&on, &line, tol), "running on");
    }

    /// A tolerance of none, and a span of no length, have no fit; a curve with a cusp is followed up
    /// to it and back.
    #[test]
    fn a_cusp_is_followed_and_nothing_is_refused() {
        let span = helix(50.0, 80.0, 0.0, 1.5);
        for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(fit_arcs(&span, tol), None);
        }
        let point = SpaceBezier::cubic([v(1.0, 2.0, 3.0); 4]).unwrap();
        assert_eq!(fit_arcs(&point, 1e-3), None);
        // x = t^2, y = t^3 on -1..1, a cusp at its middle: controls from its polar form.
        let cusp = SpaceBezier::cubic([
            v(10.0, -10.0, 0.0),
            v(-10.0 / 3.0, 10.0, 0.0),
            v(-10.0 / 3.0, -10.0, 0.0),
            v(10.0, 10.0, 0.0),
        ])
        .unwrap();
        let pieces = fit_arcs(&cusp, 1e-3).unwrap();
        assert!(close(pieces[0].start(), cusp.start()));
        assert!(close(pieces[pieces.len() - 1].end(), cusp.end()));
        let nearest = pieces.iter().map(|p| p.end().len()).fold(1.0, f64::min);
        assert!(nearest < 1e-3, "{nearest} from the cusp");
    }
}
