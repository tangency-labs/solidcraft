//! A Single hole placed by distances from reference edges (#37): up to two straight edges of the
//! face it is drilled into, each with the distance of the hole's centre from that edge's line,
//! measured in the face's plane. The edges are found again by their persistent names, else by
//! their stored points, so the hole follows them when the part changes.

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use crate::kernel::KernelError;
use crate::{DocError, ModelBody, ModelState, Result};

/// The most reference edges a hole takes.
pub const MAX_HOLE_REFERENCES: usize = 2;

/// A reference edge's line in the face's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReferenceLine {
    /// A point on the line: the edge's middle, moved into the face's plane.
    pub point: Vec3,
    /// Along the edge (unit).
    pub along: Vec3,
    /// In the plane, square to the edge, toward the side the face is on (unit): the way the
    /// distance grows.
    pub toward: Vec3,
}

impl ReferenceLine {
    /// How far `p` is from the line, toward the face's side (negative on the other side).
    pub fn distance(&self, p: Vec3) -> f64 {
        (p - self.point).dot(self.toward)
    }

    /// The point of the line nearest `p`.
    pub fn foot(&self, p: Vec3) -> Vec3 {
        self.point + self.along * (p - self.point).dot(self.along)
    }
}

/// The face a referenced hole is drilled into (its plane) and its reference edges' lines.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceFrame {
    /// The body and the face (its index).
    pub body: String,
    pub face: usize,
    /// A point on the face's plane.
    pub origin: Vec3,
    /// The face's outward unit normal.
    pub normal: Vec3,
    pub lines: Vec<ReferenceLine>,
    /// The reference edges found (their canonical indices in the body), one per line.
    pub edges: Vec<usize>,
}

impl ReferenceFrame {
    /// `p` moved square onto the face's plane.
    pub fn onto_plane(&self, p: Vec3) -> Vec3 {
        p - self.normal * (p - self.origin).dot(self.normal)
    }

    /// How far `p` is from each line (see [`ReferenceLine::distance`]).
    pub fn distances(&self, p: Vec3) -> Vec<f64> {
        let p = self.onto_plane(p);
        self.lines.iter().map(|l| l.distance(p)).collect()
    }

    /// Where [`Self::place`] starts from for a hole drawn at `at`: the middle of its only reference
    /// edge when it is `centred` on that edge (#17612), else `at` itself.
    ///
    /// # Errors
    /// Centred with another number of edges than one: two edges place the hole on their own.
    pub fn start(&self, at: Vec3, centred: bool) -> Result<Vec3> {
        match self.lines.as_slice() {
            _ if !centred => Ok(at),
            [line] => Ok(line.point),
            _ => Err(DocError::Invalid("a hole is centred on one reference edge: remove the other edge, or place it by both distances".into())),
        }
    }

    /// The hole's centre at `distances` (one per line) from the lines, in the face's plane. With
    /// one line, `near` moves square to it (it keeps its place along the edge); with two, the
    /// centre is where both distances hold.
    pub fn place(&self, near: Vec3, distances: &[f64]) -> Result<Vec3> {
        if let Some((i, _)) = distances.iter().enumerate().find(|(_, d)| !(d.is_finite() && **d >= 0.0 && **d < 1e9)) {
            return Err(DocError::Invalid(format!("reference distance {} must be a length of 0 or more", i + 1)));
        }
        let p = self.onto_plane(near);
        match (self.lines.as_slice(), distances) {
            ([], []) => Ok(p),
            ([a], [d]) => Ok(p + a.toward * (d - a.distance(p))),
            ([a, b], [d1, d2]) => {
                // p + r1 * a.toward + s * e2, with e2 square to a in the plane: a's distance is
                // then d1, and s gives b's.
                let (r1, r2) = (d1 - a.distance(p), d2 - b.distance(p));
                let e2 = self.normal.cross(a.toward);
                let across = b.toward.dot(e2);
                if across.abs() < 1e-6 {
                    return Err(DocError::Invalid("the reference edges are parallel: pick edges that cross".into()));
                }
                Ok(p + a.toward * r1 + e2 * ((r2 - r1 * a.toward.dot(b.toward)) / across))
            }
            _ => Err(DocError::Invalid("a hole takes one distance for each reference edge".into())),
        }
    }
}

