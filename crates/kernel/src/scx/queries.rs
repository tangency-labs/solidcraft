//! Queries a held scx body answers from its own form, and restoring a stored body.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name. Ids are SolidCraft's
//! indices: a face's (edge's, vertex's) position in the body's live ids ([`ScxBody::ids`]).

use crate::scx::gaps::{Gap, unported};
use solidcraft_math::det::DetMath as _;
use std::collections::HashMap;
use std::sync::Arc;

use scx_brep::{Brep, EdgeShape, Entity, EntityKind, Face, FaceId, FaceSide, VertexId};
use scx_curve::Curve as XCurve;
use scx_num::budget::Budget;
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_surface::Surface as XSurface;
use solidcraft_kernel_api::{
    BackendError, Certainty, ClassifiedPoint, FaceHit, HeldBody, HeldCurve, HeldCurveKind, HeldEdge, HeldFace, HeldLoop, HeldMass, HeldMesh,
    HeldPlane, HeldRegion, HeldShell, HeldSurface, HeldTopology, Rigor, StoredBody, Validity,
};

use crate::scx::{ScxBody, ScxKernel, with_cx};

/// scx's failure at `stage`, by its debug form (every scx error is `Debug`).
fn failed(stage: &str, e: impl std::fmt::Debug) -> BackendError {
    crate::scx::failed(stage, format!("{e:?}"))
}

/// The work one query may do (scx's budget units): generous, so a query is never cut short on a
/// body scx made, yet bounded.
const WORK: u64 = 1 << 28;

fn work() -> (Budget, crate::scx::CallStop) {
    (Budget::new(WORK), crate::scx::call_stop())
}

fn pt(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn arr(v: XVec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn invalid(what: impl std::fmt::Display) -> BackendError {
    BackendError::Invalid(format!("scx: {what}"))
}

/// The scx face of face index `face`.
fn face_id(b: &ScxBody, face: u64) -> Result<FaceId, BackendError> {
    usize::try_from(face).ok().and_then(|i| b.ids().faces.get(i).copied()).ok_or_else(|| invalid(format!("no face {face}")))
}

/// The index of scx face `f`.
fn record_face(b: &ScxBody, f: FaceId) -> Option<usize> {
    b.ids().face_index(f)
}

/// The sign that turns `face`'s natural normal out of the material: `None` for a face with
/// material on both sides or neither (a sheet, an internal face).
fn outward(face: Face<'_>) -> Option<f64> {
    let solid = |side| face.shell(side).region().is_solid();
    match (solid(FaceSide::Front), solid(FaceSide::Back)) {
        (false, true) => Some(1.0),
        (true, false) => Some(-1.0),
        _ => None,
    }
}

/// Whether a shell uses `face` along its natural normal: where that points out of the material,
/// the same in the shell on either side, and for a face with material on both sides or neither (a
/// sheet's), whose own side it is.
fn used_forward(face: Face<'_>) -> bool {
    outward(face).is_none_or(|sign| sign > 0.0)
}

fn face_of<'a>(b: &'a ScxBody, f: FaceId) -> Result<Face<'a>, BackendError> {
    b.body.face(f).ok_or_else(|| invalid("a face scx's body does not have"))
}

/// The outward unit normal of face `f` at its point nearest `p`.
fn normal_near(body: &Brep, f: FaceId, p: Point3) -> Result<Option<[f64; 3]>, BackendError> {
    let face = body.face(f).ok_or_else(|| invalid("a face scx's body does not have"))?;
    let sign = outward(face).ok_or_else(|| unported(Gap::Queries, "a face with no outward side"))?;
    let s = scx_bodyq::face_surface(body, f).map_err(|e| failed("face surface", e))?;
    let (mut budget, stop) = work();
    let near = s.closest_point(p, None, &mut budget, &stop).map_err(|e| failed("closest point", e))?;
    let Some(n) = s.normal(near.uv).map_err(|e| failed("normal", e))? else { return Ok(None) };
    let n = n * sign;
    let len = n.length();
    if !(len.is_finite() && len > 0.0) {
        return Err(unported(Gap::Queries, "no normal there"));
    }
    Ok(Some(arr(n / len)))
}

/// The indices of the faces of scx edge `e`, each once.
fn edge_faces(b: &ScxBody, e: scx_brep::Edge<'_>) -> Option<Vec<u64>> {
    let mut out = Vec::new();
    for fin in e.fins() {
        let f = record_face(b, fin.face)? as u64;
        if !out.contains(&f) {
            out.push(f);
        }
    }
    Some(out)
}

pub(crate) fn bounds(b: &ScxBody) -> Option<[[f64; 3]; 2]> {
    let got = with_cx(|cx| scx_bodyq::tight_body_box(&b.body, cx)).ok()?;
    // scx grows the box by each face's accuracy plus the body's resolution (`scx_bodyq::tight`):
    // the resolution taken off, it still holds the body, and is exact for analytic faces.
    let zone = b.body.resolution().zone().mm();
    let (lo, hi) = (pt(got.min()).map(|x| x + zone), pt(got.max()).map(|x| x - zone));
    if lo.iter().zip(&hi).any(|(l, h)| l > h) {
        return None;
    }
    lo.iter().chain(&hi).all(|v| v.is_finite()).then_some([lo, hi])
}

pub(crate) fn restore(k: &ScxKernel, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some(store::read(stored).map(crate::scx::held))
}

/// A body a saved design keeps, stored by this build or by another one ([`store::read_saved`]).
pub(crate) fn restore_saved(stored: &StoredBody) -> Result<Arc<dyn HeldBody>, BackendError> {
    store::read_saved(stored).map(crate::scx::held)
}

pub(crate) fn is_sheet(b: &ScxBody) -> Option<bool> {
    // A sheet: a face with the same shell on both sides (an edge with one fin is no test: a
    // sphere's pole and a cone's apex edge have one), or faces bounding no material at all, a
    // closed surface ([`crate::as_surface`]).
    Some(b.body.faces().any(|f| f.record().sides[0] == f.record().sides[1]) || (b.body.faces().len() > 0 && !b.body.regions().any(|r| r.is_solid())))
}

