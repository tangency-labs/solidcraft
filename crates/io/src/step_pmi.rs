//! Model annotations (RFC 0025) as AP242 semantic PMI for a STEP export: which datum and which
//! frame becomes which record. The kernel's STEP writer writes the entities
//! (`solidcraft_kernel::step_export_bodies_with_pmi` for a flat file,
//! `solidcraft_kernel::step_export_products_with_pmi` for a component tree).
//!
//! In a component tree ([`step_pmi_by_component`]) each component's annotations are written on its
//! own part, with its own datum letters, once however often it is placed. One that reaches another
//! component, or one placed copy, is listed with why.
//!
//! - A datum on a face, or on a Ø or R dimension's cylinder, cone or sphere, becomes a datum
//!   feature and its datum.
//! - A frame becomes the geometric tolerance of its characteristic on the same faces, with its
//!   datums as a datum system, Ⓜ and Ⓛ as modifiers, and a Ø or SØ zone as its zone form.
//! - A Ø or R dimension becomes a `diameter` or `radius` size on the same faces; a distance
//!   between two projected model edges (or faces seen edge-on) a linear distance between those
//!   edges. An angle between two projected model edges (or faces seen edge-on) becomes an
//!   angular location between those edges, in radians. ± deviations and limits become the dimension's lower and upper limits, an ISO 286
//!   class its limits-and-fits class; an exact (basic) or auxiliary dimension is qualified as
//!   theoretical or auxiliary.
//! - A datum on a Ø or R dimension that is written becomes part of that size: one size with
//!   datum feature and its datum.
//! - A distance's end projected from a model corner is written on that corner's `VERTEX_POINT`.
//! - A datum or a frame on a model edge is written on that edge's `EDGE_CURVE`.
//! - A dimension of an ordinary sketch with a tolerance, or an exact one, is written as one on a
//!   plane is, on the faces its sketch made ([`solidcraft_doc::sketch_pmi`]).
//! - Not written yet, each listed with why: a frame on a dimension
//!   that is not a Ø or R of a model circle, a projected zone, annotations on parts placed in an
//!   assembly, in a flat file a datum whose letter another component's datum took (one part holds
//!   each letter once), frames naming a datum of their component that is not written, frames the standard's
//!   grammar refuses,
//!   an angle from the sketch's own axes, arc sweeps and other dimension kinds, distances from a circle's centre, counts
//!   of like features, a basic dimension with a tolerance, and a fit between two classes.

use std::cell::RefCell;
use std::collections::HashMap;

use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, annotated_face};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace, Status};
use solidcraft_doc::sketch_pmi::{End, On, SketchPmi};
use solidcraft_doc::{Document, ModelBody, ModelState, WorldNames};
use solidcraft_geom::gdt::{Characteristic, MaterialModifier, ZoneShape};
use solidcraft_kernel::{
    FaceSurface, PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured, PmiQualifier, PmiSize,
    PmiTolerance, PmiToleranceKind, PmiVertex, PmiZone, StepPmi,
};
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, DimensionRole, DimensionTolerance, Link, LinkKind, LinkSource};

/// How far a Ø or R dimension's saved model point may lie off its face and still find it, mm.
const ON_FACE: f64 = 1e-4;

/// What a STEP export with PMI wrote, and what it could not.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct PmiReport {
    /// Datums written.
    pub datums: usize,
    /// Geometric tolerances written.
    pub tolerances: usize,
    /// Dimensions written.
    pub dimensions: usize,
    /// One line for each datum, frame or dimension not written, with why.
    pub not_written: Vec<String>,
}

fn material(m: Option<MaterialModifier>) -> Option<PmiMaterial> {
    m.map(|m| match m {
        MaterialModifier::Maximum => PmiMaterial::Maximum,
        MaterialModifier::Least => PmiMaterial::Least,
    })
}

/// The tolerance entity for `c`. ISO's ◎ on a derived axis (a frame on a size dimension) is
/// coaxiality; on anything else, concentricity.
fn kind(c: Characteristic, on_size: bool) -> PmiToleranceKind {
    match c {
        Characteristic::Straightness => PmiToleranceKind::Straightness,
        Characteristic::Flatness => PmiToleranceKind::Flatness,
        Characteristic::Roundness => PmiToleranceKind::Roundness,
        Characteristic::Cylindricity => PmiToleranceKind::Cylindricity,
        Characteristic::LineProfile => PmiToleranceKind::LineProfile,
        Characteristic::SurfaceProfile => PmiToleranceKind::SurfaceProfile,
        Characteristic::Parallelism => PmiToleranceKind::Parallelism,
        Characteristic::Perpendicularity => PmiToleranceKind::Perpendicularity,
        Characteristic::Angularity => PmiToleranceKind::Angularity,
        Characteristic::Position => PmiToleranceKind::Position,
        Characteristic::Concentricity if on_size => PmiToleranceKind::Coaxiality,
        Characteristic::Concentricity => PmiToleranceKind::Concentricity,
        Characteristic::Symmetry => PmiToleranceKind::Symmetry,
        Characteristic::CircularRunout => PmiToleranceKind::CircularRunout,
        Characteristic::TotalRunout => PmiToleranceKind::TotalRunout,
    }
}

