//! Measuring picked geometry (`inspect.measure` with `items`): one item gives its length, area,
//! volume or position, and a round one (circle, arc, cylinder) its diameter and radius, a slot
//! its sizes; two give the minimum and maximum distance between them (with their points), the
//! distance from a round item's centre or axis and, where both have a direction (planar faces,
//! straight edges), the angle. Faces, edges and bodies are described, and everything is measured,
//! by [`solidcraft_doc::measure_sel`], as an evaluation measures the kept measurements it reads;
//! what only a session knows (sketch curves, planes and axes, cut faces) is described here.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::measure_sel::{
    Between, Exact, Geo, Item, MeasureError, OnMesh, Pick, Picked, curve_len, densify, describe_as as describe_body, polyline_len, resolve_pick,
};
use solidcraft_doc::measure_shape::{Shape, Slot, add_round, slot_outline};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;

use crate::cut_face::{StandIns, is_stand_in};
use crate::params::bad;
use crate::schema::inspect::{
    EnclosedArea, MEASURE_ITEM_COUNT, MEASURE_MAX_ITEMS, MEASURE_TOO_MANY, MeasureKind, MeasureResult, Measured, MeasuredItems, PartOffsets, Spacing,
    SpacingPattern,
};
use crate::{Result, Sel, Session};
use solidcraft_kernel::PathSeg;
use solidcraft_kernel::api::record::brep::{Curve, Frame};

