//! Making a part from what a kernel gives of its body, once: its faces' surfaces and sides, its edges
//! as lines and arcs in each face's parameters, cells and pieces with spheres, its vertices' normals
//! and its shells. The kernel is asked here only, through [`Given`]: which side a face's material is
//! on, and which side of its edges a few points of a sphere or torus are.
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cad_values::{Seg2, Vec2, Vec3};

use super::geom::{Curve, Frame, Kind, Surf, wrap};
use super::trim::{Ring, Ruling, Trim, edge_distance, holds, holds_with, reach};
use super::{Cell, Curved, Edge, Face, Given, GivenCurve, GivenFace, Piece, Vertex};
use crate::analytic::Analytic;
use crate::det::DetMath;
use crate::prelude::*;
use crate::vec_geom::Vec3Geom;

/// Bodies with more faces or edges are not read.
const MAX_FACES: usize = 512;
const MAX_EDGES: usize = 2048;
/// How far an edge may stray from its faces' surfaces and its vertices: a share of the part's size,
/// and at most so much (mm). A gap between two parts as read can be more than their solids' by what
/// both stray. The touch band it is held against is a millionth of the largest part's size and at
/// most 1e-3 mm (`touch_band` in the engine's contact sweep), so the two together stay within a fifth
/// of the band at every size; without the cap they would pass it from 5 m on.
const READ_TOL: f64 = 1e-7;
const MOST_READ_TOL: f64 = 1e-4;
/// How near directions have to be to parallel to be read as such (the sine of the angle).
const ALIGNED: f64 = 1e-9;
/// Cells and edge pieces are made no wider than this share of the part's size.
const LEAF_SHARE: f64 = 0.1;
/// Most cells kept for one face.
const MAX_CELLS: usize = 4096;

pub(super) fn build(given: &Given<'_>) -> Option<Curved> {
    let nf = given.faces.len();
    if nf == 0 || nf > MAX_FACES || given.edges.len() > MAX_EDGES {
        return None;
    }
    let scale = given.size.max(1.0);
    let tol = read_tol(scale);
    let leaf = LEAF_SHARE * scale;
    let mut edges = Vec::new();
    for e in given.edges {
        let [v0, v1] = e.ends;
        let (p0, p1) = (*given.points.get(v0)?, *given.points.get(v1)?);
        let curve = match &e.curve {
            GivenCurve::Line => Curve::Line {
                a: p0,
                d: (p1 - p0).normalized()?,
                len: p0.dist(p1),
            },
            GivenCurve::Circle {
                center,
                axis,
                start,
                radius,
                span,
            } => Curve::Arc {
                f: Frame::toward(*center, *axis, *start - *center)?,
                r: *radius,
                span: *span,
            },
            GivenCurve::Traced(samples) => {
                let [fa, fb] = e.faces;
                let (sa, sb) = (&given.faces.get(fa)?.surface, &given.faces.get(fb)?.surface);
                let closed = p0.dist(p1) <= tol;
                if fa == fb {
                    seam_circle(samples, closed, sa, tol)?
                } else {
                    traced_circle(samples, closed, sa, sb, tol)?
                }
            }
        };
        if !joins(&curve, p0, p1, tol) {
            return None;
        }
        let pieces = pieces(&curve, leaf);
        let (center, radius) = enclose(pieces.iter().map(|p| (p.c, p.r)));
        edges.push(Edge {
            curve,
            faces: e.faces,
            pieces,
            center,
            radius,
        });
    }
    let mut faces = Vec::new();
    for (f, face) in given.faces.iter().enumerate() {
        faces.push(read_face(given, f, face, &edges, scale, tol)?);
    }
    // Each vertex's normal so far (`None`: it has none), and whether a face's corner is there.
    let mut corners = vec![(Some(Vec3::ZERO), false); given.points.len()];
    for (face, from) in faces.iter().zip(given.faces) {
        corner_normals(face, &from.loops, given, &edges, scale, &mut corners);
    }
    let vertices = given
        .points
        .iter()
        .zip(corners)
        .map(|(p, (n, on))| Vertex {
            p: *p,
            normal: n.filter(|_| on).and_then(Vec3Geom::normalized),
        })
        .collect();
    let shells = shells(nf, &edges);
    let (center, radius) = enclose(faces.iter().map(|f| (f.center, f.radius)));
    Some(Curved {
        faces,
        edges,
        vertices,
        shells,
        center,
        radius,
        scale,
    })
}