/// The reference frame of a hole placed at `at` (on the surface), drilled along `dir` (into the
/// material), from its reference edges: a point on each edge and, when it has one, the edge's
/// persistent name. A fresh pick (`exact`) must lie on its edge; a stored one is found by its
/// name, else the edge nearest its point. The face is the flat face under `at` that faces the
/// drill, else the one the edges border.
pub fn reference_frame(st: &ModelState, at: Vec3, dir: Vec3, edges: &[(Vec3, Option<&str>)], exact: bool) -> Result<ReferenceFrame> {
    if edges.len() > MAX_HOLE_REFERENCES {
        return Err(DocError::Invalid(format!("a hole takes at most {MAX_HOLE_REFERENCES} reference edges")));
    }
    let dir = dir.normalized().ok_or_else(|| DocError::Invalid("hole direction".into()))?;
    if !at.is_finite() || edges.iter().any(|(p, _)| !p.is_finite()) {
        return Err(DocError::Invalid("reference edges need finite points".into()));
    }
    let points: Vec<Vec3> = edges.iter().map(|(p, _)| *p).collect();
    let b = body_for(st, at, &points)?.ok_or_else(|| DocError::Invalid("no body at the hole for its reference edges".into()))?;
    let size = b.body.size().max(1e-9);
    let mut found = Vec::with_capacity(edges.len());
    for (k, (p, name)) in edges.iter().enumerate() {
        found.push(find_edge(b, k, *p, *name, exact)?);
    }
    let (face, origin, normal) = flat_face(b, at, dir, &found)?.ok_or_else(|| {
        DocError::Invalid("reference edges need the hole on a flat face: no flat face facing the drill at the hole or along its edges".into())
    })?;
    let mut lines = Vec::with_capacity(found.len());
    for (k, (a, z, _)) in found.iter().enumerate() {
        let flat = |q: Vec3| q - normal * (q - origin).dot(normal);
        let (a, z) = (flat(*a), flat(*z));
        let along = (z - a).normalized().ok_or_else(|| DocError::Invalid(format!("reference edge {} is square to the face", k + 1)))?;
        let across = normal.cross(along).normalized().ok_or_else(|| DocError::Invalid(format!("reference edge {} is square to the face", k + 1)))?;
        let mid = (a + z) * 0.5;
        // The side the face is on next to the edge; an edge the face doesn't border (or borders
        // on both sides) takes the side the hole is on.
        let side = face_side(b, face, mid, across, normal, size).unwrap_or_else(|| if (at - mid).dot(across) < 0.0 { -1.0 } else { 1.0 });
        lines.push(ReferenceLine { point: mid, along, toward: across * side });
    }
    if let [a, b] = lines.as_slice()
        && a.along.cross(b.along).len() < 1e-6
    {
        return Err(DocError::Invalid("the reference edges are parallel: pick edges that cross".into()));
    }
    Ok(ReferenceFrame { body: b.name.clone(), face, origin, normal, lines, edges: found.iter().map(|(_, _, i)| *i).collect() })
}

/// A reference circle's frame (#18047): its centre on the hole's face, and the directions its
/// offset is measured along.
#[derive(Clone, Debug, PartialEq)]
pub struct CircleFrame {
    /// The body and the circle's edge (its index in [`solidcraft_kernel::Body::edges`]).
    pub body: String,
    pub edge: usize,
    /// The circle's centre, on the hole's face (see [`circle_frame`]).
    pub centre: Vec3,
    /// Square to the circle's axis: world X projected, else world Y where the axis is world X.
    pub x: Vec3,
    /// Square to the circle's axis: the axis out of the material (against the drill) crossed
    /// with `x`.
    pub y: Vec3,
    pub radius: f64,
}

impl CircleFrame {
    /// The point at `offset` (X, Y) from the centre, on the hole's face.
    pub fn place(&self, offset: [f64; 2]) -> Result<Vec3> {
        let [ox, oy] = offset;
        if !(ox.is_finite() && ox.abs() < 1e9) {
            return Err(DocError::Invalid("the circle offset's X must be a length".into()));
        }
        if !(oy.is_finite() && oy.abs() < 1e9) {
            return Err(DocError::Invalid("the circle offset's Y must be a length".into()));
        }
        Ok(solidcraft_kernel::affine::parallelogram_point(self.centre.into(), self.x.into(), self.y.into(), ox, oy).into())
    }

    /// The offset (X, Y) of `p` from the centre.
    pub fn offset_of(&self, p: Vec3) -> [f64; 2] {
        let along = |axis: Vec3| solidcraft_kernel::affine::distance_along(self.centre.into(), axis.into(), p.into());
        [along(self.x), along(self.y)]
    }
}

