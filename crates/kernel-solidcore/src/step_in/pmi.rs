//! AP242 semantic PMI read back from a STEP file: the datum features, datums, geometric
//! tolerances and dimensions `step_out::pmi` writes, on the faces, edges and vertices of the bodies
//! the same file imports as.
//!
//! This is the entity reading only, the writer's mirror: which SolidCraft annotation each record
//! becomes is decided above the kernel (`solidcraft-io`'s `step_pmi`). A record this reader does
//! not understand, or whose faces and edges did not come in, is listed in [`ReadPmi::not_read`]
//! with why, and the rest is still read.
//!
//! Faces are found by the `ADVANCED_FACE` each imported face came from ([`ImportedBody::face_origin`];
//! a file face cut into pieces on import is every piece). A `VERTEX_POINT` is the one imported
//! vertex at its point, within that vertex's tolerance, on a body holding one of its faces. An
//! `EDGE_CURVE` is the imported edge whose faces came from the file faces its oriented edges bound;
//! when several edges bound the same faces, the one between its ends' vertices. Anything those do
//! not decide is left out and listed, never guessed.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_step::p21::{self, Entity, Exchange, Param};

use super::ImportedBody;
use crate::step_out::{
    PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured, PmiPrinciple, PmiQualifier, PmiSize,
    PmiTolerance, PmiToleranceKind, PmiVertex, PmiZone, StepPmi,
};
use crate::{KernelError, Result};

/// The PMI a STEP file holds, on the imported bodies, and what of it was not read.
pub use solidcraft_kernel_api::step_export::ReadPmi;

/// The semantic PMI of `text`, the STEP file `bodies` were imported from
/// ([`crate::step_import`]'s bodies). A file with none reads as an empty [`ReadPmi`]; refused only
/// when the text does not parse.
pub fn step_read_pmi(text: &str, bodies: &[ImportedBody]) -> Result<ReadPmi> {
    let _span = solidcraft_profile::span("kernel", "step_read_pmi");
    let ex = p21::parse(text).map_err(|e| KernelError::Invalid(format!("STEP PMI: the file does not read: {e}")))?;
    let (by_id, mut not_read) = read_ids(&ex);
    let found = Found::new(&ex, bodies);
    let mut pmi = StepPmi::default();
    let map = |items: &[PmiItem], what: &str, not_read: &mut Vec<String>| -> Option<Vec<PmiItem>> {
        let mut out = Vec::new();
        for item in items {
            match found.item(item) {
                Some(mapped) => out.extend(mapped),
                None => {
                    not_read.push(format!("{what}: {} did not come in as one item of the imported bodies", item_words(item)));
                    return None;
                }
            }
        }
        Some(out)
    };
    for d in by_id.datums {
        if let Some(items) = map(&d.items, &format!("datum {}", d.label), &mut not_read) {
            pmi.datums.push(PmiDatum { items, ..d });
        }
    }
    for t in by_id.tolerances {
        let what = format!("tolerance `{}`", t.name);
        if let Some(items) = map(&t.items, &what, &mut not_read) {
            pmi.tolerances.push(PmiTolerance { items, ..t });
        }
    }
    for d in by_id.dimensions {
        let what = "a dimension";
        let measured = match &d.measured {
            PmiMeasured::Size { size, items } => map(items, what, &mut not_read).map(|items| PmiMeasured::Size { size: *size, items }),
            PmiMeasured::PatternSize { size, features } => features
                .iter()
                .map(|items| map(items, what, &mut not_read))
                .collect::<Option<Vec<_>>>()
                .map(|features| PmiMeasured::PatternSize { size: *size, features }),
            PmiMeasured::Distance { from, to } => {
                map(from, what, &mut not_read).zip(map(to, what, &mut not_read)).map(|(from, to)| PmiMeasured::Distance { from, to })
            }
            PmiMeasured::Angle { from, to } => {
                map(from, what, &mut not_read).zip(map(to, what, &mut not_read)).map(|(from, to)| PmiMeasured::Angle { from, to })
            }
        };
        if let Some(measured) = measured {
            pmi.dimensions.push(PmiDimension { measured, ..d });
        }
    }
    Ok(ReadPmi { pmi, standards: standards(&ex), not_read })
}