/// A body of a STEP file.
#[derive(Clone, Copy)]
pub(crate) enum FileBody<'a> {
    /// The model's body, as it is before placing occurrences.
    Own(&'a ModelBody),
    /// A further placement of a body, where it stands in the design. Only a projected curve is on one.
    Placed(&'a ModelBody),
}

/// The exact bodies a STEP file has PMI on. An index is a body's place in the file, and a face, an
/// edge or a vertex has one index wherever its body stands. A name does not: edges between the same
/// two faces are numbered along the axis they spread on (`~n`), so a turned body can have the
/// numbers the other way round.
pub(crate) struct Bodies<'a> {
    doc: &'a Document,
    /// The model before placing occurrences.
    local: &'a ModelState,
    /// The bodies of the file, in its order.
    file: Vec<FileBody<'a>>,
    /// Bodies as a component sees them, by the component and their place in the file.
    moved: RefCell<HashMap<(u64, usize), ModelBody>>,
}

impl<'a> Bodies<'a> {
    pub(crate) fn new(doc: &'a Document, local: &'a ModelState, file: Vec<FileBody<'a>>) -> Self {
        Bodies { doc, local, file, moved: RefCell::default() }
    }

    /// The body a datum's or a frame's own face or edge is on. The model names those on the body
    /// before placing occurrences.
    fn named(&self, body: &str, origin_feature: u64) -> Result<(usize, &'a ModelBody), String> {
        let own = self.file.iter().enumerate().filter_map(|(i, b)| match b {
            FileBody::Own(b) => Some((i, *b)),
            FileBody::Placed(_) => None,
        });
        let mut found = own.filter(|(_, b)| b.name == body && b.feature == origin_feature);
        found.next().ok_or_else(|| format!("body `{body}` is not in the export"))
    }

    /// The body `body` a projected curve or point of `plane` comes from, where `link`'s name and
    /// saved point are taken: on the body itself for one read from a placement of its own, else in
    /// the frame of the plane's component.
    fn linked(&self, plane: &AnnotationPlane, link: &Link, body: &str) -> Result<(usize, ModelBody), String> {
        let missing = || format!("body `{body}` is not in the export");
        let find = |name: &str| self.file.iter().position(|b| matches!(b, FileBody::Own(b) | FileBody::Placed(b) if b.name == name));
        if let Some(placement) = &link.placement {
            let own = self.local.body(body).ok_or_else(missing)?;
            let name = WorldNames::new(self.doc, self.local).name(&own.name, self.doc.model_body_component(own), &placement.source);
            return Ok((find(&name).ok_or_else(missing)?, own.clone()));
        }
        let index = find(body).ok_or_else(missing)?;
        let (b, in_world) = match self.file.get(index).ok_or_else(missing)? {
            FileBody::Own(b) => (b, false),
            FileBody::Placed(b) => (b, true),
        };
        let seen = (plane.component, index);
        if let Some(moved) = self.moved.borrow().get(&seen) {
            return Ok((index, moved.clone()));
        }
        let moved = solidcraft_doc::body_seen_from(self.doc, self.local, plane.component, b, in_world);
        let moved = moved.map_err(|e| format!("body `{body}` cannot be moved: {e}"))?;
        self.moved.borrow_mut().insert(seen, moved.clone());
        Ok((index, moved))
    }
}

/// The export's body and face that `face` names.
fn face_of(bodies: &Bodies, face: &ModelFace) -> Result<PmiFace, String> {
    if !face.path.is_empty() {
        return Err("it is on a part placed in an assembly; a flat export writes PMI for the design's own bodies".into());
    }
    let (index, b) = bodies.named(&face.body, face.origin_feature)?;
    let found = annotated_face(b, &face.name).ok_or_else(|| format!("face `{}` is not found as one face", face.name))?;
    Ok(PmiFace { body: index, face: found })
}

/// The export's body and record edge that `edge` names: the one edge with that persistent name.
fn edge_of(bodies: &Bodies, edge: &ModelEdge) -> Result<PmiEdge, String> {
    if !edge.path.is_empty() {
        return Err("it is on a part placed in an assembly; a flat export writes PMI for the design's own bodies".into());
    }
    let (index, b) = bodies.named(&edge.body, edge.origin_feature)?;
    let names = solidcraft_doc::naming::edge_names(b);
    let mut named = names.iter().enumerate().filter(|(_, n)| **n == edge.name).map(|(i, _)| i);
    match (named.next(), named.next()) {
        (Some(found), None) => Ok(PmiEdge { body: index, edge: found }),
        _ => Err(format!("edge `{}` is not found as one edge", edge.name)),
    }
}

