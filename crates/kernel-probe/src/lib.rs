//! A kernel of its own behind the kernel interface: axis-aligned boxes held as plain corners,
//! with face, edge and vertex ids in an order of its own. It is built against
//! `solidcraft-kernel-api` alone (`cargo xtask layers` holds it to that), so it is the proof
//! that an adapter outside this tree can hold bodies through [`HeldBody`]: anything an adapter
//! must name that the interface does not export fails to build here.
//!
//! It never gives a record: [`HeldBody::export`] refuses and counts the ask ([`ProbeBox::exports`]).
//! A test that holds a probe body and finds the count above zero has found a query the router
//! still answers from the record instead of asking the kernel holding the body
//! (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! What it does not answer yet, and why: the display and picking queries
//! ([`HeldBody::tessellate`], [`HeldBody::ray`], [`HeldBody::classify`]) and
//! [`HeldBody::counts`] number faces and edges as in the record the body exports, which a kernel
//! outside the tree cannot know without the router's canonical walk. They wait for those
//! queries to answer in the kernel's own ids.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

use solidcraft_kernel_api::record::brep::history::{Change, EdgeOrigin, FaceOrigin, FaceProv, Side};
use solidcraft_kernel_api::record::brep::{Curve, Surface};
use solidcraft_kernel_api::record::{Plane, Region2, Seg2, Vec3};
use solidcraft_kernel_api::{
    BackendError, BackendId, BoolOp, ClassifiedPoint, EdgeExact, Exported, ExtrudeSides, FaceExact, FaceHit, HeldBody, HeldCurve, HeldCurveKind,
    HeldEdge, HeldFace, HeldHistory, HeldKernel, HeldLoop, HeldMass, HeldMesh, HeldPlane, HeldRegion, HeldShell, HeldSplitTool, HeldSurface,
    HeldTopology, KernelForm, Note, Place, PlaceOn, Primitive, StoredBody, UnitNormal, Validity,
};

/// The probe kernel's name.
pub const NAME: &str = "probe";

/// The version it tags what it stores with ([`HeldBody::store`]).
const VERSION: &str = "probe 1";

/// The tolerance of every probe body, its edges and its vertices (mm).
const TOLERANCE: f64 = 1e-7;

/// An axis-aligned box the probe kernel holds: its corners, nothing else.
#[derive(Debug)]
pub struct ProbeBox {
    min: [f64; 3],
    max: [f64; 3],
    exports: AtomicUsize,
    /// The history of the operation that made it, when one did ([`HeldBody::history`]).
    history: Option<HeldHistory>,
    /// What its kernel says about it ([`HeldBody::notes`]).
    notes: Vec<Note>,
}

impl ProbeBox {
    /// This box, with `notes` for the user to read.
    #[must_use]
    pub fn noting(self, notes: Vec<Note>) -> ProbeBox {
        ProbeBox { notes, ..self }
    }

    /// The box from `min` to `max`. `None` unless every coordinate is finite and `min` is below
    /// `max` on each axis.
    pub fn new(min: [f64; 3], max: [f64; 3]) -> Option<ProbeBox> {
        let ok = (0..3).all(|k| min[k].is_finite() && max[k].is_finite() && min[k] < max[k]);
        ok.then(|| ProbeBox { min, max, exports: AtomicUsize::new(0), history: None, notes: Vec::new() })
    }

    /// How many times the router asked this body for its record ([`HeldBody::export`]).
    pub fn exports(&self) -> usize {
        self.exports.load(Ordering::Relaxed)
    }

    /// Corner `v` (bit 0: x at max, bit 1: y, bit 2: z).
    fn corner(&self, v: usize) -> [f64; 3] {
        let pick = |k: usize| if v >> k & 1 == 1 { self.max[k] } else { self.min[k] };
        [pick(0), pick(1), pick(2)]
    }
}

/// The box's twelve edges, each from a corner to the corner one step up an axis.
fn edges() -> Vec<[usize; 2]> {
    let mut out = Vec::with_capacity(12);
    for v in 0..8 {
        for k in 0..3 {
            if v >> k & 1 == 0 {
                out.push([v, v | 1 << k]);
            }
        }
    }
    out
}

/// Face `f`'s axis (`f / 2`) and side (`f % 2`: 1 at the max end, its normal along the axis).
fn axis_side(f: usize) -> (usize, usize) {
    (f / 2, f % 2)
}