/// The frame of the circle or arc edge at `edge` (a point on it, and its persistent name when it
/// has one), for a hole at `at` (on its face) drilled along `dir`. Its centre is the circle's
/// centre moved along the axis onto the face's plane through `at`, so the circle may lie at
/// another height than the face: the rim at a boss's foot places a hole on its top just as well. A fresh pick (`exact`) must lie on its edge; a stored one is found by its
/// name, else the edge nearest its point. The edge must be a circle or an arc whose axis is along
/// the drill. Read from the edge's exact curve.
pub fn circle_frame(st: &ModelState, at: Vec3, dir: Vec3, edge: (Vec3, Option<&str>), exact: bool) -> Result<CircleFrame> {
    let (p, name) = edge;
    let down: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
    if !at.is_finite() || !p.is_finite() {
        return Err(DocError::Invalid("a reference circle needs a finite point".into()));
    }
    let b = body_for(st, at, &[p])?.ok_or_else(|| DocError::Invalid("no body at the hole for its reference circle".into()))?;
    let size = b.body.size().max(1e-9);
    let index = match name.filter(|n| !n.is_empty()) {
        Some(n) => crate::naming::locate_edge(b, n, p).map_err(|_| DocError::reselect(n))?.edge,
        None => {
            let reach = if exact { (size * 1e-2).max(1e-3) } else { size * 0.25 };
            match b.body.nearest_edge(p, (size * 1e-4).max(1e-6)) {
                Ok(Some((i, d))) if d <= reach => i,
                Err(e @ KernelError::Stopped(_)) => return Err(e.into()),
                _ if exact => return Err(DocError::Invalid(format!("reference circle: no edge at [{}, {}, {}]", p.x, p.y, p.z))),
                _ => return Err(DocError::Invalid("the reference circle no longer exists".into())),
            }
        }
    };
    let c = crate::kernel::edge_circle(&b.body, index)
        .ok_or_else(|| DocError::Invalid("the reference edge is not a circle or an arc: pick a round edge".into()))?;
    let axis: Vec3 = *c.axis;
    if solidcraft_kernel::affine::distance_along([0.0; 3], down.into(), axis.into()).abs() < 1.0 - 1e-6 {
        return Err(DocError::Invalid("the reference circle's axis is not along the hole's direction: pick a circle square to it".into()));
    }
    // The kernel's frame about the drill, its `y` along world X's part square to the drill
    // (world Y's where the drill is along world X): that is the offset's X, and the frame's `x`
    // is the offset's Y, the axis out of the material crossed with it.
    let [y, x] = solidcraft_kernel::affine::frame_axes(down.into(), [1.0, 0.0, 0.0])
        .or_else(|_| solidcraft_kernel::affine::frame_axes(down.into(), [0.0, 1.0, 0.0]))
        .map_err(|_| DocError::Invalid("the reference circle's plane".into()))?;
    let (x, y) = (Vec3::from(x), Vec3::from(y));
    // The circle's axis (along the drill) meets the face's plane through the hole's point at the
    // centre: the circle's centre moved along the drill by the hole point's distance along it.
    let lift = solidcraft_kernel::affine::distance_along(c.center.into(), down.into(), at.into());
    let centre: Vec3 = solidcraft_kernel::affine::parallelogram_point(c.center.into(), down.into(), x.into(), lift, 0.0).into();
    Ok(CircleFrame { body: b.name.clone(), edge: index, centre, x, y, radius: c.radius })
}

/// Whether `p` lies on the flat face a reference frame was made for, its openings counted as
/// face: a hole may go on the centre of one already drilled there (#8919). Decided on the face's
/// exact surface and trim, then on the face with its inner loops taken away.
pub fn on_reference_face(st: &ModelState, frame: &ReferenceFrame, p: Vec3) -> bool {
    let Some(b) = st.bodies.iter().find(|b| b.name == frame.body) else { return false };
    let tol = (b.body.size() * 1e-4).max(1e-6);
    if matches!(b.body.point_lies_on_face(frame.face, p, tol), Ok(Some(_))) {
        return true;
    }
    // Not on the face itself: maybe in one of its openings. Untrim fails on a face without one.
    crate::kernel::untrim(&b.body, frame.face, crate::kernel::UntrimHoles::All, false, false)
        .is_ok_and(|whole| matches!(whole.point_lies_on_face(0, p, tol), Ok(Some(_))))
}

