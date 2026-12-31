//! The outline of what a convex section sweeps under a turn about an axis square to its plane,
//! in closed form: lines and arcs, nothing sampled.

use super::{cross, dot, norm, unit, Motion, V};
use crate::math::{det, Point2};
use crate::prism::profile::Seg2;
use core::f64::consts::{PI, TAU};

type P = [f64; 2];

fn flat(p: Point2) -> P {
    [p.x, p.y]
}
fn point(p: P) -> Point2 {
    Point2 { x: p[0], y: p[1] }
}
fn less(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn inner(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
/// The turn from `a` to `b`, counter-clockwise positive, times their lengths.
fn turn(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn length(a: P) -> f64 {
    det::sqrt(inner(a, a))
}
fn heading(a: P) -> f64 {
    det::atan2(a[1], a[0])
}
fn polar(radius: f64, angle: f64) -> P {
    [radius * det::cos(angle), radius * det::sin(angle)]
}
fn turned(p: P, angle: f64) -> P {
    let (c, s) = (det::cos(angle), det::sin(angle));
    [c * p[0] - s * p[1], s * p[0] + c * p[1]]
}
/// `angle` in `[0, 2π)`.
fn positive(angle: f64) -> f64 {
    let a = angle % TAU;
    if a < 0.0 {
        a + TAU
    } else {
        a
    }
}

/// An edge of a convex section run counter-clockwise: a line, or an arc bulging out.
#[derive(Clone, Copy, Debug)]
enum Side {
    Line {
        a: P,
        b: P,
    },
    Arc {
        c: P,
        r: f64,
        start: f64,
        sweep: f64,
    },
}

impl Side {
    fn of(seg: &Seg2) -> Option<Side> {
        let side = match *seg {
            Seg2::Line { a, b } => Side::Line {
                a: flat(a),
                b: flat(b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } if radius > 0.0 && sweep > 0.0 && sweep <= TAU + 1e-9 => Side::Arc {
                c: flat(center),
                r: radius,
                start,
                sweep,
            },
            _ => return None,
        };
        let [a, b] = side.ends();
        (side.len() > 0.0 && a.iter().chain(&b).all(|x| x.is_finite())).then_some(side)
    }

    fn seg(&self) -> Seg2 {
        match *self {
            Side::Line { a, b } => Seg2::Line {
                a: point(a),
                b: point(b),
            },
            Side::Arc { c, r, start, sweep } => Seg2::Arc {
                center: point(c),
                radius: r,
                start,
                sweep,
            },
        }
    }

    fn ends(&self) -> [P; 2] {
        match *self {
            Side::Line { a, b } => [a, b],
            Side::Arc { c, r, start, sweep } => [start, start + sweep].map(|t| {
                let p = polar(r, t);
                [c[0] + p[0], c[1] + p[1]]
            }),
        }
    }

    fn len(&self) -> f64 {
        match *self {
            Side::Line { a, b } => length(less(b, a)),
            Side::Arc { r, sweep, .. } => r * sweep,
        }
    }

    /// The directions it leaves its start and reaches its end in.
    fn headings(&self) -> [P; 2] {
        match *self {
            Side::Line { a, b } => {
                let d = less(b, a);
                let n = length(d);
                [[d[0] / n, d[1] / n]; 2]
            }
            Side::Arc { start, sweep, .. } => {
                [start, start + sweep].map(|t| polar(1.0, t + 0.5 * PI))
            }
        }
    }

    fn turned(&self, angle: f64) -> Side {
        match *self {
            Side::Line { a, b } => Side::Line {
                a: turned(a, angle),
                b: turned(b, angle),
            },
            Side::Arc { c, r, start, sweep } => Side::Arc {
                c: turned(c, angle),
                r,
                start: start + angle,
                sweep,
            },
        }
    }

    /// It from its start to the length `at`, and from there on.
    fn split(&self, at: f64) -> [Side; 2] {
        match *self {
            Side::Line { a, b } => {
                let t = at / self.len();
                let m = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                [Side::Line { a, b: m }, Side::Line { a: m, b }]
            }
            Side::Arc { c, r, start, sweep } => {
                let t = at / r;
                [
                    Side::Arc {
                        c,
                        r,
                        start,
                        sweep: t,
                    },
                    Side::Arc {
                        c,
                        r,
                        start: start + t,
                        sweep: sweep - t,
                    },
                ]
            }
        }
    }

    /// Cut where its distance from the origin is least or most, so each piece comes nearer all
    /// along it or goes away all along it (an arc about the origin does neither).
    fn monotone(&self) -> Vec<Side> {
        let mut cuts = match *self {
            Side::Line { a, .. } => vec![-inner(a, self.headings()[0])],
            Side::Arc { c, r, start, .. } if length(c) > 1e-12 * r => {
                let far = heading(c);
                vec![r * positive(far - start), r * positive(far + PI - start)]
            }
            Side::Arc { .. } => Vec::new(),
        };
        cuts.sort_by(f64::total_cmp);
        let (mut out, mut rest, mut done) = (Vec::new(), *self, 0.0);
        let least = 1e-12 * self.len();
        for cut in cuts {
            if cut - done > least && self.len() - cut > least {
                let [before, after] = rest.split(cut - done);
                out.push(before);
                (rest, done) = (after, cut);
            }
        }
        out.push(rest);
        out
    }

    /// How far along it the ray from the origin at `angle` meets it; `None` where it does not.
    fn on_ray(&self, angle: f64) -> Option<f64> {
        let u = polar(1.0, angle);
        let at = match *self {
            Side::Line { a, .. } => {
                let d = self.headings()[0];
                -turn(a, u) / turn(d, u)
            }
            // the origin is inside the circle: the ray leaves it once
            Side::Arc { c, r, start, .. } if length(c) < r => {
                let (along, across) = (inner(c, u), turn(c, u));
                let far = along + det::sqrt(r * r - across * across);
                let on = less([far * u[0], far * u[1]], c);
                r * positive(heading(on) - start)
            }
            Side::Arc { .. } => return None,
        };
        (at > 0.0 && at < self.len()).then_some(at)
    }
}

/// The place after `i` going round `n` places.
fn after(i: usize, n: usize) -> usize {
    if i + 1 < n {
        i + 1
    } else {
        0
    }
}

/// Whether `sides`, each starting where the one before ends, run once round a convex region
/// counter-clockwise: every corner turns left, and all of the turning is one revolution.
fn convex(sides: &[Side], tolerance: f64) -> bool {
    let mut turning = 0.0;
    for (i, side) in sides.iter().enumerate() {
        let Some(next) = sides.get(after(i, sides.len())) else {
            return false;
        };
        let ([_, end], [start, _]) = (side.ends(), next.ends());
        let ([_, from], [to, _]) = (side.headings(), next.headings());
        let corner = det::atan2(turn(from, to), inner(from, to));
        if length(less(start, end)) > tolerance || corner < -1e-9 || corner > PI - 1e-9 {
            return false;
        }
        turning += corner;
        if let Side::Arc { sweep, .. } = side {
            turning += sweep;
        }
    }
    (turning - TAU).abs() <= 1e-6
}

/// The outline of everything a convex section passes through as it turns counter-clockwise by
/// `angle` about the origin of its plane, itself counter-clockwise: `outline` is the section's,
/// lines and arcs, met to `tolerance`.
///
/// A circle about the origin meets the section in arcs, and the turn lengthens each by `angle`.
/// Run counter-clockwise, the outline comes nearer to the origin where such arcs have their
/// leading ends and goes away where they have their trailing ends. So the result is the first
/// where the turn ends, the second where it starts, and between them the arcs that the points
/// nearest and farthest run along.
///
/// But a gap between two arcs closes once it is no longer than `angle`. The section is convex, so
/// a gap opens only over a point where the outline is nearest and the section is on the origin's
/// side of it, and it widens outwards. Both its ends come alike from that point, so the outline
/// where it starts crosses itself where it ends on the ray `angle / 2` ahead of the point: below
/// the crossing the gap has closed, and there the result turns from one to the other. Any other
/// gap is the one round the origin, at least half a revolution. An arc of the turn within
/// `tolerance` of its chord is given as the chord.
///
/// `None` where that does not hold or is not shown: a section not convex or with other curves, a
/// turn of nothing or of half a revolution or more, a nearest or farthest point on the origin,
/// and a crossing past the end of the side the point is on.
#[must_use]
pub fn outline(outline: &[Seg2], angle: f64, tolerance: f64) -> Option<Vec<Seg2>> {
    let sane = angle > 0.0 && angle < PI - 1e-6 && tolerance > 0.0;
    if !sane {
        return None;
    }
    let sides = outline.iter().map(Side::of).collect::<Option<Vec<_>>>()?;
    if sides.is_empty() || !convex(&sides, tolerance) {
        return None;
    }
    let sides: Vec<Side> = sides.iter().flat_map(Side::monotone).collect();
    // the ones that leave the section as it turns: those that come nearer
    let front: Vec<bool> = sides
        .iter()
        .map(|s| {
            let [a, b] = s.ends().map(length);
            b - a < -1e-12 * a.max(b)
        })
        .collect();
    let mut out: Vec<Side> = sides
        .iter()
        .zip(&front)
        .map(|(s, &front)| if front { s.turned(angle) } else { *s })
        .collect();
    let mut joins: Vec<Option<Seg2>> = vec![None; sides.len()];
    for (i, side) in sides.iter().enumerate() {
        let j = after(i, sides.len());
        let (next, leads, follows) = (sides.get(j)?, *front.get(i)?, *front.get(j)?);
        if leads == follows {
            continue;
        }
        let [_, at] = side.ends();
        let (r, way) = (length(at), heading(at));
        if r <= tolerance {
            return None;
        }
        let ([_, from], [to, _]) = (side.headings(), next.headings());
        let round = turn(at, [from[0] + to[0], from[1] + to[1]]) / r;
        if leads && round.abs() <= 1e-9 {
            return None;
        }
        if leads && round > 0.0 {
            // the nearest point of a side that faces away: each side up to the crossing
            let half = 0.5 * angle;
            let (kept, gone) = (side.on_ray(way - half)?, next.on_ray(way + half)?);
            let [before, _] = side.split(kept);
            let [_, rest] = next.split(gone);
            let before = before.turned(angle);
            let apart = length(less(before.ends()[1], rest.ends()[0]));
            if before.len() <= tolerance || rest.len() <= tolerance || apart > 1e-9 * (1.0 + r) {
                return None;
            }
            // a side has one nearest point, so its other end is its own
            *out.get_mut(i)? = before;
            *out.get_mut(j)? = rest;
            continue;
        }
        // an arc no farther than the tolerance from its chord is the chord: a wall that short
        // does not hold the arc's own angle
        *joins.get_mut(i)? = Some(if 0.125 * r * angle * angle <= tolerance {
            let ends = [at, turned(at, angle)].map(point);
            let [a, b] = if leads { [ends[1], ends[0]] } else { ends };
            Seg2::Line { a, b }
        } else {
            Seg2::Arc {
                center: point([0.0; 2]),
                radius: r,
                start: if leads { way + angle } else { way },
                sweep: if leads { -angle } else { angle },
            }
        });
    }
    let mut result = Vec::new();
    for (side, join) in out.iter().zip(joins) {
        result.push(side.seg());
        result.extend(join);
    }
    Some(result)
}

/// The frame a turn is a plain one in: its origin on the axis, its x and y axes square to it and
/// to each other, the turn from x to y. `None` for another motion.
#[must_use]
pub fn frame(motion: &Motion) -> Option<[V; 3]> {
    let Motion::Turn { point, axis, .. } = *motion else {
        return None;
    };
    let z = unit(axis)?;
    let least = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .min_by(|a, b| dot(*a, z).abs().total_cmp(&dot(*b, z).abs()))?;
    let x = unit(cross(z, least))?;
    debug_assert!((norm(x) - 1.0).abs() < 1e-9);
    Some([point, x, cross(z, x)])
}