/// Face `f`'s corners counter-clockwise seen from outside the box.
fn face_corners(f: usize) -> [usize; 4] {
    let (a, s) = axis_side(f);
    let (b, c) = ((a + 1) % 3, (a + 2) % 3);
    let at = |pb: usize, pc: usize| s << a | pb << b | pc << c;
    // (b, c) turn about +a: counter-clockwise from outside the max side, clockwise from the min.
    let up = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
    if s == 1 { up } else { [up[0], up[3], up[2], up[1]] }
}

/// The probe's own ids, in an order of its own, so the router's walk has work to do.
fn vertex_id(v: usize) -> u64 {
    900 + ((v * 5) % 8) as u64 * 3
}
fn edge_id(e: usize) -> u64 {
    4_000_000 + ((e * 7) % 12) as u64 * 13
}
fn face_id(f: usize) -> u64 {
    70_000 + ((f * 5) % 6) as u64 * 11
}

/// The index whose id `id` is, of `n`.
fn index_of(id: u64, n: usize, of: fn(usize) -> u64) -> Option<usize> {
    (0..n).find(|&i| of(i) == id)
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len > 0.0 && len.is_finite()).then(|| [v[0] / len, v[1] / len, v[2] / len])
}

fn axis(k: usize, sign: f64) -> [f64; 3] {
    let mut v = [0.0; 3];
    if let Some(slot) = v.get_mut(k) {
        *slot = sign;
    }
    v
}

impl ProbeBox {
    /// Face `f`'s plane: its first corner, and two unit directions in it whose cross product
    /// points out of the box.
    fn plane(&self, f: usize) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let (a, s) = axis_side(f);
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let origin = self.corner(face_corners(f)[0]);
        if s == 1 { (origin, axis(b, 1.0), axis(c, 1.0)) } else { (origin, axis(c, 1.0), axis(b, 1.0)) }
    }

    /// The point of face `f` (a rectangle) nearest `p`: `p` held to the face's plane and within
    /// its sides.
    fn face_nearest(&self, f: usize, p: [f64; 3]) -> [f64; 3] {
        let (a, s) = axis_side(f);
        let mut q = self.clamped(p);
        if let Some(slot) = q.get_mut(a) {
            *slot = if s == 1 { self.max[a] } else { self.min[a] };
        }
        q
    }

    /// The point of edge `e` (a segment along one axis) nearest `p`: `p` held to the segment.
    fn edge_nearest(&self, e: usize, p: [f64; 3]) -> Option<[f64; 3]> {
        let [from, to] = *edges().get(e)?;
        let (start, end) = (self.corner(from), self.corner(to));
        Some(std::array::from_fn(|k| if start[k] == end[k] { start[k] } else { p[k].clamp(start[k], end[k]) }))
    }

    /// `p` held within the box.
    fn clamped(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| p[k].clamp(self.min[k], self.max[k]))
    }
}

/// A straight edge of a probe box, on its own parameter from 0 at its start to 1 at its end.
#[derive(Debug)]
struct ProbeLine {
    start: [f64; 3],
    end: [f64; 3],
}

impl HeldCurve for ProbeLine {
    fn interval(&self) -> [f64; 2] {
        [0.0, 1.0]
    }

    fn point(&self, t: f64) -> Option<[f64; 3]> {
        t.is_finite().then(|| {
            let d = sub(self.end, self.start);
            [self.start[0] + d[0] * t, self.start[1] + d[1] * t, self.start[2] + d[2] * t]
        })
    }

    fn tangent(&self, t: f64) -> Option<[f64; 3]> {
        if !t.is_finite() {
            return None;
        }
        unit(sub(self.end, self.start))
    }

    fn kind(&self) -> HeldCurveKind {
        HeldCurveKind::Line
    }

    fn exact(&self) -> Option<EdgeExact> {
        Some(EdgeExact { curve: Curve::Line { start: self.start, end: self.end }, form: None, interval: [0.0, 1.0] })
    }
}