/// The faces of the feature of size a Ø or R dimension on `plane` measures: the faces of the
/// linked body that are not planes, found by the persistent names the projected circle keeps (an
/// edge's name is its faces' names), else through the model point it was projected from.
fn size_faces(bodies: &Bodies, plane: &AnnotationPlane, constraint: &str) -> Result<Vec<PmiFace>, String> {
    let sketch = &plane.sketch;
    let c = sketch.constraints.iter().find(|c| c.id == constraint).ok_or_else(|| format!("its dimension `{constraint}` is gone"))?;
    let (ConstraintKind::Diameter { c: curve, .. } | ConstraintKind::Radius { c: curve, .. }) = c.kind else {
        return Err("its dimension is not a ⌀ or R; other sizes are not written yet".into());
    };
    circle_faces(bodies, plane, curve)
}

/// The faces a projected circle `curve` of `plane`'s sketch lies on, as [`size_faces`] finds them.
fn circle_faces(bodies: &Bodies, plane: &AnnotationPlane, curve: usize) -> Result<Vec<PmiFace>, String> {
    let sketch = &plane.sketch;
    let link = sketch.curves.get(curve).and_then(|x| x.link.as_deref()).and_then(|id| sketch.links.iter().find(|l| l.id == id));
    let Some(link) = link else { return Err("its dimension's circle is not projected from the model".into()) };
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at }) = &link.source else {
        return Err("its dimension's circle is not projected from a model edge or face".into());
    };
    let (index, b) = bodies.linked(plane, link, body)?;
    let name = match &link.source {
        LinkSource::Face { .. } => link.face_name.clone(),
        _ => link.edge_name.clone().or_else(|| link.curve_edges.first().cloned()),
    };
    // An edge's name is its faces' names, sorted and joined by `|`, `~n` numbering its pieces.
    let named: Vec<usize> = name
        .iter()
        .flat_map(|n| n.split('~').next().unwrap_or_default().split('|').map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|n| annotated_face(&b, &n))
        .collect();
    let candidates: Vec<usize> = if named.is_empty() {
        (0..b.body.face_count()).filter(|f| b.body.point_lies_on_face(*f, *at, ON_FACE).ok().flatten().is_some()).collect()
    } else {
        named
    };
    let mut faces: Vec<PmiFace> = candidates
        .iter()
        .filter(|f| !matches!(solidcraft_kernel::face_surface(&b.body, **f), Some(FaceSurface::Plane { .. })))
        .map(|face| PmiFace { body: index, face: *face })
        .collect();
    faces.sort();
    faces.dedup();
    if faces.is_empty() {
        let on = name.map_or_else(|| "at its saved point".to_owned(), |n| format!("on edge `{n}`"));
        return Err(format!("no curved face of `{body}` is found {on} where its dimension measures"));
    }
    Ok(faces)
}

/// The like features of the feature whose faces a `n×` Ø or R measures, each by its faces: the
/// kernel finds them (`solidcraft_kernel::like_features`, whole round holes or bosses of one
/// radius and length); the count names how many there are.
fn like_features(bodies: &Bodies, faces: &[PmiFace], n: u32) -> Result<Vec<Vec<PmiItem>>, String> {
    let Some(first) = faces.first() else { return Err("its feature has no faces".into()) };
    let Some(FileBody::Own(b) | FileBody::Placed(b)) = bodies.file.get(first.body) else { return Err("its body is not in the export".into()) };
    let groups = solidcraft_kernel::like_features(&b.body).map_err(|e| format!("its like features are not found: {e}"))?;
    let group = groups
        .iter()
        .find(|g| g.iter().any(|f| faces.iter().all(|x| x.body == first.body && f.faces.contains(&x.face))))
        .ok_or_else(|| format!("the feature it measures on `{}` is not a whole round hole or boss, so its {n}× is not checked", b.name))?;
    if group.len() != n as usize {
        return Err(format!("it says {n}× but `{}` has {} like features of that size", b.name, group.len()));
    }
    Ok(group.iter().map(|f| f.faces.iter().map(|face| PmiItem::Face(PmiFace { body: first.body, face: *face })).collect()).collect())
}

