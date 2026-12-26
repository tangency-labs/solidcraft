//! `annotation.graphics.*` (RFC 0025, #36564): the annotations a STEP import only draws, as
//! lines and filled triangles, read from the STEP text the design keeps
//! ([`crate::drawn_annotations`]). Nothing is saved for them, not even which are shown.
//!
//! A drawing is a picture of a requirement: no value is read from its lines, and it never counts
//! as a tolerance or a datum.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::naming::face_names;
use solidcraft_kernel::FaceSource;

use super::CommandSpec;
use crate::drawn_annotations::{self, DrawnList, NotShown};
use crate::schema::annotation_graphics::{
    Drawing, DrawingFace, DrawingRecord, DrawingsCount, Drawn, GraphicsListParams, GraphicsListResult, GraphicsVisibilityParams,
    GraphicsVisibilityResult, ImportDrawings, Plane,
};
use crate::schema::insert_step::PmiRead;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const LIST: &str = "annotation.graphics.list";
const CONTRACT: TypedContract<GraphicsListParams> = TypedContract::new();
const VISIBILITY: &str = "annotation.graphics.visibility";
const VISIBILITY_CONTRACT: TypedContract<GraphicsVisibilityParams> = TypedContract::new();
/// Most drawings one call names.
const MAX_ITEMS: usize = 10_000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(LIST, "List Drawn Annotations", crate::checked!("annotation.graphics.list", list))
    .icon("list")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<GraphicsListResult>)
    .params("feature?: an Import feature's id (default: every STEP import) → {drawings: [{feature, item: the entity number in the STEP file, name, kind: the name of its geometric set (\"flatness\", \"datum\", ...: what the file calls it, a hint), views: the saved views that show it, by name, faces: [{record: the face's entity number, body?, face?: its name in the design now, when the design has it (a part the file gives as triangles has no such faces)}], data: [{kind: datum|dimension|tolerance, record}]: the requirements it draws that the file also holds as data (empty: it is only drawn), plane?: {origin, normal, x: its reading direction} (some files draw it in front of or behind this plane), drawn?: {points: how many its lines and triangles run through (a circle has none), min, max: its box, size_mm?: [width, height] on its plane}; no `drawn`: the file gives a place for it and no drawing, shown: whether the view shows it (annotation.graphics.visibility)}], counts: {drawn, without_data, place_only}, not_read: one line for each drawing left out and each view, link or plane that cannot be followed, with why}: the annotations the STEP files of the design's imports draw as lines and triangles. Lengths in mm, in the axes of the part as its file has them (an assembly's placement of the part is not applied). A drawing is not a tolerance: no value is read from its lines, and annotation.list does not give it. Limits per file: 10,000 drawings, 1,000,000 points, 2,000,000 pieces of line, 2,000,000 triangles, 32 nested sets. An import from another format keeps no STEP text, which not_read says. Read-only."),
    CommandSpec::new(VISIBILITY, "Show or Hide Drawn Annotations", crate::checked!("annotation.graphics.visibility", visibility))
        .icon("eye")
        .noundo()
        .contract(&VISIBILITY_CONTRACT)
        .output(output_schema_for::<GraphicsVisibilityResult>)
        .params("visible: bool; feature?: an Import feature's id (default: every STEP import); view?: only the drawings one saved view of the file shows, by its name; items?: [entity numbers], 1..10000, only these drawings (`view` and `items` need `feature`, and only one of them can be given) → visible, imports: [{feature, shown: how many of its drawings are shown now, of: how many the view can show, no_part?: how many it cannot, because the file has several parts they could be on and does not say which}], not_read: one line for each import whose drawings cannot be read, with why: shows or hides the annotations that STEP files draw, in the view and in pictures. Each one stands where its file puts it on its part, in the file's size, and moves with that part: every placement of the part that is shown has it, one whose part is hidden is not drawn. One of the assembly itself stands once, where the file has it. They start hidden. Which are shown is kept while the design is open; it is not saved and not an undo step. A drawing is a picture from the file: it is not checked, counts as no tolerance, and is not exported. At most 2,000,000 pieces of line and triangles are shown at once, over all placements."),
];

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: GraphicsListParams = crate::schema::read(LIST, p)?;
    let mut out = GraphicsListResult::default();
    let (mut found, mut unread) = (request.feature.is_none(), false);
    for feature in s.doc.features.iter().filter(|f| request.feature.is_none_or(|id| id == f.id)) {
        let FeatureKind::Import { step, .. } = &feature.kind else { continue };
        found = true;
        let import = format!("import `{}`", feature.name);
        if step.is_empty() {
            out.not_read.push(format!("{import}: it was read from a format other than STEP, so there are no drawings to list"));
            continue;
        }
        let read = match s.drawn_list(feature.id) {
            DrawnList::Read(read) => read,
            DrawnList::Unread => {
                s.ask_for_drawn_list(feature.id);
                unread = true;
                continue;
            }
            DrawnList::Failed(why) => {
                out.not_read.push(format!("{import}: {why}"));
                continue;
            }
        };
        out.not_read.extend(read.not_read.iter().map(|line| format!("{import}: {line}")));
        let wanted: HashSet<u64> = read.drawings.iter().flat_map(|d| d.faces.iter().copied()).collect();
        let faces = faces_now(s, feature.id, &wanted);
        for d in &read.drawings {
            out.counts.add(d.drawn.is_some(), !d.data.is_empty());
            out.drawings.push(Drawing {
                feature: feature.id,
                item: d.item,
                name: d.name.clone(),
                kind: d.kind.clone(),
                views: d.views.clone(),
                faces: d.faces.iter().flat_map(|record| now(&faces, *record)).collect(),
                data: d.data.iter().map(|r| DrawingRecord { kind: r.kind.name().into(), record: r.item }).collect(),
                plane: d.plane.as_ref().map(|f| Plane { origin: f.origin, normal: f.z, x: f.x }),
                drawn: d.drawn.as_ref().map(|d| Drawn { points: d.points, min: d.min, max: d.max, size_mm: d.size }),
                shown: s.drawn_shown(feature.id, d.item) && drawn_annotations::not_shown(&read, d).is_none(),
            });
        }
    }
    if !found {
        return Err(no_import(LIST));
    }
    if unread {
        return Err(still_reading(LIST));
    }
    serde_json::to_value(out).map_err(EngineError::from)
}

