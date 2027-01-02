//! Measuring picked geometry (`inspect.measure` with `items`): one item gives its length, area,
//! volume or position, and a round one (circle, arc, cylinder) its diameter and radius, a slot
//! its sizes; two give the minimum and maximum distance between them (with their points), the
//! distance from a round item's centre or axis (see [`super::measure_shape`]) and, where both
//! have a direction (planar faces, straight edges), the angle.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_geom::mesh_distance::TriangleSet;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Mesh, UnitVec3};

use super::measure_shape::{Shape, Slot, add_round, centre_for_picks};
use crate::cut_face::{StandIns, is_stand_in};
use crate::params::bad;
use crate::schema::inspect::{
    EnclosedArea, MEASURE_ITEM_COUNT, MEASURE_MAX_ITEMS, MEASURE_TOO_MANY, MeasureKind, MeasureResult, Measured, MeasuredItems, PartOffsets, Spacing,
    SpacingPattern,
};
use crate::{Result, Sel, Session};
use cad_geom::round_reach::{Reach, on_arc};
use solidcraft_kernel::PathSeg;
use solidcraft_kernel::api::record::brep::{Curve, Frame};
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::curves::{EllipseClosest, EllipseTarget};

/// Geometry of a picked item, as points or triangles.
enum Geo {
    Points(Vec<Vec3>),
    Tris(Vec<[Vec3; 3]>),
}

fn polyline_len(pts: &[Vec3]) -> f64 {
    pts.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// A polyline with extra points so no gap is longer than 1/64 of it.
fn densify(pts: &[Vec3]) -> Vec<Vec3> {
    let step = (polyline_len(pts) / 64.0).max(1e-9);
    let mut out = Vec::new();
    for w in pts.windows(2) {
        let n = ((w[0].dist(w[1]) / step).ceil() as usize).clamp(1, 64);
        for k in 0..n {
            out.push(w[0].lerp(w[1], k as f64 / n as f64));
        }
    }
    out.extend(pts.last().copied());
    out
}

/// How far `point` lies from the polyline `e`.
fn polyline_dist(e: &[Vec3], point: Vec3) -> f64 {
    e.windows(2).map(|w| point.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min)
}

/// The edge of `b`, drawn in `m`, a selection means: by index if it still passes through the point,
/// as drawn or on its own curve, otherwise (or with no index) the nearest. A point on no drawn line
/// goes by the exact curves: two circles nearer each other than their drawn lines lie inside them
/// are told apart.
fn edge_index(b: &solidcraft_doc::ModelBody, m: &Mesh, index: Option<usize>, point: Vec3) -> Option<usize> {
    let tol = m.bounds().diagonal().max(1.0) * 1e-6;
    let exact = |edge: usize| solidcraft_kernel::edge_distance(&b.body, edge, point).ok().flatten();
    if let Some(index) = index
        && let Some(drawn) = m.edges.get(index)
        && (polyline_dist(drawn, point) < tol || exact(index).is_some_and(|d| d < tol))
    {
        return Some(index);
    }
    let drawn: Vec<f64> = m.edges.iter().map(|e| polyline_dist(e, point)).collect();
    let (nearest, off) = drawn.iter().copied().enumerate().min_by(|(_, x), (_, y)| x.total_cmp(y))?;
    if off < tol || b.body.is_mesh() {
        return Some(nearest);
    }
    // A drawn line lies within the display tolerance of its curve: no edge further off is nearer,
    // and an exact distance larger than that allows is a nearest point missed: the drawn one stands.
    let reach = off + 2.0 * b.display_tol();
    let near = drawn.iter().copied().enumerate().filter(|(_, d)| *d <= reach);
    near.map(|(edge, d)| (edge, exact(edge).filter(|x| *x <= d + b.display_tol()).unwrap_or(d)))
        .min_by(|(_, x), (_, y)| x.total_cmp(y))
        .map(|(edge, _)| edge)
}

fn face_tris(m: &Mesh, f: usize) -> Vec<[Vec3; 3]> {
    m.triangles.iter().zip(&m.tri_face).filter(|(_, tf)| **tf as usize == f).filter_map(|(t, _)| m.tri(t)).collect()
}

/// A described item: its geometry, direction (planar face normal, straight edge direction),
/// description and exact shape.
struct Item {
    geo: Geo,
    dir: Option<Vec3>,
    json: Value,
    shape: Shape,
    /// A slot this item is one end of (or the outline of).
    slot: Option<Slot>,
    /// The exact geometry used to find the closest points of two items.
    exact: Option<Exact>,
    /// Which of its own figures were read off the display mesh.
    on_mesh: OnMesh,
}

/// Which figures of a measurement were read off the display mesh of a solid or surface body, not
/// its exact shape. A mesh body's triangles are its geometry, so its figures are never marked.
/// Sketch curves and construction geometry are not looked at: nothing is marked for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct OnMesh {
    pub distance: bool,
    pub center_distance: bool,
    pub max: bool,
    pub angle: bool,
    /// The diameter and radius.
    pub round: bool,
    pub length: bool,
    pub area: bool,
    pub volume: bool,
}

/// A picked item's record edges or faces, whole body, point, bounded sketch line, sketch arc
/// (where a sketch ellipse or spline is measured against it), sketch ellipse (as an ellipse record),
/// sketch spline or conic (as its exact pieces, end to end), or axis, which runs on for ever.
enum Exact {
    Edges { body: String, edges: Vec<usize> },
    Faces { body: String, faces: Vec<usize> },
    Body { body: String },
    Point(Vec3),
    Segment { start: Vec3, end: Vec3 },
    Axis { origin: Vec3, dir: Vec3 },
    Arc { center: Vec3, axis: Vec3, start: Vec3, radius: f64, angle: f64 },
    Ellipse(Curve),
    Path(Vec<PathSeg>),
}

/// The circle through a polyline's points (all on one within `tol`): a fallback for edges the
/// kernel can't name (mesh bodies).
fn fit_circle(pts: &[Vec3], tol: f64) -> Option<(Vec3, UnitVec3, f64)> {
    let n = pts.len().checked_sub(1)?;
    let (a, b, c) = (*pts.first()?, *pts.get(n / 3)?, *pts.get(2 * n / 3)?);
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    if !(w.len2() > u.len2() * v.len2() * 1e-16) {
        return None;
    }
    let center = a + (v * u.len2() - u * v.len2()).cross(w) * (1.0 / (2.0 * w.len2()));
    let axis = w.unit()?;
    let radius = center.dist(a);
    let on = pts.iter().all(|p| (p.dist(center) - radius).abs() <= tol && (*p - center).dot(axis).abs() <= tol);
    (on && radius.is_finite()).then_some((center, axis, radius))
}

/// The round shape of mesh edge `index` of body `b`: from the kernel's exact curve when it
/// is the same edge (its ends on the polyline), else fitted to the polyline's points; and
/// whether it is the exact one.
fn edge_round(b: &solidcraft_doc::ModelBody, m: &Mesh, index: usize, whole: bool) -> Option<(Shape, bool)> {
    edge_round_within(b, m, index, whole, edge_tolerance(m))
}

/// How far a point may lie from an exact curve and still count as on it, for mesh `m`.
fn edge_tolerance(m: &Mesh) -> f64 {
    (m.bounds().diagonal().max(1.0) * 1e-6).max(1e-9)
}

/// [`edge_round`] with the mesh's tolerance already worked out: finding it reads every vertex of
/// the mesh, which a caller going through many edges should do once.
fn edge_round_within(b: &solidcraft_doc::ModelBody, m: &Mesh, index: usize, whole: bool, tol: f64) -> Option<(Shape, bool)> {
    let pts = m.edges.get(index)?;
    let exact = solidcraft_kernel::edge_circle(&b.body, index).filter(|c| {
        let ends = [pts.first(), pts.last()].into_iter().flatten().all(|p| p.dist(c.start).min(p.dist(c.end)) <= tol * 10.0);
        let on = pts.iter().all(|p| (p.dist(c.center) - c.radius).abs() <= tol * 10.0);
        ends && on
    });
    let is_exact = exact.is_some();
    let (center, axis, radius, angle) = match exact {
        Some(c) => (c.center, c.axis, c.radius, if whole { std::f64::consts::TAU } else { c.angle }),
        None => {
            let all: Vec<Vec3> =
                if whole { m.circular_rim(index).iter().filter_map(|&i| m.edges.get(i)).flatten().copied().collect() } else { pts.clone() };
            let (center, axis, radius) = fit_circle(&all, tol * 10.0)?;
            let angle = if whole { std::f64::consts::TAU } else { polyline_len(pts) / radius };
            (center, axis, radius, angle)
        }
    };
    Some((Shape::Round { center, axis, radius, angle, planar: true, lo: 0.0, hi: 0.0 }, is_exact))
}

/// The length of a measured curve: an exact circle's or arc's own (radius times angle, as its
/// circumference and arc length are), else that of the polyline drawn for it, which runs inside
/// a curve (#9086).
fn curve_len(shape: &Shape, exact: bool, polyline: f64) -> f64 {
    match *shape {
        Shape::Round { radius, angle, .. } if exact => radius * angle,
        _ => polyline,
    }
}

/// The length of body edge `index`, drawn as the polyline `pts`: an exact circle's or arc's own
/// ([`curve_len`]), else its exact curve's, as `model.edges` lists it (#25739), when the kernel
/// has the curve and it is the same edge (its ends on the polyline's); else the polyline's, which
/// runs inside a curve. And whether it is the polyline's.
fn body_edge_len(b: &solidcraft_doc::ModelBody, index: usize, pts: &[Vec3], round: Option<(Shape, bool)>, tol: f64) -> (f64, bool) {
    let polyline = polyline_len(pts);
    if let Some((shape @ Shape::Round { .. }, true)) = round {
        return (curve_len(&shape, true, polyline), false);
    }
    let exact = || -> Option<f64> {
        #[cfg(test)]
        crate::tests::exact_edge_lengths::record();
        let edge = b.body.edge_exact(index)?;
        let interval = Some(edge.interval);
        let curve = edge.form.unwrap_or(edge.curve);
        let length = solidcraft_kernel::curves::arc_length(&curve, interval).ok()?;
        let end = |from_end: bool| solidcraft_kernel::curves::point_at_arc_length(&curve, interval, from_end, 0.0).ok().map(|p| Vec3::from(p.point));
        let (start, end) = (end(false)?, end(true)?);
        let ends = [pts.first(), pts.last()].into_iter().flatten().all(|p| p.dist(start).min(p.dist(end)) <= tol * 10.0);
        // A polyline through points of a curve is never longer than the curve.
        (ends && length.is_finite() && length >= polyline - tol).then_some(length)
    };
    exact().map_or((polyline, true), |length| (length, false))
}

/// Points along a circle or arc (`angle` from `start` about `axis`).
fn arc_points(center: Vec3, axis: UnitVec3, start: Vec3, angle: f64) -> Vec<Vec3> {
    let x = start - center;
    let y = axis.cross(x);
    let n = 128;
    (0..=n)
        .map(|i| {
            let t = angle * f64::from(i) / f64::from(n);
            center + x * t.det_cos() + y * t.det_sin()
        })
        .collect()
}

/// The solved sketch holding a picked curve or point: `sketch` when given, else the active
/// sketch, else the last sketch with that id.
pub(super) fn sketch_of<'a>(
    s: &Session,
    st: &'a solidcraft_doc::ModelState,
    sketch: Option<u64>,
    has: impl Fn(&solidcraft_sketch::Sketch) -> bool,
) -> Option<&'a solidcraft_doc::SolvedSketch> {
    if let Some(id) = sketch {
        return st.sketch(id);
    }
    if let Some(ss) = super::sketch_store::active(s).and_then(|id| st.sketch(id)).filter(|ss| has(&ss.sketch)) {
        return Some(ss);
    }
    st.sketches.iter().rev().map(|ss| &**ss).find(|ss| has(&ss.sketch))
}

/// Why a point named in a given sketch (`<sketch id>:<point id>`) isn't there: that sketch is
/// missing or has no point of that id. A point of the same id in another sketch never stands in.
fn missing_point(st: &solidcraft_doc::ModelState, sel: &Sel) -> Option<String> {
    let Sel::SketchPoint { id } = sel else { return None };
    let (sketch, point) = Sel::point_sketch(id)?;
    match st.sketch(sketch) {
        None => Some(format!("no sketch {sketch}")),
        Some(ss) if ss.sketch.point_index(point).is_none() => Some(format!("sketch {sketch} has no point `{point}`")),
        Some(_) => None,
    }
}

