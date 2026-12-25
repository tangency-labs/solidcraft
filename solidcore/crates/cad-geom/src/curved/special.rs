//! Pairs of surfaces whose interiors' nearest points are known in closed form: every pair of points
//! where the distance between two whole surfaces is stationary, or a sample of each line or circle
//! of them, and a sample of each closed curve where the surfaces meet when that is known too.
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;

use crate::det::DetMath;
use crate::prelude::*;

use super::GAP_EPS;
use super::geom::{Frame, Kind, Surf};
use super::normals::{common_normals, round_core};

/// How far (mm) a point or an axis may be from another axis to be taken as on it. Taking surfaces
/// within this and within [`Near::turn`] of each other's axis or direction as exactly so moves one
/// of them, over its face, by at most twice this; the pairs then found, put back on the surfaces,
/// are at most that further apart: 0.4 [`GAP_EPS`] in all.
const ON_LINE: f64 = 0.1 * GAP_EPS;

/// How near two surfaces must be to share an axis or a direction to be taken as so.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near {
    /// A distance (mm), [`ON_LINE`].
    pub tol: f64,
    /// The sine of an angle: [`ON_LINE`] over the faces' reach, so that turning a surface about its
    /// frame's origin by it moves no point of its face by more than [`ON_LINE`].
    pub turn: f64,
}

impl Near {
    /// `reach`: how far a point of either face can be from its own surface's frame origin.
    pub fn new(reach: f64) -> Self {
        Self {
            tol: ON_LINE,
            turn: ON_LINE / reach.max(1.0),
        }
    }
}

/// How to measure two faces' interiors against each other.
pub(crate) enum Plan {
    /// Every pair of interior points where the distance is least, or the surfaces meet, lies on a
    /// line that ends where one of the faces does: the edges find them.
    Skip,
    /// The pairs of points (on the first surface, on the second) where the distance is
    /// stationary, or samples of each set of them; `zeros`: whether where the surfaces meet is
    /// still to be searched.
    Pairs {
        pairs: Vec<(Vec3, Vec3)>,
        zeros: bool,
    },
    /// Nothing known in closed form: the first face's parameters are searched.
    Search,
}

fn parallel(u: Vec3, v: Vec3, turn: f64) -> bool {
    u.cross(v).len() <= turn
}

/// The axis line of a surface of revolution.
fn axis(s: &Surf) -> Option<(Vec3, Vec3)> {
    match s.kind {
        Kind::Cylinder { .. } | Kind::Cone { .. } | Kind::Torus { .. } => Some((s.f.o, s.f.a)),
        _ => None,
    }
}

/// `v` scaled to length 1, however short it is: a point a hair off an axis, but not within
/// [`ON_LINE`] of it, has its own direction from it (`normalized` gives none under 1e-9, and a
/// direction taken instead would put the nearest pair up to that far off).
pub(crate) fn unit(v: Vec3) -> Option<Vec3> {
    let l = v.len();
    (l > 0.0 && l.is_finite()).then(|| v * (1.0 / l))
}

/// The part of `w` square to the unit `a`, taken off twice: once leaves a part along `a` of the
/// rounding of `w`, which against a short remainder (a point a hair off an axis) is no longer
/// small, and turns its direction off the square.
pub(crate) fn square_to(w: Vec3, a: Vec3) -> Vec3 {
    let r = w - a * w.dot(a);
    r - a * r.dot(a)
}

fn on_line(p: Vec3, o: Vec3, a: Vec3, tol: f64) -> bool {
    let w = p - o;
    (w - a * w.dot(a)).len() <= tol
}

/// The axis both surfaces turn about, where there is one.
fn common_axis(sa: &Surf, sb: &Surf, near: Near) -> Option<Frame> {
    let symmetric = |s: &Surf, o: Vec3, a: Vec3| match s.kind {
        Kind::Plane => parallel(s.f.a, a, near.turn),
        Kind::Sphere { .. } => on_line(s.f.o, o, a, near.tol),
        _ => parallel(s.f.a, a, near.turn) && on_line(s.f.o, o, a, near.tol),
    };
    if let Some((o, a)) = axis(sa).or_else(|| axis(sb)) {
        return (symmetric(sa, o, a) && symmetric(sb, o, a))
            .then(|| Frame::new(o, a))
            .flatten();
    }
    match (sa.kind, sb.kind) {
        (Kind::Plane, Kind::Sphere { .. }) => Frame::new(sb.f.o, sa.f.a),
        (Kind::Sphere { .. }, Kind::Plane) => Frame::new(sa.f.o, sb.f.a),
        (Kind::Sphere { .. }, Kind::Sphere { .. }) => {
            Frame::new(sa.f.o, unit(sb.f.o - sa.f.o).unwrap_or(Vec3::Z))
        }
        _ => None,
    }
}

