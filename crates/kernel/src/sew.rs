//! Sewing a solid from face descriptions: each face is its boundary loops (lines, circular
//! arcs and Bézier chains, counter-clockwise about the outward normal; holes clockwise)
//! and its surface (planar, revolved from a line, extruded from an arc, or ruled between two
//! Bézier chains). Vertices and edges at the same places are shared, so the faces close into
//! one shell without booleans — for solids whose faces are known exactly, such as folded
//! sheet metal.
//!
//! The faces are assembled by scx's shared finishing step ([`scx_step::assemble::Assembler`],
//! through [`assemble`]) with exactly the topology the descriptions give: shared edges, shells,
//! exact pcurves and orientation. No tolerance stitching is involved: two sheets of material
//! meeting along one geometric edge give the edge once for each wedge of material, which scx
//! keeps as one edge of four uses.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use std::collections::HashMap;
use std::sync::Arc;

use scx_brep::op::{Cx, OwedMark, Proofs};
use scx_brep::{Document, EdgeId, FaceId};
use scx_curve::{Circle, Curve, Line};
use scx_num::budget::{Budget, Stop};
use scx_num::frame::{Frame, Sense};
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_nurbs::{Approach, KnotVector, NurbsCurve};
use scx_nurbs_surface::{Net, NurbsSurface};
use scx_step::assemble::{Assembler, BoundSpec, EdgeSpec as AsmEdge, FaceSpec as AsmFace, ShellSpec};
use scx_step::{Note, ShellRole, SolidOrSheet, Uncertainty};
use scx_surface::{Cone, Cylinder, Plane, Surface};
use solidcraft_geom::Ring;
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::{KernelError, Result, guard};

/// Most control points of one Bézier chain edge.
pub const MAX_CHAIN_POINTS: usize = 3 * 1024 + 1;
/// Highest degree of a Bézier chain's pieces.
pub const MAX_CHAIN_DEGREE: usize = 9;

/// A boundary edge.
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeSpec {
    Line {
        a: Vec3,
        b: Vec3,
    },
    /// A circular arc from `a` to `b` through `mid`.
    Arc {
        a: Vec3,
        b: Vec3,
        mid: Vec3,
    },
    /// A chain of Bézier pieces of degree `degree` (1…[`MAX_CHAIN_DEGREE`]): `degree`·n + 1
    /// control points (n ≥ 1); the curve passes through `ctrl[0]`, `ctrl[degree]`, …
    /// `ctrl[degree·n]`. For curves with no exact line, arc or conic form, such as a font's
    /// outline (cubic) or a cut-out edge traced across a sheet metal bend.
    Chain {
        degree: usize,
        ctrl: Arc<[Vec3]>,
    },
}

impl EdgeSpec {
    fn ends(&self) -> (Vec3, Vec3) {
        match self {
            EdgeSpec::Line { a, b } | EdgeSpec::Arc { a, b, .. } => (*a, *b),
            EdgeSpec::Chain { ctrl, .. } => (ctrl.first().copied().unwrap_or(Vec3::ZERO), ctrl.last().copied().unwrap_or(Vec3::ZERO)),
        }
    }

    /// The way the edge leaves its start (`None` when that cannot be told).
    fn start_dir(&self) -> Option<Vec3> {
        let d = match self {
            EdgeSpec::Line { a, b } => *b - *a,
            // The circle through a, mid and b, inverted about a, is the line through the images
            // of mid and b, which runs along the circle's tangent at a.
            EdgeSpec::Arc { a, b, mid } => {
                let (m, e) = (*mid - *a, *b - *a);
                m * (1.0 / m.len2()) - e * (1.0 / e.len2())
            }
            EdgeSpec::Chain { ctrl, .. } => {
                let first = *ctrl.first()?;
                ctrl.iter().skip(1).map(|p| *p - first).find(|d| d.len() > 1e-12)?
            }
        };
        d.normalized()
    }

    /// The same edge, run the other way.
    pub fn reversed(&self) -> EdgeSpec {
        match self {
            EdgeSpec::Line { a, b } => EdgeSpec::Line { a: *b, b: *a },
            EdgeSpec::Arc { a, b, mid } => EdgeSpec::Arc { a: *b, b: *a, mid: *mid },
            EdgeSpec::Chain { degree, ctrl } => EdgeSpec::Chain { degree: *degree, ctrl: ctrl.iter().rev().copied().collect() },
        }
    }

    /// A point telling apart edges with the same ends, whichever way they run.
    fn mid_key(&self) -> Option<Key> {
        match self {
            EdgeSpec::Line { .. } => None,
            EdgeSpec::Arc { mid, .. } => Some(key(*mid)),
            EdgeSpec::Chain { ctrl, .. } => {
                // Summed in pairs from both ends, so that the chain run either way gives the very
                // same point: a font's control points are simple fractions, whose mean can fall
                // exactly halfway between two steps of the key, where summing in another order
                // would round it to the other one.
                let n = ctrl.len();
                let sum = (0..n.div_ceil(2)).fold(Vec3::ZERO, |s, i| match (ctrl.get(i), ctrl.get(n - 1 - i)) {
                    (Some(p), Some(q)) if i != n - 1 - i => s + (*p + *q),
                    (Some(p), _) => s + *p,
                    _ => s,
                });
                Some(key(sum * (1.0 / n.max(1) as f64)))
            }
        }
    }

    fn valid(&self) -> bool {
        match self {
            EdgeSpec::Line { a, b } => a.is_finite() && b.is_finite(),
            EdgeSpec::Arc { a, b, mid } => a.is_finite() && b.is_finite() && mid.is_finite(),
            EdgeSpec::Chain { degree, ctrl } => {
                (1..=MAX_CHAIN_DEGREE).contains(degree)
                    && ctrl.len() > *degree
                    && ctrl.len() <= MAX_CHAIN_POINTS
                    && (ctrl.len() - 1) % degree == 0
                    && ctrl.iter().all(|p| p.is_finite())
            }
        }
    }
}

/// A face's surface.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfSpec {
    /// The plane of the boundary.
    Plane,
    /// The surface the line `a`→`b` sweeps turning `angle` about the axis.
    Revolved { a: Vec3, b: Vec3, axis_origin: Vec3, axis: Vec3, angle: f64 },
    /// The surface an arc sweeps moving along `dir`.
    Extruded { a: Vec3, b: Vec3, mid: Vec3, dir: Vec3 },
    /// The straight lines joining equal parameters of two Bézier chains of one degree with the
    /// same number of pieces, `a` and `b` running the same way; both chains lie on it as
    /// boundary edges.
    Ruled { a: EdgeSpec, b: EdgeSpec },
}

/// A face: boundary loops, surface, and a point on it with its outward normal (curved faces).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceSpec {
    pub loops: Vec<Vec<EdgeSpec>>,
    pub surface: SurfSpec,
    pub probe: Option<(Vec3, Vec3)>,
}

type Key = (i64, i64, i64);

fn key(p: Vec3) -> Key {
    let q = |x: f64| (x * 1e6).round() as i64;
    (q(p.x), q(p.y), q(p.z))
}

/// How near (mm) two edge ends weld into one vertex wherever they fall on the grid of [`key`].
/// The grid alone joins the ends in one of its cells, but not two ends a hair apart on either
/// side of a cell's border: a corner at x = 84.0764335 lies on a border, and the same corner
/// worked out again through a bend can land 1e-14 mm to the other side, leaving its face's loop
/// open. The planar booleans close loops over gaps up to 1e-6 mm, so the weld reaches as far.
const WELD: f64 = 1e-6;

/// The faces with every edge end within [`WELD`] of an end met earlier in a neighbouring cell of
/// the grid moved onto that end, so that [`key`] finds one vertex for both; `None` when no end
/// moves. Ends in one cell stay as they are (the grid already joins them).
fn welded(faces: &[FaceSpec]) -> Option<Vec<FaceSpec>> {
    // The end each cell's ends weld to: the first met in it, or a nearer one in a neighbour.
    let mut at: HashMap<Key, Vec3> = HashMap::new();
    let mut moves = false;
    for f in faces {
        // A ruled surface's chains end on the vertices of its boundary.
        let ruled: Vec<&EdgeSpec> = match &f.surface {
            SurfSpec::Ruled { a, b } => vec![a, b],
            _ => Vec::new(),
        };
        for e in f.loops.iter().flatten().chain(ruled) {
            let (a, b) = e.ends();
            for p in [a, b] {
                let k = key(p);
                if !p.is_finite() || at.contains_key(&k) {
                    continue;
                }
                let mut near = None;
                for (dx, dy, dz) in (-1i64..=1).flat_map(|x| (-1i64..=1).flat_map(move |y| (-1i64..=1).map(move |z| (x, y, z)))) {
                    let n = (k.0.saturating_add(dx), k.1.saturating_add(dy), k.2.saturating_add(dz));
                    if n != k
                        && let Some(q) = at.get(&n).filter(|q| q.dist(p) < WELD)
                    {
                        near = Some(*q);
                        break;
                    }
                }
                moves |= near.is_some();
                at.insert(k, near.unwrap_or(p));
            }
        }
    }
    if !moves {
        return None;
    }
    let weld = |p: Vec3| if p.is_finite() { at.get(&key(p)).copied().filter(|q| key(*q) != key(p)).unwrap_or(p) } else { p };
    let edge = |e: &EdgeSpec| match e {
        EdgeSpec::Line { a, b } => EdgeSpec::Line { a: weld(*a), b: weld(*b) },
        EdgeSpec::Arc { a, b, mid } => EdgeSpec::Arc { a: weld(*a), b: weld(*b), mid: *mid },
        EdgeSpec::Chain { degree, ctrl } => {
            let mut ctrl = ctrl.to_vec();
            let n = ctrl.len();
            for i in [0, n.saturating_sub(1)] {
                if let Some(p) = ctrl.get_mut(i) {
                    *p = weld(*p);
                }
            }
            EdgeSpec::Chain { degree: *degree, ctrl: ctrl.into() }
        }
    };
    Some(
        faces
            .iter()
            .map(|f| FaceSpec {
                loops: f.loops.iter().map(|l| l.iter().map(edge).collect()).collect(),
                surface: match &f.surface {
                    SurfSpec::Ruled { a, b } => SurfSpec::Ruled { a: edge(a), b: edge(b) },
                    s => s.clone(),
                },
                probe: f.probe,
            })
            .collect(),
    )
}

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn pt(p: Vec3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

fn xv(p: Vec3) -> XVec3 {
    XVec3::new(p.x, p.y, p.z)
}

/// An scx refusal of the geometry sew made.
fn refused(e: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("sew: {e}"))
}

/// The frame at `origin` with z along `z` and x the part of `x` square to it.
fn frame(origin: Vec3, z: Vec3, x: Vec3) -> Result<Frame> {
    Frame::new(pt(origin), xv(z), xv(x)).ok_or_else(|| refused("a frame with no direction"))
}

/// A non-rational B-spline curve of `degree` on the full knot vector `knots`.
fn nurbs_curve(degree: usize, knots: Vec<f64>, points: Vec<[f64; 3]>) -> Result<Curve> {
    let knots = KnotVector::new(degree, knots).map_err(refused)?;
    Ok(Curve::Nurbs(Arc::new(NurbsCurve::new(knots, points, None).map_err(refused)?)))
}

/// The vertices and edges of the faces being sewn, shared by key.
#[derive(Default)]
struct Builder {
    vertices: Vec<[f64; 3]>,
    /// Vertices by point and fan (see [`corner_fans`]).
    verts: HashMap<(Key, usize), u32>,
    edges: Vec<PartEdge>,
    by_key: HashMap<(Key, usize, Key, usize, Option<Key>, usize), u32>,
}

impl Builder {
    fn vertex(&mut self, p: Vec3, fan: usize) -> Result<u32> {
        if let Some(v) = self.verts.get(&(key(p), fan)) {
            return Ok(*v);
        }
        let v = u32::try_from(self.vertices.len()).map_err(|_| KernelError::Invalid("sew: vertex budget exceeded".into()))?;
        self.vertices.push(arr(p));
        self.verts.insert((key(p), fan), v);
        Ok(v)
    }