/// The kind of a picked free-form sketch curve, so a refusal can name it.
fn freeform_curve(s: &Session, st: &solidcraft_doc::ModelState, sel: &Sel) -> Option<&'static str> {
    use solidcraft_sketch::CurveKind;
    let (ss, id) = match sel {
        Sel::SketchCurve { id, sketch } => (sketch_of(s, st, *sketch, |sk| sk.curve_index(id).is_some())?, id),
        Sel::ExternalSketchCurve { sketch, id } => (sketch_of(s, st, Some(*sketch), |_| true)?, id),
        _ => return None,
    };
    match ss.sketch.curves.get(ss.sketch.curve_index(id)?)?.kind {
        CurveKind::Line { .. } | CurveKind::Circle { .. } | CurveKind::Arc { .. } => None,
        CurveKind::Ellipse { .. } => Some("ellipse"),
        CurveKind::Spline { .. } => Some("spline"),
        CurveKind::Conic { .. } => Some("conic"),
    }
}

/// A sketch curve. A spline or a conic is described only when `measure`: it has no shape a hover
/// ([`shape_of`]) could use.
fn sketch_curve(ss: &solidcraft_doc::SolvedSketch, id: &str, measure: bool) -> Option<Item> {
    use solidcraft_sketch::CurveKind;
    let sk = &ss.sketch;
    let Some(index) = sk.curve_index(id) else { return sketch_wire(sk, id) };
    let c = sk.curves.get(index)?;
    let at = |i: usize| sk.points.get(i).map(|p| ss.plane.to_world(p.pos));
    let normal = ss.plane.normal().unit()?;
    let mut arc_exact = None;
    let (shape, pts) = match c.kind {
        CurveKind::Circle { c, r } => {
            let center = at(c)?;
            let shape = Shape::Round { center, axis: normal, radius: r, angle: std::f64::consts::TAU, planar: true, lo: 0.0, hi: 0.0 };
            (shape, arc_points(center, normal, center + ss.plane.x * r, std::f64::consts::TAU))
        }
        CurveKind::Arc { c, a, b } => {
            let (center, a, b) = (at(c)?, at(a)?, at(b)?);
            let radius = center.dist(a);
            let (x, y) = ((a - center).normalized()?, normal.cross((a - center).normalized()?));
            let mut angle = (b - center).dot(y).det_atan2((b - center).dot(x));
            if angle <= 0.0 {
                angle += std::f64::consts::TAU;
            }
            let shape = Shape::Round { center, axis: normal, radius, angle, planar: true, lo: 0.0, hi: 0.0 };
            arc_exact = Some(Exact::Arc { center, axis: normal.vec(), start: x, radius, angle });
            (shape, arc_points(center, normal, a, angle))
        }
        CurveKind::Line { a, b } => {
            let (a, b) = (at(a)?, at(b)?);
            (Shape::Line { a, b }, densify(&[a, b]))
        }
        // An ellipse measures its exact length, not its drawn polyline's (#21129).
        CurveKind::Ellipse { c, m, r } => {
            let (center, major) = (at(c)?, at(m)?);
            let length = solidcraft_kernel::curves::ellipse_length_in_plane(center.into(), major.into(), (*normal).into(), r).ok()?;
            let pts: Vec<Vec3> = sk.polyline(index).into_iter().map(|p| ss.plane.to_world(p)).collect();
            let json = json!({"type": "sketch_curve", "id": id, "length_mm": length});
            // Its distance to other items is found on the ellipse itself, not on the polyline
            // drawn through it (#22981): the kernel's ellipse query on its record.
            let exact = cad_geom::frame::ellipse_axes(center.into(), major.into(), (*normal).into()).map(|(x_axis, y_axis, major)| {
                Exact::Ellipse(Curve::Ellipse { frame: Frame { origin: center.into(), x_axis, y_axis }, radii: [major, r] })
            });
            return Some(Item { geo: Geo::Points(pts), dir: None, json, shape: Shape::Other, slot: None, exact, on_mesh: OnMesh::default() });
        }
        // The length of the curve itself, not of the polyline drawn for it (#30971).
        CurveKind::Spline { .. } | CurveKind::Conic { .. } if measure => {
            let length = super::sketch::exact_curve_length(sk, index)?;
            let pts: Vec<Vec3> = sk.polyline(index).into_iter().map(|p| ss.plane.to_world(p)).collect();
            let json = json!({"type": "sketch_curve", "id": id, "length_mm": length});
            // Its distance to other items is found on its exact pieces, not on that polyline.
            let exact = super::sketch::exact_curve_path(sk, index, &ss.plane).map(Exact::Path);
            return Some(Item { geo: Geo::Points(pts), dir: None, json, shape: Shape::Other, slot: None, exact, on_mesh: OnMesh::default() });
        }
        _ => return None,
    };
    let mut json = json!({"type": "sketch_curve", "id": id});
    let (dir, exact) = match shape {
        Shape::Line { a, b } => {
            json["length_mm"] = json!(a.dist(b));
            ((b - a).normalized(), Some(Exact::Segment { start: a, end: b }))
        }
        _ => {
            // A sketch's circle or arc is exact.
            json["length_mm"] = json!(curve_len(&shape, true, polyline_len(&pts)));
            add_round(&mut json, &shape);
            (None, arc_exact)
        }
    };
    Some(Item { geo: Geo::Points(pts), dir, json, shape, slot: None, exact, on_mesh: OnMesh::default() })
}

/// 3D curve `w` itself, as its exact spans where it has them: a control point spline's B-spline,
/// a fit point spline's spans, a linked curve held exactly. `None` for a curve known only as
/// points (its polyline is then the curve).
fn wire_spans(w: &solidcraft_sketch::Wire) -> Option<Vec<PathSeg>> {
    if let Some(c) = w.control_curve() {
        solidcraft_kernel::curve_path(&c.curve, c.interval).ok()
    } else if w.fit.len() >= 3 {
        solidcraft_kernel::piece_spans(&solidcraft_kernel::PointPiece::Spline { fit: w.fit.clone(), reversed: false }).ok()?
    } else if !w.exact.is_empty() {
        let mut all = Vec::new();
        for c in &w.exact {
            all.extend(solidcraft_kernel::curve_path(&c.curve, c.interval).ok()?);
        }
        Some(all)
    } else {
        None
    }
}

/// A curve drawn in a 3D sketch, or a linked 3D curve (a wire, #14051), whose points are in world
/// coordinates: a line measures as a line, an exact arc as its circle, and any other curve along
/// its points. A single point is not a curve.
fn sketch_wire(sk: &solidcraft_sketch::Sketch, id: &str) -> Option<Item> {
    let w = sk.wires.get(sk.wire_index(id)?)?;
    let mut json = json!({"type": "sketch_curve", "id": id});
    if let Some(arc) = w.arc {
        let axis = arc.normal.unit()?;
        let (x, y) = ((arc.start - arc.center).normalized()?, axis.cross((arc.start - arc.center).normalized()?));
        let mut angle = (arc.end - arc.center).dot(y).det_atan2((arc.end - arc.center).dot(x));
        if angle <= 0.0 {
            angle += std::f64::consts::TAU;
        }
        let shape = Shape::Round { center: arc.center, axis, radius: arc.radius, angle, planar: true, lo: 0.0, hi: 0.0 };
        json["length_mm"] = json!(curve_len(&shape, true, 0.0));
        add_round(&mut json, &shape);
        let pts = arc_points(arc.center, axis, arc.start, angle);
        let exact = Some(Exact::Arc { center: arc.center, axis: axis.vec(), start: x, radius: arc.radius, angle });
        return Some(Item { geo: Geo::Points(pts), dir: None, json, shape, slot: None, exact, on_mesh: OnMesh::default() });
    }
    match w.pts.as_slice() {
        [] | [_] => None,
        [a, b] => {
            json["length_mm"] = json!(a.dist(*b));
            // A linked curve can have only two display samples. Only a drawn line's
            // defining points identify the segment to measure on the exact face.
            let exact = match w.fit.as_slice() {
                [start, end] if w.link.is_none() && w.exact.is_empty() && w.control.is_none() => Some(Exact::Segment { start: *start, end: *end }),
                _ => None,
            };
            Some(Item {
                geo: Geo::Points(densify(&[*a, *b])),
                dir: (*b - *a).normalized(),
                json,
                shape: Shape::Line { a: *a, b: *b },
                slot: None,
                exact,
                on_mesh: OnMesh::default(),
            })
        }
        pts => {
            // A spline measures along its own curve, not along the polyline drawn for it, which
            // runs inside it.
            let spans = wire_spans(w);
            let length = spans.as_ref().and_then(|spans| spans.iter().map(PathSeg::length).sum::<Option<f64>>()).filter(|l| *l > 0.0);
            json["length_mm"] = json!(length.unwrap_or_else(|| polyline_len(pts)));
            let exact = spans.map(Exact::Path);
            Some(Item { geo: Geo::Points(pts.to_vec()), dir: None, json, shape: Shape::Other, slot: None, exact, on_mesh: OnMesh::default() })
        }
    }
}

/// A profile (closed region of a sketch): its area, and when it is a circle or a slot, its
/// sizes.
fn profile(ss: &solidcraft_doc::SolvedSketch, index: usize) -> Option<Item> {
    use cad_values::{Seg2, Vec2};
    let pr = ss.profiles.get(index)?;
    let outline: Vec<Vec3> = pr.region.outer.polyline(1e-3).iter().map(|p| ss.plane.to_world(*p)).collect();
    let mut json = json!({"type": "profile", "area_mm2": pr.region.area()});
    let normal = ss.plane.normal().unit()?;
    // Arcs about one centre merge (a circle is two halves); straight pieces stay as they are.
    let mut arcs: Vec<(Vec2, f64, f64)> = Vec::new();
    let mut lines: Vec<(Vec2, Vec2)> = Vec::new();
    let mut other = !pr.region.holes.is_empty();
    for seg in &pr.region.outer.segs {
        match *seg {
            Seg2::Arc { center, radius, sweep, .. } => {
                match arcs.iter_mut().find(|(c, r, _)| c.dist(center) <= 1e-6 * (1.0 + radius) && (r - radius).abs() <= 1e-6 * (1.0 + radius)) {
                    Some(a) => a.2 += sweep,
                    None => arcs.push((center, radius, sweep)),
                }
            }
            Seg2::Line { a, b } => lines.push((a, b)),
            _ => other = true,
        }
    }
    let mut shape = Shape::Other;
    let mut slot = None;
    if !other {
        if let ([(c, r, sweep)], []) = (arcs.as_slice(), lines.as_slice())
            && (sweep.abs() - std::f64::consts::TAU).abs() < 1e-6
        {
            shape = Shape::Round {
                center: ss.plane.to_world(*c),
                axis: normal,
                radius: *r,
                angle: std::f64::consts::TAU,
                planar: true,
                lo: 0.0,
                hi: 0.0,
            };
            add_round(&mut json, &shape);
        } else if let Some((a, b, r)) = super::measure_shape::slot_outline(&arcs, &lines) {
            let s = Slot { width: 2.0 * r, centres: (ss.plane.to_world(a), ss.plane.to_world(b)) };
            json["slot"] = s.json();
            slot = Some(s);
        }
    }
    let planar = Some(*normal);
    let geo = Geo::Points(densify(&outline));
    let shape = if matches!(shape, Shape::Other) { Shape::Plane { point: ss.plane.origin, normal } } else { shape };
    Some(Item { geo, dir: planar, json, shape, slot, exact: None, on_mesh: OnMesh::default() })
}

/// A slot this cylindrical face is one end of, from the surfaces of the body's other faces and the
/// exact edges around them. `pts` are points of the picked face.
pub(crate) fn face_slot(b: &solidcraft_doc::ModelBody, shape: &Shape, pts: &[Vec3]) -> Option<Slot> {
    let Shape::Round { radius, .. } = *shape else { return None };
    let faces = b.body.face_count();
    if faces > 4000 {
        return None;
    }
    let surfaces: Vec<(usize, solidcraft_kernel::FaceSurface)> = (0..faces).filter_map(|i| Some((i, face_surface_of(b, i)?))).collect();
    let query = std::cell::LazyCell::new(|| solidcraft_kernel::query::Query::of(&b.body));
    // Within a thousandth of the radius, points along an arc are at most 0.09 rad apart: close enough
    // for a whole turn to count as one.
    let border = |face: usize| {
        let loops = query.face_loops(face).unwrap_or_default();
        let edges = loops.iter().filter_map(|l| if let TopoLoop::Edges(edges) = l { Some(edges) } else { None }).flatten();
        edges.filter_map(|(edge, _)| query.edge_points(*edge as usize, radius * 1e-3)).flatten().map(|(_, p)| p).collect()
    };
    super::measure_shape::slot_from_faces(shape, pts, &surfaces, border)
}

