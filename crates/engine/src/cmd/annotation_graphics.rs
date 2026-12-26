//! `annotation.graphics.list` (RFC 0025, #36564): the annotations a STEP import only draws, as
//! lines and filled triangles, read each time from the STEP text the design keeps. Nothing is
//! saved for them. The kernel reads the records ([`solidcraft_kernel::step_read_drawings`]); this
//! says which faces of the model each one points to now.
//!
//! A drawing is a picture of a requirement: no value is read from its lines, and it never counts
//! as a tolerance or a datum.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::naming::face_names;
use solidcraft_kernel::FaceSource;

use super::CommandSpec;
use crate::schema::annotation_graphics::{Drawing, DrawingFace, DrawingRecord, DrawingsCount, Drawn, GraphicsListParams, GraphicsListResult, Plane};
use crate::schema::insert_step::PmiRead;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const LIST: &str = "annotation.graphics.list";
const CONTRACT: TypedContract<GraphicsListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(LIST, "List Drawn Annotations", crate::checked!("annotation.graphics.list", list))
    .icon("list")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<GraphicsListResult>)
    .params("feature?: an Import feature's id (default: every STEP import) → {drawings: [{feature, item: the entity number in the STEP file, name, kind: the name of its geometric set (\"flatness\", \"datum\", ...: what the file calls it, a hint), views: the saved views that show it, by name, faces: [{record: the face's entity number, body?, face?: its name in the design now, when the design has it (a part the file gives as triangles has no such faces)}], data: [{kind: datum|dimension|tolerance, record}]: the requirements it draws that the file also holds as data (empty: it is only drawn), plane?: {origin, normal, x: its reading direction} (some files draw it in front of or behind this plane), drawn?: {points: how many its lines and triangles run through (a circle has none), min, max: its box, size_mm?: [width, height] on its plane}; no `drawn`: the file gives a place for it and no drawing}], counts: {drawn, without_data, place_only}, not_read: one line for each drawing left out and each view, link or plane that cannot be followed, with why}: the annotations the STEP files of the design's imports draw as lines and triangles. Lengths in mm, in the axes of the part as its file has them (an assembly's placement of the part is not applied). A drawing is not a tolerance: no value is read from its lines, and annotation.list does not give it. Limits per file: 10,000 drawings, 1,000,000 points, 2,000,000 triangles, 32 nested sets. An import from another format keeps no STEP text, which not_read says. Read-only.")];

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: GraphicsListParams = crate::schema::read(LIST, p)?;
    let mut out = GraphicsListResult::default();
    let mut found = request.feature.is_none();
    for feature in s.doc.features.iter().filter(|f| request.feature.is_none_or(|id| id == f.id)) {
        let FeatureKind::Import { step, .. } = &feature.kind else { continue };
        found = true;
        let import = format!("import `{}`", feature.name);
        if step.is_empty() {
            out.not_read.push(format!("{import}: it was read from a format other than STEP, so there are no drawings to list"));
            continue;
        }
        let read = match solidcraft_kernel::step_read_drawings(step) {
            Ok(read) => read,
            Err(e) => {
                out.not_read.push(format!("{import}: {e}"));
                continue;
            }
        };
        out.not_read.extend(read.not_read.into_iter().map(|line| format!("{import}: {line}")));
        let wanted: HashSet<u64> = read.drawings.iter().flat_map(|d| d.faces.iter().copied()).collect();
        let faces = faces_now(s, feature.id, &wanted);
        for d in read.drawings {
            out.counts.add(d.drawn.is_some(), !d.data.is_empty());
            out.drawings.push(Drawing {
                feature: feature.id,
                item: d.item,
                name: d.name,
                kind: d.kind,
                views: d.views,
                faces: d.faces.iter().flat_map(|record| now(&faces, *record)).collect(),
                data: d.data.iter().map(|r| DrawingRecord { kind: r.kind.name().into(), record: r.item }).collect(),
                plane: d.plane.map(|f| Plane { origin: f.origin, normal: f.z, x: f.x }),
                drawn: d.drawn.map(|d| Drawn { points: d.points, min: d.min, max: d.max, size_mm: d.size }),
            });
        }
    }
    if !found {
        return Err(EngineError::BadParams { cmd: LIST.into(), msg: "`feature` must be the id of an Import feature".into() });
    }
    serde_json::to_value(out).map_err(EngineError::from)
}

/// Where each file face of `wanted` is in the design now: body and face names, by entity number.
fn faces_now(s: &Session, feature: u64, wanted: &HashSet<u64>) -> HashMap<u64, Vec<(String, String)>> {
    let mut out: HashMap<u64, Vec<(String, String)>> = HashMap::new();
    for body in &s.model.state().bodies {
        let sources = body.body.face_sources().unwrap_or(&[]);
        let here: Vec<(usize, u64)> = sources
            .iter()
            .enumerate()
            .filter_map(|(at, source)| match source {
                Some(FaceSource::Imported { face, producer: Some(producer), .. }) if *producer == feature && wanted.contains(face) => {
                    Some((at, *face))
                }
                _ => None,
            })
            .collect();
        if here.is_empty() {
            continue;
        }
        let names = face_names(body);
        for (at, record) in here {
            if let Some(name) = names.get(at) {
                out.entry(record).or_default().push((body.name.clone(), name.clone()));
            }
        }
    }
    out
}

/// File face `record` as the reply gives it: once for each face of the design that came from it.
fn now(faces: &HashMap<u64, Vec<(String, String)>>, record: u64) -> Vec<DrawingFace> {
    match faces.get(&record) {
        None => vec![DrawingFace { record, body: None, face: None }],
        Some(here) => here.iter().map(|(body, face)| DrawingFace { record, body: Some(body.clone()), face: Some(face.clone()) }).collect(),
    }
}

/// Add to `pmi`, the reply of an import with `pmi: true`, how many annotations its STEP `text`
/// draws, and which of them cannot be read.
pub(in crate::cmd) fn count_drawings(pmi: &mut PmiRead, text: &str) {
    // A text that does not parse is in `not_read` already.
    let Ok(read) = solidcraft_kernel::step_read_drawings(text) else { return };
    let mut counts = DrawingsCount::default();
    for d in &read.drawings {
        counts.add(d.drawn.is_some(), !d.data.is_empty());
    }
    pmi.drawings = (counts != DrawingsCount::default()).then_some(counts);
    pmi.not_read.extend(read.not_read);
}