/// The model edge a dimension's end lies on: the edge a projected edge names, or for a projected
/// face's boundary, the edge its curve `curve` (of the link's curves) was projected from.
fn end_edge(bodies: &Bodies, plane: &AnnotationPlane, link: &str, curve: Option<usize>) -> Result<PmiItem, String> {
    let sketch = &plane.sketch;
    let link = sketch.links.iter().find(|l| l.id == link).ok_or_else(|| "one of its ends is not projected from the model".to_owned())?;
    let (body, at, name) = match &link.source {
        LinkSource::Edge { body, at } => (body, *at, link.edge_name.clone()),
        LinkSource::Face { body, at } => {
            let index = curve.and_then(|c| sketch.link_curves(&link.id).iter().position(|x| *x == c));
            (body, *at, index.and_then(|i| link.curve_edges.get(i)).filter(|n| !n.is_empty() && link.kind != LinkKind::Intersect).cloned())
        }
        LinkSource::Vertex { body, at } => return end_vertex(bodies, plane, link, body, *at),
        _ => return Err("one of its ends is not on a model edge or face".into()),
    };
    let (index, b) = bodies.linked(plane, link, body)?;
    let names = solidcraft_doc::naming::edge_names(&b);
    let named: Vec<usize> = name.iter().flat_map(|n| names.iter().enumerate().filter(move |(_, x)| *x == n).map(|(i, _)| i)).collect();
    let edge = match (named.as_slice(), &link.source) {
        ([edge], _) => *edge,
        // No name, or one that finds no single edge: the edge through the saved point, for an
        // edge link only (a face link's point is inside the face).
        (_, LinkSource::Edge { .. }) => {
            let reach = (b.body.size() * 2e-3).max(1e-3);
            let near: Vec<usize> =
                (0..names.len()).filter(|e| solidcraft_kernel::edge_distance(&b.body, *e, at).ok().flatten().is_some_and(|d| d <= reach)).collect();
            match near.as_slice() {
                [edge] => *edge,
                _ => return Err(format!("no single edge of `{body}` is found where one of its ends was projected from")),
            }
        }
        _ => return Err(format!("the edge of `{body}` one of its ends was projected from is not found by name")),
    };
    Ok(PmiItem::Edge(PmiEdge { body: index, edge }))
}

/// The model vertex a dimension's end on `plane` was projected from: the one vertex with its
/// persistent name, else the vertex at its saved point.
fn end_vertex(bodies: &Bodies, plane: &AnnotationPlane, link: &Link, body: &str, at: cad_values::Vec3) -> Result<PmiItem, String> {
    let (index, b) = bodies.linked(plane, link, body)?;
    let names = solidcraft_doc::naming::vertex_names(&b);
    let mut named = names.iter().enumerate().filter(|(_, n)| Some(*n) == link.vertex_name.as_ref()).map(|(i, _)| i);
    let vertex = match (named.next(), named.next()) {
        (Some(found), None) => found,
        _ => solidcraft_doc::naming::vertex_index_at(&b, at)
            .ok_or_else(|| format!("no corner of `{body}` is found where one of its ends was projected from"))?,
    };
    Ok(PmiItem::Vertex(PmiVertex { body: index, vertex }))
}

/// How many like features `c` measures, when more than one: a ⌀ or R only.
fn count(c: &Constraint) -> Result<Option<u32>, String> {
    let count = c.count.filter(|n| *n > 1);
    if count.is_some() && !matches!(c.kind, ConstraintKind::Diameter { .. } | ConstraintKind::Radius { .. }) {
        return Err("a count of like features is written on a ⌀ or R only".into());
    }
    Ok(count)
}

/// A ⌀ or R on `faces`, or on each of the `count` like features of theirs.
fn size(bodies: &Bodies, c: &Constraint, faces: Vec<PmiFace>, count: Option<u32>) -> Result<PmiMeasured, String> {
    let size = if matches!(c.kind, ConstraintKind::Radius { .. }) { PmiSize::Radius } else { PmiSize::Diameter };
    Ok(match count {
        None => PmiMeasured::Size { size, items: faces.into_iter().map(PmiItem::Face).collect() },
        Some(n) => PmiMeasured::PatternSize { size, features: like_features(bodies, &faces, n)? },
    })
}

/// A dimension of value `value` on what it measures: its role `role`, and its tolerance `tolerance`,
/// which is told beside that value, as deviations or a fit.
fn annotated(role: DimensionRole, tolerance: Option<&DimensionTolerance>, measured: PmiMeasured, value: f64) -> Result<PmiDimension, String> {
    let qualifier = match role {
        DimensionRole::Normal => None,
        DimensionRole::Exact => Some(PmiQualifier::Theoretical),
        DimensionRole::Auxiliary => Some(PmiQualifier::Auxiliary),
    };
    let (deviations, fit) = match tolerance {
        None => (None, None),
        Some(DimensionTolerance::PlusMinus { plus, minus }) => (Some([*plus, -*minus]), None),
        Some(DimensionTolerance::Limits { upper, lower }) => (Some([upper - value, lower - value]), None),
        Some(DimensionTolerance::Fit { fit }) => (None, Some(fit_class(fit)?)),
    };
    Ok(PmiDimension { measured, value, deviations, qualifier, fit, datum: None })
}