/// The longest standard's name kept, and the most of them: a file names one or two.
const MAX_STANDARD_CHARS: usize = 64;
const MAX_STANDARDS: usize = 8;

/// The dimensioning standards the file applies to its PMI (RP 4.1, section 4), each once and in
/// file order. A document is taken for one when the reference is on a context for dimensioning and
/// tolerancing; a document applied to anything else (a material specification) is not. Its name is
/// the version it stands for (`ASME Y14.5-2009`), else the product (`ISO 1101:2017`, or its number
/// alone), else the document's own number.
fn standards(ex: &Exchange) -> Vec<String> {
    let mut stands_for: BTreeMap<u64, u64> = BTreeMap::new();
    for e in ex.entities.values().filter(|e| e.name() == "DOCUMENT_PRODUCT_EQUIVALENCE") {
        if let (Some(document), Some(product)) = (e.params().get(2).and_then(Param::as_ref_id), e.params().get(3).and_then(Param::as_ref_id)) {
            stands_for.entry(document).or_insert(product);
        }
    }
    let mut out: Vec<String> = Vec::new();
    // Each document and each context is read once, however many references name it.
    let mut read: BTreeSet<u64> = BTreeSet::new();
    let mut contexts: BTreeMap<u64, bool> = BTreeMap::new();
    for e in ex.entities.values().filter(|e| e.name() == "APPLIED_DOCUMENT_REFERENCE") {
        if out.len() >= MAX_STANDARDS {
            break;
        }
        let Some(document) = e.params().first().and_then(Param::as_ref_id).filter(|id| !read.contains(id)) else { continue };
        let items = e.params().get(2).and_then(Param::as_list).unwrap_or(&[]);
        if !items.iter().filter_map(Param::as_ref_id).any(|item| *contexts.entry(item).or_insert_with(|| is_pmi_context(ex, item))) {
            continue;
        }
        read.insert(document);
        let name = stands_for.get(&document).and_then(|id| edition_name(ex, *id)).or_else(|| standard_text(ex, document, "DOCUMENT", 0));
        if let Some(name) = name
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out
}

/// Parameter `param` of entity `id`, when that is a `name`.
fn param_of<'a>(ex: &'a Exchange, id: u64, name: &str, param: usize) -> Option<&'a Param> {
    ex.get(id).filter(|e| e.name() == name)?.params().get(param)
}

/// The text there as a design can keep it: without control characters, then without space at its
/// ends, and cut short; `None` when nothing is left.
fn standard_text(ex: &Exchange, id: u64, name: &str, param: usize) -> Option<String> {
    let visible = param_of(ex, id, name, param)?.as_str()?.chars().filter(|c| !c.is_control());
    let mut text: String = visible.skip_while(|c| c.is_whitespace()).take(MAX_STANDARD_CHARS).collect();
    text.truncate(text.trim_end().len());
    (!text.is_empty()).then_some(text)
}

/// Whether product definition context `id` is the one for dimensioning and tolerancing.
fn is_pmi_context(ex: &Exchange, id: u64) -> bool {
    param_of(ex, id, "PRODUCT_DEFINITION_CONTEXT", 1)
        .and_then(|context| standard_text(ex, context.as_ref_id()?, "APPLICATION_CONTEXT", 0))
        .is_some_and(|application| application.to_ascii_lowercase().starts_with("geometrical dimensioning and tolerancing"))
}

/// The name of the version or the product `id` a document stands for.
fn edition_name(ex: &Exchange, id: u64) -> Option<String> {
    let product = |id: u64| {
        let (number, name) = (standard_text(ex, id, "PRODUCT", 0)?, standard_text(ex, id, "PRODUCT", 1));
        Some(name.filter(|name| name.starts_with(&number)).unwrap_or(number))
    };
    standard_text(ex, id, "PRODUCT_DEFINITION_FORMATION", 0)
        .or_else(|| product(param_of(ex, id, "PRODUCT_DEFINITION_FORMATION", 2)?.as_ref_id()?))
        .or_else(|| product(id))
}