    fn point(&self, v: u32) -> Vec3 {
        self.vertices.get(v as usize).copied().map_or(Vec3::ZERO, v3)
    }

    /// Where the vertex at `p` is (the first point met in its cell), `p` itself before any.
    fn at(&self, p: Vec3) -> Vec3 {
        self.verts.get(&(key(p), 0)).map_or(p, |v| self.point(*v))
    }

    /// The edge `e` on boundary sheet `sheet`, between the vertices of fans `fans` at its ends,
    /// and whether `e` runs along it.
    fn edge(&mut self, e: &EdgeSpec, sheet: usize, (fa, fb): (usize, usize)) -> Result<(u32, bool)> {
        let (a, b) = e.ends();
        let mid = e.mid_key();
        let (ka, kb) = (key(a), key(b));
        if let Some(found) = self.by_key.get(&(ka, fa, kb, fb, mid, sheet)) {
            return Ok((*found, true));
        }
        if let Some(found) = self.by_key.get(&(kb, fb, ka, fa, mid, sheet)) {
            return Ok((*found, false));
        }
        // Each sheet's edge of a contact runs the way the other sheet's does, so that scx takes
        // the two as one edge with a wedge of material for each.
        if sheet <= 1 && self.by_key.contains_key(&(kb, fb, ka, fa, mid, 1 - sheet)) {
            let (id, forward) = self.edge(&e.reversed(), sheet, (fb, fa))?;
            return Ok((id, !forward));
        }
        let (va, vb) = (self.vertex(a, fa)?, self.vertex(b, fb)?);
        let (pa, pb) = (self.point(va), self.point(vb));
        let curve = match e {
            EdgeSpec::Line { .. } => Curve::Line(Line::through(pt(pa), pt(pb)).map_err(refused)?),
            EdgeSpec::Arc { mid, .. } => arc_curve(pa, pb, *mid)?,
            EdgeSpec::Chain { .. } => {
                let (degree, knots, points) = chain(e, pa, pb)?;
                nurbs_curve(degree, knots, points)?
            }
        };
        let id = u32::try_from(self.edges.len()).map_err(|_| KernelError::Invalid("sew: edge budget exceeded".into()))?;
        self.edges.push(PartEdge { curve, vertices: [va, vb] });
        self.by_key.insert((ka, fa, kb, fb, mid, sheet), id);
        Ok((id, true))
    }

    /// The surface of face `fi` and whether its natural normal points outward.
    fn surface(&self, fi: usize, f: &FaceSpec) -> Result<(Surface, bool)> {
        let fail = |m: &str| KernelError::Invalid(format!("sew: face {fi}: {m}"));
        match &f.surface {
            SurfSpec::Plane => plane_of(f).map(|s| (s, true)).ok_or_else(|| fail("cannot attach a plane to a wire that is not on one plane")),
            SurfSpec::Revolved { a, b, axis_origin, axis, angle: _ } => {
                let s = revolved(*a, *b, *axis_origin, *axis).map_err(|m| fail(&m))?;
                let out = outward(&s, f.probe);
                Ok((s, out))
            }
            SurfSpec::Extruded { a, b, mid, dir } => {
                let c = circumcentre(*a, *mid, *b).ok_or_else(|| fail("an arc through points in line"))?;
                let n = (*mid - *a).cross(*b - *mid).normalized().ok_or_else(|| fail("an arc through points in line"))?;
                let z = dir.normalized().ok_or_else(|| fail("an extrusion of no length"))?;
                if n.cross(z).len() > 1e-9 {
                    return Err(fail("not supported yet: an arc wall extruded askew to its arc's axis"));
                }
                let x = (*a - c).normalized().ok_or_else(|| fail("an arc of no radius"))?;
                let cylinder = Cylinder::new(frame(c, z, x)?, Length::from_mm(a.dist(c)), Sense::Forward).map_err(refused)?;
                let s = Surface::Cylinder(cylinder);
                let out = outward(&s, f.probe);
                Ok((s, out))
            }
            SurfSpec::Ruled { a, b } => {
                let (da, ka, pa) = chain(a, self.at(a.ends().0), self.at(a.ends().1))?;
                let (db, kb, pb) = chain(b, self.at(b.ends().0), self.at(b.ends().1))?;
                if da != db || pa.len() != pb.len() || ka != kb {
                    return Err(KernelError::Invalid("sew: ruled chains differ in pieces".into()));
                }
                let rows = pa.len();
                let points: Vec<[f64; 3]> = pa.iter().zip(&pb).flat_map(|(p, q)| [*p, *q]).collect();
                let net = Net::new(rows, 2, points).map_err(refused)?;
                let u = KnotVector::new(da, ka).map_err(refused)?;
                let v = KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).map_err(refused)?;
                let s = Surface::Nurbs(Arc::new(NurbsSurface::new(u, v, net, None).map_err(refused)?));
                let out = outward(&s, f.probe);
                Ok((s, out))
            }
        }
    }
}

/// A Bézier chain as a B-spline of its degree (inner knots as many times as the degree) ending on
/// `a` and `b` (its vertices): its degree, full knot vector and control points.
fn chain(e: &EdgeSpec, a: Vec3, b: Vec3) -> Result<(usize, Vec<f64>, Vec<[f64; 3]>)> {
    let EdgeSpec::Chain { degree, ctrl } = e else { return Err(KernelError::Invalid("sew: not a Bézier chain".into())) };
    if !e.valid() {
        return Err(KernelError::Invalid("sew: a Bézier chain needs degree·n + 1 finite control points".into()));
    }
    let d = *degree;
    let n = (ctrl.len() - 1) / d;
    let mut knots = vec![0.0; d + 1];
    for i in 1..n {
        knots.extend(std::iter::repeat_n(i as f64, d));
    }
    knots.extend(std::iter::repeat_n(n as f64, d + 1));
    let mut pts: Vec<[f64; 3]> = ctrl.iter().map(|p| arr(*p)).collect();
    if let Some(first) = pts.first_mut() {
        *first = arr(a);
    }
    if let Some(last) = pts.last_mut() {
        *last = arr(b);
    }
    Ok((d, knots, pts))
}

/// The plane of a face's boundary: through the mean of its control points (arcs' midpoints and
/// chains' control points included), its normal the one the outer loop runs counter-clockwise
/// about, summed about that mean (about a far origin the rounding of the sum grows with the
/// square of the distance, and turns a thin face's short normal). None when the boundary has no
/// area or leaves the plane by more than 10⁻⁶ mm.
fn plane_of(f: &FaceSpec) -> Option<Surface> {
    let points = |e: &EdgeSpec| -> Vec<Vec3> {
        match e {
            EdgeSpec::Line { a, b } => vec![*a, *b],
            EdgeSpec::Arc { a, b, mid } => vec![*a, *mid, *b],
            EdgeSpec::Chain { ctrl, .. } => ctrl.to_vec(),
        }
    };
    let all: Vec<Vec3> = f.loops.iter().flatten().flat_map(points).collect();
    let mean = all.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / all.len().max(1) as f64);
    let n = f.loops.first()?.iter().fold(Vec3::ZERO, |n, e| {
        let p = points(e);
        p.iter().zip(p.iter().skip(1)).fold(n, |n, (a, b)| n + (*a - mean).cross(*b - mean))
    });
    let n = n.normalized()?;
    if !mean.is_finite() || all.iter().any(|p| ((*p - mean).dot(n)).abs() > 1e-6) {
        return None;
    }
    let t = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    frame(mean, n, t).ok().map(|fr| Surface::Plane(Plane::new(fr)))
}

/// The surface the line `a`→`b` sweeps turning about the axis: a cylinder (the line along the
/// axis), a plane (square to it) or a cone (in a plane through it). A line skew to the axis
/// sweeps a hyperboloid, which has no exact form here.
fn revolved(a: Vec3, b: Vec3, origin: Vec3, axis: Vec3) -> std::result::Result<Surface, String> {
    let k = axis.normalized().ok_or("the axis has no direction")?;
    let foot = |p: Vec3| origin + k * (p - origin).dot(k);
    let (ra, rb) = (a - foot(a), b - foot(b));
    let along = (b - a).dot(k);
    let scale = ra.len().max(rb.len());
    if !(scale > 1e-12) {
        return Err("a line along the axis sweeps no surface".into());
    }
    if ra.cross(rb).len() > 1e-9 * scale * scale || ra.dot(rb) < 0.0 {
        return Err("not supported yet: a face revolved from a line skew to its axis or across it".into());
    }
    let x = if ra.len() >= rb.len() { ra } else { rb }.normalized().ok_or("a line on the axis")?;
    let at = |z: Vec3| frame(foot(a), z, x).map_err(|e| e.to_string());
    if along.abs() <= 1e-12 * (b - a).len() {
        return Ok(Surface::Plane(Plane::new(at(k)?)));
    }
    let slope = (rb.len() - ra.len()) / along;
    if slope.abs() <= 1e-12 {
        let c = Cylinder::new(at(k)?, Length::from_mm(ra.len()), Sense::Forward).map_err(|e| e.to_string())?;
        return Ok(Surface::Cylinder(c));
    }
    // The cone widens along its z.
    let z = if slope > 0.0 { k } else { k * -1.0 };
    let c = Cone::new(at(z)?, Length::from_mm(ra.len()), slope.abs().det_atan(), Sense::Forward).map_err(|e| e.to_string())?;
    Ok(Surface::Cone(c))
}

/// Whether the surface's natural normal at the probe point faces the probe's outward
/// direction (true without a probe, or where the point cannot be found on the surface).
fn outward(surface: &Surface, probe: Option<(Vec3, Vec3)>) -> bool {
    let Some((p, out)) = probe else { return true };
    let stop = crate::scx::call_stop();
    let mut budget = crate::scx::budget();
    let Ok(foot) = surface.invert(pt(p), None, None, &mut budget, &stop) else { return true };
    let Some(n) = surface.normal(foot.foot().at, [Approach::Above; 2]) else { return true };
    n.dot(xv(out)) >= 0.0
}

/// Below this sagitta-to-half-chord ratio an arc is the exact rational quadratic from its ends
/// and midpoint, rather than a circle about its circumcentre: the centre of an arc 12 mm long
/// with a 0.08 µm sagitta (a 225 m radius) is found to about 1e-6 mm, and the circle about it
/// would miss the arc's own ends by as much.
const FLAT_ARC: f64 = 1e-2;

/// The arc from `a` to `b` through `mid`: a circle (angle from `a`), or for a flat arc one
/// rational quadratic: the middle control point on the line from the chord's midpoint through
/// `mid`, 2 / (1 − t²) as far, weight (1 − t²) / (1 + t²), where t is the sagitta over the half
/// chord.
fn arc_curve(a: Vec3, b: Vec3, mid: Vec3) -> Result<Curve> {
    let fail = || KernelError::Invalid("sew: an arc through points in line".into());
    let m = (a + b) * 0.5;
    let half = a.dist(b) / 2.0;
    let chord = (b - a).normalized().ok_or_else(fail)?;
    let bow = mid - m;
    let t = bow.len() / half;
    if half > 1e-9 && t < FLAT_ARC && bow.dot(chord).abs() <= 1e-9 * half.max(1.0) {
        let w = (1.0 - t * t) / (1.0 + t * t);
        let apex = m + bow * (2.0 / (1.0 - t * t));
        let knots = KnotVector::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).map_err(refused)?;
        let curve = NurbsCurve::new(knots, vec![arr(a), arr(apex), arr(b)], Some(vec![1.0, w, 1.0])).map_err(refused)?;
        return Ok(Curve::Nurbs(Arc::new(curve)));
    }
    let c = circumcentre(a, mid, b).ok_or_else(fail)?;
    let n = (mid - a).cross(b - mid).normalized().ok_or_else(fail)?;
    let x = (a - c).normalized().ok_or_else(fail)?;
    let y = n.cross(x).normalized().ok_or_else(fail)?;
    let angle = |p: Vec3| {
        let r = p - c;
        r.dot(y).det_atan2(r.dot(x)).rem_euclid(std::f64::consts::TAU)
    };
    if !(angle(b) > 0.0) {
        return Err(fail());
    }
    let circle = Circle::new(frame(c, n, x)?, Length::from_mm(a.dist(c)), Sense::Forward).map_err(refused)?;
    Ok(Curve::Circle(circle))
}