pub(crate) fn tessellate(b: &ScxBody, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
    let made = (|| -> Result<HeldMesh, BackendError> {
        let mut spec = scx_tess::TessSpec::new(Length::from_mm(chord), b.body.resolution()).map_err(|e| failed("tessellation spec", e))?;
        if let Some(a) = angle {
            spec = spec.with_angle(a).map_err(|e| failed("tessellation spec", e))?;
        }
        let (mut budget, stop) = work();
        let m = scx_tess::tessellate(&b.body, &spec, &mut budget, &stop).map_err(|e| failed("tessellation", e))?;
        let mut out = HeldMesh::default();
        // One position per (face, scx point), carrying that face's outward normal there.
        let mut at: HashMap<(FaceId, u32), u32> = HashMap::new();
        // scx winds every triangle counter-clockwise seen from outside, but a face's normals are
        // its surface's, whichever way that faces: each face's sign is the one that agrees with
        // its triangles' winding.
        let mut agree: HashMap<FaceId, f64> = HashMap::new();
        for ((tri, normals), &f) in m.triangles.iter().zip(&m.normals).zip(&m.face_of) {
            let f = scx_tess::face_id(f);
            let corner = |i: usize| tri.get(i).and_then(|&p| m.positions.get(p as usize)).copied();
            let (Some(a), Some(b2), Some(c)) = (corner(0), corner(1), corner(2)) else { continue };
            let w = (b2 - a).cross(c - a);
            *agree.entry(f).or_insert(0.0) += normals.iter().map(|n| n.dot(w)).sum::<f64>();
        }
        let mut signs: HashMap<FaceId, (f64, u64)> = HashMap::new();
        for ((tri, normals), &f) in m.triangles.iter().zip(&m.normals).zip(&m.face_of) {
            let f = scx_tess::face_id(f);
            let (sign, face) = match signs.get(&f) {
                Some(&s) => s,
                None => {
                    let sign = if agree.get(&f).copied().unwrap_or(0.0) < 0.0 { -1.0 } else { 1.0 };
                    let face = record_face(b, f).ok_or_else(|| invalid("a triangle on a face the body does not have"))? as u64;
                    signs.insert(f, (sign, face));
                    (sign, face)
                }
            };
            let mut corners = [0u32; 3];
            for (k, (&p, &n)) in tri.iter().zip(normals).enumerate() {
                let index = match at.get(&(f, p)) {
                    Some(&i) => i,
                    None => {
                        let point = m.positions.get(p as usize).ok_or_else(|| invalid("a triangle past its points"))?;
                        let i = u32::try_from(out.positions.len()).map_err(|_| invalid("too many points"))?;
                        out.positions.push(pt(*point));
                        let n = n * sign;
                        let len = n.length();
                        out.normals.push(if len > 0.0 && len.is_finite() { arr(n / len) } else { [0.0, 0.0, 0.0] });
                        at.insert((f, p), i);
                        i
                    }
                };
                corners[k] = index;
            }
            out.triangles.push(corners);
            out.tri_face.push(face);
        }
        // A normal scx could not give (a pole) is its triangle's.
        for (t, c) in out.triangles.iter().enumerate() {
            let p = |i: u32| out.positions.get(i as usize).copied().unwrap_or_default();
            let (a, bb, cc) = (p(c[0]), p(c[1]), p(c[2]));
            let u = [bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]];
            let v = [cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]];
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let _ = t;
            for &i in c {
                if let Some(slot) = out.normals.get_mut(i as usize)
                    && *slot == [0.0, 0.0, 0.0]
                    && len > 0.0
                {
                    *slot = [n[0] / len, n[1] / len, n[2] / len];
                }
            }
        }
        for line in &m.edges {
            let id = scx_tess::edge_id(line.edge);
            let Some(index) = b.ids().edge_index(id) else { continue };
            let edge = b.body.edge(id).ok_or_else(|| invalid("an edge scx's body does not have"))?;
            let faces = edge_faces(b, edge).ok_or_else(|| invalid("an edge of a face the body does not have"))?;
            let points = line
                .points
                .iter()
                .map(|&i| m.positions.get(i as usize).map(|p| pt(*p)))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| invalid("an edge past its points"))?;
            // A seam: the same face on both sides.
            out.seams.push(edge.fins().len() == 2 && faces.len() == 1);
            out.edges.push(points);
            out.edge_faces.push(faces);
            out.edge_ids.push(index as u64);
        }
        Ok(out)
    })();
    Some(made)
}

pub(crate) fn ray(b: &ScxBody, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
    let d = crate::scx::vector(direction);
    let len = d.length();
    if !(len.is_finite() && len > 0.0) || !origin.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (mut budget, stop) = work();
    let zone = b.body.resolution().zone();
    let picked = scx_bodyq::pick(&b.body, crate::scx::point(origin), d / len, EntityKind::Face, zone, &mut budget, &stop).ok()?;
    let mut hits = Vec::new();
    for p in picked {
        let Entity::Face(f) = p.entity else { continue };
        // Crossings only: a face the ray passes near without crossing is no hit.
        if p.distance > zone.mm() {
            continue;
        }
        let face = record_face(b, f)?;
        hits.push(FaceHit { face, point: pt(p.at), distance: p.depth, enters: None });
    }
    hits.sort_by(|a, c| a.distance.total_cmp(&c.distance).then(a.face.cmp(&c.face)));
    Some(Ok(hits))
}

