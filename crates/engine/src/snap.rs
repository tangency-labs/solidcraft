//! Snap points (#5881): the points a hovered edge or face offers as picks, so a point input
//! (Move's From and To, Measure, …) can take a hole's centre or an edge's middle where no vertex
//! sits. A round edge offers its centre (an arc also its ends and middle), a straight or other
//! edge its ends and middle, a cylinder or cone the centres of its ends, a sphere or torus its
//! centre, a vertex itself. A flat face offers its centre and its whole outline at once (#11476):
//! every corner, the middle of every straight edge and the centre of every round edge, holes
//! included, read from the exact faces and edges. The other shapes are Measure's: exact from the
//! kernel where it knows the curve or surface, fitted to the mesh otherwise. World coordinates,
//! as the viewport shows the model.
//!
//! [`snap_points_from`] also says where each point came from ([`SnapSource`]): the face, its
//! outward normal and the edge, so a tool can keep the point by name and turn a frame to the face.

use serde::Serialize;
use solidcraft_doc::joints::{MAX_OUTLINE_EDGES, slot_middles};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::{Body, EdgeCircle, EdgeCurveKind};

use crate::cmd::Shape;
use crate::{Sel, Session};

/// What a snap point is on its item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapKind {
    /// The centre of a circle, an arc, a sphere or a torus, or of one end of a cylinder or cone.
    Centre,
    /// The middle of an edge or, for a joint, of a straight slot.
    Middle,
    /// Halfway along a cylinder's axis, between the bounds of its trimmed face.
    AxisMiddle,
    /// One end of an edge.
    End,
    /// The centre of a flat face (of its area).
    FaceCentre,
    /// A vertex.
    Vertex,
}

/// A point an item offers as a pick.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SnapPoint {
    pub at: Vec3,
    pub kind: SnapKind,
    /// The body the item belongs to (empty for the origin and sketch geometry).
    pub body: String,
}

/// Where a snap point came from, in world coordinates: what a tool needs to keep the point by
/// name as the part changes (`joint.create`'s `{"edge", "corner", "on"}`) and to turn a frame to
/// the face it lies on. Empty for a vertex and for sketch geometry.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SnapSource {
    /// A point on the face that offered the point: where the face was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<Vec3>,
    /// Which way the point's face looks, as a unit vector: a flat face's outward normal (out of
    /// the material), or for a cylinder's or cone's end centre the axis pointing out of that end
    /// of the face. That is an axis direction, not always out of the material: at a blind hole's
    /// bottom it points into the material below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    /// A point inside the edge the point belongs to: the edge a corner starts, the straight edge a
    /// middle halves, the round edge a centre is the centre of, or the picked edge itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<Vec3>,
    /// Indices on the body that offered a straight slot. Only a pick needs their names.
    #[serde(skip)]
    pub slot_faces: Option<[usize; 3]>,
}

impl SnapSource {
    /// The rim and both end walls, only if their history is exact. An ordinary point stays fixed.
    pub fn slot_names(&self, s: &Session, body: &str) -> Option<[String; 3]> {
        let [rim, a, b] = self.slot_faces?;
        let st = s.world_state().ok()?;
        let body = st.body(body)?;
        let names = solidcraft_doc::naming::face_names(body);
        let name = |i| {
            let n: &String = names.get(i)?;
            (solidcraft_doc::naming::face_name_exact(body, i) && !n.is_empty() && names.iter().filter(|x| *x == n).count() == 1).then(|| n.clone())
        };
        Some([name(rim)?, name(a)?, name(b)?])
    }
}

/// Two round edges' radii closer than this (relative to the radii) are one circle.
const SAME: f64 = 1e-6;

/// Points of one kind closer than this (relative to how far from the origin they are) are one
/// place: well above the rounding of coordinates there and of a circle fitted to an imported
/// edge, so a point found twice is one, and far below any feature, so distinct points stay apart
/// far from the origin too (0.06 µm at 60 m, where `SAME` would be 0.06 mm).
const SAME_PLACE: f64 = 1e-9;

/// A point found on an item, its kind and where it came from.
pub(crate) type Found = (Vec3, SnapKind, SnapSource);