fn no_import(cmd: &str) -> EngineError {
    super::super::params::bad(cmd, "`feature` must be the id of an Import feature")
}

/// The window leaves the reading to a worker, and asks here only what is read.
fn still_reading(cmd: &str) -> EngineError {
    super::super::params::bad(cmd, "the drawings of this file are still being read; try again in a moment")
}

fn visibility(s: &mut Session, p: &Value) -> Result<Value> {
    let request: GraphicsVisibilityParams = crate::schema::read(VISIBILITY, p)?;
    let bad = |msg: String| Err(super::super::params::bad(VISIBILITY, msg));
    if request.view.is_some() && request.items.is_some() {
        return bad("give `view` or `items`, not both".into());
    }
    let some = request.view.is_some() || request.items.is_some();
    if some && request.feature.is_none() {
        return bad("`view` and `items` need `feature`, the import whose file has them".into());
    }
    if request.items.as_ref().is_some_and(|items| items.is_empty() || items.len() > MAX_ITEMS) {
        return bad(format!("`items` must list 1..{MAX_ITEMS} drawings"));
    }
    let step = |f: &solidcraft_doc::Feature| drawn_annotations::step_text(f).is_some();
    let imports: Vec<(u64, String)> = match request.feature {
        None => s.doc.features.iter().filter(|f| step(f)).map(|f| (f.id, f.name.clone())).collect(),
        Some(id) => match s.doc.feature(id) {
            Some(f) if step(f) => vec![(id, f.name.clone())],
            Some(f) if matches!(f.kind, FeatureKind::Import { .. }) => {
                return bad(format!("import `{}` was read from a format other than STEP, so it has no drawings", f.name));
            }
            _ => return Err(no_import(VISIBILITY)),
        },
    };
    let mut out = GraphicsVisibilityResult { visible: request.visible, imports: Vec::new(), not_read: Vec::new() };
    for (feature, name) in imports {
        let list = match s.drawn_list(feature) {
            DrawnList::Read(list) => Some(list),
            DrawnList::Unread if some => {
                s.ask_for_drawn_list(feature);
                return Err(still_reading(VISIBILITY));
            }
            DrawnList::Unread => None,
            DrawnList::Failed(why) if some => return bad(format!("import `{name}`: {why}")),
            DrawnList::Failed(why) => {
                out.not_read.push(format!("import `{name}`: {why}"));
                continue;
            }
        };
        let items: Option<Vec<u64>> = match (&request.view, &request.items, &list) {
            (Some(view), _, Some(list)) => {
                let items: Vec<u64> = list.drawings.iter().filter(|d| d.views.contains(view)).map(|d| d.item).collect();
                if items.is_empty() {
                    return bad(format!("import `{name}` has no drawings in a saved view named `{view}`"));
                }
                Some(items)
            }
            (_, Some(items), Some(list)) => {
                let known: HashSet<u64> = list.drawings.iter().map(|d| d.item).collect();
                if let Some(item) = items.iter().find(|item| !known.contains(item)) {
                    return bad(format!("import `{name}` has no drawing #{item}"));
                }
                Some(items.clone())
            }
            _ => None,
        };
        s.show_drawn(feature, items.as_deref(), request.visible);
        let count = |why: Option<NotShown>, shown: bool| {
            let of = |list: &std::sync::Arc<drawn_annotations::Drawings>| {
                let these = list.drawings.iter().filter(|d| drawn_annotations::not_shown(list, d) == why);
                these.filter(|d| !shown || s.drawn_shown(feature, d.item)).count()
            };
            list.as_ref().map(of)
        };
        let no_part = count(Some(NotShown::NoPart), false).filter(|n| *n > 0);
        out.imports.push(ImportDrawings { feature, shown: count(None, true), of: count(None, false), no_part });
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