/// The persistent names of the edges at `edges`, on the body the hole at `at` is drilled into
/// (empty where an edge has none).
pub fn reference_edge_names(st: &ModelState, at: Vec3, edges: &[Vec3]) -> Vec<String> {
    match body_for(st, at, edges) {
        Ok(Some(b)) => crate::naming::edge_names_at(b, edges),
        _ => Vec::new(),
    }
}

/// The names for reference edges sent again (`timeline.edit`): a point sent as it was saved (one of
/// `saved`, named in `names`) keeps its edge's name while that edge is still on the body, for
/// another edge may lie at the point by now. Any other point names the edge it lies on.
pub fn resent_reference_edge_names(st: &ModelState, at: Vec3, edges: &[Vec3], saved: &[Vec3], names: &[String]) -> Vec<String> {
    let mut out = reference_edge_names(st, at, edges);
    let Ok(Some(b)) = body_for(st, at, edges) else { return out };
    out.resize(edges.len(), String::new());
    for (slot, p) in out.iter_mut().zip(edges) {
        // The nearest of them: two edges may be picked closer together than the reading of a number.
        let near = saved.iter().enumerate().map(|(k, q)| (k, q.dist(*p))).filter(|(_, d)| *d < 1e-9);
        let kept = near.min_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(k, _)| names.get(k));
        if let Some(n) = kept.filter(|n| !n.is_empty() && crate::naming::locate_edge(b, n, *p).is_ok()) {
            slot.clone_from(n);
        }
    }
    out
}

/// The persistent names of a cylinder's (#6380) or a cone's (#24230) reference edges, on the body
/// it stands on at `base` (its coordinates are numbers when it has reference edges).
pub fn cylinder_edge_names(st: &ModelState, base: &crate::PointExpr, references: &[crate::HoleReference]) -> Vec<String> {
    let edges: Vec<Vec3> = references.iter().map(|r| r.edge.0).collect();
    reference_edge_names(st, base_point(base), &edges)
}

/// A cylinder's or a cone's base as a point (its coordinates are numbers when it has reference
/// edges).
pub fn base_point(base: &crate::PointExpr) -> Vec3 {
    let [x, y, z] = base.clone().map(|c| c.parse::<f64>().unwrap_or(0.0));
    Vec3::new(x, y, z)
}

/// How much further from a point than the nearest body `b` may be and still count as equally near
/// (parts that touch there).
fn tie(b: &ModelBody) -> f64 {
    (b.body.size() * 1e-4).max(1e-6)
}

/// The (non-mesh) body whose surface is nearest `p`; of the bodies equally near (parts that touch
/// at `p`), the one the `edges` run along, so a reference edge picked on one part is not looked
/// for on the part beside it. The window asks this while an edge is picked, so only the bodies
/// whose exact box comes as near `p` as the nearest surface are measured, and of those only the
/// faces that do: measuring every face of a design of a thousand parts held it for seconds
/// (#39304).
fn body_for<'a>(st: &'a ModelState, p: Vec3, edges: &[Vec3]) -> Result<Option<&'a ModelBody>> {
    // Each body with how far its exact box is from `p`, nearest first. One whose box the kernel
    // can't give is never ruled out by it.
    let mut boxed: Vec<(f64, usize, &ModelBody)> = st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.body.is_mesh())
        .map(|(i, b)| (Some(crate::eval::box_dist(b, p)).filter(|d| d.is_finite()).unwrap_or(0.0), i, b))
        .collect();
    boxed.sort_by(|a, b| a.0.total_cmp(&b.0));
    // `p` lies on a body, as nearly every hole's point does: that body says how near is near.
    let mut nearest = f64::INFINITY;
    for (apart, _, b) in &boxed {
        if *apart <= tie(b)
            && let Some((d, _)) = nearest_exact_face(b, p, tie(b))?
        {
            nearest = d;
            break;
        }
    }
    let mut near = Vec::new();
    for (apart, i, b) in boxed {
        // Twice the tie, so that a box's own rounding never rules out a body that ties.
        let reach = nearest + 2.0 * tie(b);
        if apart <= reach
            && let Some((d, _)) = nearest_exact_face(b, p, reach)?
        {
            nearest = nearest.min(d);
            near.push((i, d, b));
        }
    }
    // Of bodies equally near, the first in the model.
    near.sort_by_key(|(i, _, _)| *i);
    let tied: Vec<&ModelBody> = near.iter().filter(|(_, d, b)| *d <= nearest + tie(b)).map(|(_, _, b)| *b).collect();
    let has_edges = |b: &ModelBody| {
        let reach = (b.body.size() * 1e-2).max(1e-3);
        edges.iter().all(|q| matches!(b.body.nearest_edge(*q, tie(b)), Ok(Some((_, d))) if d <= reach))
    };
    Ok(tied.iter().find(|b| has_edges(b)).or(tied.first()).copied())
}

