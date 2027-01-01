//! AP242 semantic PMI read back from a STEP file: the datum features, datums, geometric
//! tolerances and dimensions `step_out::pmi` writes, on the faces, edges and vertices of the bodies
//! the same file imports as.
//!
//! This is the entity reading only, the writer's mirror: which SolidCraft annotation each record
//! becomes is decided above the kernel (`solidcraft-io`'s `step_pmi`). A record this reader does
//! not understand, or whose faces and edges did not come in, is listed in [`ReadPmi::not_read`]
//! with why, and the rest is still read. So is a tolerance with a condition [`PmiTolerance`] has
//! no place for (free state, a value per unit length, a projected zone): read without it, it would
//! ask for something else. Text notes and callouts that are only drawn are counted, one line each.
//!
//! A shape aspect stands for the faces it names itself and, when it is a group or a datum feature,
//! for those of its members ([`Aspects`]). A tolerance or a datum on more than one of them is
//! listed with their number: the model keeps it on one, and on the first alone it would ask for less.
//!
//! Faces are found by the `ADVANCED_FACE` each imported face came from ([`ImportedBody::face_origin`];
//! a file face cut into pieces on import is every piece). A `VERTEX_POINT` is the one imported
//! vertex at its point, within that vertex's tolerance, on a body holding one of its faces. An
//! `EDGE_CURVE` is the imported edge whose faces came from the file faces its oriented edges bound;
//! when several edges bound the same faces, the one between its ends' vertices. Anything those do
//! not decide is left out and listed, never guessed.

mod review;

pub use review::step_read_callout_text;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use solidcore_step::p21::{self, Entity, Exchange, Param};
use solidcraft_kernel_api::step_export::{PmiDatumIds, PmiDimensionSource};

use super::ImportedBody;
use crate::step_out::{
    PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured, PmiQualifier, PmiSize, PmiTolerance,
    PmiToleranceKind, PmiVertex, PmiZone, StepPmi,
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
    let (by_id, ids, mut not_read) = read_ids(&ex);
    let found = Found::new(&ex, bodies);
    let mut pmi = StepPmi::default();
    let mut datum_ids = PmiDatumIds { established: ids.established, ..PmiDatumIds::default() };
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
    for (d, id) in by_id.datums.into_iter().zip(ids.datums) {
        if let Some(items) = map(&d.items, &format!("datum {}", clip(&d.label)), &mut not_read) {
            pmi.datums.push(PmiDatum { items, ..d });
            datum_ids.datums.push(id);
        }
    }
    for (t, ids) in by_id.tolerances.into_iter().zip(ids.tolerances) {
        let what = format!("tolerance `{}`", clip(&t.name));
        if let Some(items) = map(&t.items, &what, &mut not_read) {
            pmi.tolerances.push(PmiTolerance { items, ..t });
            datum_ids.tolerances.push(ids);
        }
    }
    for ((d, id), source) in by_id.dimensions.into_iter().zip(ids.dimensions).zip(ids.dimension_sources) {
        let record = source.record;
        let what = &d.datum.as_ref().map_or_else(|| format!("dimension #{record}"), |label| format!("dimension #{record} (datum {})", clip(label)));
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
            datum_ids.dimensions.push(id);
            datum_ids.dimension_sources.push(source);
        }
    }
    let table_sources = solidcore_record::step::tables::read(&ex).unwrap_or_else(|why| {
        not_read.push(why.to_owned());
        Vec::new()
    });
    Ok(ReadPmi { pmi, datum_ids, table_sources, not_read })
}

fn item_words(item: &PmiItem) -> String {
    match item {
        PmiItem::Face(f) => format!("face #{}", f.face),
        PmiItem::Edge(e) => format!("edge #{}", e.edge),
        PmiItem::Vertex(v) => format!("vertex #{}", v.vertex),
        PmiItem::Centre(f) => format!("the centre of face #{}", f.face),
    }
}