/// Sew the faces into a closed solid.
pub fn sew(faces: &[FaceSpec]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sew");
    sew_impl(faces, false, None).map(|(body, _)| body)
}

/// Sew the faces into a closed solid that may touch itself: where four faces meet along a
/// straight edge (a cut-out's corner on the outline of a plate), each two of them that bound one
/// wedge of material get an edge of their own (see [`touching_sheets`]); where faces meet at a
/// point in fans joined by no edge (two caps touching at a corner), each fan gets a vertex of its
/// own; and a face whose loops meet at a vertex (a hole's corner on its face's outline) has them
/// as one loop through it (scx's assembly joins them).
pub fn sew_touching(faces: &[FaceSpec]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sew_touching");
    sew_impl(faces, true, None).map(|(body, _)| body)
}

/// [`sew_touching`], with the face of `faces` each face of the body was sewn from (by its place in
/// `faces`; `None` when that could not be followed): what lets the caller name the body's faces
/// by what it made each from.
pub fn sew_touching_traced(faces: &[FaceSpec]) -> Result<(Body, Option<Vec<usize>>)> {
    let _span = solidcraft_profile::span("kernel", "sew_touching");
    sew_impl(faces, true, None)
}

/// Separate boundary sheets at a shared geometric edge without moving it.
/// Optional transient sources follow only unchanged produced face identities.
/// Also reports the face each face of the body was built from (by its place in `faces`; `None`
/// when that could not be followed).
pub(crate) fn sew_touching_with_sources(faces: &[FaceSpec], sources: &[Option<crate::FaceSource>]) -> Result<(Body, Option<Vec<usize>>)> {
    if sources.len() != faces.len() {
        return Err(KernelError::Invalid("sew source alignment".into()));
    }
    sew_impl(faces, true, Some(sources))
}

type EdgeUse = (usize, usize, usize);

/// Below this angle (radians) two faces leave an edge the same way: tangent faces, ordered by
/// their curvature.
const SAME_WAY: f64 = 1e-6;

/// Where more than two faces meet along a straight edge (bodies touching along a line, or a wall
/// of no thickness), which faces bound each sheet of it (each sheet gets its own edge), and the
/// vertex fans that follow from that (see [`corner_fans`]). Only edges on planes, on the walls
/// of extruded arcs and on ruled walls are looked at.
///
/// Each sheet bounds a wedge of material, so that pieces of material meeting along an edge stay
/// apart: the edge given once for each wedge of material between the same two vertices, which
/// scx keeps as one edge of four uses in the wedges' order. A hole touching the outline from
/// inside (tangent, or at a corner) leaves its caps an outline and a hole meeting at the edge's
/// end, at one vertex, which scx's assembly joins into one loop through it.
fn touching_sheets(faces: &[FaceSpec]) -> Result<(HashMap<EdgeUse, usize>, HashMap<Corner, usize>)> {
    let mut uses: HashMap<(Key, Key), Vec<(EdgeUse, Vec3, Vec3)>> = HashMap::new();
    for (fi, face) in faces.iter().enumerate() {
        if !matches!(face.surface, SurfSpec::Plane | SurfSpec::Extruded { .. } | SurfSpec::Ruled { .. }) {
            continue;
        }
        for (li, lp) in face.loops.iter().enumerate() {
            for (ei, e) in lp.iter().enumerate() {
                if let EdgeSpec::Line { a, b } = e {
                    let (ka, kb) = (key(*a), key(*b));
                    let k = if ka < kb { (ka, kb) } else { (kb, ka) };
                    uses.entry(k).or_default().push(((fi, li, ei), *a, *b));
                }
            }
        }
    }
    // Each contact edge's sheets: its faces in the pairs that bound a wedge of material.
    // In the order of their first use, so that the one refused, and what is said, is the same
    // each time: the map's own order changes from map to map.
    let mut contacts: Vec<_> = uses.values().filter(|g| g.len() > 2).collect();
    contacts.sort_by_key(|g| g.first().map(|(u, ..)| *u));
    let mut sheets = HashMap::new();
    for group in contacts {
        for (sheet, pair) in edge_sheets(faces, group)?.iter().enumerate() {
            for u in pair {
                sheets.insert(*u, sheet);
            }
        }
    }
    // The sheets of an edge share its end vertices: scx keeps them as one edge of four uses.
    let fans = corner_fans(faces, &HashMap::new());
    Ok((sheets, fans))
}

/// The sheets of an edge four faces meet along, as the pairs of faces bounding each: around the
/// wedges of material between them.
///
/// Seen along the edge, each face leaves it as a curve; going round the edge, material and empty
/// wedges between them alternate. Faces are ordered by the way they leave the edge and, where
/// they leave it the same way (tangent faces), by how fast they turn from it: the order of
/// points a short way into each face, as in 2D loop chaining (`prism::tightest_left`).
fn edge_sheets(faces: &[FaceSpec], group: &[(EdgeUse, Vec3, Vec3)]) -> Result<[[EdgeUse; 2]; 2]> {
    let fail = |s: &str| KernelError::Invalid(format!("sew: {s}"));
    let (Some((_, a0, b0)), 4) = (group.first(), group.len()) else { return Err(fail("unsupported edge contact")) };
    let t = (if key(*a0) < key(*b0) { *b0 - *a0 } else { *a0 - *b0 }).normalized().ok_or_else(|| fail("a degenerate contact"))?;
    // Each face: its use, where the use starts, the way into it, its turn, its material side, and
    // the angle of the way into it from the first face's.
    let mut rays = Vec::with_capacity(4);
    let mut reference = None;
    for (u, a, b) in group {
        let face = faces.get(u.0).ok_or_else(|| fail("edge contact"))?;
        let (into, turn, ccw) = leaving(face, *u, *a, *b, t).ok_or_else(|| fail("unsupported edge contact"))?;
        let r: Vec3 = *reference.get_or_insert(into);
        let angle = r.cross(into).dot(t).det_atan2(r.dot(into)).rem_euclid(std::f64::consts::TAU);
        rays.push((*u, key(*a), turn, ccw, if angle > std::f64::consts::TAU - SAME_WAY { 0.0 } else { angle }));
    }
    rays.sort_by(|p, q| p.4.total_cmp(&q.4));
    // Faces leaving the same way, by their turn (a total order on each, which a comparison with
    // a tolerance is not).
    for i in 1..rays.len() {
        let mut j = i;
        while let (Some(p), Some(q)) = (rays.get(j.wrapping_sub(1)), rays.get(j)) {
            if q.4 - p.4 > SAME_WAY || p.2 <= q.2 {
                break;
            }
            rays.swap(j - 1, j);
            j -= 1;
        }
    }
    let rays = Ring::new(rays);
    let wedges: Vec<_> = rays.edges().collect();
    // Each wedge's faces must use the edge in opposite directions, and be told apart (faces
    // leaving the same way and turning alike lie on each other).
    let same_way = |p: f64, q: f64| {
        let gap = (q - p).rem_euclid(std::f64::consts::TAU);
        gap <= SAME_WAY || gap >= std::f64::consts::TAU - SAME_WAY
    };
    let alike = |p: f64, q: f64| (p - q).abs() <= 1e-9 * p.abs().max(q.abs()).max(1e-9);
    if wedges.iter().any(|(p, q)| p.3 == q.3 || p.1 == q.1 || (same_way(p.4, q.4) && alike(p.2, q.2))) {
        return Err(fail("ambiguous edge contact"));
    }
    let mut it = wedges.iter().filter(|(p, _)| p.3).map(|(p, q)| [p.0, q.0]);
    match (it.next(), it.next()) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err(fail("ambiguous edge contact")),
    }
}

/// How a face leaves the straight edge `a`→`b` it bounds (its use `u`), seen along the edge's
/// direction `t`: the way into the face square to the edge, how fast it turns from that way (its
/// curvature, positive counter-clockwise about `t`; 0 for a plane or a ruled wall), and whether
/// its material is on its counter-clockwise side. None for other faces, and for an extruded wall
/// the edge is not a ruling of.
fn leaving(face: &FaceSpec, u: EdgeUse, a: Vec3, b: Vec3, t: Vec3) -> Option<(Vec3, f64, bool)> {
    let along = (b - a).normalized()?;
    // The outward normal along the edge, and the centre of curvature (with its curvature).
    let (outward, centre) = match &face.surface {
        SurfSpec::Plane => (plane_normal(face)?, None),
        SurfSpec::Extruded { a: sa, b: sb, mid, dir } => {
            let k = dir.normalized()?;
            if along.dot(k).abs() < 1.0 - 1e-9 {
                return None;
            }
            let centre = circumcentre(*sa, *mid, *sb)?;
            let radial = |p: Vec3| {
                let r = p - centre;
                r - k * r.dot(k)
            };
            let r = radial(a);
            let (p, out) = face.probe?;
            let side = if radial(p).dot(out) < 0.0 { -1.0 } else { 1.0 };
            (r.normalized()? * side, Some((centre, 1.0 / r.len())))
        }
        // A ruled wall (a cut-out's wall across a bend, ruled between its traces on the bend's
        // two faces), standing on the edge: its normal there is square to the edge and to the way
        // the next edge leaves the edge's end into the wall, as a wall's top or bottom edge leaves
        // its upright one.
        SurfSpec::Ruled { .. } => {
            let lp = face.loops.get(u.1)?;
            let v = lp.get((u.2 + 1) % lp.len())?.start_dir()?;
            (along.cross(v - along * v.dot(along)).normalized()?, None)
        }
        _ => return None,
    };
    // A face's loops run counter-clockwise about its outward normal: it lies on their left.
    let into = outward.cross(along).normalized()?;
    let left = t.cross(into);
    let turn = match centre {
        None => 0.0,
        Some((c, curvature)) if (c - a).dot(left) > 0.0 => curvature,
        Some((_, curvature)) => -curvature,
    };
    turn.is_finite().then_some((into, turn, left.dot(outward) < 0.0))
}

/// The unit normal a planar face's outer loop runs counter-clockwise about (through its arcs'
/// midpoints and chains' control points, so that a loop of one line and one arc has one).
fn plane_normal(face: &FaceSpec) -> Option<Vec3> {
    let n = face.loops.first()?.iter().fold(Vec3::ZERO, |n, e| match e {
        EdgeSpec::Line { a, b } => n + a.cross(*b),
        EdgeSpec::Arc { a, b, mid } => n + a.cross(*mid) + mid.cross(*b),
        EdgeSpec::Chain { ctrl, .. } => ctrl.iter().zip(ctrl.iter().skip(1)).fold(n, |n, (p, q)| n + p.cross(*q)),
    });
    n.normalized()
}

