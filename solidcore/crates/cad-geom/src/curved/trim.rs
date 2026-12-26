//! Whether a point of a face's surface is on the face: the face's edges in the surface's
//! parameters, crossed by a path from the point to a point whose side is known.
use std::f64::consts::TAU;

use cad_values::{Seg2, Vec2, Vec3};

use crate::Aabb2;
use crate::det::DetMath;
use crate::prelude::*;
use crate::profile::winds_round;

use super::geom::{Curve, Kind, in_turn, wrap};
use super::{Edge, Face};

/// Points nearer a face's edges than this, relative to the part's size, are not placed on either
/// side (the edges decide there).
pub(crate) const NEAR: f64 = 1e-9;

/// A circle of a surface of revolution at one level, over a range of the angle about the axis:
/// on a cylinder the level is the height, on a cone the distance from the apex, on a torus the
/// angle round the tube (a parallel) or about the axis (a meridian, whose range is round the tube).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ring {
    pub level: f64,
    pub lo: f64,
    pub span: f64,
}

/// A straight edge of a cylinder or cone, along it, at angle `th`, from level `lo` to `hi`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ruling {
    pub th: f64,
    pub lo: f64,
    pub hi: f64,
}

/// A face's edges as its surface's parameters have them (seams left out: a path crosses a seam
/// twice or not at all).
pub(crate) enum Trim {
    /// In the plane's frame, loops of lines and arcs, each with its box.
    Plane { segs: Vec<(Seg2, Aabb2)> },
    /// A cylinder or cone: a path from a point along the surface away from the apex or upward
    /// reaches infinity, crossing only the rings above.
    Ruled {
        rings: Vec<Ring>,
        rulings: Vec<Ruling>,
    },
    /// A sphere: its arcs, and points of the sphere whose side the body's kernel told once.
    Sphere {
        arcs: Vec<Curve>,
        refs: Vec<(Vec3, bool)>,
    },
    /// A torus: its parallels and meridians, and points (as angles about the axis and round the
    /// tube) whose side the body's kernel told once.
    Torus {
        parallels: Vec<Ring>,
        meridians: Vec<Ring>,
        refs: Vec<([f64; 2], bool)>,
    },
    /// No edges but seams: the whole surface.
    Whole,
}

/// The lowest and the highest level the edges of a cylinder's or cone's face come to.
pub(crate) fn reach(rings: &[Ring], rulings: &[Ruling]) -> [f64; 2] {
    rings
        .iter()
        .map(|r| r.level)
        .chain(rulings.iter().flat_map(|r| [r.lo, r.hi]))
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
            [lo.min(x), hi.max(x)]
        })
}

/// The distance from `p` to the nearest edge of `face` (seams left out).
pub(crate) fn edge_distance(edges: &[Edge], face: &Face, p: Vec3) -> f64 {
    face.bounds
        .iter()
        .filter_map(|e| edges.get(*e))
        .map(|e| e.curve.nearest(p).1.dist(p))
        .fold(f64::INFINITY, f64::min)
}

/// Whether `p`, a point of `face`'s surface in the part's frame, is on the face: `None` within
/// [`NEAR`] of its edges, or where the path taken runs along an edge or through its end.
pub(crate) fn holds(edges: &[Edge], scale: f64, face: &Face, p: Vec3) -> Option<bool> {
    holds_with(scale, face, p, edge_distance(edges, face, p))
}

/// [`holds`] with the edge distance already known.
pub(crate) fn holds_with(scale: f64, face: &Face, p: Vec3, edges: f64) -> Option<bool> {
    let near = NEAR * scale;
    if edges <= near {
        return None;
    }
    let s = &face.surf;
    match &face.trim {
        Trim::Whole => Some(true),
        Trim::Plane { segs } => {
            let [u, v] = s.param(p);
            Some(winds_round(Vec2::new(u, v), segs.iter().map(|(s, _)| s)))
        }
        Trim::Ruled { rings, rulings } => {
            let [th, level] = s.param(p);
            let across = |at: f64| match s.kind {
                Kind::Cylinder { r } => r,
                Kind::Cone { half } => at.abs() * half.det_sin(),
                _ => 1.0,
            };
            // The face lies between its lowest and highest edges, or, where a cone's holds its
            // apex, from there up: a point past them is off it, whichever way it is turned. (The
            // path up would otherwise stop at the end of a ring at the point's turn: a point on
            // the line of a straight edge, as at a rounded box's corners, or in the plane a
            // countersink is cut in half by.)
            let [lo, hi] = reach(rings, rulings);
            if (level < lo - near && !face.apex) || level > hi + near {
                return Some(false);
            }
            let mut odd = false;
            // Rings the path passes at an end of: at each level as many must end there as start
            // there, the arcs meeting there, and the path crosses the circle they make once per
            // pair (level, starts less ends, arcs).
            let mut ends: Vec<(f64, i32, u32)> = Vec::new();
            for ring in rings {
                if ring.level <= level {
                    continue;
                }
                let d = in_turn(th, ring.lo, ring.span);
                let w = across(ring.level);
                if d.abs() * w > near {
                    odd ^= d > 0.0;
                    continue;
                }
                let from = wrap(th - ring.lo);
                let way = if from.min(TAU - from) * w <= near {
                    1
                } else if (from - ring.span).abs() * w <= near {
                    -1
                } else {
                    return None;
                };
                match ends.iter_mut().find(|e| (e.0 - ring.level).abs() <= near) {
                    Some(e) => {
                        e.1 += way;
                        e.2 += 1;
                    }
                    None => ends.push((ring.level, way, 1)),
                }
            }
            for (_, way, arcs) in ends {
                if way != 0 {
                    return None;
                }
                odd ^= (arcs / 2) % 2 == 1;
            }
            for r in rulings {
                let d = wrap(th - r.th).min(wrap(r.th - th));
                if d * across(level) <= near && r.hi > level {
                    return None;
                }
            }
            Some(odd)
        }
        Trim::Sphere { arcs, refs } => refs
            .iter()
            .find_map(|(r, side)| sphere_path(s.f.o, p, *r, arcs, near).map(|odd| *side != odd)),
        Trim::Torus {
            parallels,
            meridians,
            refs,
        } => {
            let Kind::Torus { big, small } = s.kind else {
                return None;
            };
            let at = s.param(p);
            refs.iter().find_map(|(r, side)| {
                torus_path(at, *r, parallels, meridians, big, small, near).map(|odd| *side != odd)
            })
        }
    }
}