/// How many mm one unit of the file's points came in as, as the bodies are read: by the context of
/// the first representation that lists one, or for bodies none lists by the file's first context,
/// whatever units the PMI or another context has.
fn bodies_mm(ex: &Exchange) -> f64 {
    let solid = |id: &u64| ex.get(*id).is_some_and(|e| e.records.iter().any(|r| solidcore_step::topology::is_solid_item(&r.name)));
    let listed = ex.entities.values().filter_map(super::representation).find(|(items, _)| items.iter().any(solid));
    let first = || ex.entities.iter().find(|(_, e)| e.has("GEOMETRIC_REPRESENTATION_CONTEXT") && e.has("GLOBAL_UNIT_ASSIGNED_CONTEXT"));
    let context = listed.map_or_else(|| first().map(|(id, _)| *id), |(_, context)| context);
    context.map_or(1.0, |id| solidcore_step::units::context(ex, id).units.len)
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
        let mm = bodies_mm(ex);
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
                    if let [x, y, z] = xyz.as_slice() {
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

/// The PMI of `ex` with each item the file's own entity id (body 0, the id as the index), the
/// `DATUM`s behind its letters and what was not read.
fn read_ids(ex: &Exchange) -> (StepPmi, PmiDatumIds, Vec<String>) {
    let mut not_read = Vec::new();
    let mut pmi = StepPmi::default();
    let mut ids = PmiDatumIds::default();
    let aspects = Aspects::new(ex);
    // The `DATUM`s tied to each shape aspect, whichever way round the relationship is written.
    let mut tied: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for r in ex.entities.values().filter(|e| !is_dimension(e)).filter_map(|e| e.record("SHAPE_ASPECT_RELATIONSHIP")) {
        let end = |at: usize| r.get(at).and_then(Param::as_ref_id);
        let (Some(a), Some(b)) = (end(2), end(3)) else { continue };
        for (aspect, datum) in [(a, b), (b, a)] {
            if ex.get(datum).is_some_and(|d| d.name() == "DATUM") {
                tied.entry(aspect).or_default().insert(datum);
            }
        }
    }
    // Before any is left out below: a tolerance that names one of those must not go by its letters.
    ids.established = tied.values().flatten().copied().collect();
    let datum_of = |aspect: u64| tied.get(&aspect).and_then(|datums| datums.first().copied());
    let letters = |datum: u64| ex.get(datum).and_then(|d| d.params().get(4)).and_then(Param::as_str).unwrap_or("");
    // The `DATUM`s read, or listed with why not.
    let mut tried: BTreeSet<u64> = BTreeSet::new();
    for (id, f) in &ex.entities {
        // Alone or as one record of several (a datum feature that is also a group or a size). A
        // `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` alone is read with the dimensions.
        if !f.has("DATUM_FEATURE") {
            continue;
        }
        let name = || f.record("SHAPE_ASPECT").unwrap_or(f.params()).first().and_then(Param::as_str).unwrap_or("");
        let datums: Vec<(Option<u64>, &str)> =
            tied.get(id).map_or_else(|| vec![(None, name())], |datums| datums.iter().map(|d| (Some(*d), letters(*d))).collect());
        for (datum, label) in datums {
            tried.extend(datum);
            match aspects.one_item(*id) {
                _ if label.is_empty() => not_read.push(format!("datum feature #{id}: it has no datum letters")),
                _ if too_long(label) => not_read.push(format!("{}: {TOO_LONG}", record_words("datum", &clip(label), *id))),
                Ok(items) => {
                    pmi.datums.push(PmiDatum { label: label.to_owned(), items });
                    ids.datums.push(datum);
                }
                Err(why) => not_read.push(format!("datum {label}: {why}")),
            }
        }
    }
    for (id, t) in ex.entities.iter().filter(|(_, t)| is_datum_target(t)) {
        // The target's number: its own attribute, after the four every shape aspect has.
        let number = t.record("DATUM_TARGET").filter(|_| t.is_complex()).map_or(t.params().get(4), <[Param]>::first);
        // Many targets can share one datum, so none of them copies letters of megabytes.
        let datum = datum_of(*id);
        tried.extend(datum);
        let target = clip(datum.map_or("", letters)) + &clip(number.and_then(Param::as_str).unwrap_or(""));
        not_read.push(format!("{}: datum targets are not brought in yet", record_words("datum target", &target, *id)));
    }

    for (id, e) in ex.entities.iter().filter(|(_, e)| is_dimension(e)) {
        let datum = e.records.iter().any(|r| r.name.ends_with("_WITH_DATUM_FEATURE")).then(|| datum_of(*id)).flatten();
        tried.extend(datum);
        let label = datum.map(letters);
        let what = label.map_or_else(|| format!("dimension #{id}"), |label| format!("dimension #{id} (datum {})", clip(label)));
        let with_datum = e.name() == "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE";
        if with_datum {
            let Some(ds) = tied.get(id) else {
                not_read.push(format!("dimension #{id}: its feature establishes no datum"));
                continue;
            };
            if ds.len() > 1 {
                tried.extend(ds);
                not_read.push(format!("dimension #{id}: its feature establishes several datums"));
                continue;
            }
        }
        let long = label.filter(|label| too_long(label));
        match dimension(ex, *id, e, &aspects, label.filter(|_| long.is_none()).map(str::to_owned)) {
            Ok(mut d) => {
                // The size reads without the datum on it, which has a line of its own.
                not_read.extend(long.map(|label| format!("{}: {TOO_LONG}", record_words("datum", &clip(label), *id))));
                // The datum of a size on several faces is one on several faces, too.
                if let Some(label) = &d.datum
                    && let Err(why) = aspects.one_item(*id)
                {
                    not_read.push(format!("datum {label}: {why}"));
                    d.datum = None;
                }
                ids.dimension_sources.push(PmiDimensionSource { record: *id, with_datum });
                ids.dimensions.push(datum.filter(|_| d.datum.is_some()));
                pmi.dimensions.push(d);
            }
            Err(why) => not_read.push(format!("{what}: {why}")),
        }
    }
    // A datum on anything else, a plain shape aspect say, is not read.
    for (aspect, datums) in &tied {
        for datum in datums {
            if tried.insert(*datum) {
                let kind = clip(ex.get(*aspect).map_or("missing entity", Entity::name));
                not_read.push(format!("datum {}: #{aspect}, a {kind}, is not read as its feature", clip(letters(*datum))));
            }
        }
    }

    let about = about_tolerances(ex);
    for (id, e) in ex.entities.iter().filter(|(_, e)| is_tolerance(e)) {
        match tolerance(ex, e, about.get(id), &aspects) {
            Ok((t, datums)) => {
                pmi.tolerances.push(t);
                ids.tolerances.push(datums);
            }
            Err(why) => {
                let name = e.record("GEOMETRIC_TOLERANCE").unwrap_or(e.params()).first().and_then(Param::as_str).unwrap_or("");
                let name = if name.is_empty() { String::new() } else { format!("`{}`", clip(name)) };
                not_read.push(format!("{}: {why}", record_words("tolerance", &name, *id)));
            }
        }
    }
    not_read.extend(notes_and_drawings(ex));
    (pmi, ids, not_read)
}

/// The most members or faces one group is followed to, and the most groups inside each other: a
/// file with more is damaged, or names more than anyone could check.
const GROUP_LIMIT: usize = 4096;
const GROUP_DEPTH: usize = 16;
/// The most members and faces followed in one file, so a small file of many large groups that share
/// their members can't hold the import up.
const FILE_LIMIT: usize = 1 << 20;

/// What an aspect stands for, and whether it or one of its members means all around that; or why
/// that is not known.
type Known = std::result::Result<(Rc<[PmiItem]>, bool), String>;

/// The file's shape aspects: the faces, edges and vertices each names, and the members of each.
struct Aspects<'a> {
    ex: &'a Exchange,
    /// Index the incoming links once. Keep duplicate links so an ambiguous size is reported.
    values: BTreeMap<u64, Vec<&'a Entity>>,
    tolerances: BTreeMap<u64, Vec<&'a Entity>>,
    /// Aspect → what its usages name, in the order they were written.
    usages: BTreeMap<u64, Vec<u64>>,
    /// Shape aspect relationships, relating → related, in file order, each once, but for those to
    /// a datum or a datum target.
    related: BTreeMap<u64, Vec<u64>>,
    /// Centre of symmetry → the aspect it is derived from.
    derived_from: BTreeMap<u64, u64>,
    /// What each aspect was followed to: many tolerances can share one group.
    known: RefCell<BTreeMap<u64, Known>>,
    /// How much of [`FILE_LIMIT`] is left.
    left: Cell<usize>,
}

/// What following a group has come to so far.
#[derive(Default)]
struct Followed {
    aspects: BTreeSet<u64>,
    seen: BTreeSet<PmiItem>,
    items: Vec<PmiItem>,
    around: bool,
}

impl<'a> Aspects<'a> {
    fn new(ex: &'a Exchange) -> Self {
        let ref_at = |p: &[Param], at: usize| p.get(at).and_then(Param::as_ref_id);
        let mut values: BTreeMap<u64, Vec<&Entity>> = BTreeMap::new();
        let mut tolerances: BTreeMap<u64, Vec<&Entity>> = BTreeMap::new();
        let mut usages: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut related: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut derived_from = BTreeMap::new();
        let mut links = BTreeSet::new();
        for e in ex.entities.values() {
            if let Some(id) = e.record("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").and_then(|p| ref_at(p, 0)) {
                values.entry(id).or_default().push(e);
            }
            if let Some(id) = e.record("PLUS_MINUS_TOLERANCE").and_then(|p| ref_at(p, 1)) {
                tolerances.entry(id).or_default().push(e);
            }
            // A callout's link to its aspect is a usage too, but names no face.
            let is_usage = |r: &p21::Record| matches!(r.name.as_str(), "GEOMETRIC_ITEM_SPECIFIC_USAGE" | "ITEM_IDENTIFIED_REPRESENTATION_USAGE");
            if e.records.iter().any(is_usage) && !e.records.iter().any(|r| r.name.starts_with("DRAUGHTING_MODEL_ITEM_ASSOCIATION")) {
                // One item, or a set or list of them. What is not an entity has no id (0): it is
                // found missing, so the aspect never reads as less than it names.
                let p = e.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE").unwrap_or(e.params());
                if let (Some(aspect), Some(item)) = (ref_at(p, 2), p.get(4)) {
                    let named = if let Param::Typed(_, items) = item { items.as_slice() } else { std::slice::from_ref(item) };
                    let ids = named.iter().flat_map(|i| i.as_list().unwrap_or(std::slice::from_ref(i))).map(|i| i.as_ref_id().unwrap_or(0));
                    usages.entry(aspect).or_default().extend(ids);
                }
            } else if e.name() == "SHAPE_ASPECT_DERIVING_RELATIONSHIP" {
                if let (Some(derived), Some(source)) = (ref_at(e.params(), 2), ref_at(e.params(), 3)) {
                    derived_from.insert(derived, source);
                }
            } else if let Some(p) = e.record("SHAPE_ASPECT_RELATIONSHIP").filter(|_| !is_dimension(e))
                && let (Some(a), Some(b)) = (ref_at(p, 2), ref_at(p, 3))
                && links.insert((a, b))
            {
                related.entry(a).or_default().push(b);
            }
        }
        // Every tolerance and dimension on a group looks through its members: keep only those.
        for all in related.values_mut() {
            all.retain(|m| !ex.get(*m).is_some_and(|m| m.has("DATUM") || is_datum_target(m)));
        }
        Self { ex, values, tolerances, usages, related, derived_from, known: RefCell::default(), left: Cell::new(FILE_LIMIT) }
    }

    /// The aspects `aspect` stands for: a group's, or a datum feature's own (CAx-IF PMI practice
    /// 4.1, 6.4 and 6.5.2). Its datum and its targets are not among them.
    fn members(&self, aspect: u64) -> impl Iterator<Item = u64> {
        let has_members = self.ex.get(aspect).is_some_and(|a| a.records.iter().any(|r| is_group(&r.name) || r.name.ends_with("DATUM_FEATURE")));
        self.related.get(&aspect).filter(|_| has_members).into_iter().flatten().copied()
    }

    /// Every face, edge and vertex `aspect` stands for, its own and its members', each once; or
    /// why they are not all known.
    fn known(&self, aspect: u64) -> Known {
        if let Some(known) = self.known.borrow().get(&aspect) {
            return known.clone();
        }
        let mut found = Followed::default();
        let known = self.follow(aspect, &mut Vec::new(), &mut found).map(|()| (Rc::from(found.items), found.around));
        self.known.borrow_mut().insert(aspect, known.clone());
        known
    }

    /// [`Self::known`], for a dimension to keep.
    fn items(&self, aspect: u64) -> std::result::Result<Vec<PmiItem>, String> {
        let (known, _) = self.known(aspect)?;
        self.spend(aspect, known.len())?;
        Ok(known.to_vec())
    }

    fn spend(&self, aspect: u64, n: usize) -> std::result::Result<(), String> {
        self.left.set(self.left.get().checked_sub(n).ok_or_else(|| too_large(aspect))?);
        Ok(())
    }

    fn follow(&self, aspect: u64, path: &mut Vec<u64>, found: &mut Followed) -> std::result::Result<(), String> {
        if path.contains(&aspect) {
            return Err(format!("#{aspect} is a group that is a member of itself"));
        }
        if !found.aspects.insert(aspect) {
            return Ok(());
        }
        let has = |kind: &str| self.ex.get(aspect).is_some_and(|a| a.has(kind));
        found.around |= has("ALL_AROUND_SHAPE_ASPECT");
        if has("CENTRE_OF_SYMMETRY") {
            let source = self.derived_from.get(&aspect).ok_or("a centre of symmetry derived from nothing")?;
            return match self.usages.get(source).map(Vec::as_slice) {
                Some([face]) if self.ex.get(*face).is_some_and(|f| f.name() == "ADVANCED_FACE") => {
                    found.add(PmiItem::Centre(PmiFace { body: 0, face: *face as usize }));
                    Ok(())
                }
                _ => Err("a centre of symmetry not derived from one face".into()),
            };
        }
        if has("BETWEEN_SHAPE_ASPECT") {
            return Err(format!("#{aspect} runs between two ends, which are not read yet"));
        }
        let own = self.usages.get(&aspect).map_or(&[][..], Vec::as_slice);
        self.spend(aspect, own.len())?;
        for id in own {
            found.add(match self.ex.get(*id).map(Entity::name) {
                Some("ADVANCED_FACE") => PmiItem::Face(PmiFace { body: 0, face: *id as usize }),
                Some("EDGE_CURVE") => PmiItem::Edge(PmiEdge { body: 0, edge: *id as usize }),
                Some("VERTEX_POINT") => PmiItem::Vertex(PmiVertex { body: 0, vertex: *id as usize }),
                other => return Err(format!("#{id} is a {} (not a face, edge or vertex)", clip(other.unwrap_or("missing entity")))),
            });
        }
        let mut empty = own.is_empty();
        path.push(aspect);
        for member in self.members(aspect) {
            if path.len() > GROUP_DEPTH || found.aspects.len().max(found.items.len()) > GROUP_LIMIT {
                return Err(too_large(aspect));
            }
            self.spend(aspect, 1)?;
            self.follow(member, path, found)?;
            empty = false;
        }
        path.pop();
        if !empty {
            return Ok(());
        }
        let group = self.ex.get(aspect).is_some_and(|a| a.records.iter().any(|r| is_group(&r.name)));
        Err(if group { format!("#{aspect} is a group with no members") } else { format!("#{aspect} names no face, edge or vertex") })
    }

    /// The one item a tolerance or a datum on `aspect` goes on, or how many it is on.
    fn one_item(&self, aspect: u64) -> std::result::Result<Vec<PmiItem>, String> {
        let (items, around) = self.known(aspect)?;
        if items.len() == 1 && !around {
            return Ok(items.to_vec());
        }
        let kind = if items.iter().all(|i| matches!(i, PmiItem::Face(_))) {
            "face"
        } else if items.iter().all(|i| matches!(i, PmiItem::Edge(_))) {
            "edge"
        } else {
            "item"
        };
        let on = count(items.len(), kind);
        Err(if around && !self.ex.get(aspect).is_some_and(|a| a.has("ALL_AROUND_SHAPE_ASPECT")) {
            format!("it is on {on} with an all around condition, which SolidCraft can't keep yet")
        } else if around {
            format!("it is all around {on}, which SolidCraft can't keep yet")
        } else {
            format!("it is on {on}, and SolidCraft can't keep more than one yet")
        })
    }
}

fn too_large(aspect: u64) -> String {
    format!("#{aspect} has too many members or levels to follow")
}

impl Followed {
    fn add(&mut self, item: PmiItem) {
        if self.seen.insert(item) {
            self.items.push(item);
        }
    }
}

/// Whether a shape aspect of this kind stands for other shape aspects.
fn is_group(entity: &str) -> bool {
    matches!(
        entity,
        "COMPOSITE_SHAPE_ASPECT" | "COMPOSITE_GROUP_SHAPE_ASPECT" | "ALL_AROUND_SHAPE_ASPECT" | "BETWEEN_SHAPE_ASPECT" | "CONTINUOUS_SHAPE_ASPECT"
    )
}

/// Whether this is a drawn callout: `DRAUGHTING_CALLOUT` or one of its subtypes, which all hold
/// their annotations in the same attribute.
fn is_callout(entity: &str) -> bool {
    matches!(
        entity,
        "DRAUGHTING_CALLOUT"
            | "ANGULAR_DIMENSION"
            | "CURVE_DIMENSION"
            | "DATUM_FEATURE_CALLOUT"
            | "DATUM_TARGET_CALLOUT"
            | "DIAMETER_DIMENSION"
            | "DIMENSION_CALLOUT"
            | "DIMENSION_CURVE_DIRECTED_CALLOUT"
            | "DRAUGHTING_ELEMENTS"
            | "GEOMETRICAL_TOLERANCE_CALLOUT"
            | "LEADER_DIRECTED_CALLOUT"
            | "LEADER_DIRECTED_DIMENSION"
            | "LINEAR_DIMENSION"
            | "ORDINATE_DIMENSION"
            | "PROJECTION_DIRECTED_CALLOUT"
            | "RADIUS_DIMENSION"
            | "STRUCTURED_DIMENSION_CALLOUT"
            | "SURFACE_CONDITION_CALLOUT"
    )
}

fn is_datum_target(e: &Entity) -> bool {
    e.has("DATUM_TARGET") || e.has("PLACED_DATUM_TARGET_FEATURE")
}

/// Whether `e` is a dimension of any kind, read or not. The kinds of a size and of a location are
/// named after them (`DIMENSIONAL_LOCATION_WITH_PATH`).
fn is_dimension(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        r.name.starts_with("DIMENSIONAL_SIZE")
            || r.name.starts_with("DIMENSIONAL_LOCATION")
            || matches!(r.name.as_str(), "ANGULAR_SIZE" | "ANGULAR_LOCATION" | "DIRECTED_DIMENSIONAL_LOCATION")
    })
}