/// The surface face `index` of `b` lies on.
pub(crate) fn face_surface_of(b: &solidcraft_doc::ModelBody, index: usize) -> Option<solidcraft_kernel::FaceSurface> {
    #[cfg(test)]
    SURFACES_READ.with(|n| n.set(n.get() + 1));
    solidcraft_kernel::face_surface(&b.body, index)
}

#[cfg(test)]
thread_local! {
    /// How many faces' surfaces this thread read ([`face_surface_of`]).
    static SURFACES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `sel` in the placed model `st`.
fn describe(s: &Session, st: &solidcraft_doc::ModelState, sel: &Sel) -> Option<Item> {
    describe_as(s, st, sel, true)
}

/// [`describe`], with an edge's length, a face's area, perimeter and the slot it ends only when
/// `measure`: finding the slot reads the surface of every face of the body.
fn describe_as(s: &Session, st: &solidcraft_doc::ModelState, sel: &Sel, measure: bool) -> Option<Item> {
    match sel {
        Sel::Plane { name, feature } => {
            let (point, normal) = plane_named(s, name, *feature)?;
            Some(Item {
                geo: Geo::Points(vec![point]),
                dir: Some(normal),
                json: json!({"type": "plane", "point": point, "normal": normal}),
                shape: Shape::Plane { point, normal: UnitVec3::new(normal)? },
                slot: None,
                exact: None,
                on_mesh: OnMesh::default(),
            })
        }
        Sel::Axis { name, feature } => {
            let (origin, dir) = axis_named(s, name, *feature)?;
            let (a, b) = (origin - dir * 1e6, origin + dir * 1e6);
            Some(Item {
                geo: Geo::Points(vec![origin, a, b]),
                dir: Some(dir),
                json: json!({"type": "axis", "origin": origin, "direction": dir}),
                shape: Shape::Line { a, b },
                slot: None,
                exact: Some(Exact::Axis { origin, dir }),
                on_mesh: OnMesh::default(),
            })
        }
        Sel::ConstructionPoint { name, feature } => {
            let p = construction_point_at(s, name, *feature)?;
            Some(Item {
                geo: Geo::Points(vec![p]),
                dir: None,
                json: json!({"type": "point", "position": p}),
                shape: Shape::Point(p),
                slot: None,
                exact: Some(Exact::Point(p)),
                on_mesh: OnMesh::default(),
            })
        }
        Sel::Vertex { point, .. } => Some(Item {
            geo: Geo::Points(vec![*point]),
            dir: None,
            json: json!({"type": "vertex", "position": point}),
            shape: Shape::Point(*point),
            slot: None,
            exact: Some(Exact::Point(*point)),
            on_mesh: OnMesh::default(),
        }),
        Sel::PointCloudPoint { cloud, index, point } => Some(Item {
            geo: Geo::Points(vec![*point]),
            dir: None,
            json: json!({"type": "point", "cloud": cloud, "point_index": index, "position": point}),
            shape: Shape::Point(*point),
            slot: None,
            exact: Some(Exact::Point(*point)),
            on_mesh: OnMesh::default(),
        }),
        Sel::Edge { body, index, point } => {
            let b = st.body(body)?;
            let m = b.mesh();
            let index = if is_stand_in(body) { *index } else { edge_index(b, &m, Some(*index), *point)? };
            let pts = m.edges.get(index)?;
            let rim = m.circular_rim(index);
            if rim.len() > 1 {
                let pieces: Vec<&Vec<Vec3>> = rim.iter().filter_map(|&i| m.edges.get(i)).collect();
                let len: f64 = pieces.iter().map(|p| polyline_len(p)).sum();
                let points = pieces.iter().flat_map(|p| densify(p)).collect();
                let (shape, exact) = edge_round(b, &m, index, true).unwrap_or((Shape::Other, false));
                let mut json = json!({"type": "edge", "length_mm": curve_len(&shape, exact, len)});
                add_round(&mut json, &shape);
                let fitted = !exact && !b.body.is_mesh();
                let on_mesh = OnMesh { angle: fitted, round: fitted, length: fitted, ..OnMesh::default() };
                let exact = Some(Exact::Edges { body: body.clone(), edges: rim.clone() });
                return Some(Item { geo: Geo::Points(points), dir: None, json, shape, slot: None, exact, on_mesh });
            }
            let (a, z) = (*pts.first()?, *pts.last()?);
            let straight = (z - a).normalized().filter(|d| pts.iter().all(|p| (*p - a).cross(*d).len() < 1e-6 * (1.0 + a.dist(z))));
            let (shape, exact) = match straight {
                Some(_) => (Shape::Line { a, b: z }, false),
                None => edge_round(b, &m, index, false).unwrap_or((Shape::Other, false)),
            };
            // A straight edge's polyline is the edge.
            let (length, drawn) = match straight {
                Some(_) => (polyline_len(pts), false),
                None if measure => body_edge_len(b, index, pts, Some((shape, exact)), edge_tolerance(&m)),
                None => (0.0, false),
            };
            let mut json = json!({"type": "edge", "length_mm": length});
            add_round(&mut json, &shape);
            let solid = !b.body.is_mesh();
            let fitted = solid && straight.is_none() && !exact;
            let on_mesh = OnMesh { angle: fitted, round: fitted, length: solid && drawn, ..OnMesh::default() };
            let exact = Some(Exact::Edges { body: body.clone(), edges: vec![index] });
            Some(Item { geo: Geo::Points(densify(pts)), dir: straight, json, shape, slot: None, exact, on_mesh })
        }
        Sel::Face { body, index, .. } => {
            let b = st.body(body)?;
            let m = b.mesh();
            let patch = m.surface_patch(*index);
            let tris = patch.iter().flat_map(|f| face_tris(&m, *f)).collect::<Vec<_>>();
            let on_mesh: f64 = tris.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).len() * 0.5).sum();
            // A face is measured on the surface it lies on and the exact edges around it, not
            // on the triangles of the display mesh, which run inside every curve: a curved
            // face's and a round hole's alike.
            let exact_area = if measure { super::measure_exact::patch_area(&b.body, &m, &patch) } else { None };
            let area = exact_area.unwrap_or(on_mesh);
            let normals: Vec<UnitVec3> = tris.iter().filter_map(|[a, b, c]| (*b - *a).cross(*c - *a).unit()).collect();
            let planar = normals.first().copied().filter(|n0| normals.iter().all(|n| n.dot(*n0) > 1.0 - 1e-6));
            let mut json = json!({"type": "face", "area_mm2": area, "planar": planar.is_some()});
            // Each border edge counts for what Measure shows for that edge on its own.
            let tol = edge_tolerance(&m);
            let edge_len = |edge: usize| {
                let pts = m.edges.get(edge).map_or(&[][..], Vec::as_slice);
                body_edge_len(b, edge, pts, edge_round_within(b, &m, edge, false, tol), tol).0
            };
            // The exact length of a spline edge is worked out step by step along it: only for a Measure
            // that shows it. A drag in Assemble mode reads every face here for its points (#35177).
            let perimeter = measure.then(|| super::measure_exact::patch_perimeter(&m, &patch, planar.is_some(), edge_len)).flatten();
            if let Some(perimeter) = perimeter {
                json["perimeter_mm"] = json!(perimeter.total);
                if let Some((outer, inner)) = perimeter.outer_inner {
                    json["outer_perimeter_mm"] = json!(outer);
                    json["inner_perimeter_mm"] = json!(inner);
                }
            }
            // A flat round end has the size of the circle around it (#37720). It stays a plane: a
            // distance to it is still measured from the face, not from its centre.
            if measure && planar.is_some() {
                let circle = |edge: usize| match edge_round_within(b, &m, edge, false, tol)? {
                    (Shape::Round { center, radius, angle, .. }, true) => Some((center, radius, angle)),
                    _ => None,
                };
                if let Some(radius) = super::measure_exact::patch_circle(&m, &patch, tol * 10.0, circle) {
                    json["diameter"] = json!(2.0 * radius);
                    json["radius"] = json!(radius);
                }
            }
            let verts: Vec<Vec3> = tris.iter().flat_map(|t| t.iter().copied()).collect();
            let surface = face_surface_of(b, *index);
            let shape = match surface {
                Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius }) => {
                    super::measure_shape::cylinder(origin, axis, radius, &verts).unwrap_or(Shape::Other)
                }
                Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) if planar.is_some() => Shape::Plane { point, normal },
                None => match (planar, verts.first()) {
                    (Some(normal), Some(point)) => Shape::Plane { point: *point, normal },
                    _ => Shape::Other,
                },
                _ => Shape::Other,
            };
            add_round(&mut json, &shape);
            super::measure_shape::add_curved(&mut json, surface);
            // A spline can have circular sections without being a torus (#39938).
            // Leave its shape, picks and exact distance queries alone.
            if measure
                && surface.is_none()
                && patch.len() == 1
                && let Some(radius) = solidcraft_kernel::spline_round_radius(&b.body, *index, tol)
            {
                json["radius"] = json!(radius);
            }
            let slot = if measure && matches!(shape, Shape::Round { .. }) && !shape.full() { face_slot(b, &shape, &verts) } else { None };
            if let Some(sl) = &slot {
                json["slot"] = sl.json();
            }
            let solid = !b.body.is_mesh();
            let flat = matches!(surface, Some(solidcraft_kernel::FaceSurface::Plane { .. }));
            // A round face's radius is its surface's; the angle it covers is that of its mesh.
            let marks = OnMesh { angle: solid && !flat, area: solid && exact_area.is_none(), ..OnMesh::default() };
            let exact = Some(Exact::Faces { body: body.clone(), faces: patch.clone() });
            Some(Item { geo: Geo::Tris(tris), dir: planar.map(Vec3::from), json, shape, slot, exact, on_mesh: marks })
        }
        Sel::Body { name } => {
            let body = st.body(name)?;
            let closed = body.is_closed();
            let m = body.mesh();
            let tris: Vec<[Vec3; 3]> = m.triangles.iter().filter_map(|t| m.tri(t)).collect();
            let definitions = s.model.state();
            let perforated = definitions.surface_sheets.iter().any(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty());
            // The body's exact volume, as the body list of `inspect.measure` gives it (#9086), not
            // the display mesh's, which runs inside every curved face. A perforated sheet has no
            // other volume; any other body the kernel cannot measure keeps its mesh's, so a
            // selection of it is still described.
            let (v, drawn) = match super::inspect::measure_body(body, Some(&definitions)) {
                Ok(measured) => (measured.volume, false),
                Err(_) if !perforated => (m.measure().volume, !body.body.is_mesh()),
                Err(_) => return None,
            };
            let exact = Some(Exact::Body { body: name.clone() });
            Some(Item {
                geo: Geo::Tris(tris),
                dir: None,
                json: json!({"type": "body", "name": name, "closed": closed, "volume_mm3": closed.then_some(v)}),
                shape: Shape::Other,
                slot: None,
                exact,
                on_mesh: OnMesh { volume: drawn, ..OnMesh::default() },
            })
        }
        Sel::SketchCurve { id, sketch } => {
            sketch_curve(sketch_of(s, st, *sketch, |sk| sk.curve_index(id).is_some() || sk.wire_index(id).is_some())?, id, measure)
        }
        Sel::ExternalSketchCurve { sketch, id } => sketch_curve(sketch_of(s, st, Some(*sketch), |_| true)?, id, measure),
        Sel::SketchPoint { id } | Sel::ExternalSketchPoint { id, .. } => {
            let given = match sel {
                Sel::ExternalSketchPoint { sketch, .. } => Some(*sketch),
                _ => None,
            };
            // "<sketch id>:<point id>" names a point of any sketch.
            let (given, id) = match id.split_once(':').and_then(|(k, p)| Some((k.parse::<u64>().ok()?, p))) {
                Some((k, p)) if given.is_none() => (Some(k), p),
                _ => (given, id.as_str()),
            };
            let ss = sketch_of(s, st, given, |sk| sk.point_index(id).is_some())?;
            let p = ss.plane.to_world(ss.sketch.points.get(ss.sketch.point_index(id)?)?.pos);
            Some(Item {
                geo: Geo::Points(vec![p]),
                dir: None,
                json: json!({"type": "sketch_point", "id": id, "position": p}),
                shape: Shape::Point(p),
                slot: None,
                exact: None,
                on_mesh: OnMesh::default(),
            })
        }
        Sel::Profile { sketch, index } => profile(st.sketch(*sketch)?, *index),
        _ => None,
    }
}