/// The centre of the circle through three points; None when they are in line.
fn circumcentre(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec3> {
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    let d = 2.0 * w.dot(w);
    if !(d > 1e-300) {
        return None;
    }
    let p = a + (v.cross(w) * u.dot(u) + w.cross(u) * v.dot(v)) * (1.0 / d);
    p.is_finite().then_some(p)
}

/// A loop corner: face, loop, and the edge of the loop that starts there.
type Corner = (usize, usize, usize);

/// Where the faces meeting at a point form several fans, joined to each other by no edge (two
/// caps touching at a corner), the fan each corner there is in, from 1 for every fan past the
/// first (corners not listed are in fan 0). Each fan gets its own vertex, so that pieces of
/// material touching at a point share no vertex. Two loops of one face that meet there (a hole
/// touching the outline from inside, or another hole) are joined by the face: it lies between
/// them, from an edge of the one to an edge of the other (#31849).
fn corner_fans(faces: &[FaceSpec], sheets: &HashMap<EdgeUse, usize>) -> HashMap<Corner, usize> {
    type EdgeId = (Key, Key, Option<Key>, usize);
    let id = |fi: usize, li: usize, ei: usize, e: &EdgeSpec| -> EdgeId {
        let (a, b) = e.ends();
        let (ka, kb) = (key(a), key(b));
        let sheet = sheets.get(&(fi, li, ei)).copied().unwrap_or(0);
        if ka <= kb { (ka, kb, e.mid_key(), sheet) } else { (kb, ka, e.mid_key(), sheet) }
    };
    // Every corner at each point, with the two edges it lies between.
    let mut at: HashMap<Key, Vec<(Corner, [EdgeId; 2])>> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            let n = l.len();
            for (ei, e) in l.iter().enumerate() {
                let Some(prev) = l.get((ei + n - 1) % n.max(1)) else { continue };
                let p = id(fi, li, (ei + n - 1) % n.max(1), prev);
                at.entry(key(e.ends().0)).or_default().push(((fi, li, ei), [p, id(fi, li, ei, e)]));
            }
        }
    }
    let mut out = HashMap::new();
    for corners in at.values().filter(|c| c.len() > 2) {
        let mut parent: Vec<usize> = (0..corners.len()).collect();
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while let Some(&p) = parent.get(i) {
                if p == i {
                    break;
                }
                let up = parent.get(p).copied().unwrap_or(p);
                if let Some(slot) = parent.get_mut(i) {
                    *slot = up;
                }
                i = p;
            }
            i
        }
        let mut by_edge: HashMap<&EdgeId, usize> = HashMap::new();
        // The first corner of each face there, and its loop.
        let mut by_face: HashMap<usize, (usize, usize)> = HashMap::new();
        for (k, ((face, lp, _), edges)) in corners.iter().enumerate() {
            let (first_loop, first) = *by_face.entry(*face).or_insert((*lp, k));
            if first_loop != *lp {
                let (a, b) = (root(&mut parent, k), root(&mut parent, first));
                if let Some(slot) = parent.get_mut(a) {
                    *slot = b;
                }
            }
            for e in edges {
                match by_edge.get(e) {
                    Some(&other) => {
                        let (a, b) = (root(&mut parent, k), root(&mut parent, other));
                        if let Some(slot) = parent.get_mut(a) {
                            *slot = b;
                        }
                    }
                    None => {
                        by_edge.insert(e, k);
                    }
                }
            }
        }
        let mut fan_of_root: HashMap<usize, usize> = HashMap::new();
        for (k, (corner, _)) in corners.iter().enumerate() {
            let r = root(&mut parent, k);
            let next = fan_of_root.len();
            let fan = *fan_of_root.entry(r).or_insert(next);
            if fan > 0 {
                out.insert(*corner, fan);
            }
        }
    }
    out
}

/// The parent of `i` in a union-find forest, with path halving.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = p;
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a) {
        *slot = b;
    }
}

/// The faces using each edge, a face once per use.
fn edge_users(edges: usize, faces: &[PartFace]) -> Result<Vec<Vec<usize>>> {
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); edges];
    for (fi, f) in faces.iter().enumerate() {
        for u in f.loops.iter().flatten() {
            users.get_mut(u.edge as usize).ok_or_else(|| KernelError::Failed("sew: edge reference".into()))?.push(fi);
        }
    }
    Ok(users)
}

/// The connected groups of faces (joined through shared edges), each ascending, and each face's
/// group.
fn components(faces: usize, users: &[Vec<usize>]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut parent: Vec<usize> = (0..faces).collect();
    for u in users {
        for w in u.windows(2) {
            if let [a, b] = w {
                join(&mut parent, *a, *b);
            }
        }
    }
    let mut group_of_root: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut of = vec![0; faces];
    for f in 0..faces {
        let r = root(&mut parent, f);
        let next = groups.len();
        let g = *group_of_root.entry(r).or_insert(next);
        if g == next {
            groups.push(Vec::new());
        }
        if let (Some(group), Some(slot)) = (groups.get_mut(g), of.get_mut(f)) {
            group.push(f);
            *slot = g;
        }
    }
    (groups, of)
}

fn sew_impl(faces: &[FaceSpec], touching: bool, sources: Option<&[Option<crate::FaceSource>]>) -> Result<(Body, Option<Vec<usize>>)> {
    if faces.len() < 4 || faces.len() > 200_000 {
        return Err(KernelError::Invalid("a solid needs 4…200000 faces".into()));
    }
    let mut edge_uses = 0usize;
    for f in faces {
        for l in &f.loops {
            edge_uses = edge_uses.saturating_add(l.len().max(1));
            if edge_uses > 500_000 {
                return Err(KernelError::Invalid("sew: edge budget exceeded".into()));
            }
        }
    }
    let welded = welded(faces);
    let faces = welded.as_deref().unwrap_or(faces);
    let (mut lo, mut hi) =
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut shortest = f64::INFINITY;
    for f in faces {
        for l in &f.loops {
            if l.is_empty() {
                return Err(KernelError::Invalid("sew: an empty loop".into()));
            }
            for e in l {
                let (a, b) = e.ends();
                // Ends that weld to one vertex make an edge of no length.
                if !e.valid() || !a.is_finite() || !b.is_finite() || a.dist(b) < 1e-9 || key(a) == key(b) {
                    return Err(KernelError::Invalid("sew: a degenerate edge".into()));
                }
                lo = lo.min(a).min(b);
                hi = hi.max(a).max(b);
                let length = match e {
                    EdgeSpec::Line { .. } => a.dist(b),
                    EdgeSpec::Arc { mid, .. } => a.dist(*mid) + mid.dist(b),
                    EdgeSpec::Chain { .. } => f64::INFINITY,
                };
                shortest = shortest.min(length);
            }
        }
    }
    // The accuracy the geometry is stated to: 10⁻⁶ of the solid's size, at least 10⁻⁵ mm (the
    // accuracy of a fitted face, `fill::face_tolerance`), and no coarser than half the shortest
    // line or arc, so that edge's ends stay apart (#23744).
    let tol = (lo.dist(hi) * 1e-6).max(1e-5);
    let tol = if shortest * 2.0 < tol { shortest.max(1e-5) } else { tol };
    guard("sew", || {
        // Separate fans at a point only where contact is expected (as for edge sheets); a plain
        // sew refuses bodies touching at a vertex.
        let (sheets, fans) = if touching { touching_sheets(faces)? } else { (HashMap::new(), HashMap::new()) };
        let fan = |c: Corner| fans.get(&c).copied().unwrap_or(0);
        let mut built = Builder::default();
        let mut parts: Vec<Vec<Vec<PartUse>>> = Vec::with_capacity(faces.len());
        for (fi, f) in faces.iter().enumerate() {
            let mut loops = Vec::with_capacity(f.loops.len());
            for (li, l) in f.loops.iter().enumerate() {
                let n = l.len().max(1);
                let mut uses = Vec::with_capacity(l.len());
                for (ei, e) in l.iter().enumerate() {
                    let sheet = sheets.get(&(fi, li, ei)).copied().unwrap_or(0);
                    let (edge, forward) = built.edge(e, sheet, (fan((fi, li, ei)), fan((fi, li, (ei + 1) % n))))?;
                    uses.push(PartUse { edge, forward });
                }
                loops.push(uses);
            }
            parts.push(loops);
        }
        let mut out: Vec<PartFace> = Vec::with_capacity(faces.len());
        for (fi, (f, loops)) in faces.iter().zip(parts).enumerate() {
            let (surface, forward) = built.surface(fi, f)?;
            out.push(PartFace { surface, forward, loops });
        }
        let Builder { vertices, edges, .. } = built;
        let users = edge_users(edges.len(), &out)?;
        if !sheets.is_empty() && components(out.len(), &users).0.len() > 1 {
            return Err(KernelError::Invalid("sew: bodies touch only along an edge".into()));
        }
        // Each edge bounds two faces, and separate bodies share no vertex.
        if users.iter().any(|u| u.len() > 2) {
            return Err(KernelError::Invalid("sew: nonmanifold edge contact".into()));
        }
        if users.iter().any(|u| u.len() != 2) {
            return Err(KernelError::Invalid("sew: the faces do not close".into()));
        }
        let (groups, group_of) = components(out.len(), &users);
        if groups.len() > MAX_SHELLS {
            return Err(KernelError::Invalid("sew: component budget exceeded".into()));
        }
        let mut vertex_group: Vec<Option<usize>> = vec![None; vertices.len()];
        for (e, edge) in edges.iter().enumerate() {
            let Some(&g) = users.get(e).and_then(|u| u.first()).and_then(|f| group_of.get(*f)) else { continue };
            for v in edge.vertices {
                let slot = vertex_group.get_mut(v as usize).ok_or_else(|| KernelError::Failed("sew: vertex reference".into()))?;
                if slot.is_some_and(|other| other != g) {
                    return Err(KernelError::Invalid("sew: bodies touch only at a vertex".into()));
                }
                *slot = Some(g);
            }
        }
        let made = assemble(Parts { vertices, edges, faces: out, tolerance: tol }, true)?;
        // The face of `faces` each face of the body was built from: the body's faces are
        // indexed in id order.
        let ids: Vec<FaceId> = made.body.faces().map(|f| f.id()).collect();
        let mut from = vec![None; ids.len()];
        for (spec, id) in made.faces.iter().enumerate() {
            if let Some(id) = id
                && let Ok(j) = ids.binary_search(id)
                && let Some(slot) = from.get_mut(j)
            {
                *slot = Some(spec);
            }
        }
        let from = from.into_iter().collect::<Option<Vec<usize>>>();
        let body = Body::of_scx(crate::scx::ScxBody::hold(made.body));
        let mapped = sources.map(|s| {
            let mapped: Vec<Option<crate::FaceSource>> = match &from {
                Some(from) => from.iter().map(|i| s.get(*i).cloned().flatten()).collect(),
                None => vec![None; body.face_count()],
            };
            Arc::new(mapped)
        });
        Ok((body.with_face_sources(mapped), from))
    })
}

/// Most shells one sewn body holds.
const MAX_SHELLS: usize = 100_000;

/// One face to [`assemble`].
pub(crate) struct PartFace {
    pub surface: Surface,
    /// The surface's natural normal points out of the material (on a sheet: to its front).
    pub forward: bool,
    /// The loops, counter-clockwise about the face's outward normal, the outer one first.
    pub loops: Vec<Vec<PartUse>>,
}

/// One use of an edge in a loop: whether the loop runs along it. scx writes every use's
/// pcurve.
pub(crate) struct PartUse {
    pub edge: u32,
    pub forward: bool,
}

/// One edge: its curve, run from `vertices[0]` to `vertices[1]` (the curve's way). Its interval
/// is where the curve passes its vertices.
pub(crate) struct PartEdge {
    pub curve: Curve,
    pub vertices: [u32; 2],
}

/// Faces on shared edges and vertices, to be made a body; `tolerance` is the accuracy the
/// geometry is stated to (gaps within it are not raised).
pub(crate) struct Parts {
    pub vertices: Vec<[f64; 3]>,
    pub edges: Vec<PartEdge>,
    pub faces: Vec<PartFace>,
    pub tolerance: f64,
}

/// An assembled body, with the face of each face of the parts.
pub(crate) struct Assembled {
    pub body: scx_brep::Brep,
    pub faces: Vec<Option<FaceId>>,
}

/// The body of `parts`, by scx's finishing step ([`Assembler`]): the faces grouped into shells
/// through shared edges, each use's exact pcurve, orientation by parity, and each closed shell
/// either a solid's outside or a cavity by the volume its faces' outward normals enclose.
/// `solid`: every shell must be closed, and the body is a solid; otherwise it is a sheet.
pub(crate) fn assemble(parts: Parts, solid: bool) -> Result<Assembled> {
    let _span = solidcraft_profile::span("kernel", "assemble");
    let fail = |m: &str| KernelError::Invalid(format!("sew: {m}"));
    if parts.faces.is_empty() {
        return Err(fail("no faces"));
    }
    let users = edge_users(parts.edges.len(), &parts.faces)?;
    let (groups, group_of) = components(parts.faces.len(), &users);
    if groups.len() > MAX_SHELLS {
        return Err(fail("component budget exceeded"));
    }
    if solid && users.iter().any(|u| u.len() == 1) {
        return Err(fail("the faces do not close"));
    }
    let mut roles = vec![if solid { ShellRole::Outer } else { ShellRole::Sheet }; groups.len()];
    if !solid || groups.len() < 2 {
        return Ok(assemble_as(&parts, &users, &group_of, &roles, solid, None)?.0);
    }
    // A shell whose faces' outward normals enclose negative volume is a cavity: assembled on its
    // own as a solid's outside, scx turns it, so it is assembled with the rest as a void. (The
    // shells are told apart one at a time: a solid's outer shells all face its one outside.)
    let mut cavities = 0;
    for (k, role) in roles.iter_mut().enumerate() {
        let (_, turned) = assemble_as(&parts, &users, &group_of, &[ShellRole::Outer], solid, Some(k))?;
        if !turned.is_empty() {
            *role = ShellRole::Void;
            cavities += 1;
        }
    }
    if cavities == groups.len() {
        return Err(fail("a cavity lies in no solid"));
    }
    Ok(assemble_as(&parts, &users, &group_of, &roles, solid, None)?.0)
}