/// Whether `e` is a geometric tolerance, of a characteristic this reader knows or not.
fn is_tolerance(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        tolerance_kind(&r.name).is_some()
            || r.name.starts_with("GEOMETRIC_TOLERANCE_WITH_")
            || matches!(r.name.as_str(), "GEOMETRIC_TOLERANCE" | "MODIFIED_GEOMETRIC_TOLERANCE" | "UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE")
    })
}

fn is_occurrence(kind: &str) -> bool {
    matches!(
        kind,
        "ANNOTATION_OCCURRENCE"
            | "ANNOTATION_CURVE_OCCURRENCE"
            | "ANNOTATION_FILL_AREA_OCCURRENCE"
            | "ANNOTATION_POINT_OCCURRENCE"
            | "ANNOTATION_SUBFIGURE_OCCURRENCE"
            | "ANNOTATION_SYMBOL_OCCURRENCE"
            | "ANNOTATION_TEXT_OCCURRENCE"
            | "ANNOTATION_PLACEHOLDER_OCCURRENCE"
            | "ANNOTATION_PLACEHOLDER_OCCURRENCE_WITH_LEADER_LINE"
            | "DRAUGHTING_ANNOTATION_OCCURRENCE"
            | "TESSELLATED_ANNOTATION_OCCURRENCE"
    )
}

