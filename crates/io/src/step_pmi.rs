//! Model annotations (RFC 0025) as AP242 PMI for a flat STEP export: which datum and which frame
//! becomes which record, and which drawing shows it. The kernel's STEP writer writes the entities
//! (`solidcraft_kernel::step_export_bodies_with_pmi`).
//!
//! An annotation is a record (data) and a drawing of it. One whose record can't be written, but which
//! says something that holds of the part, is written as a drawing only, on the same faces. One that is
//! lost, wrong or not on the bodies exported is not written at all. The report says which.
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
//! - Not written as records yet, each listed with why: a frame on a dimension
//!   that is not a Ø or R of a model circle, a projected zone, annotations on parts placed in an
//!   assembly, a datum whose letter another component's datum took (the file holds each letter
//!   once), frames naming a datum of their component that is not written, frames the standard's
//!   grammar refuses,
//!   a distance whose two ends on the model are not as far apart as it says, as of a horizontal one between two corners,
//!   an angle from the sketch's own axes, arc sweeps and other dimension kinds, distances from a circle's centre, counts
//!   of like features, a basic dimension with a tolerance, and a fit between two classes.

use std::collections::BTreeMap;

use cad_geom::vec_geom::line_point_distance;
use cad_values::Vec3;
use solidcraft_doc::ModelBody;
use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, annotated_face, annotated_face_match};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace, Status};
use solidcraft_doc::sketch_pmi::{End, On, SketchPmi};
use solidcraft_geom::Vec3Geom;
use solidcraft_geom::gdt::{Characteristic, MaterialModifier, ZoneShape};
use solidcraft_kernel::{
    FaceSurface, PmiCallout, PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured, PmiQualifier,
    PmiShown, PmiSize, PmiTolerance, PmiToleranceKind, PmiVertex, PmiZone, StepPmi,
};
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, DimensionRole, DimensionTolerance, LinkKind, LinkSource, Sketch};

/// How far a Ø or R dimension's saved model point may lie off its face and still find it, mm.
const ON_FACE: f64 = 1e-4;

/// How far a distance on a plane and that between its ends on the model may differ and still be one, mm: what a STEP
/// file says two of its points may be apart and be one.
const SAME_LENGTH: f64 = 2e-5;

/// A model annotation, by the ids the design gives it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PmiKey {
    Datum(u64),
    Frame(u64),
    Dimension { plane: u64, dimension: String },
    SketchDimension { sketch: u64, dimension: String },
}

/// Each annotation as it is drawn, or why it can't be. What a drawing shows and what it is on is told
/// here ([`step_pmi`]), so whoever draws it leaves those two empty.
pub type PmiDrawings = BTreeMap<PmiKey, Result<PmiCallout, String>>;

/// What a STEP export writes of the annotations.
#[derive(Clone, Copy, Debug)]
pub enum PmiContent<'a> {
    /// The data a program reads.
    Data,
    /// The drawings alone, which are only looked at.
    Drawings(&'a PmiDrawings),
    /// Both, each drawing linked to the record it shows.
    Both(&'a PmiDrawings),
}

/// Why an annotation has no record in the file.
struct Refused {
    why: String,
    /// It can still be drawn, on these faces and edges (none where they aren't told): what it says
    /// holds, and only a record can't say it.
    on: Option<Vec<PmiItem>>,
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused { why, on: None }
    }
}