/// Refuses an exact dimension with a tolerance: a file a hand edit made can hold one.
fn exact_or_toleranced(c: &Constraint) -> Result<(), String> {
    if c.role == DimensionRole::Exact && c.tolerance.is_some() {
        return Err("it is exact (basic) and has a tolerance; a basic dimension has none".into());
    }
    Ok(())
}

/// An angle dimension's value, when STEP can hold it.
fn angle_value(c: &Constraint, value: f64) -> Result<f64, String> {
    let value = value.abs();
    if !(value > 0.0 && value < std::f64::consts::TAU) {
        return Err(format!("its angle {}° is not between 0 and 360°", value.to_degrees()));
    }
    if matches!(c.tolerance, Some(DimensionTolerance::Fit { .. })) {
        return Err("an ISO 286 class is for a length, not an angle".into());
    }
    Ok(value)
}

/// A length's value, when STEP can hold it. What a solve leaves of a length of 0 is 0 too.
fn length_value(value: f64) -> Result<f64, String> {
    let value = value.abs();
    if value.is_finite() && value > 1e-9 { Ok(value) } else { Err("its length is 0; a STEP dimension's length is above 0".into()) }
}

/// A dimension of an ordinary sketch as a STEP dimension, on the faces its sketch made. A sketch
/// gives a length or an angle a sign for the way it runs, which STEP has none for: the tolerance is
/// told again beside the value without it.
fn sketch_dimension(bodies: &Bodies, pmi: &SketchPmi) -> Result<PmiDimension, String> {
    let c = &pmi.dimension;
    exact_or_toleranced(c)?;
    let on = pmi.on.as_ref().map_err(|status| match status {
        Status::Ok | Status::Overridden => "it is not found on the part".to_owned(),
        Status::Ambiguous(found) => format!("{} faces, on several bodies, fit it, and none is chosen", found.len()),
        Status::Suppressed => "a feature it depends on is suppressed or rolled back".into(),
        Status::Failed(why) => format!("a feature it depends on failed: {why}"),
        Status::Lost(why, _) | Status::Unmeasurable(why) => why.clone(),
    })?;
    let faces = |named: &[ModelFace]| named.iter().map(|face| face_of(bodies, face)).collect::<Result<Vec<PmiFace>, String>>();
    let items = |named: &[ModelFace]| Ok::<_, String>(faces(named)?.into_iter().map(PmiItem::Face).collect::<Vec<_>>());
    let end = |end: &End| match end {
        End::Flat(named) => items(named),
        End::Axis(face) => Ok(vec![PmiItem::Centre(face_of(bodies, face)?)]),
    };
    let value = c.kind.value().ok_or_else(|| "it has no value".to_owned())?;
    let count = count(c)?;
    let (measured, shown) = match on {
        On::Round(named) => (size(bodies, c, faces(named)?, count)?, length_value(value)?),
        On::Between(from, to) => (PmiMeasured::Distance { from: end(from)?, to: end(to)? }, length_value(value)?),
        On::Angle(from, to) => (PmiMeasured::Angle { from: items(from)?, to: items(to)? }, angle_value(c, value)?),
    };
    let tolerance = c.tolerance.as_ref().map(|t| t.beside(value, shown));
    annotated(c.role, tolerance.as_ref(), measured, shown)
}