fn is_requirement(e: &Entity) -> bool {
    is_tolerance(e) || is_dimension(e) || is_datum_target(e) || e.has("DATUM_FEATURE") || e.has("DATUM")
}

/// One line counting the text notes, and one counting the callouts that are only drawn: linked to
/// no datum, tolerance or dimension, which have lines of their own.
fn notes_and_drawings(ex: &Exchange) -> Vec<String> {
    let mut notes: BTreeSet<u64> = BTreeSet::new();
    // The callouts and drawn annotations linked to a datum, tolerance or dimension, and to texts.
    let mut semantic: BTreeSet<u64> = BTreeSet::new();
    let mut texts: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    // The annotations each callout is made of.
    let mut contents: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut drawings = Vec::new();
    for (id, e) in &ex.entities {
        for r in &e.records {
            match r.name.as_str() {
                "PROPERTY_DEFINITION" if r.params.first().and_then(Param::as_str) == Some("semantic text") => {
                    notes.insert(*id);
                }
                "DRAUGHTING_MODEL_ITEM_ASSOCIATION"
                | "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_EXTERNAL_IMAGE_PLACEMENT"
                | "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER" => {
                    // In a combined record, the attributes are its usage's.
                    let p = e.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE").unwrap_or(&r.params);
                    let ref_at = |at: usize| p.get(at).and_then(Param::as_ref_id);
                    if let (Some(what), Some(drawing)) = (ref_at(2), ref_at(4))
                        && let Some(w) = ex.get(what)
                    {
                        if is_requirement(w) {
                            semantic.insert(drawing);
                        } else if w.has("PROPERTY_DEFINITION") {
                            texts.entry(drawing).or_default().push(what);
                        }
                    }
                }
                kind if is_callout(kind) => {
                    let parts = r.params.iter().filter_map(Param::as_list).flatten().filter_map(Param::as_ref_id);
                    contents.entry(*id).or_default().extend(parts);
                    drawings.push(*id);
                }
                kind if is_occurrence(kind) => drawings.push(*id),
                _ => {}
            }
        }
    }
    // A complex annotation has a record of each of its kinds.
    drawings.dedup();
    notes.extend(drawings.iter().filter_map(|d| texts.get(d)).flatten());
    // The file can link the callout or one of the annotations in it.
    let parts: BTreeSet<u64> = contents.values().flatten().copied().collect();
    let linked = |d: &u64| semantic.contains(d) || texts.contains_key(d);
    let drawn = drawings.iter().filter(|&d| !parts.contains(d) && !linked(d) && !contents.get(d).into_iter().flatten().any(linked)).count();
    let mut out = Vec::new();
    if !notes.is_empty() {
        out.push(format!("{}: notes are not brought in from STEP yet", count(notes.len(), "text note")));
    }
    if drawn > 0 {
        out.push(format!("{}: only drawn, with no datum, tolerance or dimension to read", count(drawn, "callout")));
    }
    out
}

