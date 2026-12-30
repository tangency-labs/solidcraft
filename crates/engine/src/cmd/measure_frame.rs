//! The frame a measured pair's offsets follow (`inspect.measure` with `frame`, #44921): a placed
//! component's or a joint origin's axes, a plane or an axis. A plane says which way is out but not
//! where an X on it would point, and an axis not where one round it would, so each gives two
//! offsets, not three with a guessed direction. The distance never depends on the frame.

use cad_geom::about_line::{lean, off_line};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::measurements::MeasuredItem;
use solidcraft_doc::{Mat, ModelState};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::FaceSurface;

use super::measure_sel::{axis_named, describe, face_surface_of, plane_named, resolve_pick};
use super::measure_shape::Shape;
use super::measurements::{kept_pick, pick_now};
use crate::schema::inspect::{FrameKind, FrameOffset, FrameOffsets, MeasuredItems};
use crate::{Sel, Session};

/// What a frame can be, for a pick that is none.
const NO_FRAME: &str = "offsets follow a component, its origin, a joint origin, a plane, a flat face, an axis, a straight edge or a round face";

/// The most placements above a joint origin: an occurrence path holds as many.
const MAX_DEPTH: usize = 64;

/// A frame placed in the world.
enum Frame {
    Axes(Box<Axes>),
    Plane { point: Vec3, normal: Vec3 },
    Axis { origin: Vec3, dir: Vec3 },
}

struct Axes {
    /// The frame's coordinates to the world's.
    placed: Mat,
    /// The world's coordinates to the frame's.
    inverse: Mat,
}

/// A picked frame, found again after the design changed: a face or an edge by its lasting name and
/// the point picked on it, as a kept measurement finds one, so it is never another face that now
/// has the number of the one picked.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasureFrame {
    pick: Sel,
    kept: Option<MeasuredItem>,
}

impl MeasureFrame {
    /// `pick` as the frame. A face or an edge with no lasting name (a mesh body's) goes by its number.
    pub fn new(s: &Session, pick: &Sel) -> MeasureFrame {
        MeasureFrame { pick: pick.clone(), kept: kept_pick(s, pick) }
    }

    /// What was picked.
    pub fn pick(&self) -> &Sel {
        &self.pick
    }
}

impl Session {
    /// [`Session::measure_items`] with the offsets along `frame` too (`frame`), or why the frame
    /// can't be found any more (`frame_error`), the items measured all the same.
    pub fn measure_items_along(&self, items: &[Sel], frame: &MeasureFrame) -> Value {
        let measured = || {
            let world = self.world_state()?;
            // The frame alone, before anything to measure is picked.
            if items.is_empty() {
                return Ok((MeasuredItems::default(), world));
            }
            super::measure_sel::measure_items(self, &world, &json!(items), true).map(|(out, _)| (out, world))
        };
        let (mut out, world) = match measured() {
            Ok(measured) => measured,
            Err(e) => return json!({"error": e.to_string()}),
        };
        let pick = match &frame.kept {
            Some(kept) => pick_now(self, kept),
            None => serde_json::to_value(&frame.pick).map_err(|e| e.to_string()),
        };
        let why = match pick.and_then(|pick| offsets(self, &world, &pick, &out)) {
            Ok(along) => {
                out.frame = Some(along);
                None
            }
            Err(why) => Some(why),
        };
        let mut reply = serde_json::to_value(out).unwrap_or(Value::Null);
        if let Some(why) = why {
            reply["frame_error"] = json!(why);
        }
        reply
    }
}

/// The offsets of `out`, measured in the placed model `st`, along the frame `pick` names.
pub(super) fn offsets(s: &Session, st: &ModelState, pick: &Value, out: &MeasuredItems) -> Result<FrameOffsets, String> {
    let frame = frame_of(s, st, &sel_of(st, pick)?)?;
    let along = |delta: Option<[f64; 3]>| delta.map(Vec3::from).filter(|v| v.is_finite()).map(|v| frame.offset(v));
    let (kind, origin, directions) = frame.shown();
    Ok(FrameOffsets {
        kind,
        origin,
        directions,
        delta: along(out.delta),
        max_delta: along(out.max_delta),
        center_delta: along(out.center_delta),
        point: single_point(out).map(|p| frame.place(p)),
    })
}