pub(crate) fn classify(b: &ScxBody, point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
    let p = crate::scx::point(point);
    let (mut budget, stop) = work();
    let class = scx_bodyq::classify_point(&b.body, p, &mut budget, &stop).ok()?;
    let face = match class {
        scx_bodyq::PointClass::In(r) => {
            let solid = b.body.region(r).is_some_and(|r| r.is_solid());
            return Some(Ok(if solid { ClassifiedPoint::Inside } else { ClassifiedPoint::Outside }));
        }
        scx_bodyq::PointClass::On(Entity::Face(f)) => f,
        scx_bodyq::PointClass::On(Entity::Edge(e)) => b.body.edge(e)?.fins().next()?.face,
        scx_bodyq::PointClass::On(Entity::Vertex(v)) => b.body.vertex(v)?.edges().find_map(|e| e.fins().next())?.face,
        _ => return None,
    };
    let record = record_face(b, face)?;
    let normal = normal_near(&b.body, face, p).ok()?;
    // Rounded once from the exact normal: within a few ulps of it.
    let normal = normal.map(|value| solidcraft_kernel_api::UnitNormal { value, bound: 1e-12 });
    Some(Ok(ClassifiedPoint::On { face: record, normal }))
}

pub(crate) fn face_surface(b: &ScxBody, face: u64) -> Option<Result<HeldSurface, BackendError>> {
    Some((|| -> Result<HeldSurface, BackendError> {
        let f = face_id(b, face)?;
        let face = face_of(b, f)?;
        Ok(match face.surface() {
            XSurface::Plane(p) => {
                let Some(sign) = outward(face) else { return Ok(HeldSurface::Other) };
                let n = *p.frame().z() * sign;
                let o = p.frame().origin();
                // The plane's point nearest the origin, as the record's answer gives it.
                let d = n.x * o.x + n.y * o.y + n.z * o.z;
                HeldSurface::Plane { point: [n.x * d, n.y * d, n.z * d], normal: arr(n) }
            }
            XSurface::Cylinder(c) => HeldSurface::Cylinder { origin: pt(c.frame().origin()), axis: arr(*c.frame().z()), radius: c.radius().mm() },
            XSurface::Cone(c) => {
                // S(u, v) = O + (r + k v) D(u) + v Z: the apex at v = -r / k, the cone opening
                // along Z where k > 0.
                let k = c.half_angle().det_tan();
                if !(k.is_finite() && k != 0.0) {
                    return Ok(HeldSurface::Other);
                }
                let z = *c.frame().z();
                let apex = c.frame().origin() + z * (-c.radius().mm() / k);
                let axis = if k > 0.0 { z } else { z * -1.0 };
                HeldSurface::Cone { apex: pt(apex), axis: arr(axis), half_angle: c.half_angle().abs() }
            }
            XSurface::Sphere(s) => HeldSurface::Sphere { center: pt(s.frame().origin()), radius: s.radius().mm() },
            XSurface::Torus(t) => {
                HeldSurface::Torus { center: pt(t.frame().origin()), axis: arr(*t.frame().z()), major: t.major().mm(), minor: t.minor().mm() }
            }
            XSurface::Nurbs(_) => HeldSurface::Spline,
            #[allow(unreachable_patterns)]
            _ => HeldSurface::Other,
        })
    })())
}

/// The scx vertex of vertex index `vertex`.
fn vertex_id(b: &ScxBody, vertex: u64) -> Option<VertexId> {
    usize::try_from(vertex).ok().and_then(|i| b.ids().vertices.get(i).copied())
}

pub(crate) fn vertex_point(b: &ScxBody, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
    Some(vertex_id(b, vertex).and_then(|v| b.body.vertex(v)).map(|v| pt(v.point())).ok_or_else(|| invalid(format!("no vertex {vertex}"))))
}

pub(crate) fn face_plane(b: &ScxBody, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
    let f = match face_id(b, face) {
        Ok(f) => f,
        Err(e) => return Some(Err(e)),
    };
    let face = b.body.face(f)?;
    match face.surface() {
        XSurface::Plane(p) => {
            let sign = outward(face)?;
            let fr = p.frame();
            let y = *fr.y() * sign;
            Some(Ok(Some(HeldPlane { origin: pt(fr.origin()), x: arr(*fr.x()), y: arr(y) })))
        }
        _ => Some(Ok(None)),
    }
}

/// An scx edge's curve over the edge, start vertex to end vertex.
#[derive(Debug)]
struct ScxCurve {
    curve: XCurve,
    interval: [f64; 2],
}

impl HeldCurve for ScxCurve {
    fn interval(&self) -> [f64; 2] {
        self.interval
    }

    fn point(&self, t: f64) -> Option<[f64; 3]> {
        if !t.is_finite() {
            return None;
        }
        let p = pt(self.curve.point(t));
        p.iter().all(|v| v.is_finite()).then_some(p)
    }

    fn tangent(&self, t: f64) -> Option<[f64; 3]> {
        if !t.is_finite() {
            return None;
        }
        let jet = self.curve.jet::<1>(t, scx_nurbs::Approach::Above);
        let d = jet.d[0];
        let len = d.length();
        (len.is_finite() && len > 0.0).then(|| arr(d / len))
    }

    fn kind(&self) -> HeldCurveKind {
        match &self.curve {
            XCurve::Line(_) => HeldCurveKind::Line,
            XCurve::Circle(c) => {
                let axis = *c.frame().z() * c.sense().sign();
                HeldCurveKind::Circle {
                    center: pt(c.frame().origin()),
                    axis: arr(axis),
                    radius: c.radius().mm(),
                    span: self.interval[1] - self.interval[0],
                }
            }
            XCurve::Ellipse(_) => HeldCurveKind::Ellipse,
            XCurve::Nurbs(_) => HeldCurveKind::Spline,
            #[allow(unreachable_patterns)]
            _ => HeldCurveKind::Other,
        }
    }
}

pub(crate) fn edge_curve(b: &ScxBody, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
    let e = usize::try_from(edge).ok().and_then(|i| b.ids().edges.get(i).copied())?;
    let e = b.body.edge(e)?;
    let EdgeShape::Curve { curve, interval, .. } = &e.geometry().shape else { return None };
    let (lo, hi) = (interval.min(), interval.max());
    Some(Ok(Box::new(ScxCurve { curve: curve.clone(), interval: [lo, hi] })))
}