/// What the file's other records say of a tolerance.
#[derive(Default)]
struct About<'a> {
    /// The names of its zones' forms, each cut by [`form_start`].
    forms: BTreeSet<&'a str>,
    /// What of it SolidCraft has no place for, in plain words.
    lost: BTreeSet<&'static str>,
}

/// What the zones, their definitions and the relationships between tolerances say of each
/// tolerance, by its id.
fn about_tolerances(ex: &Exchange) -> BTreeMap<u64, About<'_>> {
    let mut about: BTreeMap<u64, About> = BTreeMap::new();
    let mut zones: Vec<(u64, &[Param], bool)> = Vec::new();
    let mut defined: BTreeMap<u64, BTreeSet<&'static str>> = BTreeMap::new();
    for (id, e) in &ex.entities {
        if let Some(p) = e.record("GEOMETRIC_TOLERANCE_RELATIONSHIP") {
            let composite = p.first().and_then(Param::as_str) == Some("composite");
            let why = if composite { "a frame of several rows" } else { "a link to another tolerance" };
            for tolerance in p.iter().filter_map(Param::as_ref_id) {
                about.entry(tolerance).or_default().lost.insert(why);
            }
        } else if let Some(why) = e.records.iter().find_map(|r| zone_definition(&r.name)) {
            let p = e.record("TOLERANCE_ZONE_DEFINITION").unwrap_or(e.params());
            // A definition of no special kind and with no boundaries adds nothing to its zone.
            let plain = e.name() == "TOLERANCE_ZONE_DEFINITION" && p.get(1).and_then(Param::as_list).is_some_and(<[Param]>::is_empty);
            if let Some(zone) = p.first().and_then(Param::as_ref_id).filter(|_| !plain) {
                defined.entry(zone).or_default().insert(why);
            }
        } else {
            let directed = ["DIRECTED_TOLERANCE_ZONE", "ORIENTED_TOLERANCE_ZONE", "TOLERANCE_ZONE_WITH_DATUM"].iter().any(|k| e.has(k));
            if directed || e.has("TOLERANCE_ZONE") {
                // Its own attributes, after the four every shape aspect has.
                let own = if e.is_complex() { e.record("TOLERANCE_ZONE") } else { e.params().get(4..) };
                zones.push((*id, own.unwrap_or(&[]), directed));
            }
        }
    }
    for (zone, own, directed) in zones {
        let form = own.get(1).and_then(Param::as_ref_id).and_then(|f| ex.get(f)).and_then(|f| f.params().first()).and_then(Param::as_str);
        let form = form_start(form.unwrap_or("missing"));
        for tolerance in own.first().and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
            let about = about.entry(tolerance).or_default();
            about.forms.insert(form);
            about.lost.extend(defined.get(&zone).into_iter().flatten());
            if directed {
                about.lost.insert("a zone with a direction");
            }
        }
    }
    about
}

fn zone_definition(entity: &str) -> Option<&'static str> {
    match entity {
        "PROJECTED_ZONE_DEFINITION" | "PROJECTED_ZONE_DEFINITION_WITH_OFFSET" => Some("a projected zone"),
        "NON_UNIFORM_ZONE_DEFINITION" => Some("a zone of changing width"),
        "RUNOUT_ZONE_DEFINITION" => Some("a zone with a direction"),
        "TOLERANCE_ZONE_DEFINITION" => Some("a zone with its own boundaries"),
        _ => None,
    }
}

/// The longest name of a zone form that is read, in bytes: about twice the longest one STEP has.
const FORM_LEN: usize = 100;

/// The start of a zone form's name, enough to tell a name that is too long. Many tolerances can share
/// one form, so none of them looks through a name of megabytes.
fn form_start(form: &str) -> &str {
    form.char_indices().nth(FORM_LEN + 1).and_then(|(end, _)| form.get(..end)).unwrap_or(form)
}

/// The zone a `TOLERANCE_ZONE_FORM` of this name stands for: a diameter, a sphere's diameter, or
/// the space of one width between two of a kind, which a frame gives no sign for. None for the rest.
fn zone_of(form: &str) -> Option<PmiZone> {
    match form {
        "cylindrical or circular" | "within a cylinder" | "within a circle" => Some(PmiZone::Diameter),
        "spherical" | "within a sphere" => Some(PmiZone::SphericalDiameter),
        "" | "unknown" => Some(PmiZone::Width),
        _ if form.len() <= FORM_LEN && form.starts_with("between two ") && !form.contains("non-equidistant") => Some(PmiZone::Width),
        _ => None,
    }
}

/// The most modifiers read on one tolerance or datum. STEP has them in a set, and fewer kinds of them.
const MODIFIER_LIMIT: usize = 64;

/// The most datums a tolerance is read with: SolidCraft's frames name no more.
const DATUM_LIMIT: usize = 3;

/// The Ⓜ or Ⓛ among modifiers, and the others, which SolidCraft has no place for, in plain words.
/// Files write them in a list, or one alone without it.
fn modifiers(params: &[Param]) -> (Option<PmiMaterial>, Vec<String>) {
    let all = params.iter().flat_map(|p| p.as_list().unwrap_or(std::slice::from_ref(p)));
    // Many tolerances can share one datum, so none of them looks through a list of megabytes.
    if params.len() > MODIFIER_LIMIT || all.clone().nth(MODIFIER_LIMIT).is_some() {
        return (None, vec![format!("more than {MODIFIER_LIMIT} modifiers")]);
    }
    let (mut kept, mut lost) = (None, Vec::new());
    for m in all.filter(|m| **m != Param::Null) {
        let word = match m {
            Param::Typed(_, v) => v.first().and_then(Param::as_enum),
            _ => m.as_enum(),
        };
        match word.and_then(material) {
            Some(m) if kept.is_none_or(|had| had == m) => kept = Some(m),
            // The first few say why.
            _ if lost.len() < 8 => lost.push(word.map_or_else(|| "a modifier with a value".to_owned(), |w| clip(w).to_lowercase().replace('_', " "))),
            _ => {}
        }
    }
    (kept, lost)
}