/// The snap points `sel` offers: none for things with no points to offer (a body, a plane).
pub fn snap_points(s: &Session, sel: &Sel) -> Vec<SnapPoint> {
    snap_points_from(s, sel).into_iter().map(|(p, _)| p).collect()
}

/// [`snap_points`], each with where it came from.
pub fn snap_points_from(s: &Session, sel: &Sel) -> Vec<(SnapPoint, SnapSource)> {
    points_from(s, sel, false)
}

/// Point placements can also use a cylinder's axis midpoint. Construction picks
/// keep their original set because these can only save a middle on an edge.
pub fn placement_points_from(s: &Session, sel: &Sel) -> Vec<(SnapPoint, SnapSource)> {
    points_from(s, sel, true)
}

fn points_from(s: &Session, sel: &Sel, placement: bool) -> Vec<(SnapPoint, SnapSource)> {
    let body = match sel {
        Sel::Edge { body, .. } | Sel::Face { body, .. } | Sel::Vertex { body, .. } => body.clone(),
        _ => String::new(),
    };
    let tagged =
        |points: Vec<(Vec3, SnapKind)>, from: SnapSource| -> Vec<Found> { points.into_iter().map(|(at, kind)| (at, kind, from.clone())).collect() };
    let found = match sel {
        Sel::Vertex { point, .. } => vec![(*point, SnapKind::Vertex, SnapSource::default())],
        Sel::Edge { point, .. } => tagged(edge_points(s, sel), SnapSource { edge: Some(*point), ..SnapSource::default() }),
        Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } => tagged(edge_points(s, sel), SnapSource::default()),
        Sel::Face { .. } => face_points(s, sel, placement),
        _ => Vec::new(),
    };
    merged(found, &body)
}

/// The middle of a slot on one rim (#40328). The two end walls identify
/// the sketch that made the hole when the design still has that sketch.
#[derive(Clone, Debug, PartialEq)]
pub struct JointSlot {
    pub point: SnapPoint,
    pub source: SnapSource,
}

impl JointSlot {
    /// Keep a slot's own sketch point when it also gives this rim's position and normal.
    /// Only a pick on the middle needs names. Hovering the plate never walks its history.
    pub fn sketch_point(&self, s: &Session, path: &[u64]) -> Option<Sel> {
        use solidcraft_doc::persistent_name::{Base, FaceName, Role};
        use solidcraft_sketch::{ConstraintKind, CurveKind};

        let st = s.world_state().ok()?;
        let body = st.body(&self.point.body)?;
        let names = solidcraft_doc::naming::face_names(body);
        let wall = |i: usize| {
            let name = FaceName::parse(names.get(i)?).ok()?;
            let Base::Made { feature, role: Role::Side { curve, .. } } = name.base else { return None };
            (name.suffixes.is_empty() && solidcraft_doc::naming::face_name_exact(body, i)).then_some((feature.0, curve))
        };
        let [_, a, b] = self.source.slot_faces?;
        let (feature, first) = wall(a)?;
        let (other, second) = wall(b)?;
        let cut = s.doc.feature(feature)?;
        let solidcraft_doc::FeatureKind::Extrude { sketch, .. } = &cut.kind else { return None };
        if feature != other || cut.component != s.doc.model_body_component(body) || s.doc.feature(sketch.0)?.component != cut.component {
            return None;
        }
        let ss = st.sketch(sketch.0)?;
        let sk = &ss.sketch;
        let a = sk.resolve_point(&format!("{first}.center"))?;
        let b = sk.resolve_point(&format!("{second}.center"))?;
        let mut middles = sk.constraints.iter().filter_map(|constraint| {
            let ConstraintKind::Midpoint { p, l } = constraint.kind else { return None };
            let line = sk.curves.get(l)?;
            let CurveKind::Line { a: x, b: y } = line.kind else { return None };
            (line.construction && ((a, b) == (x, y) || (a, b) == (y, x))).then_some(p)
        });
        let middle = middles.next()?;
        if middles.next().is_some() {
            return None;
        }
        let id = &sk.points.get(middle)?.id;
        let (pick, at, z) = if s.feature_path(cut.component) == path {
            (Sel::SketchPoint { id: format!("{}:{id}", sketch.0) }, ss.plane.to_world(sk.point(middle)?), ss.plane.normal())
        } else {
            let (at, z) = st.placed_sketch_point(sketch.0, path, id)?;
            (Sel::PlacedSketchPoint { sketch: sketch.0, id: id.clone(), path: path.to_vec() }, at, z)
        };
        (at.dist(self.point.at) <= SAME && z.dist(self.source.normal?) <= SAME_PLACE).then_some(pick)
    }
}