impl HeldBody for ProbeBox {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn export(&self) -> Result<Exported, BackendError> {
        self.exports.fetch_add(1, Ordering::Relaxed);
        Err(BackendError::Unsupported("the probe kernel gives no record: the router asked a probe body for one".into()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        Some([self.min, self.max])
    }

    fn tolerance(&self) -> Option<f64> {
        Some(TOLERANCE)
    }

    fn is_sheet(&self) -> Option<bool> {
        Some(false)
    }

    fn notes(&self) -> Vec<Note> {
        self.notes.clone()
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        let all = edges();
        let edge_of = |p: usize, q: usize| all.iter().position(|e| *e == [p, q] || *e == [q, p]);
        let mut faces = Vec::with_capacity(6);
        // Listed last face first: any order will do.
        for f in (0..6).rev() {
            let c = face_corners(f);
            let mut uses = Vec::with_capacity(4);
            for k in 0..4 {
                let (p, q) = (c[k], c[(k + 1) % 4]);
                let e = edge_of(p, q)?;
                uses.push((edge_id(e), all.get(e)?[0] == p));
            }
            faces.push(HeldFace { id: face_id(f), loops: vec![HeldLoop::Edges(uses)] });
        }
        let held_edges =
            all.iter().enumerate().rev().map(|(e, &[p, q])| HeldEdge { id: edge_id(e), vertices: [vertex_id(p), vertex_id(q)] }).collect();
        // Each plane's normal points out of the box: every face is used forward.
        let shell = HeldShell::Faces { faces: [3, 0, 5, 1, 4, 2].iter().map(|&f| (face_id(f), true)).collect(), wires: Vec::new() };
        let regions = vec![HeldRegion { shells: vec![shell.clone()], void: false }, HeldRegion { shells: vec![shell], void: false }];
        Some(Ok(HeldTopology { regions, faces, edges: held_edges }))
    }

    fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        let (a, s) = axis_side(f);
        let (origin, _, _) = self.plane(f);
        Some(Ok(HeldSurface::Plane { point: origin, normal: axis(a, if s == 1 { 1.0 } else { -1.0 }) }))
    }

    fn face_surface_points(&self, face: u64, points: &[[f64; 3]]) -> Option<Result<Vec<Option<[f64; 3]>>, BackendError>> {
        // A face's plane over its parameter box is the face itself: a rectangle.
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        Some(Ok(points.iter().map(|&p| p.iter().all(|v| v.is_finite()).then(|| self.face_nearest(f, p))).collect()))
    }

    fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        Some(index_of(vertex, 8, vertex_id).map(|v| self.corner(v)).ok_or_else(|| BackendError::Invalid(format!("no vertex {vertex}"))))
    }