fn item_words(item: &PmiItem) -> String {
    match item {
        PmiItem::Face(f) => format!("face #{}", f.face),
        PmiItem::Edge(e) => format!("edge #{}", e.edge),
        PmiItem::Vertex(v) => format!("vertex #{}", v.vertex),
        PmiItem::Centre(f) => format!("the centre of face #{}", f.face),
    }
}

/// Where the file's faces, edges and vertices came in.
struct Found<'a> {
    bodies: &'a [ImportedBody],
    /// `ADVANCED_FACE` id → (body, record face), every piece.
    faces: BTreeMap<u64, Vec<(usize, usize)>>,
    /// `EDGE_CURVE` id → the `ADVANCED_FACE`s it bounds.
    edge_faces: BTreeMap<u64, BTreeSet<u64>>,
    /// `EDGE_CURVE` id → its start and end `VERTEX_POINT`s.
    curve_ends: BTreeMap<u64, [u64; 2]>,
    /// `VERTEX_POINT` id → the `EDGE_CURVE`s ending at it.
    vertex_edges: BTreeMap<u64, BTreeSet<u64>>,
    /// `VERTEX_POINT` id → its point, mm.
    vertex_points: BTreeMap<u64, [f64; 3]>,
}

impl<'a> Found<'a> {
    fn new(ex: &Exchange, bodies: &'a [ImportedBody]) -> Self {
        let mut faces: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
        for (b, body) in bodies.iter().enumerate() {
            for (f, origin) in body.face_origin.iter().enumerate() {
                faces.entry(*origin).or_default().push((b, f));
            }
        }
        let mm = ex.entities.iter().find(|(_, e)| e.has("LENGTH_UNIT")).and_then(|(id, _)| unit_scale(ex, *id, 0));
        let mut edge_faces: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut curve_ends = BTreeMap::new();
        let mut vertex_edges: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut vertex_points = BTreeMap::new();
        let refs = |e: &Entity, at: usize| -> Vec<u64> {
            e.params().get(at).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id).collect()
        };
        let one = |e: &Entity, at: usize| e.params().get(at).and_then(Param::as_ref_id);
        for (id, e) in &ex.entities {
            match e.name() {
                "ADVANCED_FACE" if faces.contains_key(id) => {
                    for bound in refs(e, 1) {
                        let Some(lp) = ex.get(bound).and_then(|b| one(b, 1)).and_then(|l| ex.get(l)) else { continue };
                        if lp.name() != "EDGE_LOOP" {
                            continue;
                        }
                        for oriented in refs(lp, 1) {
                            if let Some(curve) = ex.get(oriented).filter(|o| o.name() == "ORIENTED_EDGE").and_then(|o| one(o, 3)) {
                                edge_faces.entry(curve).or_default().insert(*id);
                            }
                        }
                    }
                }
                "EDGE_CURVE" => {
                    if let (Some(start), Some(end)) = (one(e, 1), one(e, 2)) {
                        curve_ends.insert(*id, [start, end]);
                        vertex_edges.entry(start).or_default().insert(*id);
                        vertex_edges.entry(end).or_default().insert(*id);
                    }
                }
                "VERTEX_POINT" => {
                    let point = one(e, 1).and_then(|p| ex.get(p)).filter(|p| p.name() == "CARTESIAN_POINT");
                    let xyz: Vec<f64> =
                        point.and_then(|p| p.params().get(1)).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_f64).collect();
                    if let (Some(mm), [x, y, z]) = (mm, xyz.as_slice()) {
                        vertex_points.insert(*id, [x * mm, y * mm, z * mm]);
                    }
                }
                _ => {}
            }
        }
        Self { bodies, faces, edge_faces, curve_ends, vertex_edges, vertex_points }
    }

    /// The imported vertex a `VERTEX_POINT` came in as: the one vertex, of the bodies holding a
    /// face the file's vertex is on, at its point within the vertex's tolerance. None when no
    /// vertex or several are there.
    fn vertex(&self, point: u64) -> Option<(usize, u32)> {
        let at = self.vertex_points.get(&point)?;
        let file_faces: BTreeSet<u64> = self.vertex_edges.get(&point)?.iter().filter_map(|c| self.edge_faces.get(c)).flatten().copied().collect();
        let mut found = None;
        for (b, body) in self.bodies.iter().enumerate() {
            if !body.face_origin.iter().any(|f| file_faces.contains(f)) {
                continue;
            }
            for (i, v) in body.body.record().vertices.iter().enumerate() {
                let tol = v.tolerance.max(1e-6);
                if (0..3).all(|k| (v.point[k] - at[k]).abs() <= tol) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((b, u32::try_from(i).ok()?));
                }
            }
        }
        found
    }

    /// The imported edge an `EDGE_CURVE` came in as: of the edges of one body whose faces all came
    /// from the file faces the curve bounds, the only one, or else the only one that runs between
    /// the imported vertices of the curve's ends (two lines where a flat meets a cylinder bound the
    /// same two faces). None when that does not decide.
    fn edge(&self, curve: u64) -> Option<(usize, usize)> {
        let file_faces = self.edge_faces.get(&curve)?;
        let mut body_at = None;
        let mut candidates = Vec::new();
        for (b, body) in self.bodies.iter().enumerate() {
            for (e, edge) in body.body.record().edges.iter().enumerate() {
                let origins: BTreeSet<u64> = edge.uses.iter().filter_map(|u| body.face_origin.get(u.face as usize).copied()).collect();
                if !edge.uses.is_empty() && origins == *file_faces {
                    if body_at.is_some_and(|at| at != b) {
                        return None;
                    }
                    body_at = Some(b);
                    candidates.push(e);
                }
            }
        }
        let b = body_at?;
        if let [only] = candidates.as_slice() {
            return Some((b, *only));
        }
        let [start, end] = self.curve_ends.get(&curve)?.map(|v| self.vertex(v));
        let ((sb, start), (eb, end)) = (start?, end?);
        if sb != b || eb != b {
            return None;
        }
        let record = self.bodies.get(b)?.body.record();
        let ends: BTreeSet<u32> = [start, end].into();
        let mut matching = candidates.into_iter().filter(|e| record.edges.get(*e).is_some_and(|edge| BTreeSet::from(edge.vertices) == ends));
        match (matching.next(), matching.next()) {
            (Some(e), None) => Some((b, e)),
            _ => None,
        }
    }

    fn item(&self, item: &PmiItem) -> Option<Vec<PmiItem>> {
        match item {
            PmiItem::Face(f) => {
                Some(self.faces.get(&(f.face as u64))?.iter().map(|(body, face)| PmiItem::Face(PmiFace { body: *body, face: *face })).collect())
            }
            PmiItem::Centre(f) => match self.faces.get(&(f.face as u64))?.as_slice() {
                [(body, face)] => Some(vec![PmiItem::Centre(PmiFace { body: *body, face: *face })]),
                _ => None,
            },
            PmiItem::Edge(e) => {
                let (body, edge) = self.edge(e.edge as u64)?;
                Some(vec![PmiItem::Edge(PmiEdge { body, edge })])
            }
            PmiItem::Vertex(v) => {
                let (body, vertex) = self.vertex(v.vertex as u64)?;
                Some(vec![PmiItem::Vertex(PmiVertex { body, vertex: vertex as usize })])
            }
        }
    }
}