/// A joint can start halfway along an obround hole. Keep the ordinary picks
/// first, including both end centres. The middle has no single edge.
pub fn joint_slot_points(s: &Session, sel: &Sel, points: &[(SnapPoint, SnapSource)]) -> Vec<JointSlot> {
    let Sel::Face { body, index, point } = sel else { return Vec::new() };
    let mut ends = points.iter().filter(|(p, from)| p.kind == SnapKind::Centre && from.edge.is_some() && &p.body == body);
    let Some(normal) = ends.next().and_then(|(_, from)| from.normal) else { return Vec::new() };
    if ends.next().is_none() || !point.is_finite() {
        return Vec::new();
    }
    let Ok(st) = s.world_state() else { return Vec::new() };
    let Some(b) = st.body(body) else { return Vec::new() };
    slot_middles(&b.body, *index)
        .into_iter()
        .filter(|(at, _)| !points.iter().any(|(p, _)| p.at.dist(*at) <= SAME_PLACE * (1.0 + at.len())))
        .map(|(at, [a, b])| JointSlot {
            point: SnapPoint { at, kind: SnapKind::Middle, body: body.clone() },
            source: SnapSource { face: Some(*point), normal: Some(normal), edge: None, slot_faces: Some([*index, a, b]) },
        })
        .collect()
}

/// The points found on an item as snap points, a point found twice kept once.
pub(crate) fn merged(found: Vec<Found>, body: &str) -> Vec<(SnapPoint, SnapSource)> {
    // A round edge's centre with the radius its rim has (the rim point is on the circle).
    let radius = |at: Vec3, from: &SnapSource| from.edge.map(|rim| rim.dist(at));
    let mut out: Vec<(SnapPoint, SnapSource)> = Vec::new();
    for (at, kind, from) in found {
        let tol = SAME_PLACE * (1.0 + at.len());
        // Only points of one kind are one point: a hole centred on its face is both the face's
        // centre and the hole's, and only the hole's keeps its rim. Centres are one point only
        // on one circle: a washer's two rims keep a centre each, while the pieces the kernel
        // split one circle into are one.
        let r = radius(at, &from);
        let one_circle = |other: Option<f64>| match (other, r) {
            // By the radii's own size, not the place's: far from the origin two close rims
            // would otherwise count as one.
            (Some(a), Some(b)) => (a - b).abs() <= SAME * (1.0 + a.max(b)),
            (None, None) => true,
            _ => false,
        };
        let same =
            |(p, f): &(SnapPoint, SnapSource)| p.kind == kind && p.at.dist(at) <= tol && (kind != SnapKind::Centre || one_circle(radius(p.at, f)));
        if at.is_finite() && !out.iter().any(same) {
            out.push((SnapPoint { at, kind, body: body.to_string() }, from));
        }
    }
    out
}