pub(crate) fn store(b: &ScxBody) -> Option<Result<StoredBody, BackendError>> {
    Some(store::write(b))
}

pub(crate) fn face_sense(b: &ScxBody, face: u64) -> Option<Result<bool, BackendError>> {
    let f = face_id(b, face).ok()?;
    let face = b.body.face(f)?;
    let sign = outward(face)?;
    // Out of the material along the surface's natural normal.
    Some(Ok(sign > 0.0))
}

/// The body's resolution (mm): an entity with no recorded accuracy lies within it.
pub(crate) fn tolerance(b: &ScxBody) -> f64 {
    b.body.resolution().zone().mm()
}

pub(crate) fn edge_tolerance(b: &ScxBody, edge: u64) -> Option<Result<f64, BackendError>> {
    let e = usize::try_from(edge).ok().and_then(|i| b.ids().edges.get(i).copied()).and_then(|e| b.body.edge(e))?;
    Some(Ok(e.accuracy().map_or(tolerance(b), |r| r.acc.length().mm().max(tolerance(b)))))
}

pub(crate) fn vertex_tolerance(b: &ScxBody, vertex: u64) -> Option<Result<f64, BackendError>> {
    let v = vertex_id(b, vertex).and_then(|v| b.body.vertex(v))?;
    Some(Ok(v.accuracy().map_or(tolerance(b), |r| r.acc.length().mm().max(tolerance(b)))))
}

/// The body's topology in its indices ([`ScxBody::ids`]): regions in id order (the outside
/// first, which is no void), each shell's faces with whether the natural normal points out of the
/// material ([`used_forward`]), each face's loops as edge uses (a loop that is only a pole as its
/// vertex), each edge's end vertices.
pub(crate) fn topology(b: &ScxBody) -> Result<HeldTopology, BackendError> {
    let ids = b.ids();
    let fi = |f: FaceId| ids.face_index(f).map(|i| i as u64).ok_or_else(|| invalid("a face the body does not list"));
    let ei = |e: scx_brep::EdgeId| ids.edge_index(e).map(|i| i as u64).ok_or_else(|| invalid("an edge the body does not list"));
    let vi = |v: VertexId| ids.vertex_index(v).map(|i| i as u64).ok_or_else(|| invalid("a vertex the body does not list"));
    let mut regions = Vec::new();
    for r in b.body.regions() {
        let mut shells = Vec::new();
        for sh in r.shells() {
            // A face with both sides in this shell (an open sheet's) comes twice, front first: listed once.
            let once = sh.faces().filter(|(f, side)| *side == FaceSide::Front || f.shell(FaceSide::Front).id() != sh.id());
            let faces = once.map(|(f, _)| Ok((fi(f.id())?, used_forward(f)))).collect::<Result<Vec<_>, BackendError>>()?;
            let wires = sh.wires().map(|e| ei(e.id())).collect::<Result<Vec<_>, BackendError>>()?;
            let lone = sh.lone_vertices().map(|v| vi(v.id())).collect::<Result<Vec<_>, BackendError>>()?;
            if !faces.is_empty() {
                shells.push(HeldShell::Faces { faces, wires });
            } else if !wires.is_empty() {
                shells.push(HeldShell::Wire { edges: wires });
            }
            shells.extend(lone.into_iter().map(|vertex| HeldShell::Vertex { vertex }));
        }
        regions.push(HeldRegion { shells, void: !r.is_solid() && !r.is_outside() });
    }
    let mut faces = Vec::with_capacity(ids.faces.len());
    for &f in &ids.faces {
        let face = face_of(b, f)?;
        let loops = face
            .loops()
            .map(|l| {
                // A collapsed edge (a pole's) has no index: a loop of nothing else is its vertex.
                let (poles, edges): (Vec<_>, Vec<_>) = l.uses().partition(|u| matches!(u.edge().shape(), scx_brep::EdgeShape::Collapsed));
                if let (Some(pole), true) = (poles.first(), edges.is_empty()) {
                    return Ok(HeldLoop::Vertex(vi(pole.edge().start().id())?));
                }
                edges
                    .iter()
                    .map(|u| Ok((ei(u.record().edge)?, u.sense() == scx_num::frame::Sense::Forward)))
                    .collect::<Result<Vec<_>, BackendError>>()
                    .map(HeldLoop::Edges)
            })
            .collect::<Result<Vec<_>, BackendError>>()?;
        faces.push(HeldFace { id: fi(f)?, loops });
    }
    let mut edges = Vec::with_capacity(ids.edges.len());
    for &e in &ids.edges {
        let edge = b.body.edge(e).ok_or_else(|| invalid("an edge the body does not have"))?;
        let [s, t] = edge.ends();
        edges.push(HeldEdge { id: ei(e)?, vertices: [vi(s)?, vi(t)?] });
    }
    Ok(HeldTopology { regions, faces, edges })
}

/// `moved`, the body `b` placed by `a`, marked as the sweep that folds through itself where `b` is
/// one, its bends placed too: without the mark a Boolean would take the moved one as sound.
pub(crate) fn keep_folds(b: &ScxBody, moved: &mut ScxBody, a: &scx_num::math::Affine) {
    let Some(tool) = &b.folded else { return };
    let mut tool = (**tool).clone();
    tool.body = (*moved.body).clone();
    let rigid = a.is_rigid(1e-9);
    for fold in &mut tool.faces.folds {
        fold.at = a.apply(fold.at);
        let toward = fold.toward.map(|t| a.apply_vec(t));
        // Scaled, the bend's radius and the profile's reach grow alike.
        if !rigid {
            let grown = toward.unwrap_or_else(|| a.apply_vec(XVec3::new(1.0, 0.0, 0.0))).length();
            fold.radius *= grown;
            fold.reach *= grown;
        }
        fold.toward = if rigid { toward } else { toward.and_then(|t| t.normalized()).map(|t| t.as_vec()) };
    }
    moved.folded = Some(Arc::new(tool));
}