/// A plane dimension as a STEP dimension: a ⌀ or R on the faces of its circle, or a distance or
/// an angle between the model edges its two ends lie on.
fn dimension(bodies: &Bodies, plane: &AnnotationPlane, c: &Constraint) -> Result<PmiDimension, String> {
    exact_or_toleranced(c)?;
    let count = count(c)?;
    let sketch = &plane.sketch;
    // The circle or arc whose centre point `p` is (an ellipse's centre is not written).
    let centre = |p: usize| -> Option<usize> {
        sketch.curves.iter().position(|cu| matches!(cu.kind, CurveKind::Circle { c: at, .. } | CurveKind::Arc { c: at, .. } if at == p))
    };
    // A point's end: the projected curve it ends, else the point's own link.
    let point_end = |p: usize| -> Result<PmiItem, String> {
        // A circle's centre: the axis of the hole or boss the circle was projected from.
        if let Some(curve) = centre(p) {
            let faces = circle_faces(bodies, plane, curve)?;
            let [face] = faces.as_slice() else {
                return Err("one of its ends is a circle's centre whose circle lies on more than one curved face".into());
            };
            return Ok(PmiItem::Centre(*face));
        }
        let ended = sketch.curves.iter().enumerate().find_map(|(ci, cu)| {
            let (a, b) = cu.kind.ends()?;
            (a == p || b == p).then(|| cu.link.clone().map(|link| (link, Some(ci))))?
        });
        let (link, curve) = ended
            .or_else(|| sketch.points.get(p).and_then(|x| x.link.clone()).map(|link| (link, None)))
            .ok_or_else(|| "one of its ends is not projected from the model".to_owned())?;
        end_edge(bodies, plane, &link, curve)
    };
    let curve_end = |l: usize| -> Result<PmiItem, String> {
        let link = sketch.curves.get(l).and_then(|x| x.link.clone()).ok_or_else(|| "one of its ends is not projected from the model".to_owned())?;
        end_edge(bodies, plane, &link, Some(l))
    };
    let (measured, value) = match c.kind {
        ConstraintKind::Diameter { value, .. } | ConstraintKind::Radius { value, .. } => {
            (size(bodies, c, size_faces(bodies, plane, &c.id)?, count)?, value)
        }
        ConstraintKind::Distance { p, q, value } | ConstraintKind::DistanceX { p, q, value } | ConstraintKind::DistanceY { p, q, value } => {
            (PmiMeasured::Distance { from: vec![point_end(p)?], to: vec![point_end(q)?] }, value)
        }
        ConstraintKind::PointLineDistance { p, l, value } => (PmiMeasured::Distance { from: vec![point_end(p)?], to: vec![curve_end(l)?] }, value),
        ConstraintKind::Angle { a, b, value, .. } => {
            let value = angle_value(c, value)?;
            (PmiMeasured::Angle { from: vec![curve_end(a)?], to: vec![curve_end(b)?] }, value)
        }
        ConstraintKind::LineAngle { .. } => return Err("it is an angle from the sketch's own axis, which is not on the model".into()),
        _ => return Err("only ⌀, R, linear distances and angles between two edges are written yet".into()),
    };
    if let PmiMeasured::Distance { from, to } | PmiMeasured::Angle { from, to } = &measured
        && from == to
    {
        return Err("both its ends are on one model edge; an edge's own length is not written yet".into());
    }
    annotated(c.role, c.tolerance.as_ref(), measured, value)
}

/// An ISO 286 class (`H7`, `js6`) split into its deviation letters and its grade.
fn fit_class(fit: &str) -> Result<PmiFit, String> {
    if !solidcraft_sketch::tolerance::valid_fit(fit) {
        return Err(format!("its fit {fit} is not one ISO 286 tolerance class; a fit between two classes is not written yet"));
    }
    let deviation = fit.trim_end_matches(|c: char| c.is_ascii_digit());
    Ok(PmiFit { deviation: deviation.to_owned(), grade: fit[deviation.len()..].to_owned() })
}

/// The faces or edge a datum or frame controls.
fn items(bodies: &Bodies, plane: &AnnotationPlane, controls: &ModelControls) -> Result<Vec<PmiItem>, String> {
    match controls {
        ModelControls::Face { face, .. } => face_of(bodies, face).map(|f| vec![PmiItem::Face(f)]),
        ModelControls::Edge { edge, .. } => edge_of(bodies, edge).map(|e| vec![PmiItem::Edge(e)]),
        ModelControls::Dimension { constraint } => {
            if plane.sketch.constraints.iter().any(|c| c.id == *constraint && c.count.is_some_and(|n| n > 1)) {
                return Err("it is on a size of several like features; a pattern of features is written for the size only yet".into());
            }
            Ok(size_faces(bodies, plane, constraint)?.into_iter().map(PmiItem::Face).collect())
        }
    }
}