/// An edge's or sketch curve's points: a whole circle its centre; an arc its centre, ends and
/// middle; anything else its ends and middle.
fn edge_points(s: &Session, sel: &Sel) -> Vec<(Vec3, SnapKind)> {
    let Some((shape, pts, _)) = crate::cmd::shape_of(s, sel) else { return Vec::new() };
    let ends = |v: &mut Vec<(Vec3, SnapKind)>| {
        v.extend(pts.first().map(|p| (*p, SnapKind::End)));
        v.extend(pts.last().map(|p| (*p, SnapKind::End)));
    };
    let mut v = Vec::new();
    match shape {
        Shape::Round { center, axis, radius, .. } => {
            v.push((center, SnapKind::Centre));
            if !shape.full() {
                // The kernel may split one arc into pieces (at a cylinder's seam): the whole arc.
                let arc = whole_arc(s, sel, center, axis, radius).unwrap_or(pts.clone());
                v.extend(arc.first().map(|p| (*p, SnapKind::End)));
                v.extend(arc.last().map(|p| (*p, SnapKind::End)));
                v.extend(arc_middle(center, axis, &arc).map(|p| (p, SnapKind::Middle)));
            }
        }
        Shape::Line { a, b } => v.extend([(a, SnapKind::End), (b, SnapKind::End), (a.lerp(b, 0.5), SnapKind::Middle)]),
        _ => {
            ends(&mut v);
            v.extend(along(&pts, 0.5).map(|p| (p, SnapKind::Middle)));
        }
    }
    // Where one piece of an edge runs on into the next is no vertex, and no end (#18508).
    let joins = running_on_points(s, sel);
    v.retain(|(p, kind)| *kind != SnapKind::End || !joins.iter().any(|q| q.dist(*p) <= SAME_PLACE * (1.0 + p.len())));
    v
}

/// Where a picked edge's body runs one piece of an edge on into the next
/// ([`solidcraft_kernel::running_on_vertices`]), as its display edges' ends there.
fn running_on_points(s: &Session, sel: &Sel) -> Vec<Vec3> {
    let Sel::Edge { body, .. } = sel else { return Vec::new() };
    let Ok(st) = s.world_state() else { return Vec::new() };
    let Some(b) = st.body(body) else { return Vec::new() };
    let (m, ends) = (b.mesh(), b.running_on());
    let both = |(i, e): (usize, &Vec<Vec3>)| [(ends.at(i, 0), e.first().copied()), (ends.at(i, 1), e.last().copied())];
    m.edges.iter().enumerate().flat_map(both).filter_map(|(on, p)| p.filter(|_| on)).collect()
}

/// The polyline of a picked edge joined with the neighbouring edges that continue it on the
/// same circle, in order: the whole arc when the kernel split it.
fn whole_arc(s: &Session, sel: &Sel, center: Vec3, axis: UnitVec3, radius: f64) -> Option<Vec<Vec3>> {
    let Sel::Edge { body, index, .. } = sel else { return None };
    let st = s.world_state().ok()?;
    let m = st.body(body)?.mesh();
    let tol = (radius * 1e-6).max(1e-9);
    let on = |e: &Vec<Vec3>| e.iter().all(|p| (p.dist(center) - radius).abs() <= tol * 10.0 && (*p - center).dot(axis).abs() <= tol * 10.0);
    let mut left: Vec<usize> =
        m.tangent_chain(*index, solidcraft_geom::TANGENT_CHAIN).into_iter().filter(|&i| i != *index && m.edges.get(i).is_some_and(on)).collect();
    let mut arc = m.edges.get(*index).filter(|e| on(e))?.clone();
    // Add pieces at either end while one starts or ends there (capped by the pieces there are).
    while let Some((k, at_end, rev)) = left.iter().enumerate().find_map(|(k, &i)| {
        let e = m.edges.get(i)?;
        let (first, last, a, z) = (*e.first()?, *e.last()?, *arc.first()?, *arc.last()?);
        [(z, first, true, false), (z, last, true, true), (a, last, false, false), (a, first, false, true)]
            .into_iter()
            .find(|(p, q, _, _)| p.dist(*q) <= tol * 10.0)
            .map(|(_, _, at_end, rev)| (k, at_end, rev))
    }) {
        let i = left.swap_remove(k);
        let mut piece = m.edges.get(i)?.clone();
        if rev {
            piece.reverse();
        }
        if at_end {
            arc.extend(piece.into_iter().skip(1));
        } else {
            piece.pop();
            piece.extend(arc);
            arc = piece;
        }
    }
    Some(arc)
}