/// [`assemble`] with each shell's role given, and the shells scx turned. `only`: assemble the
/// faces of that shell alone (`roles` then has its one role).
///
/// Under fast work, where a face is a spline's or a procedural surface's, how far each edge lies
/// from such a face is first left to the edge's fitted pcurve
/// ([`scx_step::assemble::Assembler::under`]). That is done under `Proofs::Defer`, the assembly's
/// and its context's, not under fast work's `Proofs::Sample`, so which way a shell faces is
/// certified all the same. Where the body is refused, or its import check finds a fault or leaves
/// anything undecided, it is assembled again with every gap proved, so an edge is never kept off
/// its face unsaid. What that check left unproved stays recorded on the body kept
/// ([`Body::unchecked_faces`](crate::Body::unchecked_faces)). Both tries share one budget, and a
/// stopped assembly is not tried again.
fn assemble_as(
    parts: &Parts,
    users: &[Vec<usize>],
    group_of: &[usize],
    roles: &[ShellRole],
    solid: bool,
    only: Option<usize>,
) -> Result<(Assembled, Vec<usize>)> {
    crate::scx::with_cx(|cx| {
        let filled = |budget: &mut Budget| filled(parts, users, group_of, roles, solid, only, cx.doc, budget, cx.stop);
        let mut budget = cx.budget();
        let mut asm = filled(&mut budget)?;
        let mark = cx.scratch.owed_mark();
        if !cx.proves() && asm.has_spline_face() {
            let settings = cx.settings.with_proofs(Proofs::Defer);
            let mut deferring = Cx::new(cx.doc, &settings, &mut *cx.scratch, cx.stop, cx.trace);
            let first = finished(asm.under(Proofs::Defer), parts.faces.len(), &mut budget, mark, &mut deferring);
            if cx.stop.is_set() {
                return Err(first.err().unwrap_or_else(|| KernelError::Stopped("sew: stopped".into())));
            }
            if let Ok((made, turned, true)) = first {
                return Ok((made, turned));
            }
            // What the body not kept owes goes with it.
            drop(cx.scratch.take_owed(mark));
            asm = filled(&mut budget)?;
        }
        finished(asm, parts.faces.len(), &mut budget, mark, cx).map(|(made, turned, _)| (made, turned))
    })
}

/// scx's assembly of the faces [`assemble_as`] wants, given its vertices, edges and faces and not
/// finished, under `Proofs::Prove` until it is told otherwise.
fn filled<'a>(
    parts: &Parts,
    users: &[Vec<usize>],
    group_of: &[usize],
    roles: &[ShellRole],
    solid: bool,
    only: Option<usize>,
    doc: &'a Document,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<Assembler<'a>> {
    let failed = |e: &dyn std::fmt::Display| KernelError::Failed(format!("sew: {e}"));
    let wanted = |face: usize| only.is_none_or(|k| group_of.get(face) == Some(&k));
    let shells = roles.iter().enumerate().map(|(k, role)| ShellSpec { entity: k as u64, role: *role, reversed: false }).collect();
    let kind = if solid { SolidOrSheet::Solid } else { SolidOrSheet::Sheet };
    let mut asm = Assembler::new(doc, kind, Uncertainty::Stated(parts.tolerance), scx_step::ProvedTo::Document, shells, None);
    // The vertices of the edges the faces assembled use (a vertex no edge ends would be a
    // lone vertex of no shell).
    let edge_used = |i: usize| users.get(i).is_some_and(|u| u.iter().any(|f| wanted(*f)));
    let mut used = vec![false; parts.vertices.len()];
    for (i, e) in parts.edges.iter().enumerate() {
        if edge_used(i) {
            for v in e.vertices {
                if let Some(slot) = used.get_mut(v as usize) {
                    *slot = true;
                }
            }
        }
    }
    let mut corners = Vec::with_capacity(parts.vertices.len());
    for (i, p) in parts.vertices.iter().enumerate() {
        let corner = if used.get(i).copied().unwrap_or(false) {
            Some(asm.add_vertex(i as u64, Point3::new(p[0], p[1], p[2])).map_err(|e| failed(&e))?)
        } else {
            None
        };
        corners.push(corner);
    }
    // Each edge some face uses, with whether it runs the way it was given.
    let mut edges: Vec<Option<(EdgeId, Sense)>> = Vec::with_capacity(parts.edges.len());
    for (i, e) in parts.edges.iter().enumerate() {
        if !edge_used(i) {
            edges.push(None);
            continue;
        }
        let [s, t] = e.vertices;
        let (Some(Some(start)), Some(Some(end))) = (corners.get(s as usize), corners.get(t as usize)) else {
            return Err(KernelError::Failed("sew: vertex reference".into()));
        };
        let spec = AsmEdge { entity: i as u64, curve_entity: i as u64, curve: e.curve.clone(), start: *start, end: *end, same_sense: true };
        edges.push(Some(asm.add_edge(spec, budget, stop).map_err(|e| failed(&e))?));
    }
    for (fi, f) in parts.faces.iter().enumerate() {
        if !wanted(fi) {
            continue;
        }
        let mut bounds = Vec::with_capacity(f.loops.len());
        for (li, l) in f.loops.iter().enumerate() {
            let mut uses = Vec::with_capacity(l.len());
            for u in l {
                let Some(Some((id, sense))) = edges.get(u.edge as usize) else {
                    return Err(KernelError::Failed("sew: edge reference".into()));
                };
                let sense = if u.forward { *sense } else { sense.reversed() };
                // A use of an edge given again for another wedge of material.
                asm.copy_use(u64::from(u.edge), sense);
                uses.push((*id, sense));
            }
            bounds.push(BoundSpec { uses, outer: li == 0, pcurves: Vec::new() });
        }
        let shell = if only.is_some() { 0 } else { group_of.get(fi).copied().unwrap_or(0) };
        asm.add_face(AsmFace { entity: fi as u64, shell, surface: f.surface.clone(), natural: f.forward, bounds, points: Vec::new() });
    }
    Ok(asm)
}