impl From<&str> for Refused {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

/// A refusal of an annotation that can still be drawn, on `on`.
fn drawn_only(on: Vec<PmiItem>, why: impl Into<String>) -> Refused {
    Refused { why: why.into(), on: Some(on) }
}

/// What a STEP export with PMI wrote, and what it could not.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct PmiReport {
    /// Datums written.
    pub datums: usize,
    /// Geometric tolerances written.
    pub tolerances: usize,
    /// Dimensions written.
    pub dimensions: usize,
    /// Annotations drawn.
    pub drawings: usize,
    /// Those of them that are linked to their record.
    pub linked: usize,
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

/// The export's body and face that `face` names.
fn face_of(bodies: &[&ModelBody], face: &ModelFace) -> Result<PmiFace, Refused> {
    if !face.path.is_empty() {
        return Err("it is on a part placed in an assembly; a flat export writes PMI for the design's own bodies".into());
    }
    let (index, b) = bodies
        .iter()
        .enumerate()
        .find(|(_, b)| b.name == face.body && b.feature == face.origin_feature)
        .ok_or_else(|| format!("body `{}` is not in the export", face.body))?;
    let (found, exact) = annotated_face_match(b, &face.name).ok_or_else(|| format!("face `{}` is not found as one face", face.name))?;
    if !exact {
        if !solidcraft_doc::naming::face_name_exact(b, found) {
            let why = format!("exact history is unavailable for face `{}`. Its geometry alone cannot confirm the match", face.name);
            return Err(drawn_only(Vec::new(), why));
        }
        return Err(format!("exact history no longer matches the saved name `{}`. Pick the intended face again", face.name).into());
    }
    Ok(PmiFace { body: index, face: found })
}

/// The export's body and record edge that `edge` names: the one edge with that persistent name.
fn edge_of(bodies: &[&ModelBody], edge: &ModelEdge) -> Result<PmiEdge, String> {
    if !edge.path.is_empty() {
        return Err("it is on a part placed in an assembly; a flat export writes PMI for the design's own bodies".into());
    }
    let (index, b) = bodies
        .iter()
        .enumerate()
        .find(|(_, b)| b.name == edge.body && b.feature == edge.origin_feature)
        .ok_or_else(|| format!("body `{}` is not in the export", edge.body))?;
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
fn size_faces(bodies: &[&ModelBody], plane: &AnnotationPlane, constraint: &str) -> Result<Vec<PmiFace>, Refused> {
    let sketch = &plane.sketch;
    let c = sketch.constraints.iter().find(|c| c.id == constraint).ok_or_else(|| format!("its dimension `{constraint}` is gone"))?;
    let (ConstraintKind::Diameter { c: curve, .. } | ConstraintKind::Radius { c: curve, .. }) = c.kind else {
        projected_from_export(bodies, sketch, c)?;
        return Err(drawn_only(Vec::new(), "its dimension is not a ⌀ or R; other sizes are not written yet"));
    };
    Ok(circle_faces(bodies, sketch, curve)?)
}

/// The faces a projected circle `curve` of `sketch` lies on, as [`size_faces`] finds them.
fn circle_faces(bodies: &[&ModelBody], sketch: &Sketch, curve: usize) -> Result<Vec<PmiFace>, String> {
    let link = sketch.curves.get(curve).and_then(|x| x.link.as_deref()).and_then(|id| sketch.links.iter().find(|l| l.id == id));
    let Some(link) = link else { return Err("its dimension's circle is not projected from the model".into()) };
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at }) = &link.source else {
        return Err("its dimension's circle is not projected from a model edge or face".into());
    };
    let (index, b) = bodies.iter().enumerate().find(|(_, b)| b.name == *body).ok_or_else(|| format!("body `{body}` is not in the export"))?;
    let name = match &link.source {
        LinkSource::Face { .. } => link.face_name.clone(),
        _ => link.edge_name.clone().or_else(|| link.curve_edges.first().cloned()),
    };
    // An edge's name is its faces' names, sorted and joined by `|`, `~n` numbering its pieces.
    let named: Vec<usize> = name
        .iter()
        .flat_map(|n| n.split('~').next().unwrap_or_default().split('|').map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|n| annotated_face(b, &n))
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
fn like_features(bodies: &[&ModelBody], faces: &[PmiFace], n: u32) -> Result<Vec<Vec<PmiItem>>, Refused> {
    let Some(first) = faces.first() else { return Err("its feature has no faces".into()) };
    let b = bodies.get(first.body).ok_or_else(|| "its body is not in the export".to_owned())?;
    let groups = solidcraft_kernel::like_features(&b.body).map_err(|e| format!("its like features are not found: {e}"))?;
    let group =
        groups.iter().find(|g| g.iter().any(|f| faces.iter().all(|x| x.body == first.body && f.faces.contains(&x.face)))).ok_or_else(|| {
            let on = faces.iter().copied().map(PmiItem::Face).collect();
            drawn_only(on, format!("the feature it measures on `{}` is not a whole round hole or boss, so its {n}× is not checked", b.name))
        })?;
    if group.len() != n as usize {
        return Err(format!("it says {n}× but `{}` has {} like features of that size", b.name, group.len()).into());
    }
    Ok(group.iter().map(|f| f.faces.iter().map(|face| PmiItem::Face(PmiFace { body: first.body, face: *face })).collect()).collect())
}

/// The model edge a dimension's end lies on: the edge a projected edge names, or for a projected
/// face's boundary, the edge its curve `curve` (of the link's curves) was projected from.
fn end_edge(bodies: &[&ModelBody], sketch: &Sketch, link: &str, curve: Option<usize>) -> Result<PmiItem, String> {
    let link = sketch.links.iter().find(|l| l.id == link).ok_or_else(|| "one of its ends is not projected from the model".to_owned())?;
    let (body, at, name) = match &link.source {
        LinkSource::Edge { body, at } => (body, *at, link.edge_name.clone()),
        LinkSource::Face { body, at } => {
            let index = curve.and_then(|c| sketch.link_curves(&link.id).iter().position(|x| *x == c));
            (body, *at, index.and_then(|i| link.curve_edges.get(i)).filter(|n| !n.is_empty() && link.kind != LinkKind::Intersect).cloned())
        }
        LinkSource::Vertex { body, at } => return end_vertex(bodies, body, *at, link.vertex_name.as_deref()),
        _ => return Err("one of its ends is not on a model edge or face".into()),
    };
    let (index, b) = bodies.iter().enumerate().find(|(_, b)| b.name == *body).ok_or_else(|| format!("body `{body}` is not in the export"))?;
    let names = solidcraft_doc::naming::edge_names(b);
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

/// Refuses dimension `c` of `sketch` when geometry it refers to was projected from a body that is not
/// in the export: then it isn't drawn either.
fn projected_from_export(bodies: &[&ModelBody], sketch: &Sketch, c: &Constraint) -> Result<(), String> {
    let (points, curves) = c.kind.indices();
    // A projected line's or circle's points have no link of their own.
    let through = sketch.curves.iter().filter(|curve| curve.kind.point_ids().iter().any(|p| points.contains(p)));
    let links = through
        .chain(curves.iter().filter_map(|i| sketch.curves.get(*i)))
        .filter_map(|curve| curve.link.as_deref())
        .chain(points.iter().filter_map(|p| sketch.points.get(*p)?.link.as_deref()));
    for link in links {
        let source = sketch.links.iter().find(|l| l.id == link).map(|l| &l.source);
        if let Some(LinkSource::Edge { body, .. } | LinkSource::Face { body, .. } | LinkSource::Vertex { body, .. }) = source
            && !bodies.iter().any(|b| b.name == *body)
        {
            return Err(format!("body `{body}` is not in the export"));
        }
    }
    Ok(())
}

/// The model vertex a dimension's end was projected from: the one vertex with its persistent name,
/// else the vertex at its saved point.
fn end_vertex(bodies: &[&ModelBody], body: &str, at: cad_values::Vec3, name: Option<&str>) -> Result<PmiItem, String> {
    let (index, b) = bodies.iter().enumerate().find(|(_, b)| b.name == body).ok_or_else(|| format!("body `{body}` is not in the export"))?;
    let names = solidcraft_doc::naming::vertex_names(b);
    let mut named = names.iter().enumerate().filter(|(_, n)| Some(n.as_str()) == name).map(|(i, _)| i);
    let vertex = match (named.next(), named.next()) {
        (Some(found), None) => found,
        _ => solidcraft_doc::naming::vertex_index_at(b, at)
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

/// The count [`count`] found, when it can be written.
fn counted(count: &Result<Option<u32>, String>) -> Option<u32> {
    count.as_ref().ok().copied().flatten()
}

/// A ⌀ or R on `faces`, or on each of the `count` like features of theirs.
fn size(bodies: &[&ModelBody], c: &Constraint, faces: Vec<PmiFace>, count: Option<u32>) -> Result<PmiMeasured, Refused> {
    let size = if matches!(c.kind, ConstraintKind::Radius { .. }) { PmiSize::Radius } else { PmiSize::Diameter };
    Ok(match count {
        None => PmiMeasured::Size { size, items: faces.into_iter().map(PmiItem::Face).collect() },
        Some(n) => PmiMeasured::PatternSize { size, features: like_features(bodies, &faces, n)? },
    })
}

/// The faces, edges and vertices of what a dimension measures.
fn measured_items(measured: &PmiMeasured) -> Vec<PmiItem> {
    match measured {
        PmiMeasured::Size { items, .. } => items.clone(),
        PmiMeasured::PatternSize { features, .. } => features.concat(),
        PmiMeasured::Distance { from, to } | PmiMeasured::Angle { from, to } => [from.as_slice(), to].concat(),
    }
}

/// A dimension of value `value` on what it measures: its role `role`, and its tolerance `tolerance`,
/// which is told beside that value, as deviations or a fit.
fn annotated(role: DimensionRole, tolerance: Option<&DimensionTolerance>, measured: PmiMeasured, value: f64) -> Result<PmiDimension, Refused> {
    let qualifier = match role {
        DimensionRole::Normal => None,
        DimensionRole::Exact => Some(PmiQualifier::Theoretical),
        DimensionRole::Auxiliary => Some(PmiQualifier::Auxiliary),
    };
    let (deviations, fit) = match tolerance {
        None => (None, None),
        Some(DimensionTolerance::PlusMinus { plus, minus }) => (Some([*plus, -*minus]), None),
        Some(DimensionTolerance::Limits { upper, lower }) => (Some([upper - value, lower - value]), None),
        Some(DimensionTolerance::Fit { fit }) => (None, Some(fit_class(fit).map_err(|why| drawn_only(measured_items(&measured), why))?)),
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
fn sketch_dimension(bodies: &[&ModelBody], pmi: &SketchPmi) -> Result<PmiDimension, Refused> {
    let c = &pmi.dimension;
    exact_or_toleranced(c)?;
    let on = pmi.on.as_ref().map_err(|status| match status {
        Status::Ok | Status::Overridden => "it is not found on the part".to_owned(),
        Status::Ambiguous(found) => format!("{} faces, on several bodies, fit it, and none is chosen", found.len()),
        Status::Suppressed => "a feature it depends on is suppressed or rolled back".into(),
        Status::Failed(why) => format!("a feature it depends on failed: {why}"),
        Status::Lost(why, _) | Status::Unmeasurable(why) => why.clone(),
    })?;
    let faces = |named: &[ModelFace]| named.iter().map(|face| face_of(bodies, face)).collect::<Result<Vec<PmiFace>, Refused>>();
    let items = |named: &[ModelFace]| Ok::<_, Refused>(faces(named)?.into_iter().map(PmiItem::Face).collect::<Vec<_>>());
    let end = |end: &End| match end {
        End::Flat(named) => items(named),
        End::Axis(face) => Ok(vec![PmiItem::Centre(face_of(bodies, face)?)]),
    };
    let value = c.kind.value().ok_or_else(|| "it has no value".to_owned())?;
    let count = count(c);
    let (measured, shown) = match on {
        On::Round(named) => (size(bodies, c, faces(named)?, counted(&count))?, length_value(value)?),
        On::Between(from, to) => (PmiMeasured::Distance { from: end(from)?, to: end(to)? }, length_value(value)?),
        On::Angle(from, to) => (PmiMeasured::Angle { from: items(from)?, to: items(to)? }, angle_value(c, value)?),
    };
    count.map_err(|why| drawn_only(measured_items(&measured), why))?;
    let tolerance = c.tolerance.as_ref().map(|t| t.beside(value, shown));
    annotated(c.role, tolerance.as_ref(), measured, shown)
}

/// A plane dimension as a STEP dimension: a ⌀ or R on the faces of its circle, or a distance or
/// an angle between the model edges its two ends lie on.
fn dimension(bodies: &[&ModelBody], plane: &AnnotationPlane, c: &Constraint) -> Result<PmiDimension, Refused> {
    exact_or_toleranced(c)?;
    let count = count(c);
    let sketch = &plane.sketch;
    // The circle or arc whose centre point `p` is (an ellipse's centre is not written).
    let centre = |p: usize| -> Option<usize> {
        sketch.curves.iter().position(|cu| matches!(cu.kind, CurveKind::Circle { c: at, .. } | CurveKind::Arc { c: at, .. } if at == p))
    };
    // A point's end: the projected curve it ends, else the point's own link.
    let point_end = |p: usize| -> Result<PmiItem, String> {
        // A circle's centre: the axis of the hole or boss the circle was projected from.
        if let Some(curve) = centre(p) {
            let faces = circle_faces(bodies, sketch, curve)?;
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
        end_edge(bodies, sketch, &link, curve)
    };
    let curve_end = |l: usize| -> Result<PmiItem, String> {
        let link = sketch.curves.get(l).and_then(|x| x.link.clone()).ok_or_else(|| "one of its ends is not projected from the model".to_owned())?;
        end_edge(bodies, sketch, &link, Some(l))
    };
    let (measured, value) = match c.kind {
        ConstraintKind::Diameter { value, .. } | ConstraintKind::Radius { value, .. } => {
            (size(bodies, c, size_faces(bodies, plane, &c.id)?, counted(&count))?, value)
        }
        ConstraintKind::Distance { p, q, value } | ConstraintKind::DistanceX { p, q, value } | ConstraintKind::DistanceY { p, q, value } => {
            (PmiMeasured::Distance { from: vec![point_end(p)?], to: vec![point_end(q)?] }, value)
        }
        ConstraintKind::PointLineDistance { p, l, value } => (PmiMeasured::Distance { from: vec![point_end(p)?], to: vec![curve_end(l)?] }, value),
        ConstraintKind::Angle { a, b, value, .. } => {
            let value = angle_value(c, value)?;
            (PmiMeasured::Angle { from: vec![curve_end(a)?], to: vec![curve_end(b)?] }, value)
        }
        ConstraintKind::LineAngle { .. } => {
            projected_from_export(bodies, sketch, c)?;
            return Err(drawn_only(Vec::new(), "it is an angle from the sketch's own axis, which is not on the model"));
        }
        _ => {
            projected_from_export(bodies, sketch, c)?;
            return Err(drawn_only(Vec::new(), "only ⌀, R, linear distances and angles between two edges are written yet"));
        }
    };
    count.map_err(|why| drawn_only(measured_items(&measured), why))?;
    if let PmiMeasured::Distance { from, to } | PmiMeasured::Angle { from, to } = &measured
        && from == to
    {
        return Err(drawn_only(from.clone(), "both its ends are on one model edge; an edge's own length is not written yet"));
    }
    if let PmiMeasured::Distance { from, to } = &measured
        && let ([from], [to]) = (from.as_slice(), to.as_slice())
        && let Some(apart) = apart_otherwise(bodies, from, to, value.abs())
    {
        let mm = |v: f64| (v * 1e5).round() / 1e5;
        let why = format!(
            "it measures {} mm as its plane shows it, and its two ends on the model are {} mm apart; only the straight distance between them is written yet",
            mm(value.abs()),
            mm(apart)
        );
        return Err(drawn_only(vec![*from, *to], why));
    }
    annotated(c.role, c.tolerance.as_ref(), measured, value)
}

/// What a distance's end is on the model, as the file names it.
enum Place {
    Corner(Vec3),
    /// The line of a straight edge, with the edge's ends, or a cylinder's axis, which has none.
    Line {
        at: Vec3,
        along: Vec3,
        ends: Option<[Vec3; 2]>,
    },
}

fn place(bodies: &[&ModelBody], item: &PmiItem) -> Option<Place> {
    Some(match item {
        PmiItem::Vertex(v) => Place::Corner(bodies.get(v.body)?.body.vertex_point(v.vertex)?),
        PmiItem::Edge(e) => {
            let line = bodies.get(e.body)?.body.edge_line(e.edge)?;
            Place::Line { at: line.start, along: line.direction, ends: Some([line.start, line.end]) }
        }
        PmiItem::Centre(f) => {
            let FaceSurface::Cylinder { origin, axis, .. } = solidcraft_kernel::face_surface(&bodies.get(f.body)?.body, f.face)? else {
                return None;
            };
            Place::Line { at: origin, along: axis.vec(), ends: None }
        }
        PmiItem::Face(_) => return None,
    })
}

/// How far apart `from` and `to`, the two ends of a distance, are on the model when that is not `value`: the
/// dimension runs one way only, or its ends lie at different depths of its plane, and a file that gives it between
/// them would say that they are `value` apart. `None` when they are, or where it isn't told: for an end that is no
/// corner, straight edge or axis, and between two edges, which a dimension is put on for the faces they bound.
///
/// Both are read where the export has them, so it is the same wherever their part stands.
fn apart_otherwise(bodies: &[&ModelBody], from: &PmiItem, to: &PmiItem, value: f64) -> Option<f64> {
    if matches!((from, to), (PmiItem::Edge(_), PmiItem::Edge(_))) {
        return None;
    }
    // To an edge: to its line, or to its nearer end where the foot lies past it.
    let to_line = |p: Vec3, at: Vec3, along: Vec3, ends: Option<[Vec3; 2]>| {
        let past = ends.into_iter().flatten().map(move |end| end.dist(p));
        std::iter::once(line_point_distance(at, along, p)).chain(past).collect::<Vec<f64>>()
    };
    let gaps = match (place(bodies, from)?, place(bodies, to)?) {
        (Place::Corner(a), Place::Corner(b)) => vec![a.dist(b)],
        (Place::Corner(p), Place::Line { at, along, ends }) | (Place::Line { at, along, ends }, Place::Corner(p)) => to_line(p, at, along, ends),
        (Place::Line { at: p, along: u, ends }, Place::Line { at: q, along: v, ends: other }) => {
            let lines = match solidcraft_kernel::lines::line_line_closest(p.into(), u.into(), q.into(), v.into()) {
                Some((t, s)) => (p + u * t).dist(q + v * s),
                None => line_point_distance(p, u, q),
            };
            let ends = ends.into_iter().flatten().map(|end| line_point_distance(q, v, end));
            let other = other.into_iter().flatten().map(|end| line_point_distance(p, u, end));
            std::iter::once(lines).chain(ends).chain(other).collect()
        }
    };
    let own = |item: &PmiItem| match item {
        PmiItem::Vertex(v) => bodies.get(v.body),
        PmiItem::Edge(e) => bodies.get(e.body),
        PmiItem::Face(f) | PmiItem::Centre(f) => bodies.get(f.body),
    };
    // Two points of a body that are this near are one.
    let near = own(from)?.body.tolerance().max(own(to)?.body.tolerance()).max(SAME_LENGTH);
    let apart = *gaps.first()?;
    (apart.is_finite() && gaps.iter().all(|gap| (gap - value).abs() > near)).then_some(apart)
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
fn items(bodies: &[&ModelBody], plane: &AnnotationPlane, controls: &ModelControls) -> Result<Vec<PmiItem>, Refused> {
    match controls {
        ModelControls::Face { face, .. } => face_of(bodies, face).map(|f| vec![PmiItem::Face(f)]),
        ModelControls::Edge { edge, .. } => Ok(vec![PmiItem::Edge(edge_of(bodies, edge)?)]),
        ModelControls::Dimension { constraint } => {
            let on = size_faces(bodies, plane, constraint)?.into_iter().map(PmiItem::Face).collect();
            if plane.sketch.constraints.iter().any(|c| c.id == *constraint && c.count.is_some_and(|n| n > 1)) {
                return Err(drawn_only(on, "it is on a size of several like features; a pattern of features is written for the size only yet"));
            }
            Ok(on)
        }
    }
}

/// What became of an annotation as data.
enum Outcome {
    Record(PmiShown),
    /// A datum that the size dimension at this place among the planes establishes.
    OnSize(usize, String),
    Refused(Refused),
}

/// The PMI for `annotations` and the sketch dimensions `sketches` on the export's `bodies` (in
/// export order), its data, its drawings or both as `content` says, and the report of what it
/// leaves out.
pub(crate) fn step_pmi(
    annotations: &Annotations,
    sketches: &[SketchPmi],
    units: &str,
    bodies: &[&ModelBody],
    content: PmiContent<'_>,
) -> (StepPmi, PmiReport) {
    let mut pmi = StepPmi::default();
    // Every annotation, what it is called in the report, and what became of it as data.
    let mut said: Vec<(PmiKey, String, Outcome)> = Vec::new();
    // Datums on a Ø or R dimension that is written: (plane, dimension id, letters). The dimension
    // carries them, as one size with datum feature.
    let mut on_sizes: Vec<(usize, String, String)> = Vec::new();
    // Datums written, each with its component: the file holds a letter once, and a frame names only
    // its own component's datum.
    let mut letters: Vec<(u64, &str)> = Vec::new();
    // Datums that can only be drawn: a frame naming one can only be drawn too.
    let mut drawn_letters: Vec<(u64, &str)> = Vec::new();
    for (index, plane) in annotations.planes.iter().enumerate() {
        for d in &plane.datums {
            let outcome = if letters.iter().any(|(_, l)| *l == d.letters) {
                Outcome::Refused(format!("another datum {} is written already", d.letters).into())
            } else {
                let on_size = match &d.controls {
                    ModelControls::Dimension { constraint } if !on_sizes.iter().any(|(p, id, _)| *p == index && id == constraint) => plane
                        .sketch
                        .constraints
                        .iter()
                        .find(|c| c.id == *constraint)
                        .and_then(|c| Some((c, dimension(bodies, plane, c).ok()?.measured))),
                    _ => None,
                };
                match on_size {
                    Some((c, PmiMeasured::Size { .. })) => {
                        on_sizes.push((index, c.id.clone(), d.letters.clone()));
                        letters.push((plane.component, &d.letters));
                        Outcome::OnSize(index, c.id.clone())
                    }
                    Some((_, measured @ PmiMeasured::PatternSize { .. })) => {
                        Outcome::Refused(drawn_only(measured_items(&measured), "a datum on a pattern of features is not written yet"))
                    }
                    _ => match items(bodies, plane, &d.controls) {
                        Ok(items) => {
                            letters.push((plane.component, &d.letters));
                            pmi.datums.push(PmiDatum { label: d.letters.clone(), items });
                            Outcome::Record(PmiShown::Datum(pmi.datums.len() - 1))
                        }
                        Err(refused) => Outcome::Refused(refused),
                    },
                }
            };
            if matches!(&outcome, Outcome::Refused(refused) if refused.on.is_some()) {
                drawn_letters.push((plane.component, &d.letters));
            }
            said.push((PmiKey::Datum(d.id), format!("datum {} on {}", d.letters, plane.name), outcome));
        }
    }
    for plane in &annotations.planes {
        let standard = annotations.standard_in_use(plane.component, units);
        for f in &plane.frames {
            let what = format!("{} frame {} on {}", f.characteristic.text(), f.id, plane.name);
            let written = (|| {
                f.frame(standard).validate().map_err(|e| e.to_string())?;
                if !f.filters.is_empty() {
                    return Err("the flatness filter cannot be written to STEP".into());
                }
                let datum = |of: &[(u64, &str)], label: &str| of.contains(&(plane.component, label));
                if let Some(missing) = f.datums.iter().find(|r| !datum(&letters, &r.identifier)) {
                    let label = &missing.identifier;
                    if f.datums.iter().all(|r| datum(&letters, &r.identifier) || datum(&drawn_letters, &r.identifier)) {
                        return Err(drawn_only(items(bodies, plane, &f.controls)?, format!("it names datum {label}, which is not written")));
                    }
                    return Err(if letters.iter().any(|(_, l)| l == label) {
                        format!("it names datum {label} of its own component, which is not written; the file's datum {label} is another component's")
                    } else {
                        format!("it names datum {label}, which is not written")
                    }
                    .into());
                }
                let items = items(bodies, plane, &f.controls)?;
                if f.zone.projected_height_mm.is_some() {
                    return Err(drawn_only(items, "a projected zone is not written yet"));
                }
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
            let outcome = match written {
                Ok(t) => {
                    pmi.tolerances.push(t);
                    Outcome::Record(PmiShown::Tolerance(pmi.tolerances.len() - 1))
                }
                Err(refused) => Outcome::Refused(refused),
            };
            said.push((PmiKey::Frame(f.id), what, outcome));
        }
    }
    let written = |pmi: &mut StepPmi, d: Result<PmiDimension, Refused>| match d {
        Ok(d) => {
            pmi.dimensions.push(d);
            Outcome::Record(PmiShown::Dimension(pmi.dimensions.len() - 1))
        }
        Err(refused) => Outcome::Refused(refused),
    };
    // Where each size that establishes a datum is among the dimensions.
    let mut sized: Vec<(usize, &str, PmiShown)> = Vec::new();
    for (index, plane) in annotations.planes.iter().enumerate() {
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            let datum = on_sizes.iter().find(|(p, id, _)| *p == index && *id == c.id).map(|(_, _, letters)| letters.clone());
            let outcome = written(&mut pmi, dimension(bodies, plane, c).map(|d| PmiDimension { datum, ..d }));
            if let Outcome::Record(shown) = &outcome {
                sized.push((index, &c.id, *shown));
            }
            let key = PmiKey::Dimension { plane: plane.id, dimension: c.id.clone() };
            said.push((key, format!("dimension {} on {}", c.id, plane.name), outcome));
        }
    }
    for of in sketches {
        let outcome = written(&mut pmi, sketch_dimension(bodies, of));
        let key = PmiKey::SketchDimension { sketch: of.sketch, dimension: of.dimension.id.clone() };
        said.push((key, format!("dimension {} of sketch {}", of.dimension.id, of.name), outcome));
    }
    let mut report = PmiReport { datums: letters.len(), tolerances: pmi.tolerances.len(), dimensions: pmi.dimensions.len(), ..PmiReport::default() };
    let (drawings, data) = match content {
        PmiContent::Data => (None, true),
        PmiContent::Drawings(drawings) => (Some(drawings), false),
        PmiContent::Both(drawings) => (Some(drawings), true),
    };
    for (key, what, outcome) in said {
        let (shows, refused) = match outcome {
            Outcome::Record(shown) => (Some(shown), None),
            Outcome::OnSize(plane, id) => (sized.iter().find(|(p, c, _)| *p == plane && *c == id).map(|(_, _, shown)| *shown), None),
            Outcome::Refused(refused) => (None, Some(refused)),
        };
        let Some(drawings) = drawings else {
            report.not_written.extend(refused.map(|refused| format!("{what}: {}", refused.why)));
            continue;
        };
        // What it is on, when it can be drawn at all.
        let (on, why) = match refused {
            None => (Some(shows.map(|shows| record_items(&pmi, shows)).unwrap_or_default()), None),
            Some(refused) => (refused.on, Some(refused.why)),
        };
        let drawn = on.map(|on| (on, drawings.get(&key).cloned().unwrap_or_else(|| Err("it was not drawn".to_owned()))));
        match (drawn, why) {
            (Some((on, Ok(callout))), why) => {
                report.drawings += 1;
                let shows = shows.filter(|_| data);
                report.linked += usize::from(shows.is_some());
                // A record leads to its faces itself.
                pmi.callouts.push(PmiCallout { shows, items: if shows.is_some() { Vec::new() } else { on }, ..callout });
                if data {
                    report.not_written.extend(why.map(|why| format!("{what}: drawing only, {why}")));
                }
            }
            (Some((_, Err(undrawn))), None) if data => report.not_written.push(format!("{what}: data only, {undrawn}")),
            (Some((_, Err(undrawn))), None) => report.not_written.push(format!("{what}: {undrawn}")),
            (_, Some(why)) => report.not_written.push(format!("{what}: {why}")),
            (None, None) => {}
        }
    }
    if !data {
        pmi = StepPmi { callouts: pmi.callouts, ..StepPmi::default() };
        report = PmiReport { datums: 0, tolerances: 0, dimensions: 0, ..report };
    }
    (pmi, report)
}

/// The faces, edges and vertices of a record of `pmi`.
fn record_items(pmi: &StepPmi, shown: PmiShown) -> Vec<PmiItem> {
    match shown {
        PmiShown::Datum(i) => pmi.datums.get(i).map(|d| d.items.clone()),
        PmiShown::Tolerance(i) => pmi.tolerances.get(i).map(|t| t.items.clone()),
        PmiShown::Dimension(i) => pmi.dimensions.get(i).map(|d| measured_items(&d.measured)),
    }
    .unwrap_or_default()
}