/// The PMI of `ex` with each item the file's own entity id (body 0, the id as the index) and what
/// was not read.
fn read_ids(ex: &Exchange) -> (StepPmi, Vec<String>) {
    let mut not_read = Vec::new();
    let mut pmi = StepPmi::default();
    let named = |kind: &'static str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e));
    let str_at = |e: &Entity, at: usize| e.params().get(at).and_then(Param::as_str).unwrap_or("").to_owned();
    let ref_at = |e: &Entity, at: usize| e.params().get(at).and_then(Param::as_ref_id);
    // Each shape aspect's items, in the order their usages were written.
    let mut usages: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (_, u) in named("GEOMETRIC_ITEM_SPECIFIC_USAGE") {
        if let (Some(aspect), Some(item)) = (ref_at(u, 2), ref_at(u, 4)) {
            usages.entry(aspect).or_default().push(item);
        }
    }
    // Shape aspect relationships, relating → related, in file order.
    let mut related: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (_, r) in named("SHAPE_ASPECT_RELATIONSHIP") {
        if let (Some(a), Some(b)) = (ref_at(r, 2), ref_at(r, 3)) {
            related.entry(a).or_default().push(b);
        }
    }
    let derived_from: BTreeMap<u64, u64> =
        named("SHAPE_ASPECT_DERIVING_RELATIONSHIP").filter_map(|(_, r)| Some((ref_at(r, 2)?, ref_at(r, 3)?))).collect();
    let items = |aspect: u64| -> std::result::Result<Vec<PmiItem>, String> {
        let kind = ex.get(aspect).map(Entity::name).unwrap_or("");
        if kind == "CENTRE_OF_SYMMETRY" {
            let source = derived_from.get(&aspect).ok_or("a centre of symmetry derived from nothing")?;
            return match usages.get(source).map(Vec::as_slice) {
                Some([face]) if ex.get(*face).is_some_and(|f| f.name() == "ADVANCED_FACE") => {
                    Ok(vec![PmiItem::Centre(PmiFace { body: 0, face: *face as usize })])
                }
                _ => Err("a centre of symmetry not derived from one face".into()),
            };
        }
        let list = usages.get(&aspect).ok_or_else(|| format!("#{aspect} names no face, edge or vertex"))?;
        list.iter()
            .map(|id| match ex.get(*id).map(Entity::name) {
                Some("ADVANCED_FACE") => Ok(PmiItem::Face(PmiFace { body: 0, face: *id as usize })),
                Some("EDGE_CURVE") => Ok(PmiItem::Edge(PmiEdge { body: 0, edge: *id as usize })),
                Some("VERTEX_POINT") => Ok(PmiItem::Vertex(PmiVertex { body: 0, vertex: *id as usize })),
                other => Err(format!("#{id} is a {} (not a face, edge or vertex)", other.unwrap_or("missing entity"))),
            })
            .collect()
    };

    let datum_label = |feature: u64| -> Option<String> {
        related.get(&feature)?.iter().find_map(|d| ex.get(*d).filter(|e| e.name() == "DATUM").map(|e| str_at(e, 4)))
    };
    for (id, f) in named("DATUM_FEATURE") {
        let label = datum_label(id).unwrap_or_else(|| str_at(f, 0));
        match items(id) {
            Ok(items) if !label.is_empty() => pmi.datums.push(PmiDatum { label, items }),
            Ok(_) => not_read.push(format!("datum feature #{id}: it has no datum letters")),
            Err(why) => not_read.push(format!("datum {label}: {why}")),
        }
    }

    for (id, e) in &ex.entities {
        let size_with_datum = e.name() == "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE";
        if !(matches!(e.name(), "DIMENSIONAL_SIZE" | "DIMENSIONAL_LOCATION" | "ANGULAR_LOCATION") || size_with_datum) {
            continue;
        }
        match dimension(ex, *id, e, &items, &related, size_with_datum.then(|| datum_label(*id)).flatten()) {
            Ok(d) => pmi.dimensions.push(d),
            Err(why) => not_read.push(format!("dimension #{id}: {why}")),
        }
    }

    for (id, e) in &ex.entities {
        let Some(kind) = e.records.iter().find_map(|r| tolerance_kind(&r.name)) else { continue };
        match tolerance(ex, *id, e, kind, &items) {
            Ok(t) => pmi.tolerances.push(t),
            Err(why) => not_read.push(format!("tolerance #{id}: {why}")),
        }
    }
    (pmi, not_read)
}