/// The body of `asm`, of `faces` faces given, with the shells scx turned; it carries the notes made
/// since `mark`. Last, whether nothing is left for a second assembly: every gap was proved, or the
/// import check found no fault and left nothing undecided. What that check left unproved is
/// recorded on the body.
fn finished(asm: Assembler<'_>, faces: usize, budget: &mut Budget, mark: OwedMark, cx: &mut Cx<'_>) -> Result<(Assembled, Vec<usize>, bool)> {
    let failed = |e: &dyn std::fmt::Display| KernelError::Failed(format!("sew: {e}"));
    let (mut body, said) = asm.finish_on(cx, budget).map_err(|e| failed(&e))?;
    let mut sound = true;
    if said.left_to_fit {
        let found = cx.metered(budget, |cx| scx_check::check_proved(&body, &said.proofs, cx, scx_check::Scope::Import));
        sound = found.as_ref().is_ok_and(|f| f.list.is_empty() && f.undecided.is_empty());
        // Most are of edges that record it already; a second record could send later work on them
        // another way.
        let recorded: std::collections::BTreeSet<_> = scx_brep::op::deferred(&body).into_iter().map(|(e, _)| e).collect();
        for (entity, owed) in found.into_iter().flat_map(|f| f.unchecked) {
            if !recorded.contains(&entity) {
                cx.defer_at(owed, Some(entity));
            }
        }
    }
    scx_brep::op::settle(&mut body, cx.scratch, mark);
    let turned = said.notes.iter().filter_map(|n| if let Note::TurnedShell { shell } = n { usize::try_from(*shell).ok() } else { None }).collect();
    let mut of = vec![None; faces];
    for (key, id) in &said.faces {
        if let Some(slot) = usize::try_from(*key).ok().and_then(|k| of.get_mut(k)) {
            *slot = Some(*id);
        }
    }
    Ok((Assembled { body, faces: of }, turned, sound))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> FaceSpec {
        FaceSpec {
            loops: vec![vec![EdgeSpec::Line { a, b }, EdgeSpec::Line { a: b, b: c }, EdgeSpec::Line { a: c, b: d }, EdgeSpec::Line { a: d, b: a }]],
            surface: SurfSpec::Plane,
            probe: None,
        }
    }

    fn box_faces(origin: Vec3, size: Vec3) -> Vec<FaceSpec> {
        let p = |x: f64, y: f64, z: f64| origin + Vec3::new(x * size.x, y * size.y, z * size.z);
        let (a, b, c, d) = (p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.));
        let (e, f, g, h) = (p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.));
        vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
    }

    /// A chain's key is the same whichever way it runs. These control points (a joining stroke
    /// of a script font) have their mean exactly halfway between two steps of the key, and
    /// summed in order one way and the other they rounded to different steps: a wall and the cap
    /// beside it, reading the curve opposite ways, got two edges and the solid did not close.
    #[test]
    fn a_chain_has_one_key_both_ways() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 40.0);
        let ctrl = [
            p(34.74439583333333, 11.397236111111111),
            p(35.066196759259256, 11.722652777777778),
            p(35.32833796296296, 11.885361111111111),
            p(35.53081944444444, 11.885361111111111),
        ];
        let forward = EdgeSpec::Chain { degree: 3, ctrl: ctrl.to_vec().into() };
        assert_eq!(forward.mid_key(), forward.reversed().mid_key());
    }

    #[test]
    fn disconnected_closed_faces_keep_every_material_component() {
        let mut faces = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        faces.extend(box_faces(Vec3::X * 10.0, Vec3::new(2.0, 3.0, 4.0)));
        for reverse in [false, true] {
            if reverse {
                faces.reverse();
            }
            let case = "assembler_two_lumps";
            crate::test_repro::write_file(case, &format!("faces_reverse_{reverse}.txt"), &format!("{faces:#?}"));
            let body = sew(&faces);
            crate::test_repro::note(case, &format!("reverse {reverse}: sew: {:?}", body.as_ref().map(|b| b.shell_count())));
            if let Ok(b) = &body {
                crate::test_repro::dump(case, &[(&format!("sewn_reverse_{reverse}"), b)]);
            }
            let body = body.unwrap();
            assert_eq!(body.shell_count(), 2);
            assert!(body.validity().is_empty());
            assert!((crate::measure(&body).unwrap().volume - 48.0).abs() < 1e-9);
            let lumps = body.lumps().unwrap();
            assert_eq!(lumps.len(), 2);
            assert!(lumps.iter().all(|b| (crate::measure(b).unwrap().volume - 24.0).abs() < 1e-9));
            let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
            assert!(mesh.contains(Vec3::new(1.0, 1.0, 1.0)));
            assert!(mesh.contains(Vec3::new(11.0, 1.0, 1.0)));
            assert!(!mesh.contains(Vec3::new(5.0, 1.0, 1.0)));
            let imported = crate::step_import(&crate::step_export(&[&body], "sewn pieces").unwrap()).unwrap();
            assert!(imported.warnings.is_empty());
            let volume: f64 = imported.bodies.iter().map(|b| crate::measure(&b.body).unwrap().volume).sum();
            assert!((volume - 48.0).abs() < 1e-6);
        }
    }

    #[test]
    fn sewing_preserves_inward_cavity_orientation_and_refuses_vertex_contact() {
        let outer = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        let mut inner = box_faces(Vec3::new(0.5, 0.75, 1.0), Vec3::new(1.0, 1.5, 2.0));
        for face in &mut inner {
            for lp in &mut face.loops {
                lp.reverse();
                for edge in lp {
                    if let EdgeSpec::Line { a, b } = edge {
                        std::mem::swap(a, b);
                    }
                }
            }
        }
        let cavity = sew(&outer.iter().chain(&inner).cloned().collect::<Vec<_>>()).unwrap();
        assert_eq!(cavity.shell_count(), 2);
        assert_eq!(cavity.lumps().unwrap().len(), 1);
        assert!((crate::measure(&cavity).unwrap().volume - 21.0).abs() < 1e-9);
        assert!(!cavity.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().contains(Vec3::new(1.0, 1.5, 2.0)));
        let touching = box_faces(Vec3::new(2.0, 3.0, 4.0), Vec3::new(2.0, 3.0, 4.0));
        assert!(sew(&outer.iter().chain(&touching).cloned().collect::<Vec<_>>()).unwrap_err().to_string().contains("vertex"));
        let mut hostile = outer.clone();
        hostile[0].loops = vec![Vec::new(); 500_001];
        assert!(sew(&hostile).unwrap_err().to_string().contains("budget"));
    }

    /// Two boxes sharing a face touch face to face: at each edge of that face two faces leave
    /// the same way and lie on each other, so which faces bound which box there is ambiguous. The
    /// touching sew refuses that rather than guess (a sheet's fold must never hand it such faces).
    #[test]
    fn faces_lying_on_each_other_at_an_edge_are_refused_as_ambiguous() {
        let mut faces = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        faces.extend(box_faces(Vec3::X * 2.0, Vec3::new(2.0, 3.0, 4.0)));
        let e = sew_touching_traced(&faces).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("ambiguous edge contact"), "{e}");
    }

    #[test]
    fn flat_arcs_far_from_the_origin_keep_their_ends_and_their_faces_planes() {
        // A 12 x 30 x 2 slab 1000 mm out whose y = 0 side bows 0.00008 mm (a 225 m radius).
        for (o, bow) in [(Vec3::new(1000.0, 500.0, 0.0), 8e-5), (Vec3::new(-1238.4, 4.0, 14.0), 8e-5), (Vec3::ZERO, 0.5)] {
            let p = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
            let (a, b, c, d) = (p(0., 0., 0.), p(12., 0., 0.), p(12., 30., 0.), p(0., 30., 0.));
            let up = Vec3::new(0., 0., 2.);
            let (e, f, g, h) = (a + up, b + up, c + up, d + up);
            let (m0, m1) = (p(6., -bow, 0.), p(6., -bow, 2.));
            let line = |a, b| EdgeSpec::Line { a, b };
            let plane = |l: Vec<EdgeSpec>| FaceSpec { loops: vec![l], surface: SurfSpec::Plane, probe: None };
            let wall = FaceSpec {
                loops: vec![vec![EdgeSpec::Arc { a, b, mid: m0 }, line(b, f), EdgeSpec::Arc { a: f, b: e, mid: m1 }, line(e, a)]],
                surface: SurfSpec::Extruded { a, b, mid: m0, dir: up },
                probe: Some((p(6., -bow, 1.), Vec3::new(0., -1., 0.))),
            };
            let faces = vec![
                plane(vec![line(a, d), line(d, c), line(c, b), EdgeSpec::Arc { a: b, b: a, mid: m0 }]),
                plane(vec![EdgeSpec::Arc { a: e, b: f, mid: m1 }, line(f, g), line(g, h), line(h, e)]),
                wall,
                quad(b, c, g, f),
                quad(c, d, h, g),
                quad(d, a, e, h),
            ];
            let body = sew(&faces).unwrap_or_else(|e| panic!("{o:?} {bow}: {e}"));
            assert!(body.validity().is_empty(), "{o:?}");
            // The circular segment added to the slab (the measure follows flat arcs by chords).
            let r = (36.0 + bow * bow) / (2.0 * bow);
            let half = (6.0 / r).det_asin();
            let segment = r * r * (half - half.det_sin() * half.det_cos());
            let want = (360.0 + segment) * 2.0;
            let got = crate::measure(&body).unwrap().volume;
            assert!((got - want).abs() < 1e-4 * want, "{o:?} {bow}: {got} vs {want}");
        }
    }

    /// A 10 x 6 x 2 plate with a triangular cut-out whose corner touches the plate's edge x = 0
    /// at (0, 3): the plate touches itself along the line of that corner, where four walls meet.
    /// Each cap is one loop through the corner twice, and the line one edge of four uses (one
    /// pair per wedge of material) between the corner's two vertices.
    #[test]
    fn a_cut_out_touching_the_outline_at_a_corner_caps_with_one_loop() {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let outline = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)];
        // Clockwise: a hole.
        let hole = [(0.0, 3.0), (2.0, 3.5), (2.0, 2.5)];
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            (0..pts.len())
                .map(|i| EdgeSpec::Line { a: at(pts[i].0, pts[i].1, z), b: at(pts[(i + 1) % pts.len()].0, pts[(i + 1) % pts.len()].1, z) })
                .collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let mut faces = vec![
            FaceSpec { loops: vec![ring(&outline, 2.0), ring(&hole, 2.0)], surface: SurfSpec::Plane, probe: None },
            FaceSpec { loops: vec![down(ring(&outline, 0.0)), down(ring(&hole, 0.0))], surface: SurfSpec::Plane, probe: None },
        ];
        for pts in [&outline[..], &hole[..]] {
            for i in 0..pts.len() {
                let ((ax, ay), (bx, by)) = (pts[i], pts[(i + 1) % pts.len()]);
                faces.push(quad(at(ax, ay, 0.0), at(bx, by, 0.0), at(bx, by, 2.0), at(ax, ay, 2.0)));
            }
        }
        let body = sew_touching(&faces).unwrap();
        assert!((crate::measure(&body).unwrap().volume - 118.0).abs() < 1e-9);
        let caps = body.scx().unwrap().faces().filter(|f| f.loops().len() == 1 && f.loops().all(|l| l.len() == 8)).count();
        assert_eq!(caps, 2, "each cap one loop of the outline's five edges and the cut-out's three");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    /// #31849: the same plate and cut-out, with 5 mm more plate past the edge the cut-out touches,
    /// as caps of its own (a sheet's flat beside its bend). No wall stands on that edge, so only the
    /// cap the two loops bound joins them at the corner: it is one vertex there, on one loop.
    #[test]
    fn a_cut_out_touching_the_line_two_caps_meet_along_shares_its_vertex() {
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            let at = |i: usize| pts.get(i % pts.len()).map(|(x, y)| Vec3::new(*x, *y, z)).unwrap();
            (0..pts.len()).map(|i| EdgeSpec::Line { a: at(i), b: at(i + 1) }).collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let outline: &[(f64, f64)] = &[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)];
        // Clockwise: a hole.
        let hole: &[(f64, f64)] = &[(0.0, 3.0), (2.0, 3.5), (2.0, 2.5)];
        let beside: &[(f64, f64)] = &[(-5.0, 0.0), (0.0, 0.0), (0.0, 3.0), (0.0, 6.0), (-5.0, 6.0)];
        let mut faces = Vec::new();
        for loops in [vec![outline, hole], vec![beside]] {
            faces.push(FaceSpec { loops: loops.iter().map(|l| ring(l, 2.0)).collect(), surface: SurfSpec::Plane, probe: None });
            faces.push(FaceSpec { loops: loops.iter().map(|l| down(ring(l, 0.0))).collect(), surface: SurfSpec::Plane, probe: None });
        }
        for (a, b) in [outline, hole, beside].iter().flat_map(|l| ring(l, 0.0)).map(|e| e.ends()) {
            // No wall along the line the caps meet along.
            if a.x == 0.0 && b.x == 0.0 {
                continue;
            }
            let up = Vec3::new(0.0, 0.0, 2.0);
            faces.push(quad(a, b, b + up, a + up));
        }
        let body = sew_touching(&faces).unwrap();
        // (10 x 6 - 1) x 2 and 5 x 6 x 2.
        assert!((crate::measure(&body).unwrap().volume - 178.0).abs() < 1e-9);
        let brep = body.scx().unwrap();
        assert_eq!(brep.vertices().count(), 18, "the outline's five, the cut-out's other two and the far two on each side");
        let caps = brep.faces().filter(|f| f.loops().len() == 1 && f.loops().all(|l| l.len() == 8)).count();
        assert_eq!(caps, 2, "each cap one loop of the outline's five edges and the cut-out's three");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    /// A 40 x 40 x 1 plate with a grid of 400 square holes, as a perforated sheet's caps carry
    /// them: the holes touch nothing, so each cap keeps its outline and every hole as a loop of
    /// its own, and no wall's vertex is shared with another loop.
    #[test]
    fn a_plate_of_many_holes_keeps_each_hole_a_loop_of_its_own() {
        let n = 20;
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            (0..pts.len())
                .map(|i| EdgeSpec::Line { a: at(pts[i].0, pts[i].1, z), b: at(pts[(i + 1) % pts.len()].0, pts[(i + 1) % pts.len()].1, z) })
                .collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let side = 2.0 * n as f64;
        let outline = vec![(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)];
        // Clockwise: holes, 1 x 1 on a 2 mm grid.
        let holes: Vec<Vec<(f64, f64)>> = (0..n)
            .flat_map(|i| (0..n).map(move |j| (2.0 * i as f64 + 0.5, 2.0 * j as f64 + 0.5)))
            .map(|(x, y)| vec![(x, y), (x, y + 1.0), (x + 1.0, y + 1.0), (x + 1.0, y)])
            .collect();
        let loops = std::iter::once(&outline).chain(&holes);
        let mut faces = vec![
            FaceSpec { loops: loops.clone().map(|l| ring(l, 1.0)).collect(), surface: SurfSpec::Plane, probe: None },
            FaceSpec { loops: loops.clone().map(|l| down(ring(l, 0.0))).collect(), surface: SurfSpec::Plane, probe: None },
        ];
        for pts in loops {
            for i in 0..pts.len() {
                let ((ax, ay), (bx, by)) = (pts[i], pts[(i + 1) % pts.len()]);
                faces.push(quad(at(ax, ay, 0.0), at(bx, by, 0.0), at(bx, by, 1.0), at(ax, ay, 1.0)));
            }
        }
        let body = sew_touching(&faces).unwrap();
        let brep = body.scx().unwrap();
        assert_eq!(brep.faces().len(), 2 + 4 + 4 * n * n);
        assert_eq!(brep.faces().filter(|f| f.loops().len() == 1 + n * n).count(), 2, "each cap: the outline and every hole");
        assert_eq!(brep.vertices().len(), 8 * (1 + n * n), "no vertex shared between loops");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    #[test]
    fn a_sewn_box() {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(2., 0., 0.), p(2., 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 4.), p(2., 0., 4.), p(2., 3., 4.), p(0., 3., 4.));
        let faces = vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)];
        let body = sew(&faces).unwrap();
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 24.0).abs() < 1e-9, "{}", m.volume);
        assert_eq!(body.face_count(), 6);
        assert!(sew(&faces[..5]).is_err());
    }

    /// A 2.0000005 x 3 x 4 box: x = 2.0000005 mm is a border between two cells of the 1e-6 mm
    /// grid vertices are found on. The bottom face's edges meet at its corner (x, 3, 0) 2e-9 mm
    /// to either side of the border, as an arc's end and the end of the line it meets can: the
    /// ends weld and the box closes. Ends 3e-6 mm apart stay apart.
    #[test]
    fn edge_ends_a_hair_apart_across_a_grid_border_weld() {
        let x = 2.0000005;
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(x, 0., 0.), p(x, 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 4.), p(x, 0., 4.), p(x, 3., 4.), p(0., 3., 4.));
        let line = |a, b| EdgeSpec::Line { a, b };
        let faces = |into: Vec3, from: Vec3| {
            let bottom = FaceSpec { loops: vec![vec![line(a, d), line(d, into), line(from, b), line(b, a)]], surface: SurfSpec::Plane, probe: None };
            vec![bottom, quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
        };
        let (lo, hi) = (p(x - 2e-9, 3., 0.), p(x + 2e-9, 3., 0.));
        assert_ne!(key(lo), key(hi));
        for (into, from) in [(lo, hi), (hi, lo), (lo, c), (hi, c)] {
            let body = sew(&faces(into, from)).unwrap_or_else(|e| panic!("{into:?} {from:?}: {e}"));
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let v = crate::measure(&body).unwrap().volume;
            assert!((v - x * 12.0).abs() < 1e-6, "{v}");
        }
        assert!(sew(&faces(p(x - 2e-6, 3., 0.), p(x + 1e-6, 3., 0.))).is_err());
    }

    /// A 4 × 3 × 2 box whose +x wall bulges out as the cubic (4,0) (5,0) (5,3) (4,3), given as a
    /// chain of its two halves at the bottom (`z = 0`) and the top, the wall ruled between them.
    fn bulged_box(bottom: EdgeSpec, top: EdgeSpec) -> Vec<FaceSpec> {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(4., 0., 0.), p(4., 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 2.), p(4., 0., 2.), p(4., 3., 2.), p(0., 3., 2.));
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let flat = |edges: Vec<EdgeSpec>| FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None };
        vec![
            flat(vec![line(a, d), line(d, c), bottom.reversed(), line(b, a)]),
            flat(vec![line(e, f), top.clone(), line(g, h), line(h, e)]),
            quad(a, b, f, e),
            quad(c, d, h, g),
            quad(d, a, e, h),
            FaceSpec {
                loops: vec![vec![bottom.clone(), line(c, g), top.reversed(), line(f, b)]],
                surface: SurfSpec::Ruled { a: bottom, b: top },
                probe: Some((p(4.75, 1.5, 1.0), Vec3::X)),
            },
        ]
    }

    /// The bulge's cubic split at its middle (de Casteljau), at height `z`.
    fn bulge(z: f64) -> EdgeSpec {
        let ctrl = [(4.0, 0.0), (4.5, 0.0), (4.75, 0.75), (4.75, 1.5), (4.75, 2.25), (4.5, 3.0), (4.0, 3.0)];
        EdgeSpec::Chain { degree: 3, ctrl: ctrl.iter().map(|(x, y)| Vec3::new(*x, *y, z)).collect() }
    }

    /// The bulge's cubic raised to degree 5, (4,0) (4.6,0) (4.9,0.9) (4.9,2.1) (4.6,3) (4,3), and
    /// split at its middle (de Casteljau), at height `z`: the same curve as a quintic chain.
    fn quintic_bulge(z: f64) -> EdgeSpec {
        let raised = [(4.0, 0.0), (4.6, 0.0), (4.9, 0.9), (4.9, 2.1), (4.6, 3.0), (4.0, 3.0)].map(|(x, y)| Vec3::new(x, y, z));
        let (mut left, mut right, mut w) = (Vec::new(), Vec::new(), raised.to_vec());
        while let (Some(first), Some(last)) = (w.first().copied(), w.last().copied()) {
            left.push(first);
            right.push(last);
            w = w.windows(2).map(|p| (p[0] + p[1]) * 0.5).collect();
        }
        right.reverse();
        left.extend(right.into_iter().skip(1));
        EdgeSpec::Chain { degree: 5, ctrl: left.into() }
    }

    #[test]
    fn a_ruled_wall_between_bezier_chains_closes_the_solid() {
        let body = sew(&bulged_box(bulge(0.0), bulge(2.0))).unwrap();
        assert_eq!(body.face_count(), 6);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        // x = 4 + 3t(1 − t), y = 3(3t² − 2t³): the bulge adds ∫ (x − 4) dy = 54 ∫ t²(1 − t)² dt
        // = 1.8 to the 4 × 3 section; the solid is that section 2 high.
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 27.6).abs() < 2e-3, "{}", m.volume);
        assert!((m.bbox.max.x - 4.75).abs() < 1e-3, "{:?}", m.bbox);
    }

    /// Fast work leaves how far an edge lies from a spline wall to the edge's fitted pcurve. A wall
    /// ruled between chains that stand off its bottom and top edges, by a fifth more than the zone
    /// or by a hundred zones, is assembled again with the gaps proved: the edges record the gap
    /// certified work gives them. With the wall on its edges, and within the zone of them, fast work
    /// keeps its first assembly, sound too.
    #[test]
    fn fast_work_never_keeps_an_edge_off_its_ruled_wall_unsaid() {
        use crate::rigor::{Rigor, with_rigor};
        let gaps = |b: &Body| {
            let brep = b.scx().unwrap();
            let mut all: Vec<f64> = brep.edges().filter_map(|e| e.accuracy()).map(|r| r.acc.length().mm()).collect();
            all.sort_by(f64::total_cmp);
            all
        };
        for off in [0.0, 5e-6, 1.2e-5, 1e-3] {
            let mut faces = bulged_box(bulge(0.0), bulge(2.0));
            let moved = |e: EdgeSpec| {
                let EdgeSpec::Chain { degree, ctrl } = e else { panic!("a chain") };
                let last = ctrl.len() - 1;
                // The inner control points out by `off`: the ends stay, the middle stands `off` out.
                let out = |(i, p): (usize, &Vec3)| if i == 0 || i == last { *p } else { *p + Vec3::X * off };
                EdgeSpec::Chain { degree, ctrl: ctrl.iter().enumerate().map(out).collect() }
            };
            let Some(SurfSpec::Ruled { a, b }) = faces.last().map(|f| f.surface.clone()) else { panic!("a ruled wall") };
            if let Some(f) = faces.last_mut() {
                f.surface = SurfSpec::Ruled { a: moved(a), b: moved(b) };
            }
            let [sure, fast] = [Rigor::Certified, Rigor::Fast].map(|r| with_rigor(r, || sew(&faces)).unwrap_or_else(|e| panic!("{off} {r:?}: {e}")));
            for b in [&sure, &fast] {
                assert_eq!(b.face_count(), 6);
                assert!(b.validity().is_empty(), "{off}: {:?}", b.validity());
            }
            // The wall's gap is said to be unproved while it is; an assembly made again owes nothing
            // of the one before it.
            assert_eq!(sure.unchecked_faces(), Vec::<usize>::new(), "{off}");
            assert_eq!(fast.unchecked_faces().is_empty(), off > 1e-5, "{off}: {:?}", fast.unchecked_faces());
            if off > 1e-5 {
                let (sure, fast) = (gaps(&sure), gaps(&fast));
                assert_eq!(sure, fast, "{off}");
                // Proved to within a quarter of the zone (1e-5).
                assert!(sure.iter().filter(|g| (off..=off + 2.5e-6).contains(*g)).count() == 2, "{off}: {sure:?}");
            }
        }
    }

    /// A box with a spline wall whose faces are all given inside out comes back right side out, under
    /// fast work as under certified work: which way it faces is never left to an estimate.
    #[test]
    fn a_solid_given_inside_out_is_turned_under_fast_work_too() {
        use crate::rigor::{Rigor, with_rigor};
        let right = bulged_box(bulge(0.0), bulge(2.0));
        let turned: Vec<FaceSpec> = right
            .iter()
            .map(|f| FaceSpec {
                loops: f.loops.iter().map(|l| l.iter().rev().map(EdgeSpec::reversed).collect()).collect(),
                surface: f.surface.clone(),
                probe: f.probe.map(|(p, n)| (p, n * -1.0)),
            })
            .collect();
        let want = crate::measure(&sew(&right).unwrap()).unwrap().volume;
        assert!(want > 24.0, "{want}");
        for r in [Rigor::Certified, Rigor::Fast] {
            let body = with_rigor(r, || sew(&turned)).unwrap();
            let got = crate::measure(&body).unwrap().volume;
            assert!((got - want).abs() < 1e-6 * want, "{r:?}: {got}, not {want}");
            assert!(body.validity().is_empty(), "{r:?}: {:?}", body.validity());
        }
    }

    #[test]
    fn a_ruled_wall_between_quintic_chains_closes_the_same_solid() {
        let EdgeSpec::Chain { ctrl, .. } = quintic_bulge(0.0) else { panic!() };
        assert_eq!(ctrl.len(), 11);
        let body = sew(&bulged_box(quintic_bulge(0.0), quintic_bulge(2.0))).unwrap();
        assert_eq!(body.face_count(), 6);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 27.6).abs() < 2e-3, "{}", m.volume);
        assert!((m.bbox.max.x - 4.75).abs() < 1e-3, "{:?}", m.bbox);
    }

    #[test]
    fn hostile_bezier_chains_are_refused() {
        let chain = |ctrl: Vec<Vec3>| EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() };
        let EdgeSpec::Chain { ctrl, .. } = bulge(2.0) else { panic!() };
        // Not 3n + 1 control points; a control point that is not a number; too many pieces.
        let mut nan = ctrl.to_vec();
        nan[2].x = f64::NAN;
        let long: Vec<Vec3> = (0..MAX_CHAIN_POINTS + 3).map(|i| Vec3::new(4.0, 3.0 * i as f64 / (MAX_CHAIN_POINTS + 2) as f64, 2.0)).collect();
        for top in [chain(ctrl[..6].to_vec()), chain(ctrl[..3].to_vec()), chain(Vec::new()), chain(nan), chain(long)] {
            assert!(sew(&bulged_box(bulge(0.0), top)).is_err());
        }
        // A ruled wall needs chains with the same number of pieces.
        let whole = chain(vec![Vec3::new(4.0, 0.0, 2.0), Vec3::new(5.0, 0.0, 2.0), Vec3::new(5.0, 3.0, 2.0), Vec3::new(4.0, 3.0, 2.0)]);
        let e = sew(&bulged_box(bulge(0.0), whole)).unwrap_err().to_string();
        assert!(e.contains("ruled chains differ"), "{e}");
        // Degree 0, or above the highest, or a count of control points that doesn't fit the degree
        // (11 control points are no chain of quartics).
        let EdgeSpec::Chain { ctrl: fifth, .. } = quintic_bulge(2.0) else { panic!() };
        let degree = |degree: usize, ctrl: &[Vec3]| EdgeSpec::Chain { degree, ctrl: ctrl.to_vec().into() };
        // `n` control points bulging out from (4, 0) to (4, 3) at height `z`.
        let arch = |n: usize, z: f64| -> Vec<Vec3> {
            let at = |i: usize| i as f64 / (n - 1) as f64;
            (0..n).map(|i| Vec3::new(4.0 + (std::f64::consts::PI * at(i)).det_sin(), 3.0 * at(i), z)).collect()
        };
        for top in [degree(0, &ctrl), degree(MAX_CHAIN_DEGREE + 1, &arch(MAX_CHAIN_DEGREE + 2, 2.0)), degree(4, &fifth)] {
            assert!(sew(&bulged_box(bulge(0.0), top)).is_err());
        }
        // A ruled wall needs chains of one degree: 16 control points are five cubic pieces or
        // three quintic ones.
        let e = sew(&bulged_box(degree(3, &arch(16, 0.0)), degree(5, &arch(16, 2.0)))).unwrap_err().to_string();
        assert!(e.contains("ruled chains differ"), "{e}");
    }

    #[test]
    fn thin_faces_away_from_the_origin_get_their_planes() {
        // Slabs 30 x 2 mm and 0.00013 to 0.1 mm thick, away from the origin and turned off the
        // axes. A plane fitted by summing the cross products of a boundary's points about a far
        // centre turns a thin face's short normal so far that a 0.00013 x 30 mm face at
        // (-300, -200, 5) lies 2e-6 mm out of it; summed about the boundary's mean it lies
        // within 1e-14 mm.
        let turned = |about_z: f64, about_x: f64| {
            let (sz, cz) = about_z.det_sin_cos();
            let (sx, cx) = about_x.det_sin_cos();
            // The x, y and z axes turned about x, then about z.
            (Vec3::new(cz, sz, 0.0), Vec3::new(-sz * cx, cz * cx, sx), Vec3::new(sz * sx, -cz * sx, cx))
        };
        // A box on the corner `o` with the edges `u`, `v` and `w` (right-handed).
        let skew_box = |o: Vec3, u: Vec3, v: Vec3, w: Vec3| {
            let p = |x: f64, y: f64, z: f64| o + u * x + v * y + w * z;
            let (a, b, c, d) = (p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.));
            let (e, f, g, h) = (p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.));
            vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
        };
        for o in [Vec3::new(-300.0, -200.0, 5.0), Vec3::new(2500.0, -1800.0, 40.0), Vec3::ZERO] {
            for width in [1.3e-4, 1e-3, 0.1] {
                for (about_z, about_x) in [(0.0, 0.0), (0.0, 0.45), (0.9, 0.0), (-0.65, 0.45), (2.2, 1.1)] {
                    let tag = format!("{o:?}, {width} wide, turned {about_z} and {about_x}");
                    let (u, v, w) = turned(about_z, about_x);
                    let body = sew(&skew_box(o, u * width, v * 2.0, w * 30.0)).unwrap_or_else(|e| panic!("{tag}: {e}"));
                    assert!(body.validity().is_empty() && body.shell_count() == 1 && body.face_count() == 6, "{tag}: {:?}", body.validity());
                    // (The measure sums about the origin: it is good to about 1e-14 of the
                    // distance cubed, which three metres out is more than the thinnest slabs hold.)
                    let (got, want) = (crate::measure(&body).unwrap().volume, width * 60.0);
                    assert!((got - want).abs() < 1e-5 * want + 1e-14 * o.len().det_powi(3) + 1e-9, "{tag}: {got} vs {want}");
                }
            }
        }
        // A boundary that leaves its plane is refused as before: one corner of a face lifted by
        // a thousandth of a millimetre, on a cube and on a sliver.
        for size in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(10.0, 2e-4, 10.0)] {
            let mut warped = box_faces(Vec3::new(500.0, 300.0, 0.0), size);
            if let EdgeSpec::Line { b, .. } = &mut warped[1].loops[0][1] {
                b.z += 1e-3;
            }
            if let EdgeSpec::Line { a, .. } = &mut warped[1].loops[0][2] {
                a.z += 1e-3;
            }
            let e = sew(&warped).unwrap_err().to_string();
            assert!(e.contains("face 1") && e.contains("not on one plane"), "{e}");
        }
        // So is one with no area.
        let mut flat = box_faces(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let p = Vec3::new(0.0, 0.0, 10.0);
        flat[1] = quad(p, p + Vec3::X * 3.0, p + Vec3::X * 7.0, p + Vec3::X * 10.0);
        assert!(sew(&flat).unwrap_err().to_string().contains("not on one plane"));
    }

    /// #21829: coaxial cone faces whose frames start at different azimuths (as a cone roll's caps
    /// and rim walls do at any non-90° sweep) must align onto one quarter grid during `sew`,
    /// regardless of face ordering (caps before walls or walls before caps).
    #[test]
    fn coaxial_cones_sharing_circle_edges_sew_at_non_quarter_sweeps() {
        // Cross-section from #21829: outer cone (60, 0) -> (30, 40), inner cone (59.2, -0.6) -> (29.2, 39.4).
        let pt = |r: f64, z: f64, deg: f64| {
            let (s, c) = deg.to_radians().det_sin_cos();
            Vec3::new(r * c, r * s, z)
        };
        let arc = |r: f64, z: f64, a0: f64, a1: f64| EdgeSpec::Arc { a: pt(r, z, a0), b: pt(r, z, a1), mid: pt(r, z, 0.5 * (a0 + a1)) };
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let build_frustum = |sweep_deg: f64, walls_first: bool| {
            let (a0, a1) = (0.0, sweep_deg);
            let angle = sweep_deg.to_radians();
            let (ob0, ob1) = (pt(60.0, 0.0, a0), pt(60.0, 0.0, a1));
            let (ot0, ot1) = (pt(30.0, 40.0, a0), pt(30.0, 40.0, a1));
            let (ib0, ib1) = (pt(59.2, -0.6, a0), pt(59.2, -0.6, a1));
            let (it0, it1) = (pt(29.2, 39.4, a0), pt(29.2, 39.4, a1));
            let outer = FaceSpec {
                loops: vec![vec![arc(60.0, 0.0, a0, a1), line(ob1, ot1), arc(30.0, 40.0, a1, a0), line(ot0, ob0)]],
                surface: SurfSpec::Revolved { a: ob0, b: ot0, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(45.0, 20.0, 0.5 * a1), pt(0.8, 0.6, 0.5 * a1))),
            };
            let inner = FaceSpec {
                loops: vec![vec![arc(59.2, -0.6, a1, a0), line(ib0, it0), arc(29.2, 39.4, a0, a1), line(it1, ib1)]],
                surface: SurfSpec::Revolved { a: ib0, b: it0, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(44.2, 19.4, 0.5 * a1), pt(-0.8, -0.6, 0.5 * a1))),
            };
            // Top rim wall starts at `a1` (turned by `sweep_deg` from the caps' frame!).
            let top_rim = FaceSpec {
                loops: vec![vec![arc(30.0, 40.0, a0, a1), line(ot1, it1), arc(29.2, 39.4, a1, a0), line(it0, ot0)]],
                surface: SurfSpec::Revolved { a: ot1, b: it1, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(29.6, 39.7, 0.5 * a1), pt(-0.6, 0.8, 0.5 * a1))),
            };
            let bot_rim = FaceSpec {
                loops: vec![vec![arc(60.0, 0.0, a1, a0), line(ob0, ib0), arc(59.2, -0.6, a0, a1), line(ib1, ob1)]],
                surface: SurfSpec::Revolved { a: ob1, b: ib1, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(59.6, -0.3, 0.5 * a1), pt(0.6, -0.8, 0.5 * a1))),
            };
            let end0 =
                FaceSpec { loops: vec![vec![line(ob0, ot0), line(ot0, it0), line(it0, ib0), line(ib0, ob0)]], surface: SurfSpec::Plane, probe: None };
            let end1 =
                FaceSpec { loops: vec![vec![line(ob1, ib1), line(ib1, it1), line(it1, ot1), line(ot1, ob1)]], surface: SurfSpec::Plane, probe: None };
            if walls_first { vec![top_rim, bot_rim, end0, end1, outer, inner] } else { vec![outer, inner, top_rim, bot_rim, end0, end1] }
        };
        // Analytic volume of the 1 mm thick frustum: area (50 mm²) * centroid radius (44.6 mm) * sweep_rad.
        for (deg, want_vol) in [(100.0, 3_892.084), (200.0, 7_784.168), (359.0, 13_972.582)] {
            for walls_first in [false, true] {
                let body = sew(&build_frustum(deg, walls_first)).unwrap_or_else(|e| panic!("{deg}° walls_first={walls_first}: {e}"));
                assert_eq!(body.face_count(), 6);
                assert!(body.validity().is_empty(), "{deg}° walls_first={walls_first}: {:?}", body.validity());
                let vol = crate::measure(&body).unwrap().volume;
                assert!((vol - want_vol).abs() < 0.05, "{deg}° walls_first={walls_first}: got {vol:.3}, want {want_vol:.3}");
            }
        }
    }

    /// A 1 mm plate with an `n` x `n` grid of 2 mm round holes at a 4 mm pitch, and its volume.
    fn perforated(n: usize) -> (Vec<FaceSpec>, f64) {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let side = 4.0 * n as f64;
        let outline = [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)];
        let down = |l: &[EdgeSpec]| -> Vec<EdgeSpec> { l.iter().rev().map(EdgeSpec::reversed).collect() };
        let ring = |z: f64| -> Vec<EdgeSpec> {
            (0..4).map(|i| (outline[i], outline[(i + 1) % 4])).map(|(p, q)| EdgeSpec::Line { a: at(p.0, p.1, z), b: at(q.0, q.1, z) }).collect()
        };
        let mut faces: Vec<FaceSpec> = (0..4)
            .map(|i| (outline[i], outline[(i + 1) % 4]))
            .map(|(p, q)| quad(at(p.0, p.1, 0.0), at(q.0, q.1, 0.0), at(q.0, q.1, 1.0), at(p.0, p.1, 1.0)))
            .collect();
        let (mut top, mut bottom) = (vec![ring(1.0)], vec![down(&ring(0.0))]);
        for c in (0..n * n).map(|k| at(4.0 * (k % n) as f64 + 2.0, 4.0 * (k / n) as f64 + 2.0, 0.0)) {
            // Clockwise: a hole, as two half turns.
            let halves = [(-Vec3::X, Vec3::Y, Vec3::X), (Vec3::X, -Vec3::Y, -Vec3::X)];
            let arcs = |up: Vec3| halves.map(|(a, mid, b)| EdgeSpec::Arc { a: c + a + up, b: c + b + up, mid: c + mid + up });
            top.push(arcs(Vec3::Z).to_vec());
            bottom.push(down(&arcs(Vec3::ZERO)));
            for (low, (a, mid, b)) in arcs(Vec3::ZERO).into_iter().zip(halves) {
                let high = EdgeSpec::Arc { a: c + b + Vec3::Z, b: c + a + Vec3::Z, mid: c + mid + Vec3::Z };
                let (rise, fall) = (EdgeSpec::Line { a: c + b, b: c + b + Vec3::Z }, EdgeSpec::Line { a: c + a + Vec3::Z, b: c + a });
                faces.push(FaceSpec {
                    loops: vec![vec![low, rise, high, fall]],
                    surface: SurfSpec::Extruded { a: c + a, b: c + b, mid: c + mid, dir: Vec3::Z },
                    probe: Some((c + mid + Vec3::Z * 0.5, -mid)),
                });
            }
        }
        faces.extend([top, bottom].map(|loops| FaceSpec { loops, surface: SurfSpec::Plane, probe: None }));
        (faces, side * side - (n * n) as f64 * std::f64::consts::PI)
    }

    /// A perforated plate of some three hundred faces: the same body every time, every hole two
    /// walls and a loop of each cap, with the exact volume. Main's test also asks that its faces are
    /// worked out on threads, which this sew does not do.
    #[test]
    fn a_perforated_plate_is_the_same_body_every_time() {
        let n = 12;
        let (faces, volume) = perforated(n);
        let body = sew_touching(&faces).unwrap();
        assert_eq!(body.face_count(), 6 + 2 * n * n);
        let brep = body.scx().unwrap();
        assert_eq!(brep.faces().filter(|f| f.loops().count() == 1 + n * n).count(), 2, "each cap: the outline and every hole");
        let got = crate::measure(&body).unwrap().volume;
        assert!((got - volume).abs() < 1e-9 * volume, "{got} vs {volume}");
        assert!(crate::validity(&body).ok());
        let record = scx_record::encode(brep).unwrap();
        for _ in 0..3 {
            assert!(scx_record::encode(sew_touching(&faces).unwrap().scx().unwrap()).unwrap() == record, "another record");
        }
    }

    /// Two edges that cannot be told apart, for two reasons: one with four faces that lie on each
    /// other in pairs, one with five. What is said is of the first in the order of the faces, each
    /// time, whatever order the map of a call gives them in.
    #[test]
    fn the_first_edge_contact_that_cannot_be_told_is_the_one_refused() {
        let leaf = |x: f64, out: f64, up: f64| {
            let (a, b, c) = (Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, 10.0), Vec3::new(x + out, up, 5.0));
            let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
            FaceSpec { loops: vec![vec![line(a, b), line(b, c), line(c, a)]], surface: SurfSpec::Plane, probe: None }
        };
        let ambiguous = vec![leaf(0.0, 5.0, 0.0), leaf(0.0, 5.0, 0.0), leaf(0.0, -5.0, 0.0), leaf(0.0, -5.0, 0.0)];
        let five: Vec<FaceSpec> = (0..5).map(|k| leaf(100.0, 5.0, f64::from(k))).collect();
        for (first, then, want) in [(&ambiguous, &five, "ambiguous edge contact"), (&five, &ambiguous, "unsupported edge contact")] {
            let faces: Vec<FaceSpec> = first.iter().chain(then).cloned().collect();
            for call in 0..64 {
                let said = touching_sheets(&faces).unwrap_err().to_string();
                assert!(said.contains(want), "call {call}: {said}, not {want}");
            }
        }
    }
}