pub(crate) fn moved(b: &ScxBody, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let m = matrix;
    if m.iter().flatten().any(|v| !v.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
        return None;
    }
    let col = |j: usize| XVec3::new(m[j][0], m[j][1], m[j][2]);
    let a = scx_num::math::Affine::from_axes(col(0), col(1), col(2), Point3::new(m[3][0], m[3][1], m[3][2]));
    if !a.is_rigid(1e-9) || col(0).cross(col(1)).dot(col(2)) < 0.0 {
        return None;
    }
    let made = (|| -> Result<ScxBody, BackendError> {
        let doc = scx_brep::Document::default();
        let mut draft = b.body.edit();
        draft.transform(&a, &doc).map_err(|e| failed("move", e))?;
        let (body, _) = draft.finish(&doc).map_err(|e| failed("move", e))?;
        let mut moved = ScxBody::hold(body);
        keep_folds(b, &mut moved, &a);
        // Numbered as before, or the move's history would not be the identity.
        if moved.ids().faces != b.ids().faces || moved.ids().edges != b.ids().edges || moved.ids().vertices != b.ids().vertices {
            return Err(unported(Gap::Queries, "the moved body's ids are not the body's"));
        }
        Ok(moved)
    })();
    Some(made.map(crate::scx::held))
}

pub(crate) fn mass(b: &ScxBody) -> Option<Result<HeldMass, BackendError>> {
    Some((|| -> Result<HeldMass, BackendError> {
        let accuracy = scx_mass::RelAccuracy::new(1e-9).map_err(|e| failed("mass", e))?;
        let spec = scx_mass::MassSpec::new(accuracy);
        let (mut budget, stop) = work();
        let mut scratch = scx_brep::op::Scratch::new();
        let m = scx_mass::mass(&b.body, &spec, &mut scratch, &mut budget, &stop).map_err(|e| failed("mass", e))?;
        let solid = m.volume.abs() > 0.0;
        let centroid = if solid { m.centroid() } else { m.area_centroid() }.ok_or_else(|| unported(Gap::Queries, "a body with no volume or area"))?;
        Ok(HeldMass { volume: m.volume, area: m.area, centroid: pt(centroid) })
    })())
}

pub(crate) fn check(b: &ScxBody, faces: Option<&[u64]>, rigor: Rigor) -> Option<Result<Validity, BackendError>> {
    check_located(b, faces, rigor).map(|r| r.map(|(v, _)| v))
}

/// [`check`], with where its first failing finding is ([`crate::scx::findings::site`], decision
/// 86): the face and edge by their index in `b`, without the body, which the caller holds.
pub(crate) fn check_located(
    b: &ScxBody,
    faces: Option<&[u64]>,
    rigor: Rigor,
) -> Option<Result<(Validity, Option<crate::failure::location::Site>), BackendError>> {
    // The per-feature check is scx's `Scope::Feature`, every test but the face pairs; inside
    // `with_full_check` (save, STEP export) it is `Scope::Full` (the owner's ruling of
    // 2026-12-09). The rigor doesn't change the check. A check of some faces only is the whole
    // body's.
    let _ = (faces, rigor);
    let scope = if crate::validation::full_check() { scx_check::Scope::Full } else { scx_check::Scope::Feature };
    let found = match with_cx(|cx| scx_check::check(&b.body, cx, scope)) {
        Ok(found) => found,
        Err(scx_check::CheckError::Cancelled) => return Some(Err(BackendError::Cancelled("scx check".into()))),
        // Out of budget: undecided, which passes with a warning.
        Err(e) => return Some(Ok((Validity::Warned(format!("scx check undecided: {e:?}")), None))),
    };
    Some(Ok(validity(b, &found)))
}

/// [`check`] of `b`, the result of a feature that started from `base`: scx's
/// `check_edit(after, before, cx, Scope::Feature)`, plain `Scope::Feature`'s questions with the
/// edge gaps asked only of the edges the feature changed (`Brep::edges_since`; every other edge
/// is taken as `base` passed it, at its own feature's check). A gap `base` already had on an
/// edge the feature left alone is not reported again. Inside `with_full_check` it is the full
/// check, as [`check`]'s.
pub(crate) fn check_edit(b: &ScxBody, base: &ScxBody) -> Result<(Validity, Option<crate::failure::location::Site>), BackendError> {
    if crate::validation::full_check() {
        return check_located(b, None, Rigor::Certified).unwrap_or(Ok((Validity::Valid, None)));
    }
    let found = match with_cx(|cx| scx_check::check_edit(&b.body, &base.body, cx, scx_check::Scope::Feature)) {
        Ok(found) => found,
        Err(scx_check::CheckError::Cancelled) => return Err(BackendError::Cancelled("scx check".into())),
        Err(e) => return Ok((Validity::Warned(format!("scx check undecided: {e:?}")), None)),
    };
    Ok(validity(b, &found))
}

/// The first word of a finding's debug form: its kind (`FacesCross`).
fn kind(debug: &str) -> &str {
    debug.split([' ', '{', '(']).next().unwrap_or(debug)
}

/// A finding as its check line: `Kind detail`, the kind first ([`kind`]). A face that folds over
/// itself (PF3003) is said in words, as its debug form names only corners of a uv box.
fn finding_line(f: &scx_check::Finding) -> String {
    match f {
        scx_check::Finding::FaceFolds { face, .. } => {
            format!("FaceFolds {{ {face:?} folds over itself: its surface turns both ways inside the face, so part of it is covered twice }}")
        }
        other => format!("{other:?}"),
    }
}