mod drawing;
pub use drawing::{MeasureDrawing, Reading};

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
            return Some(Item {
                picked: Picked::Other,
                geo: Geo::Points(pts),
                dir: None,
                json,
                shape: Shape::Other,
                slot: None,
                exact,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            });
        }
        // The length of the curve itself, not of the polyline drawn for it (#30971).
        CurveKind::Spline { .. } | CurveKind::Conic { .. } if measure => {
            let length = super::sketch::exact_curve_length(sk, index)?;
            let pts: Vec<Vec3> = sk.polyline(index).into_iter().map(|p| ss.plane.to_world(p)).collect();
            let json = json!({"type": "sketch_curve", "id": id, "length_mm": length});
            // Its distance to other items is found on its exact pieces, not on that polyline.
            let exact = super::sketch::exact_curve_path(sk, index, &ss.plane).map(Exact::Path);
            return Some(Item {
                picked: Picked::Other,
                geo: Geo::Points(pts),
                dir: None,
                json,
                shape: Shape::Other,
                slot: None,
                exact,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            });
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
    Some(Item { picked: Picked::Other, geo: Geo::Points(pts), dir, json, shape, slot: None, exact, on_mesh: OnMesh::default(), border: Vec::new() })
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
        return Some(Item {
            picked: Picked::Other,
            geo: Geo::Points(pts),
            dir: None,
            json,
            shape,
            slot: None,
            exact,
            on_mesh: OnMesh::default(),
            border: Vec::new(),
        });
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
                picked: Picked::Other,
                geo: Geo::Points(densify(&[*a, *b])),
                dir: (*b - *a).normalized(),
                json,
                shape: Shape::Line { a: *a, b: *b },
                slot: None,
                exact,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
        pts => {
            // A spline measures along its own curve, not along the polyline drawn for it, which
            // runs inside it.
            let spans = wire_spans(w);
            let length = spans.as_ref().and_then(|spans| spans.iter().map(PathSeg::length).sum::<Option<f64>>()).filter(|l| *l > 0.0);
            json["length_mm"] = json!(length.unwrap_or_else(|| polyline_len(pts)));
            let exact = spans.map(Exact::Path);
            Some(Item {
                picked: Picked::Other,
                geo: Geo::Points(pts.to_vec()),
                dir: None,
                json,
                shape: Shape::Other,
                slot: None,
                exact,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
    }
}

/// A profile (closed region of a sketch): its area, and when it is a circle or a slot, its
/// sizes.
fn profile(ss: &solidcraft_doc::SolvedSketch, sketch: u64, index: usize) -> Option<Item> {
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
        } else if let Some((a, b, r)) = slot_outline(&arcs, &lines) {
            let s = Slot { width: 2.0 * r, centres: (ss.plane.to_world(a), ss.plane.to_world(b)) };
            json["slot"] = s.json();
            slot = Some(s);
        }
    }
    let planar = Some(*normal);
    let geo = Geo::Points(densify(&outline));
    let shape = if matches!(shape, Shape::Other) { Shape::Plane { point: ss.plane.origin, normal } } else { shape };
    let picked = Picked::Profile { sketch, index };
    Some(Item { picked, geo, dir: planar, json, shape, slot, exact: None, on_mesh: OnMesh::default(), border: Vec::new() })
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
                picked: Picked::Plane,
                geo: Geo::Points(vec![point]),
                dir: Some(normal),
                json: json!({"type": "plane", "point": point, "normal": normal}),
                shape: Shape::Plane { point, normal: UnitVec3::new(normal)? },
                slot: None,
                exact: None,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
        Sel::Axis { name, feature } => {
            let (origin, dir) = axis_named(s, name, *feature)?;
            let (a, b) = (origin - dir * 1e6, origin + dir * 1e6);
            Some(Item {
                picked: Picked::Axis,
                geo: Geo::Points(vec![origin, a, b]),
                dir: Some(dir),
                json: json!({"type": "axis", "origin": origin, "direction": dir}),
                shape: Shape::Line { a, b },
                slot: None,
                exact: Some(Exact::Axis { origin, dir }),
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
        Sel::ConstructionPoint { name, feature } => {
            let p = construction_point_at(s, name, *feature)?;
            Some(Item {
                picked: Picked::Other,
                geo: Geo::Points(vec![p]),
                dir: None,
                json: json!({"type": "point", "position": p}),
                shape: Shape::Point(p),
                slot: None,
                exact: Some(Exact::Point(p)),
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
        Sel::Vertex { point, .. } => Some(Item {
            picked: Picked::Other,
            geo: Geo::Points(vec![*point]),
            dir: None,
            json: json!({"type": "vertex", "position": point}),
            shape: Shape::Point(*point),
            slot: None,
            exact: Some(Exact::Point(*point)),
            on_mesh: OnMesh::default(),
            border: Vec::new(),
        }),
        Sel::PointCloudPoint { cloud, index, point } => Some(Item {
            picked: Picked::Other,
            geo: Geo::Points(vec![*point]),
            dir: None,
            json: json!({"type": "point", "cloud": cloud, "point_index": index, "position": point}),
            shape: Shape::Point(*point),
            slot: None,
            exact: Some(Exact::Point(*point)),
            on_mesh: OnMesh::default(),
            border: Vec::new(),
        }),
        Sel::Edge { body, index, point } => {
            // A cut face's sheet has the index of its own edge.
            let point = (!is_stand_in(body)).then_some(*point);
            describe_body(st, &s.model.state(), Pick::Edge { body, index: *index, point }, measure)
        }
        Sel::Face { body, index, .. } => describe_body(st, &s.model.state(), Pick::Face { body, index: *index }, measure),
        Sel::Body { name } => describe_body(st, &s.model.state(), Pick::Body { name }, measure),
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
                picked: Picked::Other,
                geo: Geo::Points(vec![p]),
                dir: None,
                json: json!({"type": "sketch_point", "id": id, "position": p}),
                shape: Shape::Point(p),
                slot: None,
                exact: None,
                on_mesh: OnMesh::default(),
                border: Vec::new(),
            })
        }
        Sel::Profile { sketch, index } => profile(st.sketch(*sketch)?, *sketch, *index),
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

/// A face or edge as `inspect.measure` takes it: the body and a point on the item, its index, or
/// both (the point finds the item without an index; an index alone names it, as `model.faces`
/// and `model.edges` list it, even after a joint has moved the body) (#14011).
#[derive(serde::Deserialize)]
struct PickParams {
    body: String,
    #[serde(default)]
    point: Option<Vec3>,
    #[serde(default)]
    index: Option<usize>,
}

/// Resolves a face or edge pick to the [`Sel`] it means ([`resolve_pick`]).
fn read_pick(st: &solidcraft_doc::ModelState, face: bool, value: &Value) -> std::result::Result<Sel, String> {
    let PickParams { body, point, index } = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let (index, point) = resolve_pick(st, face, &body, point, index)?;
    Ok(if face { Sel::Face { body, index, point } } else { Sel::Edge { body, index, point } })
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
    let out = measure_items(s, &st, items)?;
    serde_json::to_value(MeasureResult { measured: Measured::Items(Box::new(out)), param_warnings: Vec::new() })
        .map_err(|e| bad("inspect.measure", e.to_string()))
}

/// The items `list` picks in `st`, each once, and the model they are in: a section's cut face is
/// measured as the flat sheet it is, and its edges and corners as that sheet's.
fn picked(
    s: &Session,
    st: &std::sync::Arc<solidcraft_doc::ModelState>,
    list: &[Value],
) -> Result<(Vec<Sel>, std::sync::Arc<solidcraft_doc::ModelState>)> {
    let cmd = "inspect.measure";
    let mut sels = Vec::new();
    let mut cuts = StandIns::new(st.clone());
    for value in list {
        let sel = match value.get("type").and_then(Value::as_str) {
            Some(kind @ ("face" | "edge")) => read_pick(st, kind == "face", value).map_err(|e| bad(cmd, e))?,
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
    Ok((sels, cuts.world()))
}

/// What [`measure_selections`] answers, measured in the placed model `st`.
fn measure_items(s: &Session, st: &std::sync::Arc<solidcraft_doc::ModelState>, items: &Value) -> Result<MeasuredItems> {
    let cmd = "inspect.measure";
    let list = items.as_array().ok_or_else(|| bad(cmd, "`items` must be a list of selections"))?;
    if list.is_empty() {
        return Err(bad(cmd, MEASURE_ITEM_COUNT));
    }
    if list.len() > MEASURE_MAX_ITEMS {
        return Err(bad(cmd, MEASURE_TOO_MANY));
    }
    let (sels, world) = picked(s, st, list)?;
    // Three or more measure only as round items or as a loop of edges: one that can be neither (a
    // body, a vertex, a plane) is refused before anything is measured, as the third item always was.
    if sels.len() > 2
        && !sels.iter().all(|x| {
            matches!(x, Sel::Edge { .. } | Sel::Face { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } | Sel::Profile { .. })
        })
    {
        return Err(bad(cmd, MEASURE_ITEM_COUNT));
    }
    let st = &world;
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
    out.area_moments = solidcraft_doc::measure_sel::area_moments(st, &described).map(super::measure_moments::area_moments);
    if let [one] = described.as_slice() {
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
    if let [a, b] = described.as_mut_slice() {
        let (between, _) = solidcraft_doc::measure_sel::measure_items(st, a, b).map_err(|e| match e {
            MeasureError::Cancelled => crate::EngineError::Cancelled("measure".into()),
            MeasureError::Failed(why) => crate::EngineError::Other(why),
        })?;
        out.set_between(between);
        out.part_offsets = part_offsets(s, st, &sels, &out);
    }
    Ok(out)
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
    /// What lies between two items: `distance_mm` and `min` are one.
    fn set_between(&mut self, found: Between) {
        let split = |found: Option<(f64, Vec3, Vec3)>| -> (Option<f64>, Option<[f64; 3]>, Option<[f64; 3]>, Option<[f64; 3]>) {
            let Some((d, p, q)) = found else { return (None, None, None, None) };
            (Some(d), Some(p.into()), Some(q.into()), Some((q - p).into()))
        };
        self.measure = Some(if found.centres.is_some() { MeasureKind::Center } else { MeasureKind::Min });
        (self.distance_mm, self.from, self.to, self.delta) = split(found.closest);
        self.min = self.distance_mm;
        self.closest_exact = found.closest_note.is_some().then_some(false);
        self.closest_note = found.closest_note;
        (self.max, self.max_from, self.max_to, self.max_delta) = split(found.farthest);
        (self.center_distance, self.center_from, self.center_to, self.center_delta) = split(found.centres);
        self.angle_deg = found.angle_deg.map(|deg| json!(deg));
    }
}