/// How to measure two faces on the surfaces `sa` and `sb` against each other. Surfaces within
/// `near` of sharing an axis or a direction are taken as sharing it.
///
/// A plan never leaves out the only nearest pair of the two faces by more than [`ON_LINE`] twice,
/// and never asks for where the surfaces meet alone without the pairs: where it cannot name them,
/// it searches.
pub(crate) fn plan(sa: &Surf, sb: &Surf, near: Near) -> Plan {
    let cylinders =
        matches!(sa.kind, Kind::Cylinder { .. }) && matches!(sb.kind, Kind::Cylinder { .. });
    if !cylinders && let Some(pairs) = common_normals(sa, sb, near) {
        // All there are, also when there is none.
        return Plan::Pairs { pairs, zeros: true };
    }
    match plan_of(sa, sb, near) {
        Plan::Pairs { pairs, zeros: true } if pairs.is_empty() => Plan::Search,
        other => other,
    }
}

fn plan_of(sa: &Surf, sb: &Surf, near: Near) -> Plan {
    use Kind::{Cone, Cylinder, Plane, Sphere, Torus};
    let turn = near.turn;
    match (sa.kind, sb.kind) {
        (Plane, Plane) => return Plan::Skip,
        (Cylinder { .. }, Cylinder { .. }) if parallel(sa.f.a, sb.f.a, turn) => return Plan::Skip,
        (Plane, Cylinder { .. }) if sa.f.a.dot(sb.f.a).abs() <= turn => return Plan::Skip,
        (Cylinder { .. }, Plane) if sb.f.a.dot(sa.f.a).abs() <= turn => return Plan::Skip,
        _ => {}
    }
    if let Some(frame) = common_axis(sa, sb, near) {
        return Plan::Pairs {
            pairs: meridian(&frame, sa, sb, turn),
            zeros: false,
        };
    }
    let flip =
        |pairs: Vec<(Vec3, Vec3)>| pairs.into_iter().map(|(p, q)| (q, p)).collect::<Vec<_>>();
    match (sa.kind, sb.kind) {
        (Plane, Cylinder { .. } | Cone { .. }) => Plan::Pairs {
            pairs: plane_meets(sa, sb),
            zeros: false,
        },
        (Cylinder { .. } | Cone { .. }, Plane) => Plan::Pairs {
            pairs: flip(plane_meets(sb, sa)),
            zeros: false,
        },
        (Plane, Torus { .. }) => Plan::Pairs {
            pairs: plane_torus(sa, sb),
            zeros: true,
        },
        (Torus { .. }, Plane) => Plan::Pairs {
            pairs: flip(plane_torus(sb, sa)),
            zeros: true,
        },
        (Sphere { .. }, _) => Plan::Pairs {
            pairs: from_centre(sa, sb),
            zeros: true,
        },
        (_, Sphere { .. }) => Plan::Pairs {
            pairs: flip(from_centre(sb, sa)),
            zeros: true,
        },
        (Cylinder { r: r1 }, Cylinder { r: r2 }) => {
            let (pairs, apart) = crossed_cylinders(sa, r1, sb, r2);
            Plan::Pairs {
                pairs,
                zeros: !apart,
            }
        }
        _ if parallel(sa.f.a, sb.f.a, turn) => Plan::Pairs {
            pairs: side_by_side(sa, sb, turn),
            zeros: true,
        },
        (Cylinder { r }, Torus { big, small }) => line_and_ring(sa, r, sb, big, small)
            .map_or(Plan::Search, |pairs| Plan::Pairs { pairs, zeros: true }),
        (Torus { big, small }, Cylinder { r }) => {
            line_and_ring(sb, r, sa, big, small).map_or(Plan::Search, |p| Plan::Pairs {
                pairs: flip(p),
                zeros: true,
            })
        }
        (Torus { .. }, Cone { .. } | Torus { .. }) => {
            round_core(sa, sb).map_or(Plan::Search, |pairs| Plan::Pairs { pairs, zeros: true })
        }
        (Cone { .. }, Torus { .. }) => round_core(sb, sa).map_or(Plan::Search, |p| Plan::Pairs {
            pairs: flip(p),
            zeros: true,
        }),
        _ => Plan::Search,
    }
}

