//! What belongs together on the model (#44980): the faces, edges and datums an annotation points at,
//! and the annotations of a face or an edge. The view and the Browser light by these; `annotation.query`
//! asks the same question of a face ([`Asked::finder`]), so the two never answer differently.
//!
//! References are found by name on the exact model, never by nearness: one that is lost has no parts here,
//! and says why.

use solidcraft_doc::annotations::{AnnotationId, ModelFrame};
use solidcraft_doc::drawing::dimension::{Reference, ReferencePart, Status};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};

use super::annotation::{plane_now, reference_status};
use super::annotation_check::kind_of;
use super::annotation_query::{Asked, Host, Record, Row, parts, saved_maker};
use super::annotation_rules::faces_between;
use crate::Session;

/// A face or an edge of a body as the view has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinkedPart {
    /// The body's name in the view: a placed part's own name there.
    pub body: String,
    /// It is an edge, not a face.
    pub edge: bool,
    pub index: usize,
}

/// What one annotation points at.
#[derive(Clone, Debug)]
pub struct AnnotationLink {
    pub id: AnnotationId,
    /// Its annotation plane, and that plane's component.
    pub plane: u64,
    pub component: u64,
    /// The faces and edges it is on, in the placement its leader points at. Empty when it is lost.
    pub parts: Vec<LinkedPart>,
    /// Why it isn't found on the model, when it isn't.
    pub lost: Option<String>,
    /// The dimension a frame or datum is on.
    pub dimension: Option<AnnotationId>,
    /// A frame's datum features in the frame's order: the ids at each place, two at a common datum's
    /// (A-B), none where no datum has the letter.
    pub datums: Vec<Vec<u64>>,
}

/// An annotation of a face or an edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotationOn {
    pub id: AnnotationId,
    /// It is only related to what was asked about through a datum, the one at this place of its frame
    /// (0 is the first). None: it is on it.
    pub datum: Option<usize>,
}

/// The letters a datum reference names: one datum's, or each of a common datum's (A-B).
fn letters(identifier: &str) -> impl Iterator<Item = &str> {
    identifier.split('-').map(str::trim).filter(|letters| !letters.is_empty())
}

/// The datum features `frame` of component `component` names, place by place.
fn named_datums(s: &Session, component: u64, frame: &ModelFrame) -> Vec<Vec<u64>> {
    let at = |identifier: &str| letters(identifier).filter_map(|l| s.doc.annotations.datum_lettered(component, l)).map(|d| d.id).collect();
    frame.datums.iter().map(|d| at(&d.identifier)).collect()
}

/// The place in its frame where a frame of component `component` first names one of `datums`.
fn place_of(s: &Session, component: u64, frame: &ModelFrame, datums: &[u64]) -> Option<usize> {
    named_datums(s, component, frame).iter().position(|at| at.iter().any(|id| datums.contains(id)))
}

fn id_of(host: &Host<'_>, record: Record<'_>) -> AnnotationId {
    match record {
        Record::Dimension(c) => AnnotationId::Dimension { plane: host.plane.id, constraint: c.id.clone() },
        Record::Datum(d) => AnnotationId::Datum(d.id),
        Record::Frame(f) => AnnotationId::Frame(f.id),
    }
}

fn hosts(s: &Session) -> Vec<Host<'_>> {
    s.doc.annotations.planes.iter().map(|plane| Host { plane, now: plane_now(s, plane) }).collect()
}

/// Every annotation of the design with what it points at, plane by plane. Reading a plane finds its
/// projections again: keep the answer while the design and the model stay the same.
pub fn annotation_links(s: &Session) -> Vec<AnnotationLink> {
    let hosts = hosts(s);
    let link = |host: &Host<'_>, record: Record<'_>| {
        let (found, lost) = found(s, host, record);
        let component = host.plane.component;
        AnnotationLink {
            id: id_of(host, record),
            plane: host.plane.id,
            component,
            parts: found.iter().filter_map(|part| shown(s, part)).collect(),
            lost,
            dimension: record
                .controls()
                .and(record.constraint())
                .map(|constraint| AnnotationId::Dimension { plane: host.plane.id, constraint: constraint.to_owned() }),
            datums: if let Record::Frame(frame) = record { named_datums(s, component, frame) } else { Vec::new() },
        }
    };
    hosts.iter().flat_map(|host| host.records().map(move |record| link(host, record)).collect::<Vec<_>>()).collect()
}