/// `1 face`, `2 faces`.
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The most characters of a name from the file in a message, and the most letters a datum is read
/// with (SolidCraft's own have one or two).
const NAME_LEN: usize = 60;

/// Why a datum with more letters than [`NAME_LEN`] is left out. Many features, sizes and tolerances
/// can share one datum and each keeps its letters, so a small file could fill the memory. Cut, two
/// datums could become one.
const TOO_LONG: &str = "its letters are too long to read";

fn too_long(letters: &str) -> bool {
    letters.chars().nth(NAME_LEN).is_some()
}

/// The start of a name from the file, for a message.
fn clip(name: &str) -> String {
    name.chars().take(NAME_LEN).collect()
}

/// Why a tolerance with the conditions `lost` is left out.
fn cannot_keep(lost: &[String]) -> String {
    format!("SolidCraft can't keep {} yet: {}", if lost.len() == 1 { "this condition" } else { "these conditions" }, lost.join(", "))
}

/// A record in a message: by its name, when it has one, and its id.
fn record_words(kind: &str, name: &str, id: u64) -> String {
    if name.is_empty() { format!("{kind} #{id}") } else { format!("{kind} {name} (#{id})") }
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

/// Whether `unit` is a plane angle's and not a length's, and how many mm (or radians) one of it is:
/// an SI unit with its prefix, or a conversion-based unit (an inch, a degree) through its measure.
/// `None` for a unit of anything else, and for one whose size this reader cannot tell.
///
/// Either can be one record of several, beside its `LENGTH_UNIT`, or written alone, and then it
/// starts with the dimensions it has from `NAMED_UNIT`: `SI_UNIT(*,.CENTI.,.METRE.)` (#42346). So
/// its own values are its last ones, and what it measures is what its base unit does.
fn unit_scale(ex: &Exchange, unit: u64, depth: u8) -> Option<(bool, f64)> {
    let e = ex.get(unit)?;
    let (angle, scale) = if let Some(si) = e.record("SI_UNIT") {
        let [.., prefix, base] = si else { return None };
        let prefix = match prefix {
            Param::Null | Param::Derived => 1.0,
            named => match named.as_enum()? {
                "MILLI" => 1e-3,
                "CENTI" => 1e-2,
                "DECI" => 1e-1,
                "KILO" => 1e3,
                "MICRO" => 1e-6,
                _ => return None,
            },
        };
        // A length is read in mm; a plane angle in radians.
        match base.as_enum()? {
            "METRE" => (false, prefix * 1e3),
            "RADIAN" => (true, prefix),
            _ => return None,
        }
    } else {
        if depth > 4 {
            return None;
        }
        let factor = ex.get(e.record("CONVERSION_BASED_UNIT")?.last()?.as_ref_id()?)?;
        let factor = factor.records.iter().find(|r| r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2)?;
        let (angle, base) = unit_scale(ex, factor.params[1].as_ref_id()?, depth + 1)?;
        (angle, factor.params[0].as_f64()? * base)
    };
    let as_named = !e.has(if angle { "LENGTH_UNIT" } else { "PLANE_ANGLE_UNIT" });
    (as_named && scale.is_finite() && scale > 0.0).then_some((angle, scale))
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
    let (angle_unit, scale) = unit_scale(ex, unit, 0).ok_or_else(|| format!("#{id}'s unit #{unit} is not one this reader knows"))?;
    let angle = kind.ends_with("PLANE_ANGLE_MEASURE");
    if angle != angle_unit {
        let [is, of] = if angle { ["an angle", "a length"] } else { ["a length", "an angle"] };
        return Err(format!("#{id} is {is}, and its unit #{unit} is {of}'s"));
    }
    let name = e.record("REPRESENTATION_ITEM").and_then(|p| p.first()).and_then(Param::as_str).unwrap_or("").to_owned();
    Ok((value * scale, name, angle))
}

/// A size cannot discard a qualifier on its nominal value or either limit.
/// Check the measure type as well as the unit: a mass in mm is not a length.
fn size_measure(ex: &Exchange, id: u64) -> std::result::Result<(), String> {
    let item = ex.get(id).ok_or_else(|| format!("#{id} is missing"))?;
    if item.has("QUALIFIED_REPRESENTATION_ITEM") || item.has("TYPE_QUALIFIER") {
        let word = item
            .record("QUALIFIED_REPRESENTATION_ITEM")
            .and_then(|p| p.first())
            .and_then(Param::as_list)
            .and_then(|list| list.first())
            .and_then(Param::as_ref_id)
            .and_then(|q| ex.get(q))
            .and_then(|q| q.record("TYPE_QUALIFIER"))
            .and_then(|p| p.first())
            .and_then(Param::as_str);
        let note = word.map_or_else(String::new, |w| format!(" `{}`", clip(w)));
        return Err(format!("a qualifier{note} on #{id} cannot be kept"));
    }
    if item
        .records
        .iter()
        .any(|r| !matches!(r.name.as_str(), "LENGTH_MEASURE_WITH_UNIT" | "MEASURE_REPRESENTATION_ITEM" | "MEASURE_WITH_UNIT" | "REPRESENTATION_ITEM"))
    {
        return Err(format!("an extra condition on measure #{id} cannot be kept"));
    }
    let params = item.record("MEASURE_WITH_UNIT").unwrap_or(item.params());
    if params.len() != 2 {
        return Err(format!("#{id} must have one length and its unit"));
    }
    match params.first() {
        Some(Param::Typed(kind, values)) if matches!(kind.as_str(), "LENGTH_MEASURE" | "POSITIVE_LENGTH_MEASURE") && values.len() == 1 => Ok(()),
        _ => Err(format!("#{id} is not a length measure")),
    }
}

fn dimension(ex: &Exchange, id: u64, e: &Entity, aspects: &Aspects, datum: Option<String>) -> std::result::Result<PmiDimension, String> {
    let p = e.params();
    let is_pattern = |aspect: u64| ex.get(aspect).is_some_and(|a| a.has("COMPOSITE_GROUP_SHAPE_ASPECT"));
    let size_of = |name: Option<&str>| match name {
        Some("diameter") => Ok(PmiSize::Diameter),
        Some("radius") => Ok(PmiSize::Radius),
        other => Err(format!("a size named `{}` (diameter and radius are read)", clip(other.unwrap_or("")))),
    };
    let kind = if e.is_complex() { "" } else { e.name() };
    let measured = match kind {
        "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE" => {
            let size = size_of(p.get(5).and_then(Param::as_str))?;
            // Through 0.71 the writer gave this derived attribute as `*`.
            if p.len() != 6 || (!matches!(p[4], Param::Derived) && p[4].as_ref_id() != Some(id)) {
                return Err("the size does not name its own datum feature".into());
            }
            PmiMeasured::Size { size, items: aspects.items(id)? }
        }
        "DIMENSIONAL_SIZE" => {
            let size = size_of(p.get(1).and_then(Param::as_str))?;
            let aspect = p.first().and_then(Param::as_ref_id).ok_or("no shape aspect")?;
            if p.len() != 2 {
                return Err("its size has additional attributes".into());
            }
            if aspects.known(aspect)?.1 {
                return Err(format!("its feature #{aspect} has an all around condition, which SolidCraft can't keep yet"));
            }
            let items = aspects.items(aspect)?;
            let members: Vec<u64> = aspects.members(aspect).filter(|_| is_pattern(aspect)).collect();
            if members.len() < 2 {
                PmiMeasured::Size { size, items }
            } else if aspects.usages.contains_key(&aspect) {
                return Err("a pattern of features with faces of its own".into());
            } else {
                PmiMeasured::PatternSize { size, features: members.iter().map(|m| aspects.items(*m)).collect::<std::result::Result<_, _>>()? }
            }
        }
        "DIMENSIONAL_LOCATION" | "ANGULAR_LOCATION" => {
            let (from, to) = (p.get(2).and_then(Param::as_ref_id), p.get(3).and_then(Param::as_ref_id));
            let (Some(from), Some(to)) = (from, to) else { return Err("a location without its two ends".into()) };
            if is_pattern(from) || is_pattern(to) {
                return Err("a location of several features at once is not read yet".into());
            }
            let (from, to) = (aspects.items(from)?, aspects.items(to)?);
            if kind == "ANGULAR_LOCATION" {
                PmiMeasured::Angle { from, to }
            } else if p.first().and_then(Param::as_str) == Some("linear distance") {
                PmiMeasured::Distance { from, to }
            } else {
                let name = clip(p.first().and_then(Param::as_str).unwrap_or(""));
                return Err(format!("a location named `{name}` (linear distance is read)"));
            }
        }
        "ANGULAR_SIZE" => return Err("the angle of one feature is not read yet".into()),
        "DIRECTED_DIMENSIONAL_LOCATION" => return Err("a distance measured from one side is not read yet".into()),
        "DIMENSIONAL_SIZE_WITH_PATH" | "DIMENSIONAL_LOCATION_WITH_PATH" => return Err("a dimension along a path is not read yet".into()),
        _ => return Err("a dimension of this kind is not read yet".into()),
    };
    let angle = matches!(measured, PmiMeasured::Angle { .. });
    // Its value and qualifier, from its characteristic representation.
    let single_size = matches!(measured, PmiMeasured::Size { .. });
    let representations = aspects.values.get(&id).map(Vec::as_slice).unwrap_or_default();
    let link = representations.first().ok_or("no value (no DIMENSIONAL_CHARACTERISTIC_REPRESENTATION)")?;
    if single_size && representations.len() != 1 {
        return Err("it has more than one value representation".into());
    }
    let shape =
        link.params().get(1).and_then(Param::as_ref_id).and_then(|s| ex.get(s)).ok_or("no value (no DIMENSIONAL_CHARACTERISTIC_REPRESENTATION)")?;
    if single_size
        && (link.is_complex()
            || link.params().len() != 2
            || shape.name() != "SHAPE_DIMENSION_REPRESENTATION"
            || shape.is_complex()
            || shape.params().len() != 3)
    {
        return Err("its value is not a single shape dimension representation".into());
    }
    let mut value = None;
    let mut unread = None;
    let mut qualifier = None;
    let entries = shape.params().get(1).and_then(Param::as_list).unwrap_or(&[]);
    aspects.spend(id, entries.len())?;
    for entry in entries {
        let Some((item, x)) = entry.as_ref_id().and_then(|id| ex.get(id).map(|x| (id, x))) else {
            if single_size {
                return Err("a dimension item is missing".into());
            }
            continue;
        };
        if x.name() == "DESCRIPTIVE_REPRESENTATION_ITEM" {
            if single_size && (x.is_complex() || x.params().len() != 2 || x.params()[0].as_str() != Some("dimensional note")) {
                return Err(format!(
                    "an additional note #{} `{}` cannot be kept",
                    item,
                    clip(x.params().get(1).and_then(Param::as_str).unwrap_or(""))
                ));
            }
            if single_size && qualifier.is_some() {
                return Err("it has more than one dimensional note".into());
            }
            qualifier = match x.params().get(1).and_then(Param::as_str) {
                Some("theoretical") => Some(PmiQualifier::Theoretical),
                Some("auxiliary") => Some(PmiQualifier::Auxiliary),
                note if single_size => return Err(format!("a dimensional note `{}` cannot be kept", clip(note.unwrap_or("")))),
                _ => qualifier,
            };
            continue;
        }
        if single_size {
            size_measure(ex, item)?;
        }
        match measure(ex, item) {
            Ok((v, name, is_angle)) if name == "nominal value" => {
                if is_angle != angle {
                    return Err("its value is not in the unit its kind is measured in".into());
                }
                if single_size && value.is_some() {
                    return Err("it has more than one nominal value".into());
                }
                value = Some(v);
            }
            Err(why) if single_size => return Err(why),
            Ok(_) if single_size => return Err(format!("an additional measure #{item} cannot be kept")),
            Err(why) if x.has("MEASURE_WITH_UNIT") => unread = Some(why),
            _ => {}
        }
    }
    let value = value.ok_or_else(|| unread.unwrap_or_else(|| "no nominal value".into()))?;
    if single_size && (!value.is_finite() || value <= 0.0) {
        return Err("its nominal size must be a positive finite length".into());
    }
    let mut deviations = None;
    let mut fit = None;
    for t in aspects.tolerances.get(&id).into_iter().flatten() {
        if single_size && (deviations.is_some() || fit.is_some()) {
            return Err("it has more than one tolerance".into());
        }
        let range = t.params().first().and_then(Param::as_ref_id).and_then(|r| ex.get(r)).ok_or("a tolerance with no range")?;
        if single_size && (t.is_complex() || t.params().len() != 2 || range.is_complex()) {
            return Err("its tolerance is not a single range".into());
        }
        match range.name() {
            "TOLERANCE_VALUE" => {
                if single_size && range.params().len() != 2 {
                    return Err("its tolerance needs exactly two limits".into());
                }
                let limit = |at: usize| {
                    range.params().get(at).and_then(Param::as_ref_id).ok_or_else(|| "a limit is missing".to_owned()).and_then(|l| {
                        if single_size {
                            size_measure(ex, l)?;
                        }
                        measure(ex, l).map_err(|why| format!("a limit: {why}"))
                    })
                };
                let ((lower, _, low_angle), (upper, _, high_angle)) = (limit(0)?, limit(1)?);
                if low_angle != angle || high_angle != angle {
                    return Err("a limit is not in the unit its kind is measured in".into());
                }
                if single_size && !(lower.is_finite() && upper.is_finite() && lower < upper) {
                    return Err("its lower deviation must be below its upper deviation".into());
                }
                deviations = Some([upper, lower]);
            }
            "LIMITS_AND_FITS" => {
                let word = |at: usize| range.params().get(at).and_then(Param::as_str).unwrap_or("");
                let (deviation, grade) = (word(0), word(2));
                if single_size {
                    let zone = if deviation.bytes().all(|c| c.is_ascii_uppercase()) { "hole" } else { "shaft" };
                    if range.params().len() != 4
                        || !(1..=2).contains(&deviation.len())
                        || !deviation.bytes().all(|c| c.is_ascii_alphabetic())
                        || !(1..=2).contains(&grade.len())
                        || !grade.bytes().all(|c| c.is_ascii_digit())
                        || word(1) != zone
                        || range.params().get(3).and_then(Param::as_str) != Some("")
                    {
                        return Err("its limits and fits record cannot be kept as one fit class".into());
                    }
                }
                fit = Some(PmiFit { deviation: deviation.to_owned(), grade: grade.to_owned() });
            }
            other => return Err(format!("a tolerance range {}", clip(other))),
        }
    }
    Ok(PmiDimension { measured, value, deviations, qualifier, fit, datum })
}

/// A geometric tolerance, and the `DATUM` each of its datums is.
fn tolerance(ex: &Exchange, e: &Entity, about: Option<&About>, aspects: &Aspects) -> std::result::Result<(PmiTolerance, Vec<u64>), String> {
    let kind = e.records.iter().find_map(|r| tolerance_kind(&r.name)).ok_or("its characteristic is not one this reader knows")?;
    let gt = e.record("GEOMETRIC_TOLERANCE").unwrap_or(e.params());
    // What it asks for beyond a characteristic, a value, a zone's shape, Ⓜ or Ⓛ and datums: a
    // tolerance without that would be another requirement.
    let (material, mut lost) = modifiers(e.record("GEOMETRIC_TOLERANCE_WITH_MODIFIERS").unwrap_or(&[]));
    for r in &e.records {
        match r.name.as_str() {
            "GEOMETRIC_TOLERANCE" | "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE" | "GEOMETRIC_TOLERANCE_WITH_MODIFIERS" => {}
            "GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT" => lost.push("a value for each unit of area".into()),
            "GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT" if e.has("GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT") => {}
            "GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT" => lost.push("a value for each unit of length".into()),
            "GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE" => lost.push("a maximum value".into()),
            "UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE" => lost.push("an unequally divided zone".into()),
            // A runout's own attribute, the angle it is measured at.
            own if tolerance_kind(own) == Some(kind) => {
                if r.params.get(if e.is_complex() { 0 } else { 5 }).is_some_and(|angle| *angle != Param::Null) {
                    lost.push("an angle it is measured at".into());
                }
            }
            other => lost.push(format!("its {} record", clip(other))),
        }
    }
    let mut zone = None;
    if let Some(about) = about {
        lost.extend(about.lost.iter().map(|w| (*w).to_owned()));
        for form in &about.forms {
            match zone_of(form) {
                Some(z) if zone.is_none_or(|had| had == z) => zone = Some(z),
                Some(_) => lost.push("zones of two shapes".into()),
                None => lost.push(format!("the zone form `{}`", clip(form))),
            }
        }
    }
    if !lost.is_empty() {
        return Err(cannot_keep(&lost));
    }
    let name = gt.first().and_then(Param::as_str).unwrap_or("").to_owned();
    let magnitude = gt.get(2).and_then(Param::as_ref_id).ok_or("no magnitude")?;
    let (value_mm, _, is_angle) = measure(ex, magnitude)?;
    if is_angle {
        return Err("its magnitude is not a length".into());
    }
    let aspect = gt.get(3).and_then(Param::as_ref_id).ok_or("no toleranced feature")?;
    let toleranced = aspects.one_item(aspect)?;
    // The datum system: a simple instance of a kind with datums carries it after the inherited
    // attributes; a complex one in its datum reference record.
    let systems = match e.record("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE") {
        Some(p) => Some(p.first().unwrap_or(&Param::Null)),
        None if !e.is_complex() => e.params().get(4).filter(|p| **p != Param::Null),
        None => None,
    };
    let mut datums = Vec::new();
    let mut datum_ids = Vec::new();
    if let Some(systems) = systems {
        let [system] = systems.as_list().unwrap_or(&[]) else { return Err("it does not name one datum system".into()) };
        let system = system.as_ref_id().and_then(|s| ex.get(s)).filter(|s| s.name() == "DATUM_SYSTEM");
        let system = system.ok_or("a datum reference that is not a datum system")?;
        let compartments = system.params().get(4).and_then(Param::as_list).filter(|c| !c.is_empty()).ok_or("a datum system with no datums")?;
        // Many tolerances can share one system, so none of them reads a list of megabytes.
        if compartments.len() > DATUM_LIMIT {
            return Err(cannot_keep(&[format!("more than {DATUM_LIMIT} datums")]));
        }
        for compartment in compartments {
            let c = compartment.as_ref_id().and_then(|c| ex.get(c)).ok_or("a missing datum compartment")?;
            let (datum, label) = c
                .params()
                .get(4)
                .and_then(Param::as_ref_id)
                .and_then(|d| Some((d, ex.get(d)?)))
                .filter(|(_, d)| d.name() == "DATUM")
                .and_then(|(id, d)| Some((id, d.params().get(4).and_then(Param::as_str)?)))
                .ok_or("a datum compartment of a common datum or no datum (one datum each is read)")?;
            if too_long(label) {
                return Err(format!("it names datum {}: {TOO_LONG}", clip(label)));
            }
            let (material, lost) = modifiers(c.params().get(5..).unwrap_or(&[]));
            if !lost.is_empty() {
                return Err(cannot_keep(&lost.iter().map(|m| format!("{m} on datum {label}")).collect::<Vec<_>>()));
            }
            datums.push(PmiDatumRef { label: label.to_owned(), material });
            datum_ids.push(datum);
        }
    }
    Ok((PmiTolerance { kind, name, value_mm, zone: zone.unwrap_or(PmiZone::Width), material, datums, items: toleranced }, datum_ids))
}

#[cfg(test)]
#[path = "pmi_tests.rs"]
mod tests;