    fn face_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        let (origin, x, y) = self.plane(f);
        Some(Ok(Some(HeldPlane { origin, x, y })))
    }

    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        let all = edges();
        let Some([p, q]) = index_of(edge, 12, edge_id).and_then(|e| all.get(e).copied()) else {
            return Some(Err(BackendError::Invalid(format!("no edge {edge}"))));
        };
        Some(Ok(Box::new(ProbeLine { start: self.corner(p), end: self.corner(q) })))
    }

    fn store(&self) -> Option<Result<StoredBody, BackendError>> {
        let bytes = self.min.iter().chain(&self.max).flat_map(|x| x.to_le_bytes()).collect();
        Some(Ok(StoredBody { version: VERSION.to_owned(), bytes }))
    }

    fn write_form(&self) -> Option<Result<KernelForm, BackendError>> {
        let text = self.min.iter().chain(&self.max).map(f64::to_string).collect::<Vec<_>>().join(" ");
        Some(Ok(KernelForm { kernel: NAME.to_owned(), version: VERSION.to_owned(), text }))
    }

    fn face_exact(&self, face: u64) -> Option<Result<FaceExact, BackendError>> {
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        let (origin, u_axis, v_axis) = self.plane(f);
        Some(Ok(FaceExact { surface: Surface::Plane { origin, u_axis, v_axis }, form: None }))
    }

    fn face_domain(&self, face: u64) -> Option<Result<[[f64; 2]; 2], BackendError>> {
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        // The plane's origin is one corner of the face, its axes run along the sides from there.
        let (origin, u, v) = self.plane(f);
        let across = sub(self.corner(face_corners(f)[2]), origin);
        let along = |axis: [f64; 3]| across.iter().zip(axis).map(|(d, a)| d * a).sum::<f64>();
        Some(Ok([[0.0, along(u)], [0.0, along(v)]]))
    }

    fn face_sense(&self, face: u64) -> Option<Result<bool, BackendError>> {
        // Each face's plane is held with its normal out of the box.
        Some(index_of(face, 6, face_id).map(|_| true).ok_or_else(|| BackendError::Invalid(format!("no face {face}"))))
    }

    fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
        Some(index_of(edge, 12, edge_id).map(|_| TOLERANCE).ok_or_else(|| BackendError::Invalid(format!("no edge {edge}"))))
    }

    fn vertex_tolerance(&self, vertex: u64) -> Option<Result<f64, BackendError>> {
        Some(index_of(vertex, 8, vertex_id).map(|_| TOLERANCE).ok_or_else(|| BackendError::Invalid(format!("no vertex {vertex}"))))
    }

    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        // A move along the axes keeps a box a box with its ids; the probe moves nothing else.
        let turned = (0..3).any(|c| (0..3).any(|r| (matrix[c][r] - if c == r { 1.0 } else { 0.0 }).abs() > 1e-12));
        if turned {
            return None;
        }
        let by = [matrix[3][0], matrix[3][1], matrix[3][2]];
        let shift = |p: [f64; 3]| [p[0] + by[0], p[1] + by[1], p[2] + by[2]];
        let moved = ProbeBox::new(shift(self.min), shift(self.max))?;
        Some(Ok(std::sync::Arc::new(moved)))
    }

    fn check(&self, _faces: Option<&[u64]>, _rigor: solidcraft_kernel_api::Rigor) -> Option<Result<Validity, BackendError>> {
        Some(Ok(Validity::Valid))
    }

    fn mass(&self) -> Option<Result<HeldMass, BackendError>> {
        let [dx, dy, dz] = [0, 1, 2].map(|k| self.max[k] - self.min[k]);
        let centroid = [0, 1, 2].map(|k| (self.min[k] + self.max[k]) / 2.0);
        Some(Ok(HeldMass { volume: dx * dy * dz, area: 2.0 * (dx * dy + dy * dz + dz * dx), centroid }))
    }

    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        self.history.clone().map(Ok)
    }

    fn tessellate(&self, _chord: f64, _angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        // Two triangles a face, faces and edges named by the probe's own ids, its edges listed
        // in its own order (last first).
        let mut m = HeldMesh::default();
        for f in 0..6 {
            let (k, s) = axis_side(f);
            let c = face_corners(f).map(|v| self.corner(v));
            let base = u32::try_from(m.positions.len()).ok()?;
            m.positions.extend(c);
            m.normals.extend([axis(k, if s == 1 { 1.0 } else { -1.0 }); 4]);
            m.triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
            m.tri_face.extend([face_id(f); 2]);
        }
        for (e, &[p, q]) in edges().iter().enumerate().rev() {
            m.edges.push(vec![self.corner(p), self.corner(q)]);
            m.edge_faces.push(edge_faces(e).into_iter().map(face_id).collect());
            m.edge_ids.push(edge_id(e));
        }
        Some(Ok(m))
    }

    fn ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        // Each face's plane met ahead of the origin, where the point lies on the face.
        let mut hits = Vec::new();
        for f in 0..6 {
            let (k, s) = axis_side(f);
            let at = if s == 1 { self.max[k] } else { self.min[k] };
            let d = direction[k];
            if d == 0.0 || !d.is_finite() {
                continue;
            }
            let t = (at - origin[k]) / d;
            if !(t >= 0.0 && t.is_finite()) {
                continue;
            }
            let p = [0, 1, 2].map(|i| origin[i] + direction[i] * t);
            let on = (0..3).filter(|&i| i != k).all(|i| p[i] >= self.min[i] - TOLERANCE && p[i] <= self.max[i] + TOLERANCE);
            let len = (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt();
            if on {
                hits.push(FaceHit { face: face_id(f) as usize, point: p, distance: t * len, enters: None });
            }
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        Some(Ok(hits))
    }

    fn point_on_face(&self, face: u64, point: [f64; 3], tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        let Some(f) = index_of(face, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {face}")))) };
        if !(point.iter().all(|v| v.is_finite()) && tolerance.is_finite() && tolerance >= 0.0) {
            return Some(Err(BackendError::Invalid("a point or tolerance that is not finite".into())));
        }
        // On the face itself: its foot on the plane within the face's sides (as solidcore's trim
        // test decides), then within `tolerance` of the plane.
        let (a, _) = axis_side(f);
        let within = (0..3).filter(|&k| k != a).all(|k| point[k] >= self.min[k] - TOLERANCE && point[k] <= self.max[k] + TOLERANCE);
        if !within {
            return Some(Ok(None));
        }
        let near = self.face_nearest(f, point);
        Some(Ok((distance(near, point) <= tolerance).then_some(near)))
    }

    fn closest_to_point(&self, point: [f64; 3], faces: &[u64], edges: &[u64]) -> Option<Result<Option<([f64; 3], f64)>, BackendError>> {
        if !point.iter().all(|v| v.is_finite()) {
            return Some(Err(BackendError::Invalid("a point that is not finite".into())));
        }
        let mut nearest: Vec<[f64; 3]> = Vec::with_capacity(faces.len() + edges.len());
        for &id in faces {
            let Some(f) = index_of(id, 6, face_id) else { return Some(Err(BackendError::Invalid(format!("no face {id}")))) };
            nearest.push(self.face_nearest(f, point));
        }
        for &id in edges {
            let Some(q) = index_of(id, 12, edge_id).and_then(|e| self.edge_nearest(e, point)) else {
                return Some(Err(BackendError::Invalid(format!("no edge {id}"))));
            };
            nearest.push(q);
        }
        let closest = nearest.into_iter().map(|q| (q, distance(q, point))).min_by(|a, b| a.1.total_cmp(&b.1));
        Some(Ok(closest))
    }

    fn classify(&self, point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        if (0..3).any(|k| !point[k].is_finite()) {
            return Some(Err(BackendError::Invalid("a point that is not finite".into())));
        }
        let near = |a: f64, b: f64| (a - b).abs() <= TOLERANCE;
        let inside = (0..3).all(|k| point[k] >= self.min[k] - TOLERANCE && point[k] <= self.max[k] + TOLERANCE);
        if !inside {
            return Some(Ok(ClassifiedPoint::Outside));
        }
        let on = (0..6).find(|&f| {
            let (k, s) = axis_side(f);
            near(point[k], if s == 1 { self.max[k] } else { self.min[k] })
        });
        Some(Ok(match on {
            Some(f) => {
                let (k, side) = axis_side(f);
                let normal = UnitNormal { value: axis(k, if side == 1 { 1.0 } else { -1.0 }), bound: 0.0 };
                ClassifiedPoint::On { face: face_id(f) as usize, normal }
            }
            None => ClassifiedPoint::Inside,
        }))
    }
}

/// The two faces edge `e` bounds.
fn edge_faces(e: usize) -> Vec<usize> {
    let Some(&[p, q]) = edges().get(e) else { return Vec::new() };
    (0..6).filter(|&f| face_corners(f).contains(&p) && face_corners(f).contains(&q)).collect()
}

/// `a` and `b`'s common box, with its history over `[a, b]`: each face from the operand (or
/// both) whose face bounds the result there; each edge an edge of the operand both its faces
/// come from, else where faces of the two operands meet. `None` when they share no volume.
fn intersect(a: &ProbeBox, b: &ProbeBox) -> Option<ProbeBox> {
    let min = [0, 1, 2].map(|k| a.min[k].max(b.min[k]));
    let max = [0, 1, 2].map(|k| a.max[k].min(b.max[k]));
    let mut out = ProbeBox::new(min, max)?;
    let bound = |x: &ProbeBox, f: usize| {
        let (k, s) = axis_side(f);
        if s == 1 { x.max[k] } else { x.min[k] }
    };
    // The operands each face of the result comes from.
    let from: Vec<Vec<usize>> =
        (0..6).map(|f| [a, b].iter().enumerate().filter(|(_, x)| bound(x, f) == bound(&out, f)).map(|(i, _)| i).collect()).collect();
    let origins =
        |f: usize| from.get(f).into_iter().flatten().map(|&operand| FaceOrigin::Face { operand, face: face_id(f) as usize }).collect::<Vec<_>>();
    let faces = (0..6)
        .map(|f| {
            let change = if from.get(f).is_some_and(|o| o.len() > 1) { Change::Merged } else { Change::Modified };
            (face_id(f), FaceProv { origins: origins(f), change })
        })
        .collect();
    let edges = (0..12)
        .map(|e| {
            let [f, g] = edge_faces(e)[..] else { return (edge_id(e), Vec::new()) };
            let (of, og) = (from.get(f).cloned().unwrap_or_default(), from.get(g).cloned().unwrap_or_default());
            let common: Vec<EdgeOrigin> =
                of.iter().filter(|o| og.contains(o)).map(|&operand| EdgeOrigin::Edge { operand, edge: edge_id(e) as usize }).collect();
            if !common.is_empty() {
                return (edge_id(e), common);
            }
            let meet = Side::new(origins(f)).zip(Side::new(origins(g))).map(|(x, y)| EdgeOrigin::meet(x, y));
            (edge_id(e), meet.into_iter().collect())
        })
        .collect();
    out.history = Some(HeldHistory { operands: 2, faces, edges });
    Some(out)
}

/// `body` cut by the plane square to axis `k` at `at`, strictly inside it: the piece below and
/// the piece above, each with its history over `[body]`. A face on the cut is new; the face
/// opposite it is the body's, kept; the four around are pieces of the body's (Split). An edge
/// on the cut is new; every other edge is the body's, or a piece of it.
fn cut(body: &ProbeBox, k: usize, at: f64) -> Option<[ProbeBox; 2]> {
    if !(body.min[k] < at && at < body.max[k]) {
        return None;
    }
    let piece = |below: bool| {
        let (mut min, mut max) = (body.min, body.max);
        if below {
            *max.get_mut(k)? = at;
        } else {
            *min.get_mut(k)? = at;
        }
        let mut out = ProbeBox::new(min, max)?;
        // The face on the cut: the max side of the piece below, the min side of the one above.
        let on_cut = 2 * k + usize::from(below);
        let faces = (0..6)
            .map(|f| {
                let prov = match axis_side(f) {
                    _ if f == on_cut => FaceProv { origins: Vec::new(), change: Change::Generated },
                    (a, _) if a == k => FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: face_id(f) as usize }], change: Change::Kept },
                    _ => FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: face_id(f) as usize }], change: Change::Split },
                };
                (face_id(f), prov)
            })
            .collect();
        let edges = (0..12)
            .map(|e| {
                let new = edge_faces(e).contains(&on_cut);
                let origins = if new { Vec::new() } else { vec![EdgeOrigin::Edge { operand: 0, edge: edge_id(e) as usize }] };
                (edge_id(e), origins)
            })
            .collect();
        out.history = Some(HeldHistory { operands: 1, faces, edges });
        Some(out)
    };
    Some([piece(true)?, piece(false)?])
}