/// A picked item's exact shape with its points (an edge's polyline) and triangles (a face's),
/// as Measure sees it: what [`crate::snap`] takes an item's centres, middle and ends from. A
/// hover asks for it, so nothing is measured on the item (#30787).
pub(crate) fn shape_of(s: &Session, sel: &Sel) -> Option<(Shape, Vec<Vec3>, Vec<[Vec3; 3]>)> {
    let world = s.world_state().ok()?;
    let item = describe_as(s, &world, sel, false)?;
    Some(match item.geo {
        Geo::Points(p) => (item.shape, p, Vec::new()),
        Geo::Tris(t) => (item.shape, Vec::new(), t),
    })
}

/// How many faces' surfaces this thread has read.
#[cfg(test)]
pub(crate) fn surfaces_read() -> usize {
    SURFACES_READ.with(std::cell::Cell::get)
}

/// A picked item's shape, points and triangles as a measurement of it finds them: what
/// [`shape_of`] must give with nothing measured.
#[cfg(test)]
pub(crate) fn measured_shape(s: &Session, sel: &Sel) -> Option<(Shape, Vec<Vec3>, Vec<[Vec3; 3]>)> {
    let world = s.world_state().ok()?;
    let item = describe(s, &world, sel)?;
    Some(match item.geo {
        Geo::Points(p) => (item.shape, p, Vec::new()),
        Geo::Tris(t) => (item.shape, Vec::new(), t),
    })
}

/// What `selection.get` reports of a picked item beyond its identity: the measurement
/// `inspect.measure` gives it (length, area, volume, radius…), its direction where it has one
/// (a planar face's normal, a straight edge's direction) and, for an edge, whether it is a line,
/// a circle, an arc or another curve.
pub(super) fn resolve(s: &Session, st: &std::sync::Arc<solidcraft_doc::ModelState>, sel: &Sel) -> Option<(Value, Option<Vec3>)> {
    if sel.cut().is_some() {
        let mut cuts = StandIns::new(st.clone());
        let face = cuts.stand_in(s, sel.clone()).ok()?;
        return resolve(s, &cuts.world(), &face);
    }
    let item = describe(s, st, sel)?;
    let mut json = item.json;
    if matches!(sel, Sel::Edge { .. }) {
        json["curve"] = match item.shape {
            Shape::Line { .. } => json!("line"),
            Shape::Round { .. } => json.get("round").cloned().unwrap_or_else(|| json!("arc")),
            _ => json!("other"),
        };
    }
    Some((json, item.dir))
}

fn sample<T: Copy>(v: &[T], max: usize) -> Vec<T> {
    let step = v.len().div_ceil(max).max(1);
    v.iter().step_by(step).copied().collect()
}

/// An origin plane (XY, XZ, YZ) or a construction plane's point and normal.
pub(super) fn plane_named(s: &Session, name: &str, feature: Option<u64>) -> Option<(Vec3, Vec3)> {
    match (name, feature) {
        ("XY", None) => Some((Vec3::ZERO, Vec3::Z)),
        ("XZ", None) => Some((Vec3::ZERO, Vec3::Y)),
        ("YZ", None) => Some((Vec3::ZERO, Vec3::X)),
        // The construction plane picked, by its id: another can share its name (#28984).
        _ => crate::view::construction_planes(s)
            .into_iter()
            .find(|(f, n, _)| feature.map_or(n == name, |id| *f == id))
            .map(|(_, _, p)| (p.origin, p.x.cross(p.y))),
    }
}

/// Where a construction point pick sits: the picked feature by its id (another can share its
/// name, #28984), else a component origin's point or a construction point by name.
pub(super) fn construction_point_at(s: &Session, name: &str, feature: Option<u64>) -> Option<Vec3> {
    if let Some(id) = feature {
        return crate::view::construction_points(s).into_iter().find(|(f, ..)| *f == id).map(|(_, _, p)| p);
    }
    s.origin_point(name).or_else(|| crate::view::construction_points(s).into_iter().find(|(_, n, _)| n == name).map(|(_, _, p)| p))
}

/// An origin axis (X, Y, Z) or a construction axis's point and unit direction.
pub(super) fn axis_named(s: &Session, name: &str, feature: Option<u64>) -> Option<(Vec3, Vec3)> {
    match (name, feature) {
        // The construction axis picked, by its id: another can share its name (#28984).
        (_, Some(id)) => crate::view::construction_axes(s).into_iter().find(|(f, ..)| *f == id).map(|(_, _, origin, dir)| (origin, dir)),
        ("X", None) => Some((Vec3::ZERO, Vec3::X)),
        ("Y", None) => Some((Vec3::ZERO, Vec3::Y)),
        ("Z", None) => Some((Vec3::ZERO, Vec3::Z)),
        _ => crate::view::construction_axes(s).into_iter().find(|(_, n, _, _)| n == name).map(|(_, _, origin, dir)| (origin, dir)),
    }
}

/// The closest points of a datum plane and another item, which its sampled point can't give:
/// the plane runs on for ever. `anchor` is a point of `a` to measure from where any point would
/// do (two parallel planes); `unbounded` says whether `a` and `b` run on for ever (datum planes
/// and axes) rather than ending (faces and edges). A face's plane gives nothing here: the face
/// ends, and [`closest`] measures it.
fn exact_min(a: &Shape, b: &Shape, anchor: Option<Vec3>, unbounded: (bool, bool)) -> Option<(f64, Vec3, Vec3)> {
    use Shape::*;
    // From an item to a plane that runs on for ever: a segment that crosses it, or an axis not
    // parallel to it, meets it; a segment that doesn't comes nearest at its nearer end. An axis
    // is drawn as a segment with ends far out, which it runs on past.
    let to_plane = |x: &Shape, point: Vec3, normal: UnitVec3, x_runs_on: bool| {
        let n = normal.vec();
        let (p, q) = match *x {
            Point(p) => (p, p),
            Line { a, b } => (a, b),
            _ => return None,
        };
        let (hp, hq) = ((p - point).dot(n), (q - point).dot(n));
        // An axis within 1e-6 rad of the plane (as `measure_shape::parallel` counts it) is
        // parallel: its ends' heights then differ only by rounding.
        let crosses = if x_runs_on { (hp - hq).abs() > 1e-6 * p.dist(q) } else { hp * hq <= 0.0 && hp != hq };
        if crosses {
            let x = p.lerp(q, hp / (hp - hq));
            return Some((0.0, x, x));
        }
        let (p, h) = if hq.abs() < hp.abs() { (q, hq) } else { (p, hp) };
        Some((h.abs(), p, p - n * h))
    };
    match (a, b) {
        (Plane { point: p1, normal: n1 }, Plane { point: p2, normal: n2 }) if unbounded.0 || unbounded.1 => {
            super::measure_shape::plane_plane(*p1, *n1, *p2, *n2, anchor.unwrap_or(*p1), unbounded.0 && unbounded.1)
        }
        (Plane { point, normal }, x) if unbounded.0 => to_plane(x, *point, *normal, unbounded.1).map(|(d, p, q)| (d, q, p)),
        (x, Plane { point, normal }) if unbounded.1 => to_plane(x, *point, *normal, unbounded.0),
        _ => None,
    }
}

/// The gap between a datum plane, which runs on for ever, and another item: 0 where the item
/// meets it, else the height of its nearest point. Returns the distance, the point on the plane,
/// the point on the item, and whether the answer is exact. A body is measured on its exact
/// surfaces, and a mesh body's triangles are its geometry; anything else is read off the display
/// mesh.
fn gap_to_datum_plane(st: &solidcraft_doc::ModelState, plane: &Item, other: &Item) -> Option<(f64, Vec3, Vec3, bool)> {
    let Shape::Plane { point, normal } = plane.shape else { return None };
    let normal = normal.vec();
    let body = match &other.exact {
        Some(Exact::Body { body } | Exact::Faces { body, .. } | Exact::Edges { body, .. }) => st.body(body),
        _ => None,
    };
    let mesh_body = body.is_some_and(|b| b.body.is_mesh());
    if let (Some(Exact::Body { .. }), Some(b), false) = (&other.exact, body, mesh_body)
        && let Some((d, p, q)) = body_gap_to_plane(&b.body, point, normal)
    {
        return Some((d, p, q, true));
    }
    let found = match &other.geo {
        Geo::Points(p) => {
            let segments = p.iter().zip(p.iter().skip(1).chain(p.last())).map(|(&a, &b)| [a, b, b]);
            cad_geom::plane_geom::gap_to_plane(point, normal, segments)
        }
        Geo::Tris(t) => cad_geom::plane_geom::gap_to_plane(point, normal, t.iter().copied()),
    };
    found.map(|(d, p, q)| (d, p, q, mesh_body))
}

/// [`gap_to_datum_plane`] of a B-rep body, on its exact surfaces: each of its separate pieces
/// reaches from one level above the plane to another, and the nearest piece gives the gap.
/// `None` where the kernel can't say, or finds no point of the body that far from the plane.
fn body_gap_to_plane(body: &solidcraft_kernel::Body, point: Vec3, normal: Vec3) -> Option<(f64, Vec3, Vec3)> {
    let mut nearest: Option<(f64, f64, solidcraft_kernel::Body)> = None;
    for lump in body.lumps().ok()? {
        let [low, high] = solidcraft_kernel::levels_along_direction(&lump, point, normal).ok()?;
        let (d, side) = cad_geom::plane_geom::gap_of_levels(low, high);
        if nearest.as_ref().is_none_or(|(best, ..)| d < *best) {
            nearest = Some((d, side, lump));
        }
    }
    let (d, side, lump) = nearest?;
    let faces: Vec<usize> = (0..lump.face_count()).collect();
    let closest = |p: Vec3| {
        let found = solidcraft_kernel::point_closest(p, &lump, solidcraft_kernel::Members::Faces(&faces));
        found.ok().flatten().map(|c| c.to)
    };
    let bounds = lump.exact_bounds().ok()?;
    let bounds = (bounds.min, bounds.max);
    if side == 0.0 {
        // The levels are exact, so the body meets the plane; the point is where its surface does.
        let x = cad_geom::plane_geom::point_on_both_in_box(point, normal, bounds, closest)?;
        return Some((0.0, x, x));
    }
    let toward = normal * side;
    let x = cad_geom::plane_geom::lowest_point_in_box(point, toward, bounds, d, closest)?;
    let (height, on_plane, on_body) = cad_geom::plane_geom::gap_to_plane(point, toward, [[x, x, x]])?;
    ((height - d).abs() <= 1e-6).then_some((d, on_plane, on_body))
}

/// How far another item reaches from a datum plane, which runs on for ever: the height of its
/// farthest point on either side. Returns the distance, the point on the plane and the point on
/// the item. A body is searched on its exact surfaces; anything else is read off the display mesh.
fn farthest_from_datum_plane(st: &solidcraft_doc::ModelState, plane: &Item, other: &Item) -> Option<(f64, Vec3, Vec3)> {
    let Shape::Plane { point, normal } = plane.shape else { return None };
    let normal = normal.vec();
    if let Some(Exact::Body { body }) = &other.exact
        && let Some(b) = st.body(body).filter(|b| !b.body.is_mesh())
        && let Some(found) = body_farthest_from_plane(&b.body, point, normal)
    {
        return Some(found);
    }
    match &other.geo {
        Geo::Points(p) => cad_geom::plane_geom::farthest_from_plane(point, normal, p.iter().copied()),
        Geo::Tris(t) => cad_geom::plane_geom::farthest_from_plane(point, normal, t.iter().flatten().copied()),
    }
}

/// [`farthest_from_datum_plane`] of a B-rep body, on its exact surfaces: the farthest of its
/// separate pieces. `None` where the kernel can't say, or finds no point of a piece that far off.
fn body_farthest_from_plane(body: &solidcraft_kernel::Body, point: Vec3, normal: Vec3) -> Option<(f64, Vec3, Vec3)> {
    let mut farthest: Option<(f64, [f64; 2], solidcraft_kernel::Body)> = None;
    for lump in body.lumps().ok()? {
        let [low, high] = solidcraft_kernel::levels_along_direction(&lump, point, normal).ok()?;
        let d = low.abs().max(high.abs());
        if farthest.as_ref().is_none_or(|(best, ..)| d > *best) {
            farthest = Some((d, [low, high], lump));
        }
    }
    let (d, [low, high], lump) = farthest?;
    let faces: Vec<usize> = (0..lump.face_count()).collect();
    let closest = |p: Vec3| {
        let found = solidcraft_kernel::point_closest(p, &lump, solidcraft_kernel::Members::Faces(&faces));
        found.ok().flatten().map(|c| c.to)
    };
    let bounds = lump.exact_bounds().ok()?;
    let found = cad_geom::plane_geom::farthest_from_plane_in_box(point, normal, (bounds.min, bounds.max), (low, high), closest)?;
    ((found.0 - d).abs() <= 1e-6).then_some(found)
}