/// The exact middle of an arc through `pts` (first to last): on the circle, halfway round
/// from one end to the other on the side the polyline runs.
fn arc_middle(center: Vec3, axis: UnitVec3, pts: &[Vec3]) -> Option<Vec3> {
    let (a, z) = (*pts.first()? - center, *pts.last()? - center);
    let near = along(pts, 0.5)? - center;
    let radius = a.len();
    // Along the bisector of the ends, or square to them across a half circle.
    let dir = (a + z).normalized().or_else(|| axis.cross(a).normalized())?;
    let dir = if dir.dot(near) < 0.0 { -dir } else { dir };
    Some(center + dir * radius)
}

/// The point a fraction `f` of the way along a polyline (by length).
fn along(pts: &[Vec3], f: f64) -> Option<Vec3> {
    let total: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    let mut left = total * f;
    for w in pts.windows(2) {
        let d = w[0].dist(w[1]);
        if left <= d && d > 0.0 {
            return Some(w[0].lerp(w[1], left / d));
        }
        left -= d;
    }
    pts.last().copied()
}

/// A face's points: a flat face its area's centre and its outline ([`outline_points`]); a
/// cylinder or cone the centres of its two ends on the axis; a sphere or torus its centre.
fn face_points(s: &Session, sel: &Sel, placement: bool) -> Vec<Found> {
    let Sel::Face { body, index, point } = sel else { return Vec::new() };
    let Ok(st) = s.world_state() else { return Vec::new() };
    let Some(b) = st.body(body) else { return Vec::new() };
    let on = SnapSource { face: Some(*point), ..SnapSource::default() };
    let surface = crate::cmd::face_surface_of(b, *index);
    // Use the same exact trimmed range as a joint end, even for an oblique rim.
    if placement
        && let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, .. }) = surface
        && let Some(extent) = solidcraft_kernel::query::Query::of(&b.body).cylinder_axial_extent(*index, (b.body.size() * 1e-9).max(1e-9))
        && extent.within_tolerance
    {
        let [lo, hi] = extent.range;
        let [a, b] = extent.range.map(|distance| solidcraft_kernel::form_maths::translate(origin, axis.vec(), distance));
        let middle = a.lerp(b, 0.5);
        if a.is_finite() && b.is_finite() && middle.is_finite() && hi > lo {
            let mut found = ends_out(vec![(a, SnapKind::Centre), (b, SnapKind::Centre)], axis, &on);
            found.push((middle, SnapKind::AxisMiddle, SnapSource { normal: Some(axis.vec()), ..on }));
            return found;
        }
    }
    let Some((shape, _, tris)) = crate::cmd::shape_of(s, sel) else { return Vec::new() };
    let verts: Vec<Vec3> = tris.iter().flat_map(|t| t.iter().copied()).collect();
    let tagged = |points: Vec<(Vec3, SnapKind)>| -> Vec<Found> { points.into_iter().map(|(at, kind)| (at, kind, on.clone())).collect() };
    match surface {
        Some(solidcraft_kernel::FaceSurface::Sphere { center, .. } | solidcraft_kernel::FaceSurface::Torus { center, .. }) => {
            return tagged(vec![(center, SnapKind::Centre)]);
        }
        Some(solidcraft_kernel::FaceSurface::Cone { apex, axis, .. }) => return ends_out(axis_ends(apex, axis, &verts), axis, &on),
        _ => {}
    }
    match shape {
        Shape::Round { center, axis, .. } => ends_out(axis_ends(center, axis, &verts), axis, &on),
        Shape::Plane { .. } => {
            let flat = SnapSource { normal: b.body.planar_face(*index).and_then(|p| p.normal().normalized()), ..on.clone() };
            let mut v: Vec<Found> = area_centre(&tris).map(|p| vec![(p, SnapKind::FaceCentre, flat.clone())]).unwrap_or_default();
            v.extend(outline_points(&b.body, *index).into_iter().map(|(at, kind, edge)| (at, kind, SnapSource { edge: Some(edge), ..flat.clone() })));
            v
        }
        _ => Vec::new(),
    }
}