/// Whether the shorter great circle arc from `p` to `r` (points of the sphere about `c`) crosses
/// the arcs an odd number of times; `None` where it runs along one, touches one, or passes an end.
fn sphere_path(c: Vec3, p: Vec3, r: Vec3, arcs: &[Curve], near: f64) -> Option<bool> {
    let (u, w) = (p - c, r - c);
    let rad = u.len();
    let m = u.cross(w).normalized()?;
    if u.cross(w).len() <= 1e-6 * rad * rad || u.dot(w) <= -0.999_999 * rad * rad {
        return None;
    }
    let reach = u.cross(w).dot(m).det_atan2(u.dot(w));
    let mut odd = false;
    for arc in arcs {
        let Curve::Arc { f, r: ar, span } = *arc else {
            return None;
        };
        let (a, b, d) = (ar * m.dot(f.e1), ar * m.dot(f.e2), m.dot(f.o - c));
        let amp = a.det_hypot(b);
        if amp <= near {
            if d.abs() <= near {
                return None;
            }
            continue;
        }
        let x = -d / amp;
        if x.abs() >= 1.0 - 1e-12 {
            if x.abs() <= 1.0 + 1e-9 {
                return None;
            }
            continue;
        }
        let (phi0, dphi) = (b.det_atan2(a), x.det_acos());
        for phi in [phi0 + dphi, phi0 - dphi] {
            let on = in_turn(wrap(phi), 0.0, span);
            if on.abs() * ar <= near {
                return None;
            }
            if on < 0.0 {
                continue;
            }
            let q = arc.point(wrap(phi)) - c;
            let at = u.cross(q).dot(m).det_atan2(u.dot(q));
            if at.abs() * rad <= near || (at - reach).abs() * rad <= near {
                return None;
            }
            odd ^= at > 0.0 && at < reach;
        }
    }
    Some(odd)
}

/// Whether a path on the torus from `p` to `r` (angles about the axis and round the tube) crosses
/// the edges an odd number of times: round the tube at `p`'s angle then about the axis at `r`'s
/// tube angle, or the other way; `None` where both run along an edge or pass an end.
fn torus_path(
    p: [f64; 2],
    r: [f64; 2],
    parallels: &[Ring],
    meridians: &[Ring],
    big: f64,
    small: f64,
    near: f64,
) -> Option<bool> {
    // Angles (radians) a point of the torus moves by `near` round the tube, and about the axis at
    // the least distance from it.
    let tube = near / small.max(1e-300);
    let about = near / (big - small).max(1e-300);
    let apart = |x: f64, y: f64| wrap(x - y).min(wrap(y - x));
    let overlap =
        |a: f64, sa: f64, b: f64, sb: f64| in_turn(a, b, sb) >= 0.0 || in_turn(b, a, sa) >= 0.0;
    // A leg from angle `from` turning `turn` with the other angle held at `at`: round the tube
    // (`round`, crossing parallels) or about the axis (crossing meridians). Its crossings' parity,
    // or `None` where it runs along an edge, passes an edge's end, or ends on an edge.
    let leg = |round: bool, at: f64, from: f64, turn: f64| -> Option<bool> {
        let (crossed, along, tol_cross, tol_at) = if round {
            (parallels, meridians, tube, about)
        } else {
            (meridians, parallels, about, tube)
        };
        let mut odd = false;
        for e in crossed {
            let on = in_turn(at, e.lo, e.span);
            let d = in_turn(e.level, from, turn);
            if on.abs() <= tol_at && d >= -tol_cross {
                return None;
            }
            if on < 0.0 || d < -tol_cross {
                continue;
            }
            if d <= tol_cross {
                return None;
            }
            odd = !odd;
        }
        for e in along {
            if apart(e.level, at) <= tol_at && overlap(from, turn, e.lo, e.span) {
                return None;
            }
        }
        Some(odd)
    };
    let (dt, dp) = (wrap(r[0] - p[0]), wrap(r[1] - p[1]));
    // Round the tube at p's angle about the axis, then about the axis at r's tube angle.
    let first = leg(true, p[0], p[1], dp).and_then(|a| leg(false, r[1], p[0], dt).map(|b| a ^ b));
    // About the axis at p's tube angle, then round the tube at r's angle about the axis.
    first.or_else(|| {
        leg(false, p[1], p[0], dt).and_then(|a| leg(true, r[0], p[1], dp).map(|b| a ^ b))
    })
}