/// What SolidCraft makes of scx's findings (the swap's ruling): definite findings fail, one
/// per line as `Kind: detail`; a vertex that is not manifold alone, and anything undecided,
/// pass with a warning naming them.
///
/// With the place of the first failing finding ([`crate::scx::findings::site`]).
fn validity(b: &ScxBody, found: &scx_check::Findings) -> (Validity, Option<crate::failure::location::Site>) {
    let lines = |list: &[String]| list.iter().map(|d| format!("{}: {d}", kind(d))).collect::<Vec<_>>().join("\n");
    let definite: Vec<String> = found.list.iter().map(finding_line).collect();
    let undecided: Vec<String> = found.undecided.iter().map(|u| format!("{u:?}")).collect();
    let failing: Vec<String> = definite.iter().filter(|d| kind(d) != "VertexNotManifold").cloned().collect();
    if let Some((f, _)) = found.list.iter().zip(&definite).find(|(_, d)| kind(d) != "VertexNotManifold") {
        return (Validity::Invalid(lines(&failing)), Some(crate::scx::findings::site(b, f)));
    }
    if definite.is_empty() && undecided.is_empty() {
        return (Validity::Valid, None);
    }
    let mut warn = Vec::new();
    if !definite.is_empty() {
        warn.push(format!("passes with a vertex that is not manifold:\n{}", lines(&definite)));
    }
    if !undecided.is_empty() {
        warn.push(format!("{} undecided:\n{}", undecided.len(), lines(&undecided)));
    }
    (Validity::Warned(format!("scx check {}", warn.join("\n"))), None)
}

/// The faces of `b` (indices, in order) whose records are not proved: a face, or an edge or
/// vertex on it, carries a Sampled accuracy record (a build kept a sampled answer,
/// `scx_brep::op::sampled_warnings`), a Decided one (a decision taken on a sample under
/// `Proofs::Sample`, `scx_brep::op::decided`) or a Deferred one (built with "Certify geometry" off,
/// scx's `Proofs::Defer`, `scx_brep::op::deferred`: a skipped gap proof on an edge or vertex,
/// or a face's skipped fit proof, `Owed::OffsetFit`, PF3341).
pub(crate) fn unchecked(b: &ScxBody) -> Vec<usize> {
    let ids = b.ids();
    let mut faces = std::collections::BTreeSet::new();
    let edge_faces = |faces: &mut std::collections::BTreeSet<usize>, e: scx_brep::EdgeId| {
        if let Some(edge) = b.body.edge(e) {
            faces.extend(edge.fins().filter_map(|fin| ids.face_index(fin.face)));
        }
    };
    // A decision taken on a sample under `Proofs::Sample` (decision 35) is recorded Decided.
    let entities = scx_brep::op::sampled_warnings(&b.body)
        .into_iter()
        .map(|w| w.entity)
        .chain(scx_brep::op::deferred(&b.body).into_iter().map(|(e, _)| e))
        .chain(scx_brep::op::decided(&b.body).into_iter().map(|(e, _)| e));
    for entity in entities {
        match entity {
            Entity::Face(f) => faces.extend(ids.face_index(f)),
            Entity::Edge(e) => edge_faces(&mut faces, e),
            Entity::Vertex(v) => {
                let edges: Vec<scx_brep::EdgeId> = b.body.vertex(v).map(|x| x.edges().map(|e| e.id()).collect()).unwrap_or_default();
                for e in edges {
                    edge_faces(&mut faces, e);
                }
            }
            _ => {}
        }
    }
    faces.into_iter().collect()
}

/// The proofs `b` was made without (decision 68): each step that kept a sampled answer, or took a
/// decision on a sample, owes one. Read from every record the body holds: the body's own notes
/// (`Brep::noted`: a maker's whole-body note, a loft's `WallsFold` or `SurfaceHealth`, kept however
/// later operations rebuilt its entities), each edge's record and its uses' bounds, and each
/// vertex's record. Each owed proof once, by its name, in scx's order. Empty for a body every step
/// of which was proved. One pass over the edges and vertices, no check.
pub(crate) fn sampled_not_proved(b: &ScxBody) -> Vec<String> {
    owed_by(sampled_records(&b.body))
}

/// The bases of every record of `body` that may owe a proof: its notes ([`Brep::noted`]), each
/// edge's own record and its uses' bounds, and each vertex's record ([`sampled_not_proved`]).
fn sampled_records(body: &Brep) -> impl Iterator<Item = &scx_num::cert::Basis> {
    let edges = body.edges().flat_map(|e| e.accuracy().into_iter().chain(e.uses().filter_map(|u| u.bound())));
    let vertices = body.vertices().filter_map(|v| v.accuracy());
    body.noted().iter().chain(edges.chain(vertices).map(|r| &r.basis))
}

/// The proofs `bases` owe, Sampled and Decided alike, each once, by name, in scx's order. A
/// Deferred record owes none here: it was skipped at the caller's choice and Prove proves it.
fn owed_by<'a>(bases: impl IntoIterator<Item = &'a scx_num::cert::Basis>) -> Vec<String> {
    let owed: std::collections::BTreeSet<scx_num::cert::Owed> =
        bases.into_iter().map(|b| scx_num::cert::Debts::of(*b)).flat_map(|debts| debts.sampled().chain(debts.decided())).collect();
    owed.into_iter().map(|o| format!("{o:?}")).collect()
}

/// scx's full check of `b` at this thread's rigor, its answers told apart
/// ([`crate::FullCheckReport`]). A check that ran out of work is an undecided question; `Err` only
/// where it was cancelled.
pub(crate) fn full_check_report(b: &ScxBody) -> Result<crate::FullCheckReport, BackendError> {
    let line = |d: String| format!("{}: {d}", kind(&d));
    let mut out = crate::FullCheckReport::default();
    let found = match with_cx(|cx| scx_check::check(&b.body, cx, scx_check::Scope::Full)) {
        Ok(found) => found,
        Err(scx_check::CheckError::Cancelled) => return Err(BackendError::Cancelled("scx check".into())),
        Err(e) => {
            out.undecided.push(line(format!("{e:?}")));
            return Ok(out);
        }
    };
    for f in &found.list {
        let of = if matches!(f, scx_check::Finding::VertexNotManifold { .. }) { &mut out.not_manifold } else { &mut out.findings };
        of.push(line(finding_line(f)));
    }
    out.undecided.extend(found.undecided.iter().map(|u| line(format!("{u:?}"))));
    let owed: std::collections::BTreeSet<scx_num::cert::Owed> = found.unchecked.iter().map(|(_, owed)| *owed).collect();
    out.not_proved.extend(owed.into_iter().map(|o| format!("{o:?}")));
    Ok(out)
}