/// Reference edge `k` (its ends, and its canonical index), found by `name` (a name that finds
/// no edge fails, asking for the edge to be picked again), else by the edge nearest `p`: one
/// that runs through `p` for a fresh pick, within a quarter of the body for a stored one. It
/// must be straight.
fn find_edge(b: &ModelBody, k: usize, p: Vec3, name: Option<&str>, exact: bool) -> Result<(Vec3, Vec3, usize)> {
    let size = b.body.size().max(1e-9);
    let by_name = match name.filter(|n| !n.is_empty()) {
        Some(n) => Some(crate::name_lookup::locate_line_edge(b, n, p).map_err(|_| DocError::reselect(n))?.edge),
        None => None,
    };
    let i = match by_name {
        Some(i) => i,
        None => {
            let reach = if exact { (size * 1e-2).max(1e-3) } else { size * 0.25 };
            b.body.nearest_edge(p, (size * 1e-4).max(1e-6))?.filter(|(_, d)| *d <= reach).map(|(i, _)| i).ok_or_else(|| {
                DocError::Invalid(if exact {
                    format!("reference edge {}: no edge at [{}, {}, {}]", k + 1, p.x, p.y, p.z)
                } else {
                    format!("reference edge {} no longer exists", k + 1)
                })
            })?
        }
    };
    let ends = if let Some(line) = b.body.edge_line(i) {
        Some((line.start, line.end))
    } else {
        // Sample the exact curve, never the cached display tessellation. Keep main's
        // chord test for straight splines and intersection curves.
        let curves = b.body.edge_polylines((size * 1e-7).max(1e-8))?;
        curves.get(i).and_then(|e| {
            let (a, z) = (*e.first()?, *e.last()?);
            let len = a.dist(z);
            (len > size * 1e-9 && e.iter().all(|q| q.dist_to_segment(a, z) <= 1e-5 * (1.0 + len))).then_some((a, z))
        })
    };
    let (a, z) = ends.ok_or_else(|| DocError::Invalid(format!("reference edge {} is not straight: pick a straight edge", k + 1)))?;
    Ok((a, z, i))
}

/// The flat face a referenced hole goes into (its index, a point on it and its outward normal):
/// the one under `at` when it faces the drill, preferring a face the reference edges border when
/// `at` lies in its plane (so a replayed hole whose opening sits over a shallow blind bore bottom
/// still picks the outer wall, #23221), else, for a centre in a drilled opening, the flat face in
/// its plane most square to the drill, then nearest (#23504), else the one the edges border that
/// faces it most.
fn flat_face(b: &ModelBody, at: Vec3, dir: Vec3, edges: &[(Vec3, Vec3, usize)]) -> Result<Option<(usize, Vec3, Vec3)>> {
    let size = b.body.size().max(1e-9);
    let tol = (size * 1e-4).max(1e-6);
    let plane = |f: usize| match crate::kernel::face_surface(&b.body, f) {
        // Outward, so against the drill.
        Some(crate::kernel::FaceSurface::Plane { normal, point }) => {
            let normal: Vec3 = normal.into();
            let n = if normal.dot(dir) > 0.0 { -normal } else { normal };
            (n.dot(dir) < -1e-3).then_some((f, point, n))
        }
        _ => None,
    };
    // The faces every edge borders.
    let topology = b.body.topology();
    let mut faces = edges.first().map(|(_, _, i)| topology.edge_faces(*i)).unwrap_or_default();
    for (_, _, i) in edges.iter().skip(1) {
        let theirs = topology.edge_faces(*i);
        faces.retain(|f| theirs.contains(f));
    }
    let at_face = nearest_exact_face(b, at, tol)?.and_then(|(_, f)| plane(f));
    if let Some(hit) = at_face
        && faces.contains(&hit.0)
    {
        return Ok(Some(hit));
    }
    let shared: Vec<(usize, Vec3, Vec3)> = faces.into_iter().filter_map(plane).collect();
    let by_drill = |x: &(usize, Vec3, Vec3), y: &(usize, Vec3, Vec3)| x.2.dot(dir).total_cmp(&y.2.dot(dir));
    let coplanar = shared.iter().copied().filter(|hit| b.body.planar_face(hit.0).is_some_and(|pl| pl.height(at).abs() <= tol)).min_by(by_drill);
    if let Some(hit) = coplanar {
        return Ok(Some(hit));
    }
    // A hole already drilled (a mirror or pattern replaying it) has its centre in the opening,
    // with no face under it: the face it was drilled into is a flat face in the centre's plane
    // that faces the drill, whether or not the reference edges border it (#23504). The drill
    // removed everything within its radius of the centre, so the faces left all lie that far or
    // farther; of those, the one square to the drill wins over one at an angle that meets it
    // along a line through the centre (a chamfer's hinge), then the nearest, by exact distance.
    let drilled_into = || {
        let near = b.body.faces_within(at, size).ok()?;
        let square = |x: &(f64, (usize, Vec3, Vec3))| x.1.2.dot(dir);
        near.into_iter()
            .filter(|(f, _)| b.body.planar_face(*f).is_some_and(|pl| pl.height(at).abs() <= tol))
            .filter_map(|(f, d)| plane(f).map(|hit| (d, hit)))
            .min_by(|x, y| {
                let (sx, sy) = (square(x), square(y));
                if (sx - sy).abs() > 1e-9 { sx.total_cmp(&sy) } else { x.0.total_cmp(&y.0) }
            })
            .map(|(_, hit)| hit)
    };
    Ok(at_face.or_else(drilled_into).or_else(|| shared.into_iter().min_by(by_drill)))
}