/// How far a part of size `scale` may stray from what it is read as (mm).
fn read_tol(scale: f64) -> f64 {
    (READ_TOL * scale).min(MOST_READ_TOL)
}

/// Whether `curve` goes from `p0` to `p1` within `tol`. Each end is held to it on its own: a distance
/// that is not a number is refused at either.
fn joins(curve: &Curve, p0: Vec3, p1: Vec3, tol: f64) -> bool {
    let end = curve.end();
    end > 0.0 && curve.point(0.0).dist(p0) <= tol && curve.point(end).dist(p1) <= tol
}

/// The axis two surfaces turn about together, where there is one: a line through a sphere's
/// centre, a plane's normal through the other's axis or centre.
fn shared_axis(sa: &Analytic, sb: &Analytic, tol: f64) -> Option<(Vec3, Vec3)> {
    let axis = |s: &Analytic| match *s {
        Analytic::Cylinder { point: o, axis, .. }
        | Analytic::Cone { apex: o, axis, .. }
        | Analytic::Torus {
            center: o, axis, ..
        } => Some((Vec3::from(o), Vec3::from(axis))),
        Analytic::Plane { .. } | Analytic::Sphere { .. } => None,
    };
    let parallel = |u: Vec3, v: Vec3| u.cross(v).len() <= ALIGNED;
    let on = |p: Vec3, o: Vec3, a: Vec3| {
        let w = p - o;
        (w - a * w.dot(a)).len() <= tol
    };
    // Whether `s` turns about the line through `o` along `a`.
    let about = |s: &Analytic, o: Vec3, a: Vec3| match *s {
        Analytic::Plane { normal, .. } => parallel(Vec3::from(normal), a),
        Analytic::Sphere { center, .. } => on(Vec3::from(center), o, a),
        _ => axis(s).is_some_and(|(q, b)| parallel(a, b) && on(q, o, a)),
    };
    if let Some((o, a)) = axis(sa).or_else(|| axis(sb)) {
        return (about(sa, o, a) && about(sb, o, a)).then_some((o, a));
    }
    match (*sa, *sb) {
        (Analytic::Sphere { center, .. }, Analytic::Plane { normal, .. })
        | (Analytic::Plane { normal, .. }, Analytic::Sphere { center, .. }) => {
            Some((Vec3::from(center), Vec3::from(normal)))
        }
        (Analytic::Sphere { center: c1, .. }, Analytic::Sphere { center: c2, .. }) => {
            let (c1, c2) = (Vec3::from(c1), Vec3::from(c2));
            Some((c1, (c2 - c1).normalized()?))
        }
        _ => None,
    }
}

/// The circle a traced edge between two faces is, where their surfaces turn about one axis (so
/// they meet in circles about it) and the edge's samples (start to end) lie on one; `closed`: the
/// edge ends where it starts.
fn traced_circle(
    samples: &[Vec3],
    closed: bool,
    sa: &Analytic,
    sb: &Analytic,
    tol: f64,
) -> Option<Curve> {
    let (o, a) = shared_axis(sa, sb, tol)?;
    let &start = samples.first()?;
    let center = o + a * (start - o).dot(a);
    arc_through(samples, closed, center, a, start.dist(center), tol)
}