fn tolerance_kind(entity: &str) -> Option<PmiToleranceKind> {
    use PmiToleranceKind::*;
    Some(match entity {
        "STRAIGHTNESS_TOLERANCE" => Straightness,
        "FLATNESS_TOLERANCE" => Flatness,
        "ROUNDNESS_TOLERANCE" => Roundness,
        "CYLINDRICITY_TOLERANCE" => Cylindricity,
        "LINE_PROFILE_TOLERANCE" => LineProfile,
        "SURFACE_PROFILE_TOLERANCE" => SurfaceProfile,
        "PARALLELISM_TOLERANCE" => Parallelism,
        "PERPENDICULARITY_TOLERANCE" => Perpendicularity,
        "ANGULARITY_TOLERANCE" => Angularity,
        "POSITION_TOLERANCE" => Position,
        "COAXIALITY_TOLERANCE" => Coaxiality,
        "CONCENTRICITY_TOLERANCE" => Concentricity,
        "SYMMETRY_TOLERANCE" => Symmetry,
        "CIRCULAR_RUNOUT_TOLERANCE" => CircularRunout,
        "TOTAL_RUNOUT_TOLERANCE" => TotalRunout,
        _ => return None,
    })
}

fn material(word: &str) -> Option<PmiMaterial> {
    match word {
        "MAXIMUM_MATERIAL_REQUIREMENT" => Some(PmiMaterial::Maximum),
        "LEAST_MATERIAL_REQUIREMENT" => Some(PmiMaterial::Least),
        _ => None,
    }
}