/// The probe kernel itself, as the composition root hands it to the router
/// ([`HeldKernel`]): it makes boxes, and takes no other operation.
#[derive(Debug, Default)]
pub struct ProbeKernel;

/// The probe kernel with something to say: every box it makes has this note, at one corner.
#[derive(Debug)]
pub struct NotingKernel(pub &'static str);

impl HeldKernel for NotingKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        let Primitive::Box { a, b } = p else { return None };
        let at = vec![Place { on: PlaceOn::Made, point: Some(*b), edge: None, face: None }];
        let made = ProbeBox::new([a.x, a.y, a.z], [b.x, b.y, b.z])?.noting(vec![Note { text: self.0.into(), at }]);
        Some(Ok(std::sync::Arc::new(made)))
    }
}

/// The probe kernel with a fault, for a test of what notices it: every box it makes is this much (mm)
/// longer along Z than asked for.
#[derive(Debug)]
pub struct TallKernel(pub f64);

impl HeldKernel for TallKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        let Primitive::Box { a, b } = p else { return None };
        let made = ProbeBox::new([a.x, a.y, a.z], [b.x, b.y, b.z + self.0])?;
        Some(Ok(std::sync::Arc::new(made)))
    }
}

/// A kernel that makes nothing, and says so of a box or cylinder only once the sender it came with is
/// dropped: a build on it lasts as long as a test needs.
#[derive(Debug)]
pub struct WaitingKernel(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl WaitingKernel {
    #[must_use]
    pub fn new() -> (std::sync::mpsc::Sender<()>, std::sync::Arc<WaitingKernel>) {
        let (go, wait) = std::sync::mpsc::channel();
        (go, std::sync::Arc::new(WaitingKernel(std::sync::Mutex::new(wait))))
    }
}

impl HeldKernel for WaitingKernel {
    fn backend(&self) -> BackendId {
        BackendId("waiting")
    }

    fn primitive(&self, _p: &Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        if let Ok(wait) = self.0.lock() {
            let _ = wait.recv();
        }
        None
    }
}

impl HeldKernel for ProbeKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn version(&self) -> Option<String> {
        Some(VERSION.to_owned())
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        let Primitive::Box { a, b } = p else { return None };
        let (min, max) = ([a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)], [a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)]);
        Some(
            ProbeBox::new(min, max)
                .map(|b| std::sync::Arc::new(b) as std::sync::Arc<dyn HeldBody>)
                .ok_or_else(|| BackendError::Invalid("a box needs finite corners apart on every axis".into())),
        )
    }

    fn extrude(
        &self,
        plane: &Plane,
        regions: &[Region2],
        start: f64,
        end: f64,
        _sides: ExtrudeSides<'_>,
    ) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        // Rectangles on a plane square to the axes extrude to boxes; the probe takes nothing else.
        regions
            .iter()
            .map(|r| extruded_rectangle(plane, r, start, end).map(|b| std::sync::Arc::new(b) as std::sync::Arc<dyn HeldBody>))
            .collect::<Option<Vec<_>>>()
            .map(Ok)
    }

    fn restore(&self, stored: &StoredBody) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        if stored.version != VERSION {
            return Some(Err(BackendError::Invalid(format!("a body of {}, not {VERSION}", stored.version))));
        }
        let values: Vec<f64> = stored.bytes.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect();
        let body = match values[..] {
            [a, b, c, d, e, f] if stored.bytes.len() == 48 => ProbeBox::new([a, b, c], [d, e, f]),
            _ => None,
        };
        Some(body.map(|b| std::sync::Arc::new(b) as std::sync::Arc<dyn HeldBody>).ok_or_else(|| BackendError::Invalid("not a probe box".into())))
    }

    fn read_form(&self, form: &KernelForm) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>> {
        let values: Option<Vec<f64>> = form.text.split(' ').map(|x| x.parse().ok()).collect();
        let body = match values.as_deref() {
            Some(&[a, b, c, d, e, f]) => ProbeBox::new([a, b, c], [d, e, f]),
            _ => None,
        };
        Some(body.map(|b| std::sync::Arc::new(b) as std::sync::Arc<dyn HeldBody>).ok_or_else(|| BackendError::Invalid("not a probe box".into())))
    }

    fn split_body(&self, body: &dyn HeldBody, tool: &HeldSplitTool<'_>) -> Option<Result<Vec<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        // A box cut through by a plane square to an axis falls into two boxes; the probe takes
        // no other split.
        let (Some(body), HeldSplitTool::Plane(plane)) = (body.as_any().downcast_ref::<ProbeBox>(), tool) else { return None };
        let normal = [
            plane.x.y * plane.y.z - plane.x.z * plane.y.y,
            plane.x.z * plane.y.x - plane.x.x * plane.y.z,
            plane.x.x * plane.y.y - plane.x.y * plane.y.x,
        ];
        let k = (0..3).find(|&k| normal[k].abs() == 1.0 && (0..3).all(|j| j == k || normal[j] == 0.0))?;
        let origin = [plane.origin.x, plane.origin.y, plane.origin.z];
        let [below, above] = cut(body, k, origin[k])?;
        // The plane's back first: below it when its normal points up the axis.
        let parts = if normal[k] > 0.0 { [below, above] } else { [above, below] };
        Some(Ok(parts.into_iter().map(|b| std::sync::Arc::new(b) as std::sync::Arc<dyn HeldBody>).collect()))
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<std::sync::Arc<dyn HeldBody>>, BackendError>> {
        // Two boxes meet in a box; the probe takes no other boolean.
        let (BoolOp::Intersect, Some(a), Some(b)) = (op, a.as_any().downcast_ref::<ProbeBox>(), b.as_any().downcast_ref::<ProbeBox>()) else {
            return None;
        };
        Some(Ok(intersect(a, b).map(|c| std::sync::Arc::new(c) as std::sync::Arc<dyn HeldBody>)))
    }
}

