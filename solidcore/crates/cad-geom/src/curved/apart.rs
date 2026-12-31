//! Whether two faces' surfaces can be told not to meet, at once and with no search: one inside the
//! other, or a plane between them. What tells it bounds the faces by the circles that end them, and is
//! as tight as the faces are near where their axes are within a small angle, however small.
use cad_values::Vec3;

use crate::det::DetMath;
use crate::prelude::*;

use super::GAP_EPS;
use super::geom::{Kind, Surf};
use super::normals::{Ruled, ruled};
use super::special::unit;

/// How far apart (mm) surfaces have to be told to be, against rounding.
const TOLD: f64 = 0.1 * GAP_EPS;

/// A circle about an axis `a`.
#[derive(Clone, Copy)]
struct Circle {
    c: Vec3,
    a: Vec3,
    r: f64,
}

/// What holds a face: the points within `ball` of the lines from one of the circles to the other (one
/// circle, given twice, for a torus).
struct Hull {
    ends: [Circle; 2],
    ball: f64,
}

/// `v` less its part along the unit `a`.
fn across(v: Vec3, a: Vec3) -> Vec3 {
    v - a * v.dot(a)
}

/// The hull of a face of `s` whose second parameter stays in `levels`: `None` for a plane or sphere.
fn hull(s: &Surf, levels: [f64; 2]) -> Option<Hull> {
    let a = s.f.a;
    let ends = |f: &dyn Fn(f64) -> Circle| levels.map(f);
    Some(match s.kind {
        Kind::Cylinder { r } => Hull {
            ends: ends(&|v| Circle {
                c: s.f.o + a * v,
                a,
                r,
            }),
            ball: 0.0,
        },
        Kind::Cone { half } => {
            let (sn, cs) = half.det_sin_cos();
            Hull {
                ends: ends(&|v| Circle {
                    c: s.f.o + a * (v * cs),
                    a,
                    r: v.abs() * sn,
                }),
                ball: 0.0,
            }
        }
        Kind::Torus { big, small } => {
            let core = Circle {
                c: s.f.o,
                a,
                r: big,
            };
            Hull {
                ends: [core, core],
                ball: small,
            }
        }
        Kind::Plane | Kind::Sphere { .. } => return None,
    })
}

/// The most and the least, all round the circle, of `cos ρ - sin z - r` for a cylinder or cone, `ρ`
/// the distance from its axis and `z` the height along it: the signed distance from the surface, or
/// less than that behind a cone's apex.
///
/// With `w` the circle's centre from the axis (square to it, `d` long), `e` the direction to a point of
/// the circle and `s` the sine between the axes, `ρ² = d² + r² (1 - (e·a)²) + 2 r e·w` lies between
/// `(r - d)² - r² s²` and `(r + d)²`. The root is concave: over it lies its tangent at the upper end,
/// under it its chord. Either makes the whole a constant and a part linear in `e`, whose most and
/// least round the circle are the length of its vector in the circle's plane.
fn round(k: &Circle, s: &Ruled) -> (f64, f64) {
    let from = k.c - s.o;
    let z = from.dot(s.a);
    let w = across(from, s.a);
    let d = w.len();
    let swing = |v: Vec3| k.r * across(v, k.a).len();
    let top = d + k.r;
    let most = if top > 0.0 {
        s.cs * (top - k.r * d / top) + swing(w * (s.cs / top) - s.a * s.sn)
    } else {
        0.0
    } - s.sn * z
        - s.r;
    let tilt = k.r * across(s.a, k.a).len();
    let low = (k.r - d) * (k.r - d) - tilt * tilt;
    let least = if low >= 0.0 {
        let root = low.sqrt();
        let sum = (low + 4.0 * k.r * d).sqrt() + root;
        let chord = if sum > 0.0 { 2.0 / sum } else { 0.0 };
        s.cs * (root + k.r * d * chord) - swing(w * (s.cs * chord) - s.a * s.sn) - s.sn * z - s.r
    } else {
        f64::NEG_INFINITY
    };
    (most, least)
}

/// Whether the face held by `h` is wholly inside or wholly round the cylinder or cone `s`. The solid
/// a cylinder or cone bounds is convex: lines whose ends are inside are. Round it only a torus is told
/// to be (the surface goes through its hole).
fn nested(h: &Hull, s: &Ruled) -> bool {
    if h.ends.iter().all(|k| round(k, s).0 < -h.ball - TOLD) {
        return true;
    }
    h.ball > 0.0 && round(&h.ends[0], s).1 > h.ball + TOLD
}

/// The furthest the hull reaches along the unit `n`.
fn furthest(h: &Hull, n: Vec3) -> f64 {
    h.ends
        .iter()
        .map(|k| k.c.dot(n) + k.r * across(n, k.a).len())
        .fold(f64::NEG_INFINITY, f64::max)
        + h.ball
}