/// How many mm (or radians, for a plane angle unit) one of `unit` is: an SI unit with its prefix,
/// or a conversion-based unit (an inch, a degree) through its measure.
fn unit_scale(ex: &Exchange, unit: u64, depth: u8) -> Option<f64> {
    let e = ex.get(unit)?;
    if let Some(si) = e.record("SI_UNIT") {
        let prefix = match si.first().and_then(Param::as_enum) {
            None => 1.0,
            Some("MILLI") => 1e-3,
            Some("CENTI") => 1e-2,
            Some("DECI") => 1e-1,
            Some("KILO") => 1e3,
            Some("MICRO") => 1e-6,
            Some(_) => return None,
        };
        // A length is read in mm; a plane angle in radians.
        return Some(if e.has("LENGTH_UNIT") { prefix * 1e3 } else { prefix });
    }
    if let Some(conversion) = e.record("CONVERSION_BASED_UNIT") {
        if depth > 4 {
            return None;
        }
        let measure = ex.get(conversion.get(1)?.as_ref_id()?)?;
        let params = measure.record("MEASURE_WITH_UNIT").unwrap_or(measure.params());
        return Some(params.first()?.as_f64()? * unit_scale(ex, params.get(1)?.as_ref_id()?, depth + 1)?);
    }
    None
}

/// A measure's value in mm or radians, its representation item's name and whether it is a plane
/// angle: a `MEASURE_WITH_UNIT` simple or complex.
fn measure(ex: &Exchange, id: u64) -> std::result::Result<(f64, String, bool), String> {
    let e = ex.get(id).ok_or_else(|| format!("#{id} is missing"))?;
    let params = e
        .record("MEASURE_WITH_UNIT")
        .or_else(|| e.name().ends_with("_MEASURE_WITH_UNIT").then_some(e.params()))
        .ok_or_else(|| format!("#{id} is not a measure"))?;
    let (Some(Param::Typed(kind, v)), Some(unit)) = (params.first(), params.get(1).and_then(Param::as_ref_id)) else {
        return Err(format!("#{id} is not a typed measure with a unit"));
    };
    let value = v.first().and_then(Param::as_f64).ok_or_else(|| format!("#{id} has no value"))?;
    let scale = unit_scale(ex, unit, 0).ok_or_else(|| format!("#{id}'s unit is not one this reader knows"))?;
    let name = e.record("REPRESENTATION_ITEM").and_then(|p| p.first()).and_then(Param::as_str).unwrap_or("").to_owned();
    Ok((value * scale, name, kind == "PLANE_ANGLE_MEASURE"))
}