/// The PMI for `annotations` and the sketch dimensions `sketches` on the export's `bodies`, and the
/// report of what it leaves out.
pub(crate) fn step_pmi(annotations: &Annotations, sketches: &[SketchPmi], bodies: &Bodies) -> (StepPmi, PmiReport) {
    let mut pmi = StepPmi::default();
    let mut report = PmiReport::default();
    // Datums on a Ø or R dimension that is written: (plane, dimension id, letters). The dimension
    // carries them, as one size with datum feature.
    let mut on_sizes: Vec<(usize, String, String)> = Vec::new();
    // Datums written, each with its component: the file holds a letter once, and a frame names only
    // its own component's datum.
    let mut letters: Vec<(u64, &str)> = Vec::new();
    for (index, plane) in annotations.planes.iter().enumerate() {
        for d in &plane.datums {
            if letters.iter().any(|(_, l)| *l == d.letters) {
                report.not_written.push(format!("datum {} on {}: another datum {} is written already", d.letters, plane.name, d.letters));
                continue;
            }
            if let ModelControls::Dimension { constraint } = &d.controls
                && !on_sizes.iter().any(|(p, id, _)| *p == index && id == constraint)
                && let Some(c) = plane.sketch.constraints.iter().find(|c| c.id == *constraint)
            {
                match dimension(bodies, plane, c) {
                    Ok(PmiDimension { measured: PmiMeasured::Size { .. }, .. }) => {
                        on_sizes.push((index, constraint.clone(), d.letters.clone()));
                        letters.push((plane.component, &d.letters));
                        continue;
                    }
                    Ok(PmiDimension { measured: PmiMeasured::PatternSize { .. }, .. }) => {
                        report
                            .not_written
                            .push(format!("datum {} on {}: a datum on a pattern of features is not written yet", d.letters, plane.name));
                        continue;
                    }
                    _ => {}
                }
            }
            match items(bodies, plane, &d.controls) {
                Ok(items) => {
                    letters.push((plane.component, &d.letters));
                    pmi.datums.push(PmiDatum { label: d.letters.clone(), items });
                }
                Err(why) => report.not_written.push(format!("datum {} on {}: {why}", d.letters, plane.name)),
            }
        }
    }
    for plane in &annotations.planes {
        let standard = annotations.standard_in_use(plane.component, &bodies.doc.units);
        for f in &plane.frames {
            let what = format!("{} frame {} on {}", f.characteristic.text(), f.id, plane.name);
            let written = (|| {
                f.frame(standard).validate().map_err(|e| e.to_string())?;
                if f.zone.projected_height_mm.is_some() {
                    return Err("a projected zone is not written yet".to_owned());
                }
                if let Some(missing) = f.datums.iter().find(|r| !letters.contains(&(plane.component, &r.identifier))) {
                    let label = &missing.identifier;
                    return Err(if letters.iter().any(|(_, l)| l == label) {
                        format!("it names datum {label} of its own component, which is not written; the file's datum {label} is another component's")
                    } else {
                        format!("it names datum {label}, which is not written")
                    });
                }
                let items = items(bodies, plane, &f.controls)?;
                let on_size = matches!(f.controls, ModelControls::Dimension { .. });
                Ok(PmiTolerance {
                    kind: kind(f.characteristic, on_size),
                    name: f.id.to_string(),
                    value_mm: f.zone.value_mm,
                    zone: match f.zone.shape {
                        ZoneShape::Width => PmiZone::Width,
                        ZoneShape::Diameter => PmiZone::Diameter,
                        ZoneShape::SphericalDiameter => PmiZone::SphericalDiameter,
                    },
                    material: material(f.zone.material),
                    datums: f.datums.iter().map(|r| PmiDatumRef { label: r.identifier.clone(), material: material(r.material) }).collect(),
                    items,
                })
            })();
            match written {
                Ok(t) => pmi.tolerances.push(t),
                Err(why) => report.not_written.push(format!("{what}: {why}")),
            }
        }
    }
    for (index, plane) in annotations.planes.iter().enumerate() {
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            match dimension(bodies, plane, c) {
                Ok(mut d) => {
                    d.datum = on_sizes.iter().find(|(p, id, _)| *p == index && *id == c.id).map(|(_, _, letters)| letters.clone());
                    pmi.dimensions.push(d);
                }
                Err(why) => report.not_written.push(format!("dimension {} on {}: {why}", c.id, plane.name)),
            }
        }
    }
    for of in sketches {
        match sketch_dimension(bodies, of) {
            Ok(d) => pmi.dimensions.push(d),
            Err(why) => report.not_written.push(sketch_line(of, &why)),
        }
    }
    report.datums = letters.len();
    report.tolerances = pmi.tolerances.len();
    report.dimensions = pmi.dimensions.len();
    (pmi, report)
}

/// The parts of a component tree that PMI goes on.
pub(crate) struct Tree<'a> {
    /// The exact bodies of each component in the file, in export order, as the model has them.
    pub(crate) bodies: HashMap<u64, Vec<&'a ModelBody>>,
    /// The component each body of the design belongs to, by body name.
    pub(crate) owners: HashMap<&'a str, u64>,
    pub(crate) doc: &'a Document,
    /// The model before placing occurrences.
    pub(crate) local: &'a ModelState,
}

/// What a report calls `component`, whose datum letters are its own: its name, or `the design` for
/// what belongs to no component.
pub fn pmi_component(doc: &Document, component: u64) -> String {
    match doc.components.iter().find(|c| c.id == component) {
        Some(c) => c.name.clone(),
        None if component == 0 => "the design".into(),
        None => format!("component {component}"),
    }
}