/// The circle a seam of a sphere or a torus is, where the kernel gives it as a spline: a great
/// circle of the sphere, or a circle round the torus's tube, through the seam's samples (start to
/// end). It is drawn on the surface itself, so whatever the kernel's spline is off it by, the seam
/// stays inside its face (seams bound nothing: a face's test and the search leave them out).
fn seam_circle(samples: &[Vec3], closed: bool, surface: &Analytic, tol: f64) -> Option<Curve> {
    let &start = samples.first()?;
    match *surface {
        Analytic::Sphere { center, radius } => {
            let center = Vec3::from(center);
            let normal = samples
                .iter()
                .map(|p| (start - center).cross(*p - center))
                .max_by(|x, y| x.len().total_cmp(&y.len()))?
                .normalized()?;
            arc_through(samples, closed, center, normal, radius, tol)
        }
        Analytic::Torus {
            center,
            axis,
            major,
            minor,
        } => {
            let (center, a) = (Vec3::from(center), Vec3::from(axis));
            let w = start - center;
            let out = (w - a * w.dot(a)).normalized()?;
            arc_through(
                samples,
                closed,
                center + out * major,
                a.cross(out),
                minor,
                tol,
            )
        }
        _ => None,
    }
}

/// The arc of the circle about `center` in the plane square to `a`, radius `r`, through the samples
/// (start to end) within `tol`, turning the way they go; `closed`: it ends where it starts.
fn arc_through(
    samples: &[Vec3],
    closed: bool,
    center: Vec3,
    a: Vec3,
    r: f64,
    tol: f64,
) -> Option<Curve> {
    let &start = samples.first()?;
    if r <= tol
        || samples
            .iter()
            .any(|p| (*p - center).dot(a).abs() > tol || (p.dist(center) - r).abs() > tol)
    {
        return None;
    }
    // Turn the way the samples go.
    for a in [a, -a] {
        let f = Frame::toward(center, a, start - center)?;
        let angles: Vec<f64> = samples.iter().map(|p| f.angle(*p)).collect();
        let span = if closed { TAU } else { *angles.last()? };
        let inner = angles.get(1..angles.len() - 1)?;
        if inner.is_sorted_by(|a, b| a < b) && inner.iter().all(|t| *t > 0.0 && *t < span) {
            return Some(Curve::Arc { f, r, span });
        }
    }
    None
}