type Items<'a> = dyn Fn(u64) -> std::result::Result<Vec<PmiItem>, String> + 'a;

fn dimension(
    ex: &Exchange,
    id: u64,
    e: &Entity,
    items: &Items,
    related: &BTreeMap<u64, Vec<u64>>,
    datum: Option<String>,
) -> std::result::Result<PmiDimension, String> {
    let p = e.params();
    let size_of = |name: Option<&str>| match name {
        Some("diameter") => Ok(PmiSize::Diameter),
        Some("radius") => Ok(PmiSize::Radius),
        other => Err(format!("a size named `{}` (diameter and radius are read)", other.unwrap_or(""))),
    };
    let measured = match e.name() {
        "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE" => PmiMeasured::Size { size: size_of(p.get(5).and_then(Param::as_str))?, items: items(id)? },
        "DIMENSIONAL_SIZE" => {
            let size = size_of(p.get(1).and_then(Param::as_str))?;
            let aspect = p.first().and_then(Param::as_ref_id).ok_or("no shape aspect")?;
            if ex.get(aspect).is_some_and(|a| a.name() == "COMPOSITE_GROUP_SHAPE_ASPECT") {
                let members = related.get(&aspect).ok_or("a pattern of features with no features")?;
                PmiMeasured::PatternSize { size, features: members.iter().map(|m| items(*m)).collect::<std::result::Result<_, _>>()? }
            } else {
                PmiMeasured::Size { size, items: items(aspect)? }
            }
        }
        name => {
            let (from, to) = (p.get(2).and_then(Param::as_ref_id), p.get(3).and_then(Param::as_ref_id));
            let (Some(from), Some(to)) = (from, to) else { return Err("a location without its two ends".into()) };
            let (from, to) = (items(from)?, items(to)?);
            if name == "ANGULAR_LOCATION" {
                PmiMeasured::Angle { from, to }
            } else if p.first().and_then(Param::as_str) == Some("linear distance") {
                PmiMeasured::Distance { from, to }
            } else {
                return Err(format!("a location named `{}` (linear distance is read)", p.first().and_then(Param::as_str).unwrap_or("")));
            }
        }
    };
    let angle = matches!(measured, PmiMeasured::Angle { .. });
    // Its value and qualifier, from its characteristic representation.
    let shape = ex
        .entities
        .values()
        .find(|d| d.name() == "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION" && d.params().first().and_then(Param::as_ref_id) == Some(id))
        .and_then(|d| d.params().get(1).and_then(Param::as_ref_id))
        .and_then(|s| ex.get(s))
        .ok_or("no value (no DIMENSIONAL_CHARACTERISTIC_REPRESENTATION)")?;
    let mut value = None;
    let mut qualifier = None;
    for item in shape.params().get(1).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
        let Some(x) = ex.get(item) else { continue };
        if x.name() == "DESCRIPTIVE_REPRESENTATION_ITEM" {
            qualifier = match x.params().get(1).and_then(Param::as_str) {
                Some("theoretical") => Some(PmiQualifier::Theoretical),
                Some("auxiliary") => Some(PmiQualifier::Auxiliary),
                _ => qualifier,
            };
        } else if let Ok((v, name, is_angle)) = measure(ex, item)
            && name == "nominal value"
        {
            if is_angle != angle {
                return Err("its value is not in the unit its kind is measured in".into());
            }
            value = Some(v);
        }
    }
    let value = value.ok_or("no nominal value")?;
    let stated = shape.params().first().and_then(Param::as_str);
    let principle = [PmiPrinciple::Envelope, PmiPrinciple::Independency].into_iter().find(|p| stated == Some(p.word()));
    let mut deviations = None;
    let mut fit = None;
    for t in ex.entities.values().filter(|t| t.name() == "PLUS_MINUS_TOLERANCE" && t.params().get(1).and_then(Param::as_ref_id) == Some(id)) {
        let range = t.params().first().and_then(Param::as_ref_id).and_then(|r| ex.get(r)).ok_or("a tolerance with no range")?;
        match range.name() {
            "TOLERANCE_VALUE" => {
                let limit = |at: usize| {
                    range
                        .params()
                        .get(at)
                        .and_then(Param::as_ref_id)
                        .ok_or("a limit is missing")
                        .and_then(|l| measure(ex, l).map_err(|_| "a limit is not a measure"))
                };
                let ((lower, ..), (upper, ..)) = (limit(0)?, limit(1)?);
                deviations = Some([upper, lower]);
            }
            "LIMITS_AND_FITS" => {
                let word = |at: usize| range.params().get(at).and_then(Param::as_str).unwrap_or("").to_owned();
                fit = Some(PmiFit { deviation: word(0), grade: word(2) });
            }
            other => return Err(format!("a tolerance range {other}")),
        }
    }
    Ok(PmiDimension { measured, value, deviations, qualifier, fit, datum, principle })
}