/// A flat face's outline from the body's exact edges: every corner (where one edge ends and another
/// begins, but not where a round edge runs on into the next piece of its circle, nor on a closed
/// circle's seam), the middle of every straight edge and the centre of every round edge, holes
/// included. Each comes with a point inside the edge it belongs to, which finds that edge again.
fn outline_points(body: &Body, face: usize) -> Vec<(Vec3, SnapKind, Vec3)> {
    let topology = body.topology();
    let Some(loops) = topology.face_loops(face) else { return Vec::new() };
    let tol = (body.size() * 1e-7).max(1e-9) * 100.0;
    let mut out = Vec::new();
    let mut left = MAX_OUTLINE_EDGES;
    for l in &loops {
        let TopoLoop::Edges(edges) = l else { continue };
        let edges = &edges[..edges.len().min(left)];
        left -= edges.len();
        let circles: Vec<Option<EdgeCircle>> = edges.iter().map(|&(e, _)| solidcraft_kernel::edge_circle(body, e as usize)).collect();
        for (i, &(edge, forward)) in edges.iter().enumerate() {
            let Some(ends) = topology.edge_vertices(edge as usize) else { continue };
            let Some(c) = body.edge_curve(edge as usize) else { continue };
            let [t0, t1] = c.interval();
            let Some(inside) = c.point((t0 + t1) * 0.5) else { continue };
            match circles.get(i).and_then(Option::as_ref) {
                Some(circle) => out.push((circle.center, SnapKind::Centre, inside)),
                None if matches!(c.kind(), EdgeCurveKind::Line) => {
                    if let (Some(a), Some(b)) = (c.point(t0), c.point(t1)) {
                        out.push((a.lerp(b, 0.5), SnapKind::Middle, inside));
                    }
                }
                None => {}
            }
            // The corner this edge starts from in the loop.
            if ends[0] == ends[1] {
                continue;
            }
            let previous = i.checked_sub(1).unwrap_or(edges.len().saturating_sub(1));
            let runs_on = match (circles.get(previous).and_then(Option::as_ref), circles.get(i).and_then(Option::as_ref)) {
                (Some(a), Some(b)) if previous != i => same_circle(a, b, tol),
                _ => false,
            };
            let start = if forward { ends[0] } else { ends[1] };
            if let (false, Some(p)) = (runs_on, body.vertex_point(start as usize).filter(|p| p.is_finite())) {
                out.push((p, SnapKind::End, inside));
            }
        }
        if left == 0 {
            break;
        }
    }
    out
}

/// Whether two round edges lie on one circle: one circle the kernel split into pieces.
fn same_circle(a: &EdgeCircle, b: &EdgeCircle, tol: f64) -> bool {
    a.center.dist(b.center) <= tol && (a.radius - b.radius).abs() <= tol && a.axis.dot(b.axis).abs() >= 1.0 - 1e-9
}

/// A round face's two end centres (lower along `axis` first), each with the axis pointing out of
/// its end as the normal: the normal of the face a hole opens onto, or of a pin's end.
fn ends_out(ends: Vec<(Vec3, SnapKind)>, axis: UnitVec3, on: &SnapSource) -> Vec<Found> {
    ends.into_iter().zip([-axis.vec(), axis.vec()]).map(|((at, kind), out)| (at, kind, SnapSource { normal: Some(out), ..on.clone() })).collect()
}

/// The points of the axis through `origin` along `axis` level with the face's two ends.
fn axis_ends(origin: Vec3, axis: UnitVec3, verts: &[Vec3]) -> Vec<(Vec3, SnapKind)> {
    let along = || verts.iter().map(|p| (*p - origin).dot(axis));
    let (lo, hi) = (along().fold(f64::INFINITY, f64::min), along().fold(f64::NEG_INFINITY, f64::max));
    if !(lo.is_finite() && hi.is_finite()) {
        return Vec::new();
    }
    vec![(origin + axis * lo, SnapKind::Centre), (origin + axis * hi, SnapKind::Centre)]
}

/// The centre of the area of some triangles.
fn area_centre(tris: &[[Vec3; 3]]) -> Option<Vec3> {
    let (mut sum, mut area) = (Vec3::ZERO, 0.0);
    for [a, b, c] in tris {
        let w = (*b - *a).cross(*c - *a).len() * 0.5;
        sum += (*a + *b + *c) * (w / 3.0);
        area += w;
    }
    (area > 0.0).then(|| sum * (1.0 / area))
}