/// A sphere holding the spheres given.
fn enclose(spheres: impl Iterator<Item = (Vec3, f64)> + Clone) -> (Vec3, f64) {
    let (mut lo, mut hi) = (
        Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for (c, r) in spheres.clone() {
        lo = lo.min(c - Vec3::new(r, r, r));
        hi = hi.max(c + Vec3::new(r, r, r));
    }
    let c = (lo + hi) * 0.5;
    (c, spheres.map(|(x, r)| x.dist(c) + r).fold(0.0, f64::max))
}

/// `curve` cut into pieces no longer than `leaf` (256 at most), each with a sphere holding it.
fn pieces(curve: &Curve, leaf: f64) -> Vec<Piece> {
    let (end, speed) = (curve.end(), curve.speed());
    let n = ((end * speed / leaf).ceil() as usize).clamp(1, 256);
    (0..n)
        .map(|i| {
            let (s0, s1) = (end * i as f64 / n as f64, end * (i + 1) as f64 / n as f64);
            Piece {
                s0,
                s1,
                c: curve.point(0.5 * (s0 + s1)),
                r: 0.5 * (s1 - s0) * speed,
            }
        })
        .collect()
}

/// The surface of face `f` with its outward side (asked of the kernel at a point of the face), its
/// edges in the surface's parameters, and its cells.
fn read_face(
    given: &Given<'_>,
    f: usize,
    face: &GivenFace,
    edges: &[Edge],
    scale: f64,
    tol: f64,
) -> Option<Face> {
    let loops = &face.loops;
    let (kind, o, a) = match face.surface {
        Analytic::Plane { origin, normal } => (Kind::Plane, origin, normal),
        Analytic::Cylinder {
            axis,
            point,
            radius,
        } if radius > 0.0 => (Kind::Cylinder { r: radius }, point, axis),
        Analytic::Cone {
            axis,
            apex,
            half_angle,
        } if half_angle > 1e-6 && half_angle < PI / 2.0 - 1e-6 => {
            (Kind::Cone { half: half_angle }, apex, axis)
        }
        Analytic::Sphere { center, radius } if radius > 0.0 => {
            (Kind::Sphere { r: radius }, center, [0.0, 0.0, 1.0])
        }
        Analytic::Torus {
            axis,
            center,
            major,
            minor,
        } if minor > 0.0 && major > minor => (
            Kind::Torus {
                big: major,
                small: minor,
            },
            center,
            axis,
        ),
        _ => return None,
    };
    let mut surf = Surf {
        kind,
        f: Frame::new(Vec3::from(o), Vec3::from(a))?,
        sense: 1.0,
    };
    let seam = |e: usize| edges.get(e).is_some_and(Edge::is_seam);
    let uses: Vec<(usize, bool)> = loops
        .iter()
        .flatten()
        .map(|(e, fwd)| (*e as usize, *fwd))
        .collect();
    let bounds: Vec<usize> = uses
        .iter()
        .filter(|(e, _)| !seam(*e))
        .map(|(e, _)| *e)
        .collect();
    // Every edge on the surface.
    for (e, _) in &uses {
        let c = &edges.get(*e)?.curve;
        let end = c.end();
        if (0..=4).any(|i| surf.near(c.point(end * f64::from(i) / 4.0)).g.abs() > tol) {
            return None;
        }
    }
    // The outward side, from the kernel's normal at a point of the face.
    let at = match bounds.first() {
        Some(e) => {
            let c = &edges.get(*e)?.curve;
            c.point(0.5 * c.end())
        }
        None => surf.point(0.3, 0.2),
    };
    let given_n = (given.outward)(f, at)?;
    let ours = surf.near(at).n?;
    let side = given_n.dot(ours);
    if side.abs() < 0.5 {
        return None;
    }
    if matches!(surf.kind, Kind::Plane) {
        if side < 0.0 {
            surf.f = Frame::new(surf.f.o, -surf.f.a)?;
        }
    } else {
        surf.sense = side.signum();
    }
    let trim = trim_of(&surf, loops, edges, &seam, tol)?;
    let mut face = Face {
        surf,
        trim,
        bounds,
        cells: Vec::new(),
        center: Vec3::ZERO,
        radius: 0.0,
        apex: false,
    };
    // Points of a sphere or torus whose side the kernel tells.
    if matches!(face.trim, Trim::Sphere { .. } | Trim::Torus { .. }) {
        let found = references(given, f, &face, edges, scale);
        if found.is_empty() {
            return None;
        }
        match &mut face.trim {
            Trim::Sphere { refs, .. } => {
                *refs = found
                    .iter()
                    .map(|(uv, side)| (face.surf.point(uv[0], uv[1]), *side))
                    .collect();
            }
            Trim::Torus { refs, .. } => *refs = found,
            _ => {}
        }
    }
    let (lo, hi) = domain(&mut face, edges, scale)?;
    cells(&mut face, edges, scale, lo, hi)?;
    Some(face)
}

/// The face's edges in its surface's parameters; `None` where one cannot be put so.
fn trim_of(
    surf: &Surf,
    loops: &[Vec<(u32, bool)>],
    edges: &[Edge],
    seam: &dyn Fn(usize) -> bool,
    tol: f64,
) -> Option<Trim> {
    let f = &surf.f;
    let parallel = |u: Vec3, v: Vec3| u.cross(v).len() <= ALIGNED;
    let on_axis = |p: Vec3| f.cyl(p).1 <= tol;
    // An arc's range of angle about the surface's axis, from its start, the way it turns.
    let turn = |c: &Curve| -> Option<(f64, f64)> {
        let Curve::Arc { f: af, span, .. } = *c else {
            return None;
        };
        let start = f.angle(c.point(0.0));
        Some(if af.a.dot(f.a) > 0.0 {
            (start, span)
        } else {
            (wrap(start - span), span)
        })
    };
    let mut rings = Vec::new();
    let mut rulings = Vec::new();
    let mut segs = Vec::new();
    let mut arcs = Vec::new();
    let mut parallels = Vec::new();
    let mut meridians = Vec::new();
    for lp in loops {
        for (e, fwd) in lp {
            let e = *e as usize;
            if seam(e) {
                continue;
            }
            let c = edges.get(e)?.curve;
            match (surf.kind, c) {
                (Kind::Plane, Curve::Line { a, d, len }) => {
                    let (p, q) = (surf.param(a), surf.param(a + d * len));
                    let (p, q) = (Vec2::new(p[0], p[1]), Vec2::new(q[0], q[1]));
                    let s = if *fwd {
                        Seg2::Line { a: p, b: q }
                    } else {
                        Seg2::Line { a: q, b: p }
                    };
                    segs.push((s, s.bounds()));
                }
                (Kind::Plane, Curve::Arc { f: af, r, span }) if parallel(af.a, f.a) => {
                    let c2 = surf.param(af.o);
                    let w = c.point(0.0) - af.o;
                    let start = w.dot(f.e2).det_atan2(w.dot(f.e1));
                    let sweep = span * af.a.dot(f.a).signum();
                    let s = if *fwd {
                        Seg2::Arc {
                            center: Vec2::new(c2[0], c2[1]),
                            radius: r,
                            start,
                            sweep,
                        }
                    } else {
                        Seg2::Arc {
                            center: Vec2::new(c2[0], c2[1]),
                            radius: r,
                            start: start + sweep,
                            sweep: -sweep,
                        }
                    };
                    segs.push((s, s.bounds()));
                }
                (Kind::Cylinder { .. }, Curve::Line { a, d, len }) if parallel(d, f.a) => {
                    let (h0, h1) = ((a - f.o).dot(f.a), (a + d * len - f.o).dot(f.a));
                    rulings.push(Ruling {
                        th: f.angle(a),
                        lo: h0.min(h1),
                        hi: h0.max(h1),
                    });
                }
                (Kind::Cone { .. }, Curve::Line { a, d, len })
                    if (a - f.o).cross(d).len() <= tol =>
                {
                    let (t0, t1) = ((a - f.o).len(), (a + d * len - f.o).len());
                    let far = if t0 > t1 { a } else { a + d * len };
                    rulings.push(Ruling {
                        th: f.angle(far),
                        lo: t0.min(t1),
                        hi: t0.max(t1),
                    });
                }
                (Kind::Cylinder { r: rr }, Curve::Arc { f: af, r, .. })
                    if parallel(af.a, f.a) && on_axis(af.o) && (r - rr).abs() <= tol =>
                {
                    let (lo, span) = turn(&c)?;
                    rings.push(Ring {
                        level: (af.o - f.o).dot(f.a),
                        lo,
                        span,
                    });
                }
                (Kind::Cone { .. }, Curve::Arc { f: af, .. })
                    if parallel(af.a, f.a) && on_axis(af.o) =>
                {
                    let (lo, span) = turn(&c)?;
                    rings.push(Ring {
                        level: (c.point(0.0) - f.o).len(),
                        lo,
                        span,
                    });
                }
                (Kind::Sphere { .. }, Curve::Arc { .. }) => arcs.push(c),
                (Kind::Torus { .. }, Curve::Arc { f: af, .. })
                    if parallel(af.a, f.a) && on_axis(af.o) =>
                {
                    let (lo, span) = turn(&c)?;
                    parallels.push(Ring {
                        level: surf.param(c.point(0.0))[1],
                        lo,
                        span,
                    });
                }
                (Kind::Torus { big, small }, Curve::Arc { f: af, r, span })
                    if af.a.dot(f.a).abs() <= ALIGNED =>
                {
                    let (z, rho, _) = f.cyl(af.o);
                    let th = f.angle(af.o);
                    let around = f.radial(th + PI / 2.0);
                    if z.abs() > tol
                        || (rho - big).abs() > tol
                        || (r - small).abs() > tol
                        || !parallel(af.a, around)
                    {
                        return None;
                    }
                    let start = surf.param(c.point(0.0))[1];
                    let lo = if af.a.dot(around) < 0.0 {
                        start
                    } else {
                        wrap(start - span)
                    };
                    meridians.push(Ring {
                        level: th,
                        lo,
                        span,
                    });
                }
                _ => return None,
            }
        }
    }
    Some(match surf.kind {
        Kind::Plane => Trim::Plane { segs },
        Kind::Cylinder { .. } | Kind::Cone { .. } => {
            if rings.is_empty() {
                return None;
            }
            Trim::Ruled { rings, rulings }
        }
        Kind::Sphere { .. } if arcs.is_empty() => Trim::Whole,
        Kind::Sphere { .. } => Trim::Sphere {
            arcs,
            refs: Vec::new(),
        },
        Kind::Torus { .. } if parallels.is_empty() && meridians.is_empty() => Trim::Whole,
        Kind::Torus { .. } => Trim::Torus {
            parallels,
            meridians,
            refs: Vec::new(),
        },
    })
}

/// Points of a sphere or torus face, away from its edges, with the side the kernel puts them on.
fn references(
    given: &Given<'_>,
    f: usize,
    face: &Face,
    edges: &[Edge],
    scale: f64,
) -> Vec<([f64; 2], bool)> {
    let mut out = Vec::new();
    let away = |x: f64, levels: &[Ring]| {
        levels
            .iter()
            .all(|l| wrap(x - l.level).min(wrap(l.level - x)) > 1e-3)
    };
    for th in [0.71, 2.93, 4.41, 1.57, 5.6] {
        for phi in [0.31, -0.43, 1.02, -1.13, 0.05, 2.4, 3.9] {
            if out.len() >= 3 {
                return out;
            }
            let phi = if matches!(face.surf.kind, Kind::Torus { .. }) {
                wrap(phi)
            } else if phi.abs() < PI / 2.0 {
                phi
            } else {
                continue;
            };
            if let Trim::Torus {
                parallels,
                meridians,
                ..
            } = &face.trim
                && (!away(phi, parallels) || !away(th, meridians))
            {
                continue;
            }
            let p = face.surf.point(th, phi);
            if edge_distance(edges, face, p) <= 1e-4 * scale {
                continue;
            }
            if let Some(on) = (given.on_face)(f, p, 1e-6 * scale) {
                out.push(([th, phi], on));
            }
        }
    }
    out
}

/// The parameter box that holds the face. For a cone, whether it holds its apex.
fn domain(face: &mut Face, edges: &[Edge], scale: f64) -> Option<([f64; 2], [f64; 2])> {
    Some(match &face.trim {
        Trim::Plane { segs } => {
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for (_, b) in segs {
                lo = [lo[0].min(b.min.x), lo[1].min(b.min.y)];
                hi = [hi[0].max(b.max.x), hi[1].max(b.max.y)];
            }
            (lo[0] <= hi[0] && lo[1] <= hi[1]).then_some((lo, hi))?
        }
        Trim::Ruled { rings, rulings } => {
            let [mut lo, hi] = reach(rings, rulings);
            if let Kind::Cone { .. } = face.surf.kind {
                // Points next to the apex are told by the path from them alone, not by the face's
                // ends, which this settles; where one's path passes the end of an edge, the next.
                face.apex = true;
                let near_apex = |th: f64| face.surf.point(th, 1e-6 * hi.max(1e-3));
                face.apex = lo <= 1e-9 * scale
                    || [0.37, 2.41, 4.53]
                        .iter()
                        .find_map(|th| holds(edges, scale, face, near_apex(*th)))?;
                if face.apex {
                    lo = 0.0;
                }
            }
            ([0.0, lo], [TAU, hi])
        }
        Trim::Sphere { .. } => ([0.0, -PI / 2.0], [TAU, PI / 2.0]),
        Trim::Torus { .. } | Trim::Whole => match face.surf.kind {
            Kind::Sphere { .. } => ([0.0, -PI / 2.0], [TAU, PI / 2.0]),
            _ => ([0.0, 0.0], [TAU, TAU]),
        },
    })
}

/// Cells of the box `lo`..`hi` no wider than the leaf size, those wholly off the face dropped.
fn cells(face: &mut Face, edges: &[Edge], scale: f64, lo: [f64; 2], hi: [f64; 2]) -> Option<()> {
    let leaf = LEAF_SHARE * scale;
    let mut stack = vec![(lo, hi, 0usize)];
    let mut out = Vec::new();
    while let Some((lo, hi, depth)) = stack.pop() {
        let sp = face.surf.spread(lo, hi);
        let (hu, hv) = (0.5 * (hi[0] - lo[0]), 0.5 * (hi[1] - lo[1]));
        let r = sp.su * hu + sp.sv * hv;
        let c = face.surf.point(lo[0] + hu, lo[1] + hv);
        let near = edge_distance(edges, face, c);
        let side = if matches!(face.trim, Trim::Whole) {
            Some(true)
        } else {
            holds_with(scale, face, c, near)
        };
        if near > r && side == Some(false) {
            continue;
        }
        let inside = near > r && side == Some(true);
        if r <= leaf || depth >= 24 {
            out.push(Cell {
                lo,
                hi,
                c,
                r,
                inside,
            });
            if out.len() > MAX_CELLS {
                return None;
            }
            continue;
        }
        if sp.su * hu >= sp.sv * hv {
            let m = lo[0] + hu;
            stack.push((lo, [m, hi[1]], depth + 1));
            stack.push(([m, lo[1]], hi, depth + 1));
        } else {
            let m = lo[1] + hv;
            stack.push((lo, [hi[0], m], depth + 1));
            stack.push(([lo[0], m], hi, depth + 1));
        }
    }
    if out.is_empty() {
        return None;
    }
    (face.center, face.radius) = enclose(out.iter().map(|c| (c.c, c.r)));
    face.cells = out;
    Some(())
}

/// Adds each corner of `face` to its vertex's angle-weighted normal: the face's outward normal at
/// the vertex times the angle between its two edges there, measured across the face.
fn corner_normals(
    face: &Face,
    loops: &[Vec<(u32, bool)>],
    given: &Given<'_>,
    edges: &[Edge],
    scale: f64,
    corners: &mut [(Option<Vec3>, bool)],
) {
    let side = inner_side(face, loops, edges, scale);
    for lp in loops {
        for (i, (e_in, f_in)) in lp.iter().enumerate() {
            let Some((e_out, f_out)) = lp.get((i + 1) % lp.len()) else {
                continue;
            };
            let (e_in, e_out) = (*e_in as usize, *e_out as usize);
            let (Some(a), Some(b)) = (edges.get(e_in), edges.get(e_out)) else {
                continue;
            };
            let Some([start, end]) = given.edges.get(e_in).map(|e| e.ends) else {
                continue;
            };
            let v = if *f_in { end } else { start };
            let Some((slot, on)) = corners.get_mut(v) else {
                continue;
            };
            *on = true;
            let (Some(p), Some(side)) = (given.points.get(v), side) else {
                *slot = None;
                continue;
            };
            let (ca, cb) = (&a.curve, &b.curve);
            let d_in = if *f_in {
                -ca.deriv(ca.end())
            } else {
                ca.deriv(0.0)
            };
            let d_out = if *f_out {
                cb.deriv(0.0)
            } else {
                -cb.deriv(cb.end())
            };
            let (Some(d_in), Some(d_out), Some(n)) =
                (d_in.normalized(), d_out.normalized(), face.surf.normal(*p))
            else {
                *slot = None;
                continue;
            };
            let turn = n.dot(d_out.cross(d_in)).det_atan2(d_out.dot(d_in));
            match sector(turn, side) {
                Some(angle) => {
                    if let Some(s) = slot.as_mut() {
                        *s += n * angle;
                    }
                }
                None => *slot = None,
            }
        }
    }
}

/// The angle a face has at a corner whose edges leave it `turn` apart (from the outgoing edge to the
/// incoming one, about the outward normal), the face on the `side` given. `None` at a cusp, where
/// the edges leave the corner along one line the same way: whether the face's angle there is 0 or
/// a whole turn is told by the edges' curvature, not by the sign of a turn that is only rounding.
fn sector(turn: f64, side: f64) -> Option<f64> {
    (turn.abs() > ALIGNED).then(|| wrap(turn * side))
}

/// +1 where the face lies to the left of its edges' directions seen from outside, -1 to the right:
/// a point a little to each side of an edge's middle, told by the face's own test.
fn inner_side(face: &Face, loops: &[Vec<(u32, bool)>], edges: &[Edge], scale: f64) -> Option<f64> {
    for (e, fwd) in loops.iter().flatten() {
        let e = *e as usize;
        if !face.bounds.contains(&e) {
            continue;
        }
        let c = &edges.get(e)?.curve;
        let mid = 0.5 * c.end();
        let p = c.point(mid);
        let Some(n) = face.surf.normal(p) else {
            continue;
        };
        let along = if *fwd { 1.0 } else { -1.0 };
        let Some(w) = n.cross(c.deriv(mid) * along).normalized() else {
            continue;
        };
        for step in [1e-3, 1e-4, 1e-5] {
            let off = |k: f64| {
                face.surf
                    .near(p + w * (k * step * scale))
                    .foot
                    .and_then(|q| holds(edges, scale, face, q))
            };
            match (off(1.0), off(-1.0)) {
                (Some(true), Some(false)) => return Some(1.0),
                (Some(false), Some(true)) => return Some(-1.0),
                _ => {}
            }
        }
    }
    None
}

/// The faces of each connected piece of the boundary.
fn shells(nf: usize, edges: &[Edge]) -> Vec<Vec<usize>> {
    // Each face's link towards the one that stands for its piece.
    let mut link: Vec<usize> = (0..nf).collect();
    let root = |link: &[usize], mut x: usize| {
        while let Some(&next) = link.get(x)
            && next != x
        {
            x = next;
        }
        x
    };
    for e in edges {
        let (a, b) = (root(&link, e.faces[0]), root(&link, e.faces[1]));
        if let Some(x) = link.get_mut(a) {
            *x = b;
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for f in 0..nf {
        out.entry(root(&link, f)).or_default().push(f);
    }
    out.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two parts' reading tolerances together stay within a fifth of the touch band, a millionth of the
    /// larger's size and at most 1e-3 mm.
    #[test]
    fn reading_stays_inside_the_touch_band_at_every_size() {
        for size in [1.0_f64, 100.0, 1e3, 5e3, 1e4, 1e6] {
            let band = (1e-6 * size).min(1e-3);
            assert!(2.0 * read_tol(size) <= 0.2 * band * (1.0 + 1e-12), "{size}");
        }
    }

    /// An edge joins its vertices when both ends do; one end that is no number is enough to refuse it.
    #[test]
    fn an_edge_ends_at_both_its_vertices() {
        let (a, d) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.0, 0.0));
        let line = Curve::Line { a, d, len: 4.0 };
        let b = a + d * 4.0;
        let none = Vec3::new(f64::NAN, 2.0, 3.0);
        assert!(joins(&line, a, b, 1e-6));
        for (p0, p1) in [(a, none), (none, b), (none, none), (b, b), (a, a)] {
            assert!(!joins(&line, p0, p1, 1e-6), "{p0:?} {p1:?}");
        }
    }

    /// At a corner whose two edges leave it along one line the same way, the face's angle is 0 or a
    /// whole turn by the edges' curvature; the turn between them is rounding either way, so the
    /// corner is given no angle (and its vertex no normal) instead of one picked by that rounding's
    /// sign.
    #[test]
    fn cusp_corners_have_no_angle() {
        for turn in [1e-17, -1e-17, 0.0, 3e-16] {
            for side in [1.0, -1.0] {
                assert_eq!(sector(turn, side), None, "{turn} {side}");
            }
        }
        assert!((sector(PI / 2.0, 1.0).unwrap() - PI / 2.0).abs() < 1e-15);
        assert!((sector(PI / 2.0, -1.0).unwrap() - 1.5 * PI).abs() < 1e-15);
        assert!((sector(PI, 1.0).unwrap() - PI).abs() < 1e-15);
    }
}