/// How short of a full turn a round item without an arc's ends may be and still be measured
/// as its whole circle: rounding only. [`Shape::full`]'s 1e-3 rad would let an
/// arc whose missing piece is where the circle comes nearest read the whole circle's distance.
const WHOLE_CIRCLE_SLACK: f64 = 1e-9;

/// How far (mm) from a face or an edge a point worked out on its whole circle, cylinder or plane may
/// lie and still be on it: the rounding of a body's stored numbers.
const ON_ITEM: f64 = 1e-6;

/// Whether `p`, a point of the circle, cylinder or plane that `item`, picked as `sel`, is part of,
/// is a point of the item: an arc and a face end, and a cylinder's wall can be slotted or drilled
/// where the whole one comes nearest. Body faces and edges are asked of the kernel, as they are trimmed.
fn on_item(st: &solidcraft_doc::ModelState, sel: &Sel, item: &Item, p: Vec3) -> bool {
    let near = |body: &str, to: solidcraft_kernel::Members<'_>| {
        let b = st.body(body)?;
        solidcraft_kernel::point_closest(p, &b.body, to).ok().flatten().map(|c| c.distance <= ON_ITEM)
    };
    match (&item.exact, item.shape) {
        (_, Shape::Round { angle, planar: true, .. }) if angle >= std::f64::consts::TAU - WHOLE_CIRCLE_SLACK => true,
        (Some(Exact::Arc { center, axis, start, angle, .. }), _) => on_arc(*center, *axis, *start, *angle, p),
        (Some(Exact::Faces { body, faces }), Shape::Round { .. } | Shape::Plane { .. }) => {
            // A mesh body's triangles are its geometry.
            near(body, solidcraft_kernel::Members::Faces(faces)).unwrap_or_else(|| {
                let point = TriangleSet::new(&Mesh { positions: vec![p; 3], triangles: vec![[0, 1, 2]], ..Mesh::default() });
                triangle_set(item).closest(&point, ON_ITEM).is_some()
            })
        }
        (Some(Exact::Edges { body, edges }), Shape::Round { .. }) => {
            // A mesh body's edge is drawn inside its circle: all of the circle counts if it closes.
            near(body, solidcraft_kernel::Members::Edges(edges)).unwrap_or_else(|| match &item.geo {
                Geo::Points(drawn) => drawn.first().zip(drawn.last()).is_some_and(|(a, z)| a.dist(*z) <= ON_ITEM),
                Geo::Tris(_) => false,
            })
        }
        (None, Shape::Plane { .. }) => match sel {
            Sel::Profile { sketch, index } => st.sketch(*sketch).and_then(|ss| Some((ss, ss.profiles.get(*index)?))).is_some_and(|(ss, pr)| {
                let on_outline = |pts: Vec<cad_values::Vec2>| {
                    let mut pts: Vec<Vec3> = pts.into_iter().map(|q| ss.plane.to_world(q)).collect();
                    pts.extend(pts.first().copied());
                    polyline_dist(&pts, p) <= ON_ITEM
                };
                pr.region.contains(ss.plane.to_local(p)) || pr.region.loops().any(|l| on_outline(l.polyline(1e-3).iter().copied().collect()))
            }),
            // A datum plane runs on for ever.
            _ => true,
        },
        // Points, and lines and edges measured between their ends.
        _ => true,
    }
}

/// What a sketch ellipse or spline is measured against exactly, short of a body: a point, a
/// straight line, a sketch arc, a whole planar circle, a datum plane or another ellipse. `None` for
/// anything else (a face, a body, an edge arc whose ends it doesn't have).
fn ellipse_target(item: &Item, unbounded: bool) -> Option<EllipseTarget> {
    match &item.exact {
        Some(Exact::Ellipse(e)) => return Some(EllipseTarget::Ellipse { curve: e.clone() }),
        Some(Exact::Arc { center, axis, start, radius, angle }) => {
            return Some(EllipseTarget::Arc {
                center: (*center).into(),
                normal: (*axis).into(),
                start: (*start).into(),
                radius: *radius,
                angle: *angle,
            });
        }
        _ => {}
    }
    match item.shape {
        Shape::Point(p) => Some(EllipseTarget::Point { point: p.into() }),
        Shape::Line { a, b } => Some(EllipseTarget::Segment { start: a.into(), end: b.into() }),
        Shape::Round { center, axis, radius, angle, planar: true, .. } if angle >= std::f64::consts::TAU - WHOLE_CIRCLE_SLACK => {
            Some(EllipseTarget::Arc {
                center: center.into(),
                normal: axis.vec().into(),
                start: axis.vec().any_perp().into(),
                radius,
                angle: std::f64::consts::TAU,
            })
        }
        Shape::Plane { point, normal } if unbounded => Some(EllipseTarget::Plane { point: point.into(), normal: normal.vec().into() }),
        _ => None,
    }
}