pub(crate) fn prove(b: &ScxBody, faces: Option<&[u64]>) -> Option<Result<Vec<(u64, Certainty)>, BackendError>> {
    // A face is Unchecked where its records are not proved ([`unchecked`]); every other face is
    // Proved.
    let open: std::collections::BTreeSet<u64> = unchecked(b).into_iter().map(|f| f as u64).collect();
    let all: Vec<u64> = match faces {
        Some(f) => f.to_vec(),
        None => (0..b.ids().faces.len() as u64).collect(),
    };
    Some(Ok(all.into_iter().map(|f| (f, if open.contains(&f) { Certainty::Unchecked } else { Certainty::Proved })).collect()))
}

/// The model cache's form of an scx body: scx's own record (`scx_record`) under a header that
/// names [`crate::results_key`] (the record format, the results epoch and the reader of bodies
/// saved before scx). To a cache any other key is a miss, and the design replays; a saved design's
/// own body is read whichever build wrote it ([`store::read_saved`]). scx's ids, and so SolidCraft's indices, come back as they were.
mod store {
    use super::*;

    /// What this kernel writes, and reads back only from itself: the crate, and its results' key.
    pub(super) fn version() -> String {
        format!("scx {} {}", env!("CARGO_PKG_VERSION"), crate::results_key())
    }
    const MAGIC: &[u8; 8] = b"SCXHELD3";

    pub(super) fn write(b: &ScxBody) -> Result<StoredBody, BackendError> {
        let scx = scx_record::encode(&b.body).map_err(|e| failed("store: scx_record", e))?;
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&scx);
        Ok(StoredBody { version: version(), bytes: out })
    }

    /// What this build wrote, and nothing else: a cache's body stands for this build's own result.
    pub(super) fn read(stored: &StoredBody) -> Result<ScxBody, BackendError> {
        if stored.version != version() {
            return Err(invalid(format!("a body stored by {}, not {}", stored.version, version())));
        }
        decode(stored)
    }

    /// What any build on scx wrote, in every record format scx reads, for a body kept as it was saved
    /// (behaviour decision 174). Which build wrote it is not told to scx: what it then cannot read for
    /// certain it refuses by name, and that stands.
    pub(super) fn read_saved(stored: &StoredBody) -> Result<ScxBody, BackendError> {
        if !stored.version.starts_with("scx ") {
            return Err(invalid(format!("a body stored by {}, not scx", stored.version)));
        }
        decode(stored)
    }

    fn decode(stored: &StoredBody) -> Result<ScxBody, BackendError> {
        let scx = stored.bytes.strip_prefix(MAGIC.as_slice()).ok_or_else(|| invalid("not a stored scx body"))?;
        let doc = scx_brep::Document::default();
        let body = scx_record::decode(scx, &doc, scx_record::Limits::DEFAULT).map_err(|e| failed("restore: scx_record", e))?;
        Ok(ScxBody::hold(body))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod held_topology_tests {
    use solidcraft_kernel_api::{ClassifiedPoint, HeldRegion, HeldShell, HeldTopology};
    use solidcraft_values::Vec3;

    use crate::{Body, BoolOp};

    fn cube(half: f64) -> Body {
        crate::box_solid(Vec3::new(-half, -half, -half), Vec3::new(half, half, half)).unwrap()
    }

    fn held(b: &Body) -> HeldTopology {
        b.held_body().unwrap().topology().unwrap().unwrap()
    }

    /// The faces of a region that is bounded by shells of faces alone, over all its shells.
    fn faces(region: &HeldRegion) -> Vec<(u64, bool)> {
        let of = |s: &HeldShell| match s {
            HeldShell::Faces { faces, wires } if wires.is_empty() => faces.clone(),
            other => panic!("a shell of faces: {other:?}"),
        };
        region.shells.iter().flat_map(of).collect()
    }

    /// The middle of plane face `f` of `b` and its surface's natural normal.
    fn middle(b: &Body, t: &HeldTopology, f: usize) -> ([f64; 3], [f64; 3]) {
        let scx = b.scx().unwrap();
        let face = scx.face(b.face_id(f).unwrap()).unwrap();
        let scx_surface::Surface::Plane(p) = face.surface() else { panic!("face {f} is flat") };
        let n = p.frame().z().as_vec();
        let mut corners: Vec<u32> =
            b.topology().face_edge_loops(f).unwrap().iter().flatten().flat_map(|(e, _)| b.topology().edge_vertices(*e as usize).unwrap()).collect();
        corners.sort_unstable();
        corners.dedup();
        assert_eq!((corners.len(), t.faces[f].loops.len()), (4, 1), "face {f} is a rectangle");
        let sum = corners.iter().map(|&v| b.vertex_point(v as usize).unwrap()).fold(Vec3::ZERO, |a, p| a + p);
        ([sum.x / 4.0, sum.y / 4.0, sum.z / 4.0], [n.x, n.y, n.z])
    }

    /// A 40 mm cube with a closed 20 mm void: the infinite region, the material and the void, which
    /// alone is one. Each face is named once by the region on either side of it, with the same side:
    /// forward where a step along its surface's natural normal leaves the material. The app's own
    /// count of the same body: one lump, one void, two shells.
    #[test]
    fn only_a_closed_void_is_one_and_a_face_has_one_side() {
        let solid = cube(20.0);
        let hollow = crate::boolean(&solid, &cube(10.0), BoolOp::Cut).unwrap().unwrap();
        for (b, voids, listed) in [(&solid, vec![false, false], vec![6, 6]), (&hollow, vec![false, false, true], vec![6, 12, 6])] {
            let t = held(b);
            assert!(!t.regions[0].void, "the infinite region is no void");
            let mut regions: Vec<(bool, usize)> = t.regions.iter().map(|r| (r.void, faces(r).len())).collect();
            regions[1..].sort_unstable();
            assert_eq!(regions, voids.iter().copied().zip(listed).collect::<Vec<_>>());
            assert_eq!(b.material_region_count(), 1);
            assert_eq!(b.topology().void_faces().len(), voids.iter().filter(|v| **v).count());
            assert_eq!(b.topology().face_shell_count(), voids.len() - 1);
            for f in 0..b.face_count() {
                let (at, n) = middle(b, &t, f);
                let step = [0, 1, 2].map(|k| at[k] + 0.5 * n[k]);
                let out = match b.held_body().unwrap().classify(step).unwrap().unwrap() {
                    ClassifiedPoint::Outside => true,
                    ClassifiedPoint::Inside => false,
                    on => panic!("face {f}: {on:?}"),
                };
                let used: Vec<bool> = t.regions.iter().flat_map(faces).filter(|(i, _)| *i == f as u64).map(|(_, forward)| forward).collect();
                assert_eq!(used, [out, out], "face {f} from either side");
            }
        }
        let t = held(&hollow);
        assert!(t.regions.iter().flat_map(faces).any(|(_, forward)| !forward), "one of its faces has its natural normal into the material");
    }

    /// Sheets have material nowhere. An open one is named by the infinite region alone, each face
    /// once; a closed one by the regions on both sides, the inner one a void. Its own side is its
    /// natural normal's.
    #[test]
    fn a_sheets_faces_are_named_once_a_side_along_their_own_normal() {
        let solid = cube(10.0);
        let at = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| [a * 10.0, a * -10.0]).concat();
        let sides: Vec<Body> = at.iter().map(|p| crate::copy_faces(&solid, &[*p]).unwrap()).collect();
        let stitched = |n: usize| crate::stitch_as_surface(&sides[..n].iter().collect::<Vec<_>>(), 0.0, false, false).unwrap();
        for (n, voids) in [(1, vec![false]), (5, vec![false]), (6, vec![false, true])] {
            let b = stitched(n);
            assert!(b.is_surface() && b.material_region_count() == 0);
            let t = held(&b);
            assert_eq!(t.regions.iter().map(|r| r.void).collect::<Vec<_>>(), voids, "{n} faces");
            for r in &t.regions {
                let mut listed = faces(r);
                listed.sort_unstable();
                assert_eq!(listed, (0..n as u64).map(|f| (f, true)).collect::<Vec<_>>(), "{n} faces");
            }
        }
    }
}