/// The faces and edges `record` is on, or why they aren't found.
fn found(s: &Session, host: &Host<'_>, record: Record<'_>) -> (Vec<ReferencePart>, Option<String>) {
    let status = match (record.controls(), record.constraint()) {
        (Some(controls), _) => reference_status(s, host.plane, || &host.now, controls),
        (None, Some(constraint)) => host.now.status(constraint),
        (None, None) => Status::Ok,
    };
    if let Some((_, why)) = kind_of(status, "what it is on") {
        return (Vec::new(), Some(why));
    }
    let mut found: Vec<ReferencePart> = match (record.constraint(), record.controls()) {
        (Some(constraint), _) => sized(s, host, constraint),
        (None, Some(controls)) => super::annotation::references(controls).iter().flat_map(|r| parts(s, r, saved_maker(controls))).collect(),
        (None, None) => Vec::new(),
    };
    found.sort();
    found.dedup();
    (found, None)
}

/// What a dimension sizes: the flat faces it runs between, or the walls of the round holes and bosses
/// whose edges it is taken from, or those edges themselves.
fn sized(s: &Session, host: &Host<'_>, constraint: &str) -> Vec<ReferencePart> {
    if let Some(ends) = faces_between(s, host.plane, &host.now, constraint) {
        return ends.iter().flatten().flat_map(|face| s.doc.reference_parts(&s.model, Reference::Face(face))).collect();
    }
    let state = s.model.state();
    let mut out = Vec::new();
    for (reference, _) in host.now.measured(constraint) {
        let Some(origin_feature) = state.body(&reference.body).map(|b| b.feature) else { continue };
        let (body, name, path) = (reference.body.clone(), reference.name.clone(), reference.path.clone());
        let whole = match reference.kind.as_str() {
            "face" => s.doc.feature_parts(&s.model, Reference::Face(&ModelFace { body, origin_feature, name, path })),
            "edge" => s.doc.feature_parts(&s.model, Reference::Edge(&ModelEdge { body, origin_feature, name, path })),
            _ => continue,
        };
        let walls: Vec<ReferencePart> = whole.iter().filter(|part| !part.is_edge()).cloned().collect();
        out.extend(if walls.is_empty() { whole } else { walls });
    }
    out
}

/// `part` as the view has it: at the placement it was saved on, else at its part's first one, which is
/// where a leader points.
fn shown(s: &Session, part: &ReferencePart) -> Option<LinkedPart> {
    let state = s.model.state();
    let body = state.bodies.get(part.body())?;
    let component = s.doc.model_body_component(body);
    let path = if part.path().is_empty() { s.doc.first_path(component) } else { part.path().to_vec() };
    let name = if path.is_empty() { body.name.clone() } else { s.doc.world_body_name(&state, &body.name, component, &path) };
    Some(LinkedPart { body: name, edge: part.is_edge(), index: part.index() })
}

/// The annotations of `picked`, faces and edges in the view, each once and in the design's order: those on
/// one of them, and the frames that only name one of them as a datum. A wall or a rim of a hole stands for
/// the whole hole, and a part's annotations are those of each of its placements.
pub fn annotations_on(s: &Session, picked: &[LinkedPart]) -> Vec<AnnotationOn> {
    if picked.is_empty() || s.doc.annotations.planes.is_empty() {
        return Vec::new();
    }
    let asked: Vec<Asked> = picked.iter().filter_map(|part| asked(s, part)).collect();
    if asked.is_empty() {
        return Vec::new();
    }
    let hosts = hosts(s);
    let rows: Vec<Row<'_>> = hosts.iter().flat_map(|host| host.records().map(move |record| Row { host, record, through: Vec::new() })).collect();
    let finders: Vec<_> = asked.iter().map(|asked| asked.finder(s, &hosts)).collect();
    let on: Vec<bool> = rows.iter().map(|row| finders.iter().any(|on| on(row))).collect();
    let datums: Vec<u64> = rows
        .iter()
        .zip(&on)
        .filter(|(_, on)| **on)
        .filter_map(|(row, _)| if let Record::Datum(d) = row.record { Some(d.id) } else { None })
        .collect();
    rows.iter()
        .zip(on)
        .filter_map(|(row, on)| {
            let datum = match row.record {
                _ if on => None,
                Record::Frame(frame) => Some(place_of(s, row.host.plane.component, frame, &datums)?),
                _ => return None,
            };
            Some(AnnotationOn { id: id_of(row.host, row.record), datum })
        })
        .collect()
}

/// What `part` of the view asks about: the face or edge of the design's own body, at its placement.
fn asked(s: &Session, part: &LinkedPart) -> Option<Asked> {
    let state = s.model.state();
    if let Some(body) = state.body(&part.body).filter(|b| s.doc.model_body_component(b) == 0) {
        return Asked::picked(s, body, part.edge, part.index, Vec::new());
    }
    let (_, source, _, path, _) = s.doc.body_frames_with_source(&state).into_iter().find(|(world, ..)| *world == part.body)?;
    Asked::picked(s, state.body(&source)?, part.edge, part.index, path)
}