impl Tree<'_> {
    /// Why what `controls` names on `plane` is not the plane's own component's alone: it is on
    /// another component's body, or on one placed copy of a part.
    fn reaches_out(&self, plane: &AnnotationPlane, controls: &ModelControls) -> Option<String> {
        // Each body it is on, and whether as one placed copy.
        let on: Vec<(&str, bool)> = match controls {
            ModelControls::Face { face, .. } => vec![(&face.body, !face.path.is_empty())],
            ModelControls::Edge { edge, .. } => vec![(&edge.body, !edge.path.is_empty())],
            ModelControls::Dimension { constraint } => {
                let c = plane.sketch.constraints.iter().find(|c| c.id == *constraint)?;
                let links = plane.sketch.constraint_links(&c.kind);
                links.into_iter().flat_map(|l| l.source.bodies().into_iter().map(|b| (b, l.placement.is_some()))).collect()
            }
        };
        let copy = || {
            let (body, _) = on.iter().find(|(_, copy)| *copy)?;
            Some(format!("it is on one placed copy of `{body}`; a requirement on one copy is not written yet"))
        };
        on.iter().find_map(|(body, _)| self.elsewhere(plane.component, body)).or_else(copy)
    }

    /// Why a requirement of `component` on `body` is not that component's alone: another one owns it.
    fn elsewhere(&self, component: u64, body: &str) -> Option<String> {
        let owner = self.owners.get(body).filter(|owner| **owner != component)?;
        let owner = pmi_component(self.doc, *owner);
        Some(format!("it is on body `{body}` of {owner}; a requirement on another component's body is not written yet"))
    }

    /// Why the sketch dimension `of` is not its sketch's own component's alone.
    fn sketch_reaches_out(&self, of: &SketchPmi) -> Option<String> {
        let on = of.on.as_ref().ok()?;
        on.faces().iter().find_map(|face| self.elsewhere(of.component, &face.body))
    }
}

/// The report's line for a sketch dimension that is not written.
fn sketch_line(of: &SketchPmi, why: &str) -> String {
    format!("dimension {} of sketch {}: {why}", of.dimension.id, of.name)
}

/// Takes every datum, frame and dimension `why_not` has a reason against off `plane`, with a line
/// for each.
fn take_off(plane: &mut AnnotationPlane, why_not: impl Fn(&AnnotationPlane, &ModelControls) -> Option<String>) -> Vec<String> {
    let whole = plane.clone();
    let mut lines = Vec::new();
    let mut keeps = |what: String, controls: &ModelControls| match why_not(&whole, controls) {
        Some(why) => {
            lines.push(format!("{what} on {}: {why}", whole.name));
            false
        }
        None => true,
    };
    plane.datums.retain(|d| keeps(format!("datum {}", d.letters), &d.controls));
    plane.frames.retain(|f| keeps(format!("{} frame {}", f.characteristic.text(), f.id), &f.controls));
    plane
        .sketch
        .constraints
        .retain(|c| !c.kind.is_dimension() || keeps(format!("dimension {}", c.id), &ModelControls::Dimension { constraint: c.id.clone() }));
    lines
}

/// The PMI of each component of `tree` for `annotations` and the sketch dimensions `sketches`, on that
/// component's own bodies as [`step_pmi`] writes it, and the report of all of them: each is counted
/// once, and each line of what is left out names its component.
pub(crate) fn step_pmi_by_component(annotations: &Annotations, sketches: &[SketchPmi], tree: &Tree) -> (HashMap<u64, StepPmi>, PmiReport) {
    let mut written = HashMap::new();
    let mut report = PmiReport::default();
    let mut components: Vec<u64> = Vec::new();
    for component in annotations.planes.iter().map(|p| p.component).chain(sketches.iter().map(|s| s.component)) {
        if !components.contains(&component) {
            components.push(component);
        }
    }
    for component in components {
        let mut own = Annotations {
            standards: annotations.standards.clone(),
            planes: annotations.planes.iter().filter(|p| p.component == component).cloned().collect(),
        };
        let bodies = tree.bodies.get(&component);
        let mut lines = Vec::new();
        for plane in &mut own.planes {
            lines.extend(take_off(plane, |plane, controls| {
                let out = tree.reaches_out(plane, controls);
                out.or_else(|| bodies.is_none().then(|| "its component is not in the export".to_owned()))
            }));
        }
        let mut own_sketches = Vec::new();
        for of in sketches.iter().filter(|s| s.component == component) {
            match tree.sketch_reaches_out(of).or_else(|| bodies.is_none().then(|| "its component is not in the export".to_owned())) {
                Some(why) => lines.push(sketch_line(of, &why)),
                None => own_sketches.push(of.clone()),
            }
        }
        let bodies = bodies.into_iter().flatten().map(|b| FileBody::Own(b)).collect();
        let (pmi, of) = step_pmi(&own, &own_sketches, &Bodies::new(tree.doc, tree.local, bodies));
        report.datums += of.datums;
        report.tolerances += of.tolerances;
        report.dimensions += of.dimensions;
        let name = pmi_component(tree.doc, component);
        report.not_written.extend(lines.into_iter().chain(of.not_written).map(|line| format!("{name}: {line}")));
        written.insert(component, pmi);
    }
    (written, report)
}