// -------------------------------------------------------------------------------------------------
// Sections in a plane through the axes

/// A piece of a surface's section by a plane through its axis, in that plane's coordinates: a line
/// (a ray from its start where `ray`), or a circle.
#[derive(Clone, Copy, Debug)]
enum Piece {
    Line { p: [f64; 2], d: [f64; 2], ray: bool },
    Circle { c: [f64; 2], r: f64 },
}

/// The section of `s` by the plane of the frame's axis (y) and its first direction (x), whose axis,
/// for a surface of revolution, is parallel to y at `x0`.
fn section(s: &Surf, fr: &Frame) -> Vec<Piece> {
    let w = s.f.o - fr.o;
    let (x0, y0) = (w.dot(fr.e1), w.dot(fr.a));
    let up = s.f.a.dot(fr.a).signum();
    match s.kind {
        Kind::Plane => {
            // A plane square to the axis.
            vec![Piece::Line {
                p: [x0, y0],
                d: [1.0, 0.0],
                ray: false,
            }]
        }
        Kind::Cylinder { r } => [-1.0, 1.0]
            .map(|k| Piece::Line {
                p: [x0 + k * r, y0],
                d: [0.0, 1.0],
                ray: false,
            })
            .to_vec(),
        Kind::Cone { half } => [-1.0, 1.0]
            .map(|k| Piece::Line {
                p: [x0, y0],
                d: [k * half.det_sin(), up * half.det_cos()],
                ray: true,
            })
            .to_vec(),
        Kind::Sphere { r } => vec![Piece::Circle { c: [x0, y0], r }],
        Kind::Torus { big, small } => [-1.0, 1.0]
            .map(|k| Piece::Circle {
                c: [x0 + k * big, y0],
                r: small,
            })
            .to_vec(),
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn at(p: [f64; 2], d: [f64; 2], t: f64) -> [f64; 2] {
    [p[0] + d[0] * t, p[1] + d[1] * t]
}
fn len(a: [f64; 2]) -> f64 {
    a[0].det_hypot(a[1])
}

/// The points of `piece` nearest and furthest from `x` that are stationary, and the ends.
fn stationary(piece: &Piece, x: [f64; 2]) -> Vec<[f64; 2]> {
    match *piece {
        Piece::Line { p, d, ray } => {
            let t = dot(sub(x, p), d);
            let mut out = Vec::new();
            if !ray || t >= 0.0 {
                out.push(at(p, d, t));
            }
            if ray {
                out.push(p);
            }
            out
        }
        Piece::Circle { c, r } => {
            // At the centre every point is: a sample of them. A direction that is off by rounding
            // moves the points by far less than the gap's bracket.
            let w = sub(x, c);
            let l = len(w);
            let u = if l > 0.0 {
                [w[0] / l, w[1] / l]
            } else {
                [1.0, 0.0]
            };
            [1.0, -1.0].map(|k| at(c, u, k * r)).to_vec()
        }
    }
}

/// Where two pieces meet; lines within `turn` of parallel are taken as parallel.
fn meets(a: &Piece, b: &Piece, turn: f64) -> Vec<[f64; 2]> {
    let on = |piece: &Piece, x: [f64; 2]| match *piece {
        Piece::Line { p, d, ray } => !ray || dot(sub(x, p), d) >= 0.0,
        Piece::Circle { .. } => true,
    };
    let line_circle = |p: [f64; 2], d: [f64; 2], c: [f64; 2], r: f64| -> Vec<[f64; 2]> {
        let t = dot(sub(c, p), d);
        let foot = at(p, d, t);
        let off = len(sub(c, foot));
        if off >= r {
            return Vec::new();
        }
        let half = (r * r - off * off).sqrt();
        vec![at(p, d, t - half), at(p, d, t + half)]
    };
    let found = match (*a, *b) {
        (Piece::Line { p, d, .. }, Piece::Line { p: q, d: e, .. }) => {
            let den = cross(d, e);
            if den.abs() <= turn {
                Vec::new()
            } else {
                vec![at(p, d, cross(sub(q, p), e) / den)]
            }
        }
        (Piece::Line { p, d, .. }, Piece::Circle { c, r })
        | (Piece::Circle { c, r }, Piece::Line { p, d, .. }) => line_circle(p, d, c, r),
        (Piece::Circle { c: c1, r: r1 }, Piece::Circle { c: c2, r: r2 }) => {
            let dc = sub(c2, c1);
            let l = len(dc);
            if l <= 0.0 || l >= r1 + r2 || l <= (r1 - r2).abs() {
                Vec::new()
            } else {
                let x = (l * l + r1 * r1 - r2 * r2) / (2.0 * l);
                let half = (r1 * r1 - x * x).max(0.0).sqrt();
                let u = [dc[0] / l, dc[1] / l];
                let m = at(c1, u, x);
                vec![
                    [m[0] - u[1] * half, m[1] + u[0] * half],
                    [m[0] + u[1] * half, m[1] - u[0] * half],
                ]
            }
        }
    };
    found
        .into_iter()
        .filter(|x| on(a, *x) && on(b, *x))
        .collect()
}

/// Pairs of points of two pieces where their distance is stationary, where they meet, and a sample
/// of a set of them where it is all at one distance (concentric circles). Parallel lines are left
/// out: theirs is a line on each surface, which ends where a face does.
fn piece_pairs(a: &Piece, b: &Piece, turn: f64) -> Vec<([f64; 2], [f64; 2])> {
    let mut out: Vec<([f64; 2], [f64; 2])> =
        meets(a, b, turn).into_iter().map(|x| (x, x)).collect();
    match (*a, *b) {
        (Piece::Line { .. }, Piece::Line { .. }) => {}
        (Piece::Line { .. }, Piece::Circle { c, .. }) => {
            for foot in stationary(a, c) {
                out.extend(stationary(b, foot).into_iter().map(|q| (foot, q)));
            }
        }
        (Piece::Circle { c, .. }, Piece::Line { .. }) => {
            for foot in stationary(b, c) {
                out.extend(stationary(a, foot).into_iter().map(|p| (p, foot)));
            }
        }
        (Piece::Circle { c: c1, r: r1 }, Piece::Circle { c: c2, r: r2 }) => {
            let dc = sub(c2, c1);
            let l = len(dc);
            let u = if l > 0.0 {
                [dc[0] / l, dc[1] / l]
            } else {
                [0.37f64.det_cos(), 0.37f64.det_sin()]
            };
            for k1 in [1.0, -1.0] {
                for k2 in [1.0, -1.0] {
                    out.push((at(c1, u, k1 * r1), at(c2, u, k2 * r2)));
                }
            }
        }
    }
    // A ray's start (a cone's apex) against the other piece.
    for (piece, other, first) in [(a, b, true), (b, a, false)] {
        if let Piece::Line { p, ray: true, .. } = *piece {
            for q in stationary(other, p) {
                out.push(if first { (p, q) } else { (q, p) });
            }
        }
    }
    out
}

/// Two surfaces turning about one axis: the pairs in a plane through it, each turned to three
/// angles about it (a pair turned to any angle is as far apart).
fn meridian(fr: &Frame, sa: &Surf, sb: &Surf, turn: f64) -> Vec<(Vec3, Vec3)> {
    let (pa, pb) = (section(sa, fr), section(sb, fr));
    let lift = |x: [f64; 2], th: f64| fr.o + fr.a * x[1] + fr.radial(th) * x[0];
    let mut out = Vec::new();
    for a in &pa {
        for b in &pb {
            for (p, q) in piece_pairs(a, b, turn) {
                for k in 0..3 {
                    let th = 0.123 + TAU * f64::from(k) / 3.0;
                    out.push((lift(p, th), lift(q, th)));
                }
            }
        }
    }
    out
}

/// Two surfaces of revolution with parallel axes (not one axis). A surface's normal at a point
/// lies in the plane through its axis and the point, so a line square to both surfaces lies in
/// both such planes: either they are one, the plane of the axes, or the line is where they cross,
/// parallel to the axes. Only a torus has normals along its axis, on its top and bottom circles;
/// so for two tori the pairs are also the points of those circles over each other, where the two
/// tori's core circles cross seen along the axes. (Where they only touch, that point is in the
/// plane of the axes.)
fn side_by_side(sa: &Surf, sb: &Surf, turn: f64) -> Vec<(Vec3, Vec3)> {
    let w = sb.f.o - sa.f.o;
    let (o, a) = (sa.f.o, sa.f.a);
    // The plane through the other axis, however near this one it is (`Frame::toward` gives none
    // under 1e-9, and a plane taken instead puts the pairs up to that far off).
    let fr = unit(square_to(w, a)).map(|e1| Frame {
        o,
        a,
        e1,
        e2: a.cross(e1),
    });
    let Some(fr) = fr.or_else(|| Frame::new(o, a)) else {
        return Vec::new();
    };
    let (pa, pb) = (section(sa, &fr), section(sb, &fr));
    let lift = |x: [f64; 2]| fr.o + fr.a * x[1] + fr.e1 * x[0];
    let mut out = Vec::new();
    for a in &pa {
        for b in &pb {
            out.extend(
                piece_pairs(a, b, turn)
                    .into_iter()
                    .map(|(p, q)| (lift(p), lift(q))),
            );
        }
    }
    if let (Kind::Torus { big: b1, small: s1 }, Kind::Torus { big: b2, small: s2 }) =
        (sa.kind, sb.kind)
    {
        let core_a = Piece::Circle {
            c: [0.0, 0.0],
            r: b1,
        };
        let core_b = Piece::Circle {
            c: [w.dot(fr.e1), w.dot(fr.e2)],
            r: b2,
        };
        let zb = w.dot(fr.a);
        for x in meets(&core_a, &core_b, turn) {
            let over = |h: f64| fr.o + fr.e1 * x[0] + fr.e2 * x[1] + fr.a * h;
            for ha in [s1, -s1] {
                for hb in [s2, -s2] {
                    out.push((over(ha), over(zb + hb)));
                }
            }
        }
    }
    out
}

// -------------------------------------------------------------------------------------------------
// Others

/// A plane and a cylinder or cone (not about its normal): no stationary pairs; where they meet is
/// an ellipse when the plane cuts every line of the surface, which three points sample.
fn plane_meets(plane: &Surf, s: &Surf) -> Vec<(Vec3, Vec3)> {
    let (n, o) = (plane.f.a, plane.f.o);
    let mut out = Vec::new();
    let mut cut = |p0: Vec3, d: Vec3, ray: bool| {
        let den = n.dot(d);
        if den == 0.0 {
            return;
        }
        let t = n.dot(o - p0) / den;
        if !ray || t >= 0.0 {
            let x = p0 + d * t;
            out.push((x, x));
        }
    };
    match s.kind {
        Kind::Cylinder { r } => {
            for k in 0..3 {
                let th = 0.31 + TAU * f64::from(k) / 3.0;
                cut(s.f.o + s.f.radial(th) * r, s.f.a, false);
            }
        }
        Kind::Cone { half } => {
            let (sn, cs) = half.det_sin_cos();
            let na = n.dot(s.f.a);
            let across = (n - s.f.a * na).len();
            // An ellipse (or circle): every line of the cone meets the plane on one side.
            if cs * na.abs() > sn * across {
                for k in 0..3 {
                    let th = 0.31 + TAU * f64::from(k) / 3.0;
                    cut(s.f.o, s.f.radial(th) * sn + s.f.a * cs, true);
                }
            }
        }
        _ => {}
    }
    out
}

/// A plane and a torus (its axis not along the normal): the four points whose normal is the
/// plane's, each with its foot on the plane.
fn plane_torus(plane: &Surf, t: &Surf) -> Vec<(Vec3, Vec3)> {
    let Kind::Torus { big, small } = t.kind else {
        return Vec::new();
    };
    let (n, f) = (plane.f.a, &t.f);
    let Some(e_n) = unit(square_to(n, f.a)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for k in [1.0, -1.0] {
        let e = e_n * k;
        let phi0 = n.dot(f.a).det_atan2(n.dot(e));
        for phi in [phi0, phi0 + PI] {
            let q = f.o + e * (big + small * phi.det_cos()) + f.a * (small * phi.det_sin());
            let p = q - n * (q - plane.f.o).dot(n);
            out.push((p, q));
        }
    }
    out
}

/// A sphere against another surface: the line between stationary points passes through its
/// centre, so they are the other surface's points stationary from the centre, each with the two
/// points of the sphere on the line to it.
///
/// Off the axis by any amount, the direction away from it is used: where rounding turns it, the
/// points stay on the surface and their distance grows by about the square of the rounding over
/// the centre's distance from the axis, never more than twice that distance. On the axis exactly,
/// the stationary points make circles, sampled in any direction.
fn from_centre(sphere: &Surf, s: &Surf) -> Vec<(Vec3, Vec3)> {
    let Kind::Sphere { r } = sphere.kind else {
        return Vec::new();
    };
    let c = sphere.f.o;
    let f = &s.f;
    let w = c - f.o;
    let z = w.dot(f.a);
    let e = unit(square_to(w, f.a)).unwrap_or(f.e1);
    let mut feet: Vec<Vec3> = Vec::new();
    match s.kind {
        Kind::Plane => feet.push(c - f.a * z),
        Kind::Cylinder { r: rr } => feet.extend([1.0, -1.0].map(|k| f.o + f.a * z + e * (k * rr))),
        Kind::Cone { half } => {
            let (sn, cs) = half.det_sin_cos();
            for k in [1.0, -1.0] {
                let g = e * (k * sn) + f.a * cs;
                let t = w.dot(g);
                if t > 0.0 {
                    feet.push(f.o + g * t);
                }
            }
            feet.push(f.o);
        }
        Kind::Sphere { r: rr } => {
            if let Some(u) = unit(c - f.o) {
                feet.extend([1.0, -1.0].map(|k| f.o + u * (k * rr)));
            }
        }
        Kind::Torus { big, small } => {
            for k in [1.0, -1.0] {
                // At the core circle the whole circle of the tube about it is as near: a sample.
                let tube = f.o + e * (k * big);
                let v = unit(c - tube).unwrap_or(e);
                feet.extend([1.0, -1.0].map(|j| tube + v * (j * small)));
            }
        }
    }
    let mut out = Vec::new();
    for q in feet {
        if let Some(u) = unit(q - c) {
            out.extend([1.0, -1.0].map(|k| (c + u * (k * r), q)));
        }
    }
    out
}

/// A cylinder and a torus whose axes are neither shared nor parallel: the stationary pairs lie on
/// the lines from the torus's core circle square to the cylinder's axis where their length is
/// stationary along the circle (the line from a core point to its foot on the axis is then in the
/// tube's meridian plane, square to both surfaces). The squared length along the circle is
/// `A + B cos u + C sin u + D cos 2u + E sin 2u`; the zeros of its derivative `g` are bracketed by
/// halving `[0, 2π)` and dropping every piece whose ends' `|g|` add to more than its width times a
/// bound on `|g'|` (such a piece holds no zero), down to pieces of 1e-12 rad, over which the length
/// changes by nothing measurable. Every zero is found, however near the axes are to parallel (where
/// the length is nearly the same all round and a search of the faces cannot finish); `None` where
/// the pieces kept are too many to be few zeros, or none is kept (the faces are then searched).
fn line_and_ring(
    cyl: &Surf,
    r: f64,
    torus: &Surf,
    big: f64,
    small: f64,
) -> Option<Vec<(Vec3, Vec3)>> {
    let (o, a, t) = (cyl.f.o, cyl.f.a, &torus.f);
    let (p, q) = (t.e1 * big, t.e2 * big);
    let w0 = t.o - o;
    let across = square_to(w0, a);
    let (be, ga) = (p.dot(a), q.dot(a));
    let (b, c) = (2.0 * p.dot(across), 2.0 * q.dot(across));
    let (d, e) = (-0.5 * (be * be - ga * ga), -be * ga);
    let g = |u: f64| {
        let ((s1, c1), (s2, c2)) = (u.det_sin_cos(), (2.0 * u).det_sin_cos());
        -b * s1 + c * c1 - 2.0 * d * s2 + 2.0 * e * c2
    };
    let bound = b.abs() + c.abs() + 4.0 * (d.abs() + e.abs());
    // What rounding `g` may be off by (its terms are under `bound`, its angle off by an ulp of 2π),
    // allowed at both ends: where a zero's slope is the bound itself, its pieces' ends are only
    // just under it.
    let slack = 4.0 * 1e-15 * bound;
    let mut zeros: Vec<f64> = Vec::new();
    if bound > 0.0 {
        let mut stack: Vec<(f64, f64, f64, f64)> = Vec::new();
        let n = 64;
        let at = |k: usize| TAU * k as f64 / n as f64;
        for k in 0..n {
            let (lo, hi) = (at(k), at(k + 1));
            stack.push((lo, hi, g(lo), g(hi)));
        }
        while let Some((lo, hi, glo, ghi)) = stack.pop() {
            if glo.abs() + ghi.abs() > bound * (hi - lo) + slack {
                continue;
            }
            if hi - lo <= 1e-12 {
                zeros.push(0.5 * (lo + hi));
                if zeros.len() > 256 {
                    return None;
                }
                continue;
            }
            let mid = 0.5 * (lo + hi);
            let gm = g(mid);
            stack.push((lo, mid, glo, gm));
            stack.push((mid, hi, gm, ghi));
        }
    }
    if bound == 0.0 {
        // The same length all round: any point of the circle is one.
        zeros.push(0.0);
    }
    if zeros.is_empty() {
        // A periodic length has a least and a most: none kept is rounding gone wrong.
        return None;
    }
    let mut out = Vec::new();
    for u in zeros {
        let core = t.o + t.radial(u) * big;
        // A core point on the axis: the surfaces meet there, which the search finds.
        let Some(n) = unit(square_to(core - o, a)) else {
            continue;
        };
        let foot = o + a * (core - o).dot(a);
        for k1 in [1.0, -1.0] {
            for k2 in [1.0, -1.0] {
                out.push((foot + n * (k1 * r), core + n * (k2 * small)));
            }
        }
    }
    Some(out)
}

/// Two cylinders whose axes are not parallel: the stationary pairs lie on the line square to both
/// axes. Where along the first axis it is, is the least of the distance from the second axis,
/// `|b + s a|` with `a` and `b` the first axis's direction and origin across the second's: `a` is
/// worked out from the difference of the two directions, so it keeps its precision however near
/// parallel they are (a product like `u · v` would round away all of an angle under 1e-8). Where
/// the axes are nearly parallel the place along them is still only as good as the rounding of `b`
/// over the angle, but the distance changes there only by the square of that.
///
/// Also whether the surfaces are apart: their axes further apart than both radii (by more than
/// [`GAP_EPS`], against rounding), so that no point of one is within the other's radius of its axis
/// and where they meet need not be searched. The axes' distance is the length of `b` square to `a`,
/// which keeps its precision as `a` and `b` do.
fn crossed_cylinders(sa: &Surf, r1: f64, sb: &Surf, r2: f64) -> (Vec<(Vec3, Vec3)>, bool) {
    let v = sb.f.a;
    let u = if sa.f.a.dot(v) < 0.0 { -sa.f.a } else { sa.f.a };
    let d = u - v;
    let a = square_to(d, v);
    let b = square_to(sa.f.o - sb.f.o, v);
    let aa = a.dot(a);
    if aa <= 0.0 {
        return (Vec::new(), false);
    }
    let p1 = sa.f.o + u * (-b.dot(a) / aa);
    let p2 = sb.f.o + v * (p1 - sb.f.o).dot(v);
    let Some(dir) = (p2 - p1)
        .normalized()
        .or_else(|| unit(d.cross(v)))
        .or_else(|| unit(a))
    else {
        return (Vec::new(), false);
    };
    let apart = unit(a).is_some_and(|ua| square_to(b, ua).len() > r1 + r2 + GAP_EPS);
    let mut out = Vec::new();
    for k1 in [1.0, -1.0] {
        for k2 in [1.0, -1.0] {
            out.push((p1 + dir * (k1 * r1), p2 + dir * (k2 * r2)));
        }
    }
    (out, apart)
}