/// The one point measured, when it is the only item.
fn single_point(out: &MeasuredItems) -> Option<Vec3> {
    let [item] = out.items.as_slice() else { return None };
    serde_json::from_value(item.get("position")?.clone()).ok().filter(|p: &Vec3| p.is_finite())
}

/// The pick a `frame` parameter names: a selection, or its short form.
fn sel_of(st: &ModelState, pick: &Value) -> Result<Sel, String> {
    let name = |key: &str| pick.get(key).and_then(Value::as_str).map(str::to_owned);
    match pick.get("type").and_then(Value::as_str) {
        Some(kind @ ("face" | "edge")) => resolve_pick(st, kind == "face", pick),
        Some(_) => serde_json::from_value(pick.clone()).map_err(|e| e.to_string()),
        None => {
            if let Some(name) = name("axis") {
                return Ok(Sel::Axis { name, feature: None });
            }
            if let Some(name) = name("plane") {
                return Ok(Sel::Plane { name, feature: None });
            }
            if let Some(name) = name("joint_origin") {
                return Ok(Sel::JointOrigin { name });
            }
            let path = match pick.get("occurrence") {
                Some(Value::Number(id)) => id.as_u64().map(|id| vec![id]),
                Some(path) => serde_json::from_value(path.clone()).ok(),
                None => None,
            };
            path.map(|path| Sel::Occurrence { path }).ok_or_else(|| NO_FRAME.to_string())
        }
    }
}

fn frame_of(s: &Session, st: &ModelState, sel: &Sel) -> Result<Frame, String> {
    let missing = || "the picked frame is not in the design now".to_string();
    let axis = |origin: Vec3, dir: Vec3| dir.unit().map(|dir| Frame::Axis { origin, dir: dir.vec() }).ok_or_else(missing);
    let plane = |point: Vec3, normal: Vec3| normal.unit().map(|n| Frame::Plane { point, normal: n.vec() }).ok_or_else(missing);
    match sel {
        Sel::Occurrence { path } => axes(&shown(s, path)?, path.len()),
        // The design's own origin point, as the Browser picks it.
        Sel::Vertex { body, point } if body.is_empty() && *point == Vec3::ZERO => axes(&solidcraft_doc::IDENTITY, 1),
        Sel::JointOrigin { name } => {
            let origin = s.joint_origin_for_alignment(&json!(name)).map_err(|e| e.to_string())?;
            let placed = s.shown_document().origin_world(&s.model.state(), &origin).map_err(|e| e.to_string())?;
            axes(&placed, MAX_DEPTH)
        }
        Sel::Plane { name, feature: None } | Sel::Axis { name, feature: None } | Sel::ConstructionPoint { name, feature: None }
            if let Some(datum) = crate::origins::datum(name) =>
        {
            let placed = shown(s, &datum.path)?;
            match datum.item.geom().placed(&placed) {
                ConstructGeom::Plane(p) => plane(p.origin, p.normal()),
                ConstructGeom::Axis { origin, dir } => axis(origin, dir),
                ConstructGeom::Point(_) => axes(&placed, datum.path.len()),
            }
        }
        Sel::Plane { name, feature } => plane_named(s, name, *feature).ok_or_else(missing).and_then(|(point, normal)| plane(point, normal)),
        Sel::Axis { name, feature } => axis_named(s, name, *feature).ok_or_else(missing).and_then(|(origin, dir)| axis(origin, dir)),
        Sel::Face { body, index, .. } => {
            let b = st.body(body).ok_or_else(missing)?;
            // The view shows the frame at the face, not where its surface happens to start.
            let beside = || b.body.point_inside_face(*index).ok().filter(|p| p.is_finite());
            match face_surface_of(b, *index) {
                Some(FaceSurface::Plane { normal, point }) => plane(beside().unwrap_or(point), normal.vec()),
                Some(FaceSurface::Cylinder { origin, axis: dir, .. } | FaceSurface::Cone { apex: origin, axis: dir, .. }) => {
                    let level = beside().map(|p| p - off_line(p, origin, dir.vec()));
                    axis(level.unwrap_or(origin), dir.vec())
                }
                Some(FaceSurface::Torus { center, axis: dir, .. }) => axis(center, dir.vec()),
                None if b.body.is_mesh() => described(s, st, sel),
                _ => Err(NO_FRAME.into()),
            }
        }
        Sel::Edge { body, index, .. } => {
            let b = st.body(body).ok_or_else(missing)?;
            if b.body.is_mesh() {
                return described(s, st, sel);
            }
            if let Some(line) = b.body.edge_line(*index) {
                return axis(line.start, line.direction);
            }
            let circle = solidcraft_kernel::edge_circle(&b.body, *index).ok_or(NO_FRAME)?;
            axis(circle.center, circle.axis.vec())
        }
        Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } => described(s, st, sel),
        _ => Err(NO_FRAME.into()),
    }
}