/// Which side of an edge (through `mid`, square to it in the plane along `across`) face `face`
/// lies on: +1 or −1, or `None` when both sides or neither are that face.
fn face_side(b: &ModelBody, face: usize, mid: Vec3, across: Vec3, normal: Vec3, size: f64) -> Option<f64> {
    let step = (size * 1e-3).max(1e-6);
    let lands = |s: f64| {
        let point = solidcraft_kernel::affine::parallelogram_point(mid.into(), across.into(), normal.into(), s * step, 0.0);
        matches!(b.body.point_lies_on_face(face, point.into(), step * 1e-3), Ok(Some(_)))
    };
    match (lands(1.0), lands(-1.0)) {
        (true, false) => Some(1.0),
        (false, true) => Some(-1.0),
        _ => None,
    }
}

/// The nearest face within `reach` of `p` by exact trimmed-surface distance, independent of the
/// display plan ([`exact_face_distances`]).
pub(crate) fn nearest_exact_face(b: &ModelBody, p: Vec3, reach: f64) -> Result<Option<(f64, usize)>> {
    let measured = exact_face_distances(b, p, reach)?;
    Ok(measured.into_iter().map(|(f, d)| (d, f)).reduce(|near, next| if next.0 < near.0 { next } else { near }))
}

/// Every face of `b` within `reach` of `p` that can be measured, in face order, with its exact
/// distance, one kernel call a face. Only the faces whose box is within a finite reach are
/// measured, as each measurement reads the whole body again: a face is never nearer than its box
/// by this same measurement ([`solidcraft_kernel::Body::face_boxes`]). Every face when the reach
/// has no limit or the kernel can't box them.
pub(crate) fn exact_face_distances(b: &ModelBody, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
    let boxes = if reach.is_finite() { b.body.face_boxes() } else { None };
    not_stopped()?;
    let mut measured = Vec::new();
    for f in 0..b.body.face_count() {
        if boxes.as_ref().and_then(|boxes| boxes.get(f)).is_some_and(|x| x.distance_to(p) > reach) {
            continue;
        }
        // A face solved in closed form has no check of its own.
        not_stopped()?;
        #[cfg(test)]
        crate::eval::cost_tests::count(|c| c.faces_alone += 1);
        let hit = match b.body.closest_to_point(&[f], &[], p.into()) {
            Ok(hit) => hit,
            Err(e @ KernelError::Stopped(_)) => return Err(e.into()),
            // A face that cannot be measured does not take the others' place.
            Err(_) => None,
        };
        measured.extend(hit.filter(|hit| hit.distance <= reach).map(|hit| (f, hit.distance)));
    }
    Ok(measured)
}

/// An error once the work over this thread was stopped.
pub(crate) fn not_stopped() -> Result<()> {
    if solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled()) {
        return Err(KernelError::Stopped("the nearest face to a point: cancelled".into()).into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "hole_reference_tests.rs"]
mod tests;