#[cfg(test)]
mod sampled_not_proved_tests {
    use super::*;
    use scx_num::cert::{Basis, Owed, Recorded};
    use scx_num::units::Accuracy;

    /// Every proof a body's records owe is listed (decision 68), not only the least per edge: a
    /// 10 mm box whose first edge's own record owes `SurfaceHealth` and one of its uses' bounds
    /// owes `WallsFold` (two Sampled proofs on one edge), whose other use of that edge was decided
    /// by `MatchSeam`'s sampled arm and one vertex by `TracedSpan`'s, lists all four; a Deferred
    /// record owes nothing here. scx's own summary of the edge (`scx_brep::op::Marks`) holds the
    /// same three, and a record that owes several at once (`Basis::Several`) lists each.
    /// The box as made owes nothing (the clean control).
    #[test]
    fn every_proof_a_body_s_records_owe_is_listed_not_only_the_least_per_edge() {
        let made = crate::box_solid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::new(10., 10., 10.)).unwrap();
        let held = made.scx_held().unwrap();
        assert_eq!(sampled_not_proved(held), Vec::<String>::new(), "a box as made owes no proof");
        let brep = &held.body;
        let acc = Accuracy::new(Length::from_mm(1e-6)).unwrap();
        let rec = |basis| Some(Arc::new(Recorded { acc, basis }));
        let edge = brep.edges().next().unwrap().id();
        let vertex = brep.vertices().last().unwrap().id();
        let faces: Vec<FaceId> = brep.faces().filter(|f| f.loops().any(|l| l.uses().any(|u| u.edge().id() == edge))).map(|f| f.id()).collect();
        assert_eq!(faces.len(), 2, "the edge is used by two faces");
        let mut draft = brep.edit();
        draft.edge_mut(edge).unwrap().accuracy = rec(Basis::Sampled { owed: Owed::SurfaceHealth });
        for (face, basis) in faces.iter().zip([Basis::Sampled { owed: Owed::WallsFold }, Basis::Decided { owed: Owed::MatchSeam }]) {
            draft.edit_face(*face, |fr| {
                for u in fr.loops.iter_mut().flat_map(|l| l.uses.iter_mut()).filter(|u| u.edge == edge) {
                    u.bound = rec(basis);
                }
            });
        }
        draft.vertex_mut(vertex).unwrap().accuracy = rec(Basis::Decided { owed: Owed::TracedSpan });
        let other = brep.edges().nth(1).unwrap().id();
        draft.edge_mut(other).unwrap().accuracy = rec(Basis::Deferred { owed: Owed::ChannelFill });
        let (marked, _) = draft.finish(&scx_brep::Document::default()).unwrap();
        let marks = scx_brep::op::Marks::of_edge(marked.edges().find(|e| e.id() == edge).unwrap());
        let both: std::collections::BTreeSet<_> = [Owed::SurfaceHealth, Owed::WallsFold].into();
        assert_eq!((marks.0.sampled().collect(), marks.0.decided().collect::<Vec<_>>()), (both, vec![Owed::MatchSeam]));
        assert_eq!(owed_by(marks.0.basis().iter()).len(), 3, "one record of three debts");
        let owed = [Owed::SurfaceHealth, Owed::WallsFold, Owed::MatchSeam, Owed::TracedSpan];
        let want: Vec<String> = owed.into_iter().collect::<std::collections::BTreeSet<_>>().iter().map(|o| format!("{o:?}")).collect();
        assert_eq!(sampled_not_proved(&ScxBody::hold(marked)), want);
    }
}