/// Whether two tori's tubes are apart, or the first inside the second: from the ranges of the distance from
/// the second's axis and the height along it, round the first's core circle.
fn tubes(k: &Circle, small: f64, sb: &Surf, big: f64, other: f64) -> bool {
    let from = k.c - sb.f.o;
    let z = from.dot(sb.f.a);
    let d = across(from, sb.f.a).len();
    let tilt = k.r * across(sb.f.a, k.a).len();
    let hi = k.r + d;
    let lo = ((k.r - d) * (k.r - d) - tilt * tilt).max(0.0).sqrt();
    let (z0, z1) = (z - tilt, z + tilt);
    let gap = |lo: f64, hi: f64| lo.max(-hi).max(0.0);
    let least = gap(lo - big, hi - big).det_hypot(gap(z0, z1));
    let most = (lo - big)
        .abs()
        .max((hi - big).abs())
        .det_hypot(z0.abs().max(z1.abs()));
    least > small + other + TOLD || most < other - small - TOLD
}

/// The least and the most height along its axis of a face of `s` whose second parameter stays in
/// `levels`; `None` for a plane or sphere.
fn heights(s: &Surf, [lo, hi]: [f64; 2]) -> Option<[f64; 2]> {
    match s.kind {
        Kind::Cylinder { .. } => Some([lo, hi]),
        Kind::Cone { half } => Some([lo * half.det_cos(), hi * half.det_cos()]),
        Kind::Torus { small, .. } => Some([-small, small]),
        Kind::Plane | Kind::Sphere { .. } => None,
    }
}

/// The part of `levels` of a cylinder or cone face of `s` that comes level with a face of `other`
/// between `heights` along that one's axis: past it the face meets only the other's surface drawn on.
/// `None` where none does. A circle of the face at level `v` is between `v · up ± reach · sin` of its
/// origin's height, all linear in `v`.
fn level_with(
    s: &Surf,
    [lo, hi]: [f64; 2],
    other: &Surf,
    [least, most]: [f64; 2],
) -> Option<[f64; 2]> {
    let Some(line) = ruled(s) else {
        return Some([lo, hi]);
    };
    let sin = across(other.f.a, s.f.a).len();
    let at = (s.f.o - other.f.o).dot(other.f.a);
    let up = s.f.a.dot(other.f.a) * line.cs;
    let (r0, r1) = (line.r * sin + TOLD, line.sn * sin);
    // c + k v >= 0, for the circle's top to be over `least` and its bottom under `most`.
    let mut kept = [lo, hi];
    for (c, k) in [(at + r0 - least, up + r1), (most - at + r0, r1 - up)] {
        let [lo, hi] = &mut kept;
        if k > 0.0 {
            *lo = lo.max(-c / k);
        } else if k < 0.0 {
            *hi = hi.min(-c / k);
        } else if c < 0.0 {
            return None;
        }
    }
    (kept[0] <= kept[1]).then_some(kept)
}

/// Whether the face of `sa` whose second parameter stays in `la` and the one of `sb` in `lb` are told
/// not to meet. `false` tells nothing.
pub(crate) fn apart(sa: &Surf, la: [f64; 2], sb: &Surf, lb: [f64; 2]) -> bool {
    match (sa.kind, sb.kind) {
        // A sphere meets a surface only where its centre is no further from it than its radius.
        (Kind::Sphere { r }, _) => return sb.near(sa.f.o).g.abs() > r + TOLD,
        (_, Kind::Sphere { r }) => return sa.near(sb.f.o).g.abs() > r + TOLD,
        _ => {}
    }
    // Only what is level with the other face can meet it.
    let (mut la, mut lb) = (la, lb);
    if let (Some(a), Some(b)) = (heights(sa, la), heights(sb, lb)) {
        let (Some(a), Some(b)) = (level_with(sa, la, sb, b), level_with(sb, lb, sa, a)) else {
            return true;
        };
        (la, lb) = (a, b);
    }
    let (ha, hb) = match (hull(sa, la), hull(sb, lb)) {
        (Some(ha), Some(hb)) => (ha, hb),
        // A plane against what is on one side of it.
        (Some(h), None) => return beside(&h, sb),
        (None, Some(h)) => return beside(&h, sa),
        (None, None) => return false,
    };
    if ruled(sb).is_some_and(|s| nested(&ha, &s)) || ruled(sa).is_some_and(|s| nested(&hb, &s)) {
        return true;
    }
    if let (Kind::Torus { small, .. }, Kind::Torus { big, small: other }) = (sa.kind, sb.kind)
        && (tubes(&ha.ends[0], small, sb, big, other)
            || tubes(&hb.ends[0], other, sa, ha.ends[0].r, small))
    {
        return true;
    }
    // A plane square to either surface's normal toward the middle of the other, or to the line between
    // their middles.
    let middle = |h: &Hull| (h.ends[0].c + h.ends[1].c) * 0.5;
    let (ca, cb) = (middle(&ha), middle(&hb));
    let toward = |s: &Surf, x: Vec3| s.near(x).n.map(|n| n * s.sense);
    [toward(sa, cb), toward(sb, ca).map(|n| -n), unit(cb - ca)]
        .into_iter()
        .flatten()
        .any(|n| -furthest(&hb, -n) - furthest(&ha, n) > TOLD)
}

fn beside(h: &Hull, plane: &Surf) -> bool {
    let (n, at) = (plane.f.a, plane.f.o.dot(plane.f.a));
    -furthest(h, -n) - at > TOLD || at - furthest(h, n) > TOLD
}