/// An item's geometry as triangles for [`TriangleSet::closest`]: a straight edge or axis is one
/// flat triangle along it, so it is measured as the whole segment, a spline or a conic is one along
/// each side of its drawn polyline, and a point is a triangle with all three corners at it.
fn triangle_set(item: &Item) -> TriangleSet {
    let tris: Vec<[Vec3; 3]> = match (&item.geo, item.shape) {
        (Geo::Tris(t), _) => t.clone(),
        (Geo::Points(_), Shape::Line { a, b }) => vec![[a, b, b]],
        (Geo::Points(p), _) if matches!(item.exact, Some(Exact::Path(_))) => p.iter().zip(p.iter().skip(1)).map(|(&a, &b)| [a, b, b]).collect(),
        (Geo::Points(p), _) => p.iter().map(|&p| [p, p, p]).collect(),
    };
    let positions: Vec<Vec3> = tris.iter().flatten().copied().collect();
    let triangles = (0..tris.len() as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
    TriangleSet::new(&Mesh { positions, triangles, ..Mesh::default() })
}

/// A point of the axis item `axis` and its direction. Its shape is a segment, but it has no ends.
fn axis_line(axis: &Item) -> Option<(Vec3, UnitVec3)> {
    let Geo::Points(p) = &axis.geo else { return None };
    Some((*p.first()?, UnitVec3::new(axis.dir?)?))
}

/// Every point an item is drawn with.
fn points_of(geo: &Geo) -> Vec<Vec3> {
    match geo {
        Geo::Points(p) => p.clone(),
        Geo::Tris(t) => t.iter().flatten().copied().collect(),
    }
}

/// An axis has no ends, but it is measured as a segment: the one beside `other`, reaching past
/// both ends of it. The axis comes nearest any point at that point's own height along it, so
/// nothing of the axis outside this segment is nearer (#37731). It reaches the centre of a round
/// item too, which can lie far from the points an arc is drawn with.
fn segment_beside(axis: &Item, other: &Item) -> Option<Shape> {
    let (origin, dir) = axis_line(axis)?;
    let dir = dir.vec();
    let mut points = points_of(&other.geo);
    if let Shape::Round { center, .. } = other.shape {
        points.push(center);
    }
    let [lo, hi] = cad_geom::axis_geom::span_along_axis(&points, origin, dir)?;
    let past = 1.0 + (hi - lo);
    let (a, b) = (origin + dir * (lo - past), origin + dir * (hi + past));
    (a.is_finite() && b.is_finite()).then_some(Shape::Line { a, b })
}

/// How far another item reaches from an axis, which runs on for ever: its point farthest out from
/// the axis, square to it. Returns the distance, the point on the axis and the point on the item,
/// read off the display mesh.
fn farthest_from_axis(axis: &Item, other: &Item) -> Option<(f64, Vec3, Vec3)> {
    let (origin, dir) = axis_line(axis)?;
    let dir = dir.vec();
    let out = points_of(&other.geo).into_iter().map(|p| {
        let foot = origin + dir * cad_geom::cylinder::station(p.into(), origin.into(), dir.into());
        (p.dist(foot), foot, p)
    });
    out.filter(|(d, foot, _)| d.is_finite() && foot.is_finite()).max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Closest pair of points between two items: triangles against triangles, so faces that cross
/// meet and an edge of one face can come nearest an edge of the other.
fn closest(a: &Item, b: &Item) -> Option<(Vec3, Vec3)> {
    triangle_set(a).closest(&triangle_set(b), f64::INFINITY).map(|m| (m.a, m.b))
}

/// A sketch spline or conic, as its exact pieces `path`, against another item: a body's faces or
/// edges, a whole body, a point, a sketch line, arc, circle or ellipse, an axis (as the segment of
/// it beside the curve), the outline of a round profile, or another spline or conic. `None` for an
/// item with no exact form here (a mesh body, any other profile, a datum plane).
fn path_to_item(
    st: &solidcraft_doc::ModelState,
    path: &[PathSeg],
    other: &Item,
) -> std::result::Result<Option<solidcraft_kernel::BodyDistance>, String> {
    use solidcraft_kernel::{Members, curve_path, path_closest, path_point_closest, paths_closest};
    let body = |name: &str| st.body(name).map(|b| &b.body).ok_or_else(|| format!("no body named '{name}'"));
    let whole_turn = [0.0, std::f64::consts::TAU];
    let found = match &other.exact {
        Some(Exact::Faces { body: y, faces }) => path_closest(path, body(y)?, Members::Faces(faces)),
        Some(Exact::Edges { body: y, edges }) => path_closest(path, body(y)?, Members::Edges(edges)),
        Some(Exact::Body { body: y }) => {
            let y = body(y)?;
            let faces: Vec<usize> = (0..y.face_count()).collect();
            path_closest(path, y, Members::Faces(&faces))
        }
        Some(Exact::Path(to)) => paths_closest(path, to).map(Some),
        _ => match ellipse_target(other, false) {
            Some(EllipseTarget::Point { point }) => path_point_closest(path, point.into()).map(Some),
            Some(EllipseTarget::Segment { start, end }) if start == end => path_point_closest(path, start.into()).map(Some),
            Some(EllipseTarget::Segment { start, end }) => paths_closest(path, &[PathSeg::Line { a: start.into(), b: end.into() }]).map(Some),
            Some(EllipseTarget::Arc { center, normal, start, radius, angle }) => {
                let center = Vec3::from(center);
                let from = center + Vec3::from(start) * radius;
                let arc = solidcraft_kernel::datum::arc_curve(center, normal.into(), radius, from, angle);
                arc.and_then(|(circle, turn)| curve_path(&circle, turn)).and_then(|to| paths_closest(path, &to)).map(Some)
            }
            Some(EllipseTarget::Ellipse { curve }) => curve_path(&curve, whole_turn).and_then(|to| paths_closest(path, &to)).map(Some),
            Some(EllipseTarget::Plane { .. }) | None => Ok(None),
        },
    };
    found.map_err(|e| e.to_string())
}

/// Whether a piece of `path` is a conic other than a parabola (weights that differ). A parabola is
/// a degree 2 spline.
fn has_conic(path: &[PathSeg]) -> bool {
    path.iter().any(|piece| match piece {
        PathSeg::Curve { seg: cad_values::Seg2::Conic { w, .. }, .. } => *w != 1.0,
        PathSeg::Bezier(b) => b.ctrl().iter().zip(b.ctrl().iter().skip(1)).any(|(p, q)| p.w != q.w),
        _ => false,
    })
}

/// Whether `a` and `b` are a sketch spline or conic and a face or whole body, both curved, with a
/// conic in the pair: the kernel's search between a curve and faces can stop at a distance that is
/// too large, and doesn't prove it as the one between two curves does (#42337). A flat face counts
/// with its edges: its nearest point can lie on a curved one.
fn conic_against_curved_body(st: &solidcraft_doc::ModelState, a: &Item, b: &Item) -> bool {
    use solidcraft_kernel::{EdgeCurveKind, FaceSurface};
    let (path, other) = match (&a.exact, &b.exact) {
        (Some(Exact::Path(path)), other) | (other, Some(Exact::Path(path))) => (path, other),
        _ => return false,
    };
    let Some(Exact::Faces { body, .. } | Exact::Body { body }) = other else { return false };
    if path.iter().all(|piece| matches!(piece, PathSeg::Line { .. })) {
        return false;
    }
    let Some(b) = st.body(body) else { return true };
    let topology = b.body.topology();
    let (faces, edges): (Vec<usize>, Vec<usize>) = match other {
        Some(Exact::Faces { faces, .. }) => {
            (faces.clone(), (0..topology.edge_count()).filter(|&e| topology.edge_faces(e).iter().any(|f| faces.contains(f))).collect())
        }
        _ => ((0..b.body.face_count()).collect(), (0..b.body.edge_count()).collect()),
    };
    let kinds: Vec<_> = edges.iter().map(|&e| (e, b.body.edge_curve_kind(e))).collect();
    let curved = kinds.iter().any(|(_, kind)| !matches!(kind, EdgeCurveKind::Line | EdgeCurveKind::Polyline))
        || !faces.iter().all(|&f| matches!(face_surface_of(b, f), Some(FaceSurface::Plane { .. })));
    curved
        && (has_conic(path)
            || kinds.iter().any(|(e, kind)| {
                matches!(kind, EdgeCurveKind::Spline) && solidcraft_kernel::edge_path(&b.body, *e).map_or(true, |path| has_conic(&path))
            }))
}

/// Finds the closest points on exact geometry. The kernel measures body faces, edges and
/// vertices against one another, bounded sketch lines and axes against trimmed body faces, edges and
/// whole bodies, points, edges and faces against whole bodies, and two whole bodies against each other.
/// Returns `None` for unsupported pairs and mesh bodies, whose triangles are their geometry.
fn exact_closest(st: &solidcraft_doc::ModelState, a: &Item, b: &Item) -> std::result::Result<Option<solidcraft_kernel::BodyDistance>, String> {
    use solidcraft_kernel::{BodyDistance, Members, edges_closest, faces_closest, point_closest, segment_closest};
    let body = |name: &str| st.body(name).map(|b| &b.body).ok_or_else(|| format!("no body named '{name}'"));
    let swap = |d: Option<BodyDistance>| d.map(|d| BodyDistance { from: d.to, to: d.from, ..d });
    #[cfg(test)]
    let forced_failure = forced::failing();
    #[cfg(not(test))]
    let forced_failure = false;
    if forced_failure {
        return Err("the kernel's solve was made to fail for a test".into());
    }
    match (&a.exact, &b.exact) {
        (Some(Exact::Path(path)), _) => return path_to_item(st, path, b),
        (_, Some(Exact::Path(path))) => return path_to_item(st, path, a).map(swap),
        _ => {}
    }
    // An axis against a body is measured as a segment of it that runs past the body's exact box.
    let cut = |x: &Item, other: &Item| -> std::result::Result<Option<Exact>, String> {
        let (Some(Exact::Axis { origin, dir }), Some(Exact::Faces { body: name, .. } | Exact::Edges { body: name, .. } | Exact::Body { body: name })) =
            (&x.exact, &other.exact)
        else {
            return Ok(None);
        };
        let bounds = body(name)?.exact_bounds().map_err(|e| e.to_string())?;
        Ok(cad_geom::axis_geom::segment_past_box(*origin, *dir, bounds.min, bounds.max).map(|(start, end)| Exact::Segment { start, end }))
    };
    let (cut_a, cut_b) = (cut(a, b)?, cut(b, a)?);
    let found = match (cut_a.as_ref().or(a.exact.as_ref()), cut_b.as_ref().or(b.exact.as_ref())) {
        (Some(Exact::Faces { body: x, faces }), Some(Exact::Faces { body: y, faces: to })) => faces_closest(body(x)?, faces, body(y)?, to),
        (Some(Exact::Edges { body: x, edges }), Some(Exact::Edges { body: y, edges: to })) => {
            edges_closest(body(x)?, edges, body(y)?, Members::Edges(to))
        }
        (Some(Exact::Edges { body: x, edges }), Some(Exact::Faces { body: y, faces })) => {
            edges_closest(body(x)?, edges, body(y)?, Members::Faces(faces))
        }
        (Some(Exact::Faces { body: x, faces }), Some(Exact::Edges { body: y, edges })) => {
            edges_closest(body(y)?, edges, body(x)?, Members::Faces(faces)).map(swap)
        }
        (Some(Exact::Edges { body: x, edges }), Some(Exact::Point(p))) => point_closest(*p, body(x)?, Members::Edges(edges)).map(swap),
        (Some(Exact::Point(p)), Some(Exact::Edges { body: y, edges })) => point_closest(*p, body(y)?, Members::Edges(edges)),
        // A vertex or point and a curved face: the face's exact surface as it is trimmed (#16262).
        (Some(Exact::Faces { body: x, faces }), Some(Exact::Point(p))) => point_closest(*p, body(x)?, Members::Faces(faces)).map(swap),
        (Some(Exact::Point(p)), Some(Exact::Faces { body: y, faces })) => point_closest(*p, body(y)?, Members::Faces(faces)),
        (Some(Exact::Segment { start, end }), Some(Exact::Faces { body: y, faces })) => {
            segment_closest(*start, *end, body(y)?, Members::Faces(faces))
        }
        (Some(Exact::Faces { body: x, faces }), Some(Exact::Segment { start, end })) => {
            segment_closest(*start, *end, body(x)?, Members::Faces(faces)).map(swap)
        }
        (Some(Exact::Segment { start, end }), Some(Exact::Edges { body: y, edges })) => {
            segment_closest(*start, *end, body(y)?, Members::Edges(edges))
        }
        (Some(Exact::Edges { body: x, edges }), Some(Exact::Segment { start, end })) => {
            segment_closest(*start, *end, body(x)?, Members::Edges(edges)).map(swap)
        }
        // A sketch line or axis and a whole body: the nearest of all its exact faces.
        (Some(Exact::Segment { start, end }), Some(Exact::Body { body: y })) => {
            let y = body(y)?;
            let faces: Vec<usize> = (0..y.face_count()).collect();
            segment_closest(*start, *end, y, Members::Faces(&faces))
        }
        (Some(Exact::Body { body: x }), Some(Exact::Segment { start, end })) => {
            let x = body(x)?;
            let faces: Vec<usize> = (0..x.face_count()).collect();
            segment_closest(*start, *end, x, Members::Faces(&faces)).map(swap)
        }
        // A point and a whole body: the nearest of all its exact faces (#34560). A mesh body gives
        // `None`, as below.
        (Some(Exact::Body { body: x }), Some(Exact::Point(p))) => {
            let x = body(x)?;
            let faces: Vec<usize> = (0..x.face_count()).collect();
            point_closest(*p, x, Members::Faces(&faces)).map(swap)
        }
        (Some(Exact::Point(p)), Some(Exact::Body { body: y })) => {
            let y = body(y)?;
            let faces: Vec<usize> = (0..y.face_count()).collect();
            point_closest(*p, y, Members::Faces(&faces))
        }
        // Edges or faces and a whole body, likewise.
        (Some(Exact::Edges { body: x, edges }), Some(Exact::Body { body: y })) => {
            let y = body(y)?;
            let faces: Vec<usize> = (0..y.face_count()).collect();
            edges_closest(body(x)?, edges, y, Members::Faces(&faces))
        }
        (Some(Exact::Body { body: x }), Some(Exact::Edges { body: y, edges })) => {
            let x = body(x)?;
            let faces: Vec<usize> = (0..x.face_count()).collect();
            edges_closest(body(y)?, edges, x, Members::Faces(&faces)).map(swap)
        }
        (Some(Exact::Faces { body: x, faces }), Some(Exact::Body { body: y })) => {
            let y = body(y)?;
            let to: Vec<usize> = (0..y.face_count()).collect();
            faces_closest(body(x)?, faces, y, &to)
        }
        (Some(Exact::Body { body: x }), Some(Exact::Faces { body: y, faces: to })) => {
            let x = body(x)?;
            let faces: Vec<usize> = (0..x.face_count()).collect();
            faces_closest(x, &faces, body(y)?, to)
        }
        // Two whole bodies: the kernel's own minimum distance between their exact faces, edges
        // and vertices (#28236). A mesh body gives `None`, and keeps the display mesh's answer.
        (Some(Exact::Body { body: x }), Some(Exact::Body { body: y })) => {
            let (a, b) = (body(x)?, body(y)?);
            let (faces, to): (Vec<usize>, Vec<usize>) = ((0..a.face_count()).collect(), (0..b.face_count()).collect());
            faces_closest(a, &faces, b, &to)
        }
        _ => Ok(None),
    };
    found.map_err(|e| e.to_string())
}

/// The farthest point of a whole B-rep body from a vertex, a construction point or a point cloud's
/// point, on the body's exact edges and faces (#34560), from the first item to the second. `None`
/// for any other pair, for a mesh body, whose triangles are its geometry, and where the kernel's
/// search can't answer: the display mesh's farthest point stands then.
fn exact_farthest(st: &solidcraft_doc::ModelState, a: &Item, b: &Item) -> Option<solidcraft_kernel::BodyDistance> {
    let from = |p: Vec3, body: &str| {
        solidcraft_kernel::point_farthest(p, &st.body(body)?.body).unwrap_or_else(|e| {
            log::warn!("measure: the farthest point of '{body}' is read from its display mesh: {e}");
            None
        })
    };
    match (&a.exact, &b.exact) {
        (Some(Exact::Point(p)), Some(Exact::Body { body })) => from(*p, body),
        (Some(Exact::Body { body }), Some(Exact::Point(p))) => {
            from(*p, body).map(|d| solidcraft_kernel::BodyDistance { from: d.to, to: d.from, ..d })
        }
        _ => None,
    }
}

/// A forced failure of [`exact_closest`], for the measure tests: no geometry the tests can build
/// makes the kernel's solve fail, so a test asks for it. Compiled only for tests.
#[cfg(test)]
pub(crate) mod forced {
    use std::cell::Cell;

    thread_local! {
        static FAIL: Cell<bool> = const { Cell::new(false) };
    }

    /// Fails every exact closest-points solve on this thread until the guard is dropped.
    pub(crate) struct Failing;

    impl Drop for Failing {
        fn drop(&mut self) {
            FAIL.with(|f| f.set(false));
        }
    }

    pub(crate) fn fail() -> Failing {
        FAIL.with(|f| f.set(true));
        Failing
    }

    pub(super) fn failing() -> bool {
        FAIL.with(Cell::get)
    }
}

/// Two straight edges sharing exactly one end define rays away from that corner. Their
/// stored directions are arbitrary, so use the rays to preserve obtuse (and straight) angles.
/// Separate edges and coincident copies have no unique corner and keep the undirected angle.
fn corner_cos(a: Shape, b: Shape) -> Option<f64> {
    let (Shape::Line { a, b }, Shape::Line { a: c, b: d }) = (a, b) else { return None };
    let tol = a.dist(b).min(c.dist(d)).max(1.0) * 1e-6;
    let mut corners = [(a, b, c, d), (a, b, d, c), (b, a, c, d), (b, a, d, c)].into_iter().filter(|(p, _, q, _)| p.dist(*q) <= tol);
    let (p, end_a, q, end_b) = corners.next()?;
    if corners.next().is_some() {
        return None;
    }
    Some((end_a - p).normalized()?.dot((end_b - q).normalized()?))
}

/// A face or edge as `inspect.measure` takes it: the body and a point on the item, its index, or
/// both (the point finds the item without an index; an index alone names it, as `model.faces`
/// and `model.edges` list it, even after a joint has moved the body) (#14011).
#[derive(serde::Deserialize)]
struct Pick {
    body: String,
    #[serde(default)]
    point: Option<Vec3>,
    #[serde(default)]
    index: Option<usize>,
}

/// Resolves a face or edge pick to the [`Sel`] it means, merging the two kernel halves of one
/// visible item (a split cylinder's patches, a circle's two arcs) into one measurement target.
fn resolve_pick(st: &solidcraft_doc::ModelState, face: bool, value: &Value) -> std::result::Result<Sel, String> {
    let Pick { body, point, index } = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let b = st.body(&body).ok_or_else(|| format!("no body named '{body}'"))?;
    let m = b.mesh();
    let point = match (point, index) {
        (Some(p), _) => p,
        (None, Some(i)) if face => face_tris(&m, i).first().map(|t| t[0]).ok_or_else(|| format!("'{body}' has no face {i}"))?,
        (None, Some(i)) => m.edges.get(i).and_then(|e| e.get(e.len() / 2).copied()).ok_or_else(|| format!("'{body}' has no edge {i}"))?,
        (None, None) => return Err("give a `point` on the item or its `index`".into()),
    };
    if face {
        let index = match index {
            Some(i) => i,
            None => solidcraft_doc::appearance::face_index_at(b, point).ok_or_else(|| format!("no face of '{body}' at the picked point"))?,
        };
        // A number the body has no face for would be measured as a face of no area. One of its
        // faces the display mesh left out is still measured on its surface.
        if index >= b.body.face_count() && face_tris(&m, index).is_empty() {
            return Err(format!("'{body}' has no face {index}"));
        }
        let index = m.surface_patch(index).first().copied().unwrap_or(index);
        return Ok(Sel::Face { body, index, point });
    }
    // A number the body has no edge for names nothing: only the point can find the edge then.
    let named = index.filter(|&i| i < m.edges.len());
    let resolved = edge_index(b, &m, index, point)
        .filter(|&i| named.is_some() || m.edges.get(i).is_some_and(|e| polyline_dist(e, point) <= solidcraft_doc::appearance::pick_tolerance(b)))
        .or(named)
        .ok_or_else(|| format!("no edge of '{body}' at the picked point"))?;
    let index = m.circular_rim(resolved).first().copied().unwrap_or(resolved);
    Ok(Sel::Edge { body, index, point })
}

/// The spacing of three or more round items (#10170): the kernel reads the pattern of their
/// centres and measures the gaps. Every item must be round (a circle, an arc or a cylinder), and
/// the kernel refuses axes that are not parallel and two items on one centre, in its words.
fn spacing(cmd: &str, items: &[Item]) -> Result<Spacing> {
    let mut rounds: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for item in items {
        let Shape::Round { center, axis, .. } = item.shape else { return Err(bad(cmd, MEASURE_ITEM_COUNT)) };
        rounds.push((center.into(), Vec3::from(axis).into()));
    }
    let k = solidcraft_feature_holes::ops::hole_spacing::spacing(&rounds).map_err(|e| {
        // The kernel's words, without the name of its routine.
        let words = e.to_string();
        bad(cmd, words.split_once(": ").map_or(words.as_str(), |(_, reason)| reason).to_owned())
    })?;
    let pattern = match k.pattern {
        solidcraft_feature_holes::ops::hole_spacing::Pattern::Line => SpacingPattern::Line,
        solidcraft_feature_holes::ops::hole_spacing::Pattern::Circle => SpacingPattern::Circle,
        solidcraft_feature_holes::ops::hole_spacing::Pattern::None => SpacingPattern::None,
    };
    Ok(Spacing {
        pattern,
        order: k.order,
        gaps: k.gaps,
        gap_points: k.gap_points,
        span: k.span,
        even: k.even,
        pitch: k.pitch,
        odd_gaps: k.odd_gaps,
        pcd: k.circle.as_ref().map(|c| c.diameter),
        pcd_center: k.circle.as_ref().map(|c| c.centre),
        angle_pitch_deg: k.circle.as_ref().and_then(|c| c.angle_pitch_deg),
        angle_deg: k.circle.map(|c| c.angles_deg),
    })
}

/// `inspect.measure` with `items`: one or two selections, three or more round ones for their
/// spacing, or the edges of a closed flat loop for the area inside.
pub(crate) fn measure_selections(s: &Session, items: &Value) -> Result<Value> {
    let st = s.world_state()?;
    let (out, _) = measure_items(s, &st, items, true)?;
    serde_json::to_value(MeasureResult { measured: Measured::Items(Box::new(out)), param_warnings: Vec::new() })
        .map_err(|e| bad("inspect.measure", e.to_string()))
}

/// What [`measure_selections`] answers, measured in the placed model `st`, and which of its figures
/// were read off the display mesh: `measurement.list` measures many in one model. `area_moments`:
/// with a flat face's second moments of area, which no kept measurement gives.
pub(super) fn measure_items(
    s: &Session,
    st: &std::sync::Arc<solidcraft_doc::ModelState>,
    items: &Value,
    area_moments: bool,
) -> Result<(MeasuredItems, OnMesh)> {
    let cmd = "inspect.measure";
    let list = items.as_array().ok_or_else(|| bad(cmd, "`items` must be a list of selections"))?;
    if list.is_empty() {
        return Err(bad(cmd, MEASURE_ITEM_COUNT));
    }
    if list.len() > MEASURE_MAX_ITEMS {
        return Err(bad(cmd, MEASURE_TOO_MANY));
    }
    let mut sels = Vec::new();
    // A section's cut face is measured as the flat sheet it is, and its edges and corners as
    // that sheet's.
    let mut cuts = StandIns::new(st.clone());
    for value in list {
        let sel = match value.get("type").and_then(Value::as_str) {
            Some(kind @ ("face" | "edge")) => resolve_pick(st, kind == "face", value).map_err(|e| bad(cmd, e))?,
            _ => {
                let sel = serde_json::from_value::<Sel>(value.clone()).map_err(|e| bad(cmd, e.to_string()))?;
                cuts.stand_in(s, sel).map_err(|e| bad(cmd, e))?
            }
        };
        let duplicate = sels.iter().any(|x| match (x, &sel) {
            (Sel::Edge { body: a, index: i, .. }, Sel::Edge { body: b, index: j, .. })
            | (Sel::Face { body: a, index: i, .. }, Sel::Face { body: b, index: j, .. }) => a == b && i == j,
            _ => false,
        });
        if !duplicate {
            sels.push(sel);
        }
    }
    // Three or more measure only as round items or as a loop of edges: one that can be neither (a
    // body, a vertex, a plane) is refused before anything is measured, as the third item always was.
    if sels.len() > 2
        && !sels.iter().all(|x| {
            matches!(x, Sel::Edge { .. } | Sel::Face { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } | Sel::Profile { .. })
        })
    {
        return Err(bad(cmd, MEASURE_ITEM_COUNT));
    }
    let st = &cuts.world();
    let mut described = Vec::new();
    for x in &sels {
        described.push(describe(s, st, x).ok_or_else(|| match (missing_point(st, x), freeform_curve(s, st, x)) {
            (Some(why), _) => bad(cmd, why),
            (None, Some(kind)) => bad(cmd, format!("this sketch {kind} can't be measured: its exact length can't be found")),
            (None, None) => match x {
                Sel::Body { name } if st.body(name).is_none() => bad(cmd, format!("no body named '{name}'")),
                _ => bad(cmd, "an item can't be measured (pick vertices, edges, faces, bodies, sketch curves or profiles)"),
            },
        })?);
    }
    let is_axis = |i: usize| matches!(sels.get(i), Some(Sel::Axis { .. }));
    let unbounded = |i: usize| matches!(sels.get(i), Some(Sel::Plane { .. } | Sel::Axis { .. }));
    if let [a, b] = described.as_mut_slice() {
        if is_axis(0) && !unbounded(1) {
            a.shape = segment_beside(a, b).unwrap_or(a.shape);
        } else if is_axis(1) && !unbounded(0) {
            b.shape = segment_beside(b, a).unwrap_or(b.shape);
        }
    }
    let mut out =
        MeasuredItems { items: described.iter().map(|d| d.json.as_object().cloned().unwrap_or_default()).collect(), ..MeasuredItems::default() };
    if described.len() > 1 {
        match super::measure_loop::area(st, &sels) {
            Some(Ok(area_mm2)) => {
                let length = |item: &Item| ["length_mm", "circumference", "arc_length"].iter().find_map(|key| item.json[*key].as_f64());
                out.enclosed = Some(EnclosedArea { area_mm2, perimeter_mm: described.iter().filter_map(length).sum() });
                // Arcs that close a loop can be holes in a row too: their spacing stays.
                if described.len() > 2 && described.iter().all(|item| matches!(item.shape, Shape::Round { .. })) {
                    out.spacing = spacing(cmd, &described).ok();
                }
            }
            // Round edges that make no loop are holes in a row or round a bolt circle.
            Some(Err(why)) if described.len() > 2 && !described.iter().all(|item| matches!(item.shape, Shape::Round { .. })) => {
                return Err(bad(cmd, why));
            }
            _ if described.len() > 2 => out.spacing = Some(spacing(cmd, &described)?),
            _ => {}
        }
    }
    let mut on_mesh = OnMesh::default();
    let moments = |face: &Item, along: Option<Vec3>| match (&face.exact, face.shape) {
        (Some(Exact::Faces { body, faces }), Shape::Plane { .. }) => super::measure_moments::of_face(st.body(body)?, faces, along),
        _ => None,
    };
    out.area_moments = match described.as_slice() {
        _ if !area_moments => None,
        [face] => moments(face, None),
        [face, Item { shape: Shape::Line { a, b }, .. }] | [Item { shape: Shape::Line { a, b }, .. }, face] => moments(face, Some(*b - *a)),
        _ => None,
    };
    if let [one] = described.as_slice() {
        on_mesh = one.on_mesh;
        let copy = |k: &str| one.json.get(k).cloned();
        out.diameter = copy("diameter");
        out.radius = copy("radius");
        out.circumference = copy("circumference");
        out.angle_deg = copy("angle_deg");
        out.arc_length = copy("arc_length");
        out.center = copy("center");
        out.slot = copy("slot");
        if let Some(sl) = &one.slot {
            out.center_from = Some(sl.centres.0.into());
            out.center_to = Some(sl.centres.1.into());
        }
    }
    if let [a, b] = described.as_slice() {
        let near = match (axis_line(a).filter(|_| is_axis(0)), axis_line(b).filter(|_| is_axis(1))) {
            (Some((p, d)), Some((q, e))) => Some(super::measure_shape::line_line(p, d, q, e)),
            _ => closest(a, b),
        };
        let farthest = farthest(&a.geo, &b.geo);
        let far = farthest.map(|(p, q, _)| (p, q));
        let c = centre_for_picks(&a.shape, &b.shape, is_axis(0) || is_axis(1));
        // An exact closest or farthest distance stands only where the mesh agrees with it to
        // within its chord error and its two points lie on the items: a bounded face, an arc or a
        // slotted wall can end before the exact value's point.
        let radii = [a.shape, b.shape].iter().map(|x| if let Shape::Round { radius, .. } = x { *radius } else { 0.0 }).sum::<f64>();
        let slack = radii * 0.05 + 1e-6;
        // Two mesh bodies are measured on their own triangles, anything else here on its drawing.
        let meshes = is_mesh_item(st, a) && is_mesh_item(st, b);
        on_mesh = OnMesh {
            distance: !meshes,
            center_distance: a.on_mesh.round || b.on_mesh.round,
            max: !(meshes && farthest.is_some_and(|(.., all)| all)),
            angle: a.on_mesh.angle || b.on_mesh.angle,
            ..on_mesh
        };
        let lie_on = |r: &Reach| {
            let mut ends = [(a, 0, r.from), (b, 1, r.to)];
            // A profile's own outline first: that asks nothing of the kernel.
            if matches!(sels.get(1), Some(Sel::Profile { .. })) {
                ends.reverse();
            }
            ends.into_iter().all(|(item, i, p)| sels.get(i).is_some_and(|sel| on_item(st, sel, item, p)))
        };
        let bounded = |item: &Item, i: usize| matches!(item.shape, Shape::Plane { .. }) && !unbounded(i);
        let ends = bounded(a, 0) || bounded(b, 1);
        // Its points come with it: the mesh's lie beside them on its chords, and their distances
        // along the axes would not be those of the length shown (#41441). Where the two are as near
        // in many places, the one beside the mesh's points is on both if the first isn't.
        let settled = |(p, q): (Vec3, Vec3), exact: Option<Reach>, nearest: bool| -> Option<(Vec3, Vec3)> {
            let exact = exact.filter(|e| (p.dist(q) - e.distance()).abs() <= slack)?;
            let plane = [a.shape, b.shape].iter().any(|x| matches!(x, Shape::Plane { .. }));
            let first = if plane { exact.level_with(p) } else { exact };
            // The points of a wall and a sketch profile beside it lie at one of the profile's levels.
            let slides = exact.run.is_some_and(|(_, [back, on])| on > back);
            let levels: Vec<Vec3> = [a, b].into_iter().filter(|x| slides && x.exact.is_none() && ends).flat_map(|x| points_of(&x.geo)).collect();
            let found = [first, exact.beside(p)].into_iter().chain(levels.into_iter().map(|l| exact.level_with(l))).find(lie_on)?;
            // A face's farthest point is one of its corners, seldom the one straight across, and a
            // small tilt can make another pair the nearest: the mesh's stands where it is better.
            let sure = found.certain && (nearest || !ends);
            let better = if nearest { found.distance() <= p.dist(q) } else { found.distance() >= p.dist(q) };
            (sure || better).then_some((found.from, found.to))
        };
        if let Some(mesh) = near {
            let exactly = settled(mesh, c.and_then(|c| c.min), true);
            if exactly.is_some() {
                on_mesh.distance = on_mesh.center_distance;
            }
            let (p, q) = exactly.unwrap_or(mesh);
            out.set_closest(p.dist(q), p, q);
        }
        let far = far.map(|mesh| {
            let exactly = settled(mesh, c.and_then(|c| c.max), false);
            if exactly.is_some() {
                on_mesh.max = on_mesh.center_distance;
            }
            exactly.unwrap_or(mesh)
        });
        let max = far.map(|(p, q)| p.dist(q));
        // Edges, faces and vertices of B-rep bodies come nearest where their exact curves and
        // surfaces do, not where the display mesh's chords and triangles do (#17823). Where the
        // kernel's solve can't answer for face pairs, measurement fails; existing edge paths
        // retain their marked approximate result.
        let has_path = [a, b].iter().any(|x| matches!(x.exact, Some(Exact::Path(_))));
        match exact_closest(st, a, b) {
            Ok(Some(e)) => {
                out.set_closest(e.distance, e.from, e.to);
                on_mesh.distance = e.unproved > 0.0;
                // Two edges whose search stopped before it proved them no nearer (#42337), such as
                // two that run side by side at one distance.
                if e.unproved > 0.0 {
                    out.closest_exact = Some(false);
                    out.closest_note = Some(if e.unproved.is_finite() {
                        format!(
                            "approximate: the search along the edges stopped before it could prove this closest; the true distance is at most {:.3e} mm less",
                            e.unproved
                        )
                    } else {
                        "approximate: these edges' curves can't be searched to prove this closest".into()
                    });
                }
                if conic_against_curved_body(st, a, b) {
                    on_mesh.distance = true;
                    out.closest_exact = Some(false);
                    out.closest_note =
                        Some("approximate: the search between a conic and a curved face or body can stop before the closest points".into());
                }
            }
            // A spline or a conic against an item with no exact form here (a square profile, a mesh body).
            Ok(None) if has_path && out.distance_mm.is_some() => {
                out.closest_exact = Some(false);
                out.closest_note = Some("approximate, from the curve's drawn polyline".into());
            }
            Ok(None) => {}
            Err(_) if has_path && solidcraft_kernel::watch::cancelled() => return Err(crate::EngineError::Cancelled("measure".into())),
            Err(e) => {
                if matches!((&a.exact, &b.exact), (Some(Exact::Faces { .. }), Some(Exact::Faces { .. }))) {
                    return Err(crate::EngineError::Other(e));
                }
                out.closest_exact = Some(false);
                out.closest_note = Some(format!("approximate, from the display mesh: {e}"));
                on_mesh.distance = !meshes;
            }
        }
        // A datum plane runs on for ever: against anything its drawn point can't stand for (a
        // body, a cylinder or sphere face, a circle), the other item's nearest point.
        let datum = |plane: &Item, other: &Item| match sels.get(if std::ptr::eq(plane, a) { 0 } else { 1 }) {
            Some(Sel::Plane { .. }) => gap_to_datum_plane(st, plane, other),
            _ => None,
        };
        if let Some((d, p, q, exact)) = exact_min(&a.shape, &b.shape, near.map(|(p, _)| p), (unbounded(0), unbounded(1)))
            .map(|(d, p, q)| (d, p, q, true))
            .or_else(|| datum(a, b))
            .or_else(|| datum(b, a).map(|(d, p, q, exact)| (d, q, p, exact)))
            .filter(|(d, p, q, _)| d.is_finite() && p.is_finite() && q.is_finite())
        {
            // A whole circle or cylinder that stands beside the plane: exactly its nearest point.
            let exactly = if exact { None } else { settled((p, q), c.and_then(|c| c.min), true) };
            let (d, p, q, exact) = exactly.map_or((d, p, q, exact), |(p, q)| (p.dist(q), p, q, true));
            out.set_closest(d, p, q);
            on_mesh.distance = !exact || (exactly.is_some() && on_mesh.center_distance);
            if exact {
                out.closest_exact = None;
                out.closest_note = None;
            } else {
                out.closest_exact = Some(false);
                out.closest_note = Some("approximate, from the display mesh".into());
            }
        }
        // A sketch ellipse comes nearest where the ellipse itself does (#22981), by the kernel's
        // ellipse query. The answer is exact where it is proved closest; where the search stopped
        // at its split limit first, or against an item the query doesn't take (the answer then
        // stays the polyline's), it is marked approximate. A cancelled search cancels the measure.
        let ellipse = |x: &Item| if let Some(Exact::Ellipse(e)) = &x.exact { Some(e.clone()) } else { None };
        let whole = [0.0, std::f64::consts::TAU];
        let found = match (ellipse(a), ellipse(b)) {
            (Some(e), _) => ellipse_target(b, unbounded(1)).map(|t| solidcraft_kernel::curves::ellipse_closest(&e, whole, &t)),
            (None, Some(e)) => ellipse_target(a, unbounded(0)).map(|t| {
                solidcraft_kernel::curves::ellipse_closest(&e, whole, &t).map(|c| EllipseClosest {
                    on_ellipse: c.on_target,
                    on_target: c.on_ellipse,
                    ..c
                })
            }),
            (None, None) => None,
        };
        // (against a spline or a conic, the exact solve above has measured the ellipse)
        let has_ellipse = !has_path && (ellipse(a).is_some() || ellipse(b).is_some());
        match found {
            Some(Ok(c)) => {
                out.set_closest(c.distance, c.on_ellipse.into(), c.on_target.into());
                on_mesh.distance = !c.certified;
                if c.certified {
                    out.closest_exact = None;
                    out.closest_note = None;
                } else {
                    out.closest_exact = Some(false);
                    out.closest_note = Some(format!(
                        "approximate: the search over the ellipse stopped before it could prove this closest; the true distance is at most {:.3e} mm less",
                        c.gap
                    ));
                }
            }
            Some(Err(e)) if solidcraft_kernel::watch::cancelled() || e.0.to_lowercase().contains("cancel") => {
                return Err(crate::EngineError::Cancelled("measure".into()));
            }
            _ if has_ellipse && out.distance_mm.is_some() => {
                out.closest_exact = Some(false);
                out.closest_note = Some("approximate, from the ellipse's drawn polyline".into());
            }
            _ => {}
        }
        // Against a datum plane the farthest point is the one highest off the plane, not the one
        // farthest from where the plane is drawn, and against an axis the one farthest out from
        // it. An axis and another axis or a datum plane have no farthest points.
        let is_plane = |i: usize| matches!(sels.get(i), Some(Sel::Plane { .. }));
        let off_datum = match (unbounded(0), unbounded(1)) {
            (false, true) if is_plane(1) => farthest_from_datum_plane(st, b, a).map(|(d, p, q)| (d, q, p)),
            (true, false) if is_plane(0) => farthest_from_datum_plane(st, a, b),
            (false, true) => farthest_from_axis(b, a).map(|(d, p, q)| (d, q, p)),
            (true, false) => farthest_from_axis(a, b),
            _ => None,
        };
        let (far, max) = match off_datum {
            Some((d, p, q)) => {
                let exact = c.filter(|_| is_plane(0) || is_plane(1)).and_then(|c| c.max);
                let exactly = settled((p, q), exact, false);
                if is_plane(0) || is_plane(1) {
                    on_mesh.max = exactly.is_none() || on_mesh.center_distance;
                }
                (exactly.or(Some((p, q))), Some(exactly.map_or(d, |(p, q)| p.dist(q))))
            }
            None if is_axis(0) || is_axis(1) => (None, None),
            // A point is farthest from a B-rep body where the body's exact edges and faces are,
            // not the vertices of its display mesh (#34560).
            None => match exact_farthest(st, a, b) {
                Some(e) => {
                    on_mesh.max = e.unproved > 0.0;
                    (Some((e.from, e.to)), Some(e.distance))
                }
                None => (far, max),
            },
        };
        if let (Some((p, q)), Some(d)) = (far, max) {
            out.max = Some(d);
            out.max_from = Some(p.into());
            out.max_to = Some(q.into());
            out.max_delta = Some((q - p).into());
        }
        if let Some(c) = c {
            out.center_distance = Some(c.distance);
            out.center_from = Some(c.from.into());
            out.center_to = Some(c.to.into());
            out.center_delta = Some((c.to - c.from).into());
        }
        out.measure = Some(if c.is_some() { MeasureKind::Center } else { MeasureKind::Min });
        out.part_offsets = part_offsets(s, st, &sels, &out);
        if let (Some(da), Some(db)) = (a.dir, b.dir) {
            let both_faces = matches!(sels.as_slice(), [Sel::Face { .. }, Sel::Face { .. }]);
            let cos = if both_faces { da.dot(db) } else { corner_cos(a.shape, b.shape).unwrap_or_else(|| da.dot(db).abs()) };
            let to_normal = cos.clamp(-1.0, 1.0).det_acos().to_degrees();
            // A face's, a plane's or a profile's direction is its normal, an edge's or a line's
            // runs along it: a line and a plane meet at the angle between the line and the plane,
            // which is what is left of a right angle after the angle to the normal.
            let normal = |sel: Option<&Sel>| matches!(sel, Some(Sel::Face { .. } | Sel::Plane { .. } | Sel::Profile { .. }));
            let angle = if normal(sels.first()) == normal(sels.get(1)) { to_normal } else { 90.0 - to_normal };
            out.angle_deg = Some(json!(angle));
        }
    }
    Ok((out, on_mesh))
}

/// Whether `item` is a mesh body, or a face or edge of one.
fn is_mesh_item(st: &solidcraft_doc::ModelState, item: &Item) -> bool {
    match &item.exact {
        Some(Exact::Body { body } | Exact::Faces { body, .. } | Exact::Edges { body, .. }) => st.body(body).is_some_and(|b| b.body.is_mesh()),
        _ => false,
    }
}

/// Two bodies may belong to one part. Two copies of it, even if coincident,
/// have different paths. Body names alone cannot tell which frame to use.
fn part_offsets(s: &Session, world: &solidcraft_doc::ModelState, sels: &[Sel], out: &MeasuredItems) -> Option<PartOffsets> {
    let [Sel::Face { body: a, .. }, Sel::Face { body: b, .. }] = sels else { return None };
    if s.doc.occurrences.is_empty() {
        return None;
    }
    let paths = solidcraft_doc::world_body_paths(&s.doc, &s.model.state());
    // A stand-in for a section cut adds a body with no occurrence.
    if paths.len() != world.bodies.len() {
        return None;
    }
    let path_of = |name: &str| {
        let mut matches = world.bodies.iter().zip(&paths).filter(|(body, _)| body.name == name);
        let (_, path) = matches.next()?;
        matches.next().is_none().then_some(path)
    };
    let path = path_of(a)?;
    if path.is_empty() || (a != b && path_of(b)? != path) {
        return None;
    }
    // Include pending moves and parents, but not a body's own modelling offset.
    let placed = s.shown_occurrence_placement(path).ok()?;
    if ![a, b].iter().all(|name| placed.bodies.iter().any(|body| &body.world == *name)) {
        return None;
    }
    offsets_in_part(placed.path, placed.name, &placed.world, out)
}

fn offsets_in_part(path: Vec<u64>, name: String, frame: &solidcraft_doc::Mat, out: &MeasuredItems) -> Option<PartOffsets> {
    if !solidcraft_doc::is_composed_placement(frame, path.len()) {
        return None;
    }
    let inverse = solidcraft_doc::mat_inverse(&solidcraft_doc::exact_placement(frame)?)?;
    // Rotate the signed displacement, so the translation cannot change a distance.
    let local = |delta: [f64; 3]| {
        let v = solidcraft_doc::apply_vector(&inverse, delta.into());
        v.is_finite().then_some(v.into())
    };
    let delta = out.delta.and_then(local);
    let max_delta = out.max_delta.and_then(local);
    let center_delta = out.center_delta.and_then(local);
    if delta.is_none() && max_delta.is_none() && center_delta.is_none() {
        return None;
    }
    Some(PartOffsets { path, name, delta, max_delta, center_delta })
}

impl MeasuredItems {
    /// The closest distance between two items and where it is: `distance_mm` and `min` are one.
    fn set_closest(&mut self, d: f64, p: Vec3, q: Vec3) {
        self.distance_mm = Some(d);
        self.min = Some(d);
        self.from = Some(p.into());
        self.to = Some(q.into());
        self.delta = Some((q - p).into());
    }
}

/// Farthest pair of points between two pieces of geometry (on their samples and vertices), and
/// whether every vertex was looked at: of more than 2,000 only some are.
fn farthest(a: &Geo, b: &Geo) -> Option<(Vec3, Vec3, bool)> {
    const MOST: usize = 2000;
    let pts = |g: &Geo| -> (Vec<Vec3>, bool) {
        let all: Vec<Vec3> = match g {
            Geo::Points(p) => p.clone(),
            Geo::Tris(t) => t.iter().flatten().copied().collect(),
        };
        (sample(&all, MOST), all.len() <= MOST)
    };
    let ((p, all_p), (q, all_q)) = (pts(a), pts(b));
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    for x in &p {
        for y in &q {
            let d = x.dist(*y);
            if best.is_none_or(|(bd, _, _)| d > bd) {
                best = Some((d, *x, *y));
            }
        }
    }
    best.map(|(_, x, y)| (x, y, all_p && all_q))
}