/// The box `region` on `plane` makes extruded from `start` to `end` along the plane's normal,
/// when the plane's axes are the world's and the region is a rectangle along them with no
/// holes; `None` for anything else.
fn extruded_rectangle(plane: &Plane, region: &Region2, start: f64, end: f64) -> Option<ProbeBox> {
    let along_an_axis =
        |v: Vec3| [v.x, v.y, v.z].iter().filter(|c| c.abs() == 1.0).count() == 1 && [v.x, v.y, v.z].iter().filter(|c| **c == 0.0).count() == 2;
    if !region.holes.is_empty() || region.outer.segs.len() != 4 || !along_an_axis(plane.x) || !along_an_axis(plane.y) {
        return None;
    }
    let normal = Vec3 {
        x: plane.x.y * plane.y.z - plane.x.z * plane.y.y,
        y: plane.x.z * plane.y.x - plane.x.x * plane.y.z,
        z: plane.x.x * plane.y.y - plane.x.y * plane.y.x,
    };
    let mut corners = Vec::new();
    for seg in &region.outer.segs {
        let Seg2::Line { a, b } = *seg else { return None };
        // Each side runs along one of the plane's axes.
        if (a.x != b.x) == (a.y != b.y) {
            return None;
        }
        for q in [a, b] {
            for h in [start, end] {
                let at = |o: f64, x: f64, y: f64, n: f64| o + q.x * x + q.y * y + h * n;
                corners.push([
                    at(plane.origin.x, plane.x.x, plane.y.x, normal.x),
                    at(plane.origin.y, plane.x.y, plane.y.y, normal.y),
                    at(plane.origin.z, plane.x.z, plane.y.z, normal.z),
                ]);
            }
        }
    }
    let lo = |i: usize| corners.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min);
    let hi = |i: usize| corners.iter().map(|c| c[i]).fold(f64::NEG_INFINITY, f64::max);
    // Four sides along the axes that close make a rectangle only if each corner is a box corner.
    let on_box = corners.iter().all(|c| (0..3).all(|i| c[i] == lo(i) || c[i] == hi(i)));
    on_box.then(|| ProbeBox::new([lo(0), lo(1), lo(2)], [hi(0), hi(1), hi(2)])).flatten()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn probe() -> ProbeBox {
        ProbeBox::new([1.0, 2.0, 3.0], [11.0, 22.0, 33.0]).unwrap()
    }

    /// Every edge is used twice, once each way, and every face's loop closes: a closed shell.
    #[test]
    fn a_probe_box_is_one_closed_shell() {
        let t = probe().topology().unwrap().unwrap();
        assert_eq!((t.faces.len(), t.edges.len()), (6, 12));
        for e in &t.edges {
            let uses: Vec<bool> = t
                .faces
                .iter()
                .flat_map(|f| &f.loops)
                .flat_map(|l| match l {
                    HeldLoop::Edges(uses) => uses.clone(),
                    HeldLoop::Vertex(_) => Vec::new(),
                })
                .filter(|(id, _)| *id == e.id)
                .map(|(_, forward)| forward)
                .collect();
            assert_eq!(uses.len(), 2, "edge {}", e.id);
            assert_ne!(uses[0], uses[1], "edge {} is used once each way", e.id);
        }
        let ends = |id: u64, forward: bool| {
            let e = t.edges.iter().find(|e| e.id == id).unwrap();
            if forward { e.vertices } else { [e.vertices[1], e.vertices[0]] }
        };
        for f in &t.faces {
            let HeldLoop::Edges(uses) = &f.loops[0] else { panic!("an edge loop") };
            for k in 0..uses.len() {
                let (a, b) = (uses[k], uses[(k + 1) % uses.len()]);
                assert_eq!(ends(a.0, a.1)[1], ends(b.0, b.1)[0], "face {} closes", f.id);
            }
        }
    }

    /// Each face's plane points out of the box: from the box's centre to the face's point lies
    /// along its normal, and the exact plane's axes cross to it.
    #[test]
    fn a_probe_box_faces_outward() {
        let b = probe();
        let centre = [6.0, 12.0, 18.0];
        for f in 0..6 {
            let id = face_id(f);
            let HeldSurface::Plane { point, normal } = b.face_surface(id).unwrap().unwrap() else { panic!("a plane") };
            let out = sub(point, centre);
            assert!(out.iter().zip(normal).map(|(a, n)| a * n).sum::<f64>() > 0.0, "face {id}");
            let FaceExact { surface: Surface::Plane { u_axis: u, v_axis: v, .. }, .. } = b.face_exact(id).unwrap().unwrap() else {
                panic!("a plane")
            };
            let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            assert_eq!(cross, normal, "face {id}");
            assert!(b.face_sense(id).unwrap().unwrap(), "face {id} faces its plane's way");
        }
    }

    /// Each face's box on its plane's parameters is the face: its corners there are the face's own.
    #[test]
    fn a_probe_box_gives_each_face_its_parameter_box() {
        let b = probe();
        for f in 0..6 {
            let id = face_id(f);
            let FaceExact { surface: Surface::Plane { origin, u_axis, v_axis }, .. } = b.face_exact(id).unwrap().unwrap() else { panic!("a plane") };
            let [us, vs] = b.face_domain(id).unwrap().unwrap();
            assert!(us[0] < us[1] && vs[0] < vs[1], "face {id}");
            let at = |u: f64, v: f64| [0, 1, 2].map(|k| origin[k] + u * u_axis[k] + v * v_axis[k]);
            let corners = face_corners(f).map(|c| b.corner(c));
            for p in [at(us[0], vs[0]), at(us[1], vs[0]), at(us[1], vs[1]), at(us[0], vs[1])] {
                assert!(corners.iter().any(|c| distance(*c, p) < 1e-12), "face {id}: {p:?} of {corners:?}");
            }
        }
        assert!(b.face_domain(0).unwrap().is_err(), "no such face");
    }

    /// The probe never gives a record, and counts each ask.
    #[test]
    fn a_probe_box_gives_no_record_and_counts_the_ask() {
        let b = probe();
        assert!(b.export().is_err());
        assert_eq!(b.exports(), 1);
    }
}