/// A sketch's line, or a flat face or an edge of a mesh body, whose triangles are its geometry.
fn described(s: &Session, st: &ModelState, sel: &Sel) -> Result<Frame, String> {
    match describe(s, st, sel).map(|item| item.shape) {
        Some(Shape::Plane { point, normal }) => Ok(Frame::Plane { point, normal: normal.vec() }),
        Some(Shape::Line { a, b }) => UnitVec3::new(b - a).map(|dir| Frame::Axis { origin: a, dir: dir.vec() }).ok_or_else(|| NO_FRAME.to_string()),
        Some(Shape::Round { center, axis, .. }) => Ok(Frame::Axis { origin: center, dir: axis.vec() }),
        Some(_) => Err(NO_FRAME.into()),
        None => Err("the picked frame is not in the design now".into()),
    }
}

/// Where the occurrence at `path` is shown.
fn shown(s: &Session, path: &[u64]) -> Result<Mat, String> {
    if !path.iter().all(|id| s.doc.active_occurrences().any(|o| o.id == *id)) {
        return Err("the component of the picked frame is not in the design now".into());
    }
    s.shown_occurrence_placement(path).map(|p| p.world).map_err(|e| e.to_string())
}

/// The axes of `placed`, a product of at most `placements` placements.
fn axes(placed: &Mat, placements: usize) -> Result<Frame, String> {
    let exact = solidcraft_doc::exact_placement(placed).filter(|_| solidcraft_doc::is_composed_placement(placed, placements));
    exact
        .and_then(|placed| Some(Frame::Axes(Box::new(Axes { inverse: solidcraft_doc::mat_inverse(&placed)?, placed }))))
        .ok_or_else(|| "the picked frame's axes can't be read".to_string())
}

impl Frame {
    /// `v`, from the first pick to the second, as the frame has it. A placement turns it, so where
    /// the frame stands does not change a number.
    fn offset(&self, v: Vec3) -> FrameOffset {
        match self {
            Frame::Axes(axes) => FrameOffset::Axes(solidcraft_doc::apply_vector(&axes.inverse, v).into()),
            Frame::Plane { normal, .. } => FrameOffset::Plane { square_to: lean(v, *normal), along: Some(off_line(v, Vec3::ZERO, *normal).len()) },
            Frame::Axis { dir, .. } => FrameOffset::Axis { along: Some(lean(v, *dir)), across: off_line(v, Vec3::ZERO, *dir).len() },
        }
    }

    /// Where `p` is, seen from the frame. A plane and an axis have no place of their own along
    /// them to count from, so they give one number.
    fn place(&self, p: Vec3) -> FrameOffset {
        match self {
            Frame::Axes(axes) => FrameOffset::Axes(solidcraft_doc::apply_point(&axes.inverse, p).into()),
            Frame::Plane { point, normal } => FrameOffset::Plane { square_to: lean(p - *point, *normal), along: None },
            Frame::Axis { origin, dir } => FrameOffset::Axis { along: None, across: off_line(p, *origin, *dir).len() },
        }
    }

    /// What it is, a point of it and its directions in the world.
    fn shown(&self) -> (FrameKind, [f64; 3], Vec<[f64; 3]>) {
        match self {
            Frame::Axes(axes) => (
                FrameKind::Axes,
                solidcraft_doc::apply_point(&axes.placed, Vec3::ZERO).into(),
                [Vec3::X, Vec3::Y, Vec3::Z].map(|v| solidcraft_doc::apply_vector(&axes.placed, v).into()).to_vec(),
            ),
            Frame::Plane { point, normal } => (FrameKind::Plane, (*point).into(), vec![(*normal).into()]),
            Frame::Axis { origin, dir } => (FrameKind::Axis, (*origin).into(), vec![(*dir).into()]),
        }
    }
}