fn tolerance(ex: &Exchange, id: u64, e: &Entity, kind: PmiToleranceKind, items: &Items) -> std::result::Result<PmiTolerance, String> {
    let gt = e.record("GEOMETRIC_TOLERANCE").unwrap_or(e.params());
    let name = gt.first().and_then(Param::as_str).unwrap_or("").to_owned();
    let magnitude = gt.get(2).and_then(Param::as_ref_id).ok_or("no magnitude")?;
    let (value_mm, _, is_angle) = measure(ex, magnitude)?;
    if is_angle {
        return Err("its magnitude is not a length".into());
    }
    let aspect = gt.get(3).and_then(Param::as_ref_id).ok_or("no toleranced feature")?;
    let toleranced = items(aspect)?;
    // The datum system: a simple instance of a kind with datums carries it after the inherited
    // attributes; a complex one in its datum reference record.
    let system = match e.record("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE") {
        Some(p) => p.first(),
        None if !e.is_complex() => e.params().get(4).filter(|p| p.as_list().is_some()),
        None => None,
    };
    let mut datums = Vec::new();
    for system in system.and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
        let system = ex.get(system).filter(|s| s.name() == "DATUM_SYSTEM").ok_or("a datum reference that is not a datum system")?;
        for compartment in system.params().get(4).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
            let c = ex.get(compartment).ok_or("a missing datum compartment")?;
            let label = c
                .params()
                .get(4)
                .and_then(Param::as_ref_id)
                .and_then(|d| ex.get(d))
                .filter(|d| d.name() == "DATUM")
                .and_then(|d| d.params().get(4).and_then(Param::as_str))
                .ok_or("a datum compartment of a common datum or no datum (one datum each is read)")?
                .to_owned();
            let modifier = c.params().get(5).and_then(Param::as_list).unwrap_or(&[]).iter().find_map(|m| match m {
                Param::Typed(name, v) if name == "SIMPLE_DATUM_REFERENCE_MODIFIER" => v.first().and_then(Param::as_enum).and_then(material),
                _ => None,
            });
            datums.push(PmiDatumRef { label, material: modifier });
        }
    }
    let material = e
        .record("GEOMETRIC_TOLERANCE_WITH_MODIFIERS")
        .and_then(|p| p.first())
        .and_then(Param::as_list)
        .unwrap_or(&[])
        .iter()
        .find_map(|m| m.as_enum().and_then(material));
    let zone = ex
        .entities
        .values()
        .filter(|z| z.name() == "TOLERANCE_ZONE")
        .find(|z| z.params().get(4).and_then(Param::as_list).is_some_and(|l| l.iter().any(|t| t.as_ref_id() == Some(id))))
        .and_then(|z| z.params().get(5).and_then(Param::as_ref_id))
        .and_then(|f| ex.get(f))
        .and_then(|f| f.params().first().and_then(Param::as_str))
        .map_or(PmiZone::Width, |form| match form {
            "cylindrical or circular" => PmiZone::Diameter,
            "spherical" => PmiZone::SphericalDiameter,
            _ => PmiZone::Width,
        });
    Ok(PmiTolerance { kind, name, value_mm, zone, material, datums, items: toleranced })
}

#[cfg(test)]
#[path = "pmi_tests.rs"]
mod tests;
