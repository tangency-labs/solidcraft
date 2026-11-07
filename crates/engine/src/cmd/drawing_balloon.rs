//! `drawing.balloon.add`, `.edit`, `.delete`, `.repair` and `.inspect` (W26, #3874; B5, #4892): a balloon on a
//! saved view of the open drawing, pointing at a placed part by an edge of it, a new name for the
//! edge when it is lost, and where it stands with the model now. The edge is picked as a
//! dimension's is and saved by name ([`solidcraft_doc::Document::edge_reference`]); its path is the
//! part the balloon numbers, and a repair keeps it. Adding, editing and repairing are one undo step
//! of the drawing each, and none of the commands evaluates the model.
//!
//! The number it shows is its row's item in the parts list it reads
//! ([`solidcraft_doc::drawing::Drawing::parts_list_for`]), worked out on each read and never saved,
//! by the one rule the sheet draws it with ([`balloon_rows`]).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::bom::Unlisted;
use solidcraft_doc::drawing::OnSheet;
use solidcraft_doc::drawing::balloon::{Balloon, MAX_BALLOONS, RowRead, balloon_rows};
use solidcraft_doc::drawing::dimension::{EdgePick, ModelEdge, Reference};
use solidcraft_doc::drawing::table::Kind;
use solidcraft_doc::ids;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec2;
use solidcraft_sketch::PaperFonts;

use super::CommandSpec;
use super::drawing_dimension::{Slot, repair_reference, status_words};
use super::drawing_view::{check_drawn, drawn_warning};
use crate::drawing_balloon_paper::{MAX_FRAMED, frame, one_size};
use crate::drawing_scene::{ViewEdge, ViewEdges, row_why, view_edges};
use crate::drawing_view::{CHORD_MM, ViewSessions};
use crate::params::bad;
use crate::schema::drawing_balloon::{
    AddParams, AtEdge, AutoAdded, AutoParams, AutoResult, AutoSkipped, BalloonResult, DeleteParams, DeleteResult, EditParams, EditResult,
    InspectParams, RepairParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.balloon.add";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const AUTO: &str = "drawing.balloon.auto";
const AUTO_CONTRACT: TypedContract<AutoParams> = TypedContract::new();
const DELETE: &str = "drawing.balloon.delete";
const DELETE_CONTRACT: TypedContract<DeleteParams> = TypedContract::new();
const EDIT: &str = "drawing.balloon.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const INSPECT: &str = "drawing.balloon.inspect";
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const REPAIR: &str = "drawing.balloon.repair";
const REPAIR_CONTRACT: TypedContract<RepairParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Balloon", crate::checked!("drawing.balloon.add", add)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<BalloonResult>)
        .params(
            "view: a saved view's id; edge: the edge its arrow points at, a point on it [x, y, z] in the design's frame, {point} or \
             {body, index}, and `path` INSIDE it (not a top-level field), the occurrences its body is placed through, from the top (the part the \
             balloon numbers; at least one; a design of one part has none, so place it as a component first), e.g. \
             edge: {point: [40, 0, 0], path: [3]}; at: [x, y], the balloon's centre on paper in mm from the view's centre; parts_list?: the table it reads \
             (default its sheet's only parts list, else the drawing's); at_edge?: middle (default: the arrow ends on the edge's middle) or \
             picked (it ends at the edge's `point`, kept as a part of the edge's length) → what drawing.balloon.inspect \
             answers for it. Saved by the edge's name, never the point picked; one on a part its view doesn't draw (its hide or source leaves it out) is refused. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(AUTO, "Balloon Each Part", crate::checked!("drawing.balloon.auto", auto)).begins_edit()
        .at("DRAWING PARTS", "ASSEMBLY")
        .icon("drawing_auto_balloon")
        .in_drawing()
        .doc_only()
        .contract(&AUTO_CONTRACT)
        .output(output_schema_for::<AutoResult>)
        .params(
            "view: a saved view's id; parts_list?: the table its balloons read (default the one a balloon on the view reads: its sheet's \
             only parts list, else the drawing's) → {parts_list, added: [{balloon, item}], skipped?: [{occurrence, item?, why}], \
             warnings?: [text]}. One \
             balloon for each row of the list that the view shows a part of and no balloon numbers yet, pointing at an edge of the part \
             whose middle the view draws visible. The balloons go in a row above the view, a row below it and a column on each side, \
             each to the side its arrow's end is nearest, pushed apart until they don't touch; a column too full passes its outer ones \
             to the next row, and two leaders that cross swap balloons, at most 64 passes of swaps; if leaders still cross then, the \
             balloons are added and warnings says how many to move by hand. Running it again adds none. Refused for a view \
             that isn't drawn or that a deferred drawing holds out of date. One undo step, none when it adds nothing; a view of another \
             configuration evaluates a copy of the design; the design is unchanged.",
        ),
    CommandSpec::new(DELETE, "Delete Balloon", crate::checked!("drawing.balloon.delete", delete)).begins_edit()
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params("balloon: its id → {balloon}. The part it numbered keeps its row in the parts list. One undo step; no model is evaluated."),
    CommandSpec::new(EDIT, "Edit Balloon", crate::checked!("drawing.balloon.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(
            "balloon: its id; set: {at?: [x, y], tip?: [x, y] or null (manual arrow tip on paper in mm from the view's centre, or null to return it to its edge), along?: 0..1 or null, parts_list?: a table's id, or null to read the only list} → {balloon, changed: [fields]}. The part it numbers stays: to number another part, add \
             a new one. One undo step, none when nothing changes; no model is evaluated.",
        ),
    CommandSpec::new(REPAIR, "Repair Balloon", crate::checked!("drawing.balloon.repair", repair)).begins_edit()
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&REPAIR_CONTRACT)
        .output(output_schema_for::<BalloonResult>)
        .params(
            "balloon: its id, one that reads lost or ambiguous; pick: {edge}, the edge it points at now, as add takes it but without \
             path (it keeps its own, the part it numbers); an edge candidate inspect lists passes back as it stands → what \
             drawing.balloon.inspect answers for it. Saved by the edge's name; its id, place and parts list stay. One undo step; no \
             model is evaluated.",
        ),
    CommandSpec::new(INSPECT, "Inspect Balloon", crate::checked!("drawing.balloon.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<BalloonResult>)
        .params(
            "balloon: its id → {balloon, view, record: as saved, occurrence: the part it numbers, status: ok, ambiguous, suppressed, \
             failed or lost, why?, point?: where its arrow ends (its edge's middle, or where `at_edge: picked` picked it, in the design's frame), exact, candidates?: [{edge: \
             {body, index}}] what an ambiguous edge's name finds, or a lost one's leads ({face: {body, index}} too), parts_list?: the \
             list it reads, choices?: with none to go by, those it could name, item?: its row's item (\"1.2\"), \
             row_status: ok, no_list, reference, no_row, not_found or unread (its list's design can't be read), warnings?: such as its view edited since to leave its part out}. A lost row never removes it. Read-only; no model is \
             evaluated.",
        ),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    let record = s.drawing(ADD)?.clone();
    let view = request.view.0;
    record.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let edge = s.doc.edge_reference(&s.model, &request.edge.pick, &request.edge.path).map_err(|why| bad(ADD, why.to_string()))?;
    check_drawn(s, &record, view, [Reference::Edge(&edge)], ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let along = leader_along(s, &edge, &request.edge.pick, request.at_edge, ADD)?;
    let balloon = Balloon { id, view, edge, at: request.at, parts_list: request.parts_list.map(|list| list.0), along, tip: None };
    s.edit_drawing(ADD, |d| {
        d.balloons.add([Arc::new(balloon)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

/// Where on `edge` a leader picked by `pick` ends, as `at_edge` asks (#22195): none for its middle,
/// else how far along the edge the picked point is.
pub(crate) fn leader_along(s: &Session, edge: &ModelEdge, pick: &EdgePick, at_edge: AtEdge, cmd: &str) -> Result<Option<f64>> {
    match (at_edge, pick) {
        (AtEdge::Middle, _) => Ok(None),
        (AtEdge::Picked, EdgePick::Point(at)) => s
            .doc
            .along_edge(&s.model, edge, *at)
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`at_edge: picked` finds no one place on edge `{}` to end at", edge.name))),
        (AtEdge::Picked, EdgePick::Index { .. }) => Err(bad(cmd, "`at_edge: picked` ends where the edge's `point` is: pick the edge by a point")),
    }
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DeleteParams = crate::schema::read(DELETE, p)?;
    let id = request.balloon.0;
    s.edit_drawing(DELETE, |d| {
        d.balloons.by_id(id).ok_or_else(|| bad(DELETE, format!("the drawing has no balloon {}", ids::encode(id))))?;
        d.remove_objects(&OnSheet { balloons: vec![id], ..Default::default() });
        Ok(())
    })?;
    serde_json::to_value(DeleteResult { balloon: ids::encode(id) }).map_err(|e| EngineError::Other(e.to_string()))
}

/// The most edges of one part tried, longest first, for one whose middle its view draws visible.
const TRIES: usize = 3;
/// How far a balloon's tip may be from a visible stroke of its edge and be on it, on paper: a few of
/// the chords a view's lines are sampled at.
const ON_STROKE_MM: f64 = 5.0 * CHORD_MM;
/// The space between two automatic balloons, and between them and their view's boundary, on paper.
const GAP_MM: f64 = 2.0;

/// An edge of a part that an automatic balloon may point at: where its arrow would end on paper, and
/// how long the edge shows.
struct Candidate {
    path: Vec<u64>,
    edge: ModelEdge,
    tip: Vec2,
    shows_mm: f64,
}

fn auto(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AutoParams = crate::schema::read(AUTO, p)?;
    let view = request.view.0;
    let record = s.drawing(AUTO)?.clone();
    record.view(view).ok_or_else(|| bad(AUTO, format!("the drawing has no view {}", ids::encode(view))))?;
    let named = request.parts_list.map(|list| list.0);
    if let Some(id) = named.filter(|id| !record.tables.by_id(*id).is_some_and(|t| matches!(t.kind, Kind::PartsList(_)))) {
        return Err(bad(AUTO, format!("table {} isn't one of the drawing's parts lists", ids::encode(id))));
    }
    let (list, _) = record.parts_list_on(view, named).map_err(|choices| match choices.as_slice() {
        [] => bad(AUTO, "the drawing has no parts list to number its balloons by"),
        _ => bad(AUTO, format!("name the parts list to number by: {}", choices.iter().map(|id| ids::encode(*id)).collect::<Vec<_>>().join(", "))),
    })?;
    let shown = view_edges(s, view, AUTO)?;
    // Its edges are found where it drew them: on a posed or exploded view, its own copy of the design.
    let (candidates, mut skipped) = {
        let mut sessions = ViewSessions::new(s);
        let from = sessions.of(&shown.view).map_err(|why| bad(AUTO, format!("view {} isn't drawn: {why}", ids::encode(view))))?;
        candidates(from, &shown)
    };
    // One read of the list's rows: the balloons that already read it, then each candidate's.
    let reading = record.balloons_by_list().remove(&list).unwrap_or_default();
    let probes: Vec<Balloon> =
        candidates.iter().map(|c| Balloon { id: 0, view, edge: c.edge.clone(), at: [0.0, 0.0], parts_list: Some(list), along: None, tip: None }).collect();
    let all: Vec<&Balloon> = reading.iter().copied().chain(&probes).collect();
    let mut rows = balloon_rows(&record, &all, |source| s.source_design(&record, source));
    let theirs: Vec<RowRead> = rows.drain(..reading.len().min(rows.len())).collect();
    let numbered: HashSet<&str> = theirs.iter().filter_map(RowRead::item).collect();
    // For each row, the part whose edge shows longest; on a tie, the first of the view's parts.
    let mut chosen: BTreeMap<&str, usize> = BTreeMap::new();
    for (at, (c, row)) in candidates.iter().zip(&rows).enumerate() {
        let occurrence = c.path.clone();
        match row.item() {
            Some(item) if numbered.contains(item) => {
                skipped.push(AutoSkipped { occurrence, item: Some(item.into()), why: "it has a balloon".into() })
            }
            Some(item) => {
                let longer = |kept: &usize| candidates.get(*kept).is_none_or(|k| c.shows_mm > k.shows_mm);
                if chosen.get(item).is_none_or(longer) {
                    chosen.insert(item, at);
                }
            }
            None => skipped.push(AutoSkipped { occurrence, item: None, why: row_why(row).unwrap_or_default() }),
        }
    }
    let mut picked: Vec<(usize, String)> = chosen.into_iter().map(|(item, at)| (at, item.to_string())).collect();
    picked.sort_unstable();
    if picked.is_empty() {
        return reply(list, Vec::new(), skipped, Vec::new());
    }
    if picked.len() > MAX_FRAMED || record.balloons.len().saturating_add(picked.len()) > MAX_BALLOONS {
        return Err(bad(AUTO, format!("one call adds at most {MAX_FRAMED} balloons, and a drawing has at most {MAX_BALLOONS}")));
    }
    let chosen: Vec<&Candidate> = picked.iter().filter_map(|(at, _)| candidates.get(*at)).collect();
    let tips: Vec<Vec2> = chosen.iter().map(|c| c.tip).collect();
    // Every place has room for the list's one size once these join it: the sheet draws them all at it.
    let lettering = PaperFonts::new(&record.font, &record.language, true);
    let widest = one_size(numbered.iter().copied().chain(picked.iter().map(|(_, item)| item.as_str())), &lettering);
    let framed = frame(&tips, shown.boundary, widest, GAP_MM).map_err(|why| bad(AUTO, why))?;
    let warnings: Vec<String> = framed.warning().into_iter().collect();
    check_drawn(s, &record, view, chosen.iter().map(|c| Reference::Edge(&c.edge)), AUTO)?;
    let mut balloons = Vec::with_capacity(chosen.len());
    let mut added = Vec::with_capacity(chosen.len());
    for ((c, (_, item)), place) in chosen.iter().zip(picked).zip(framed.places) {
        let id = record.allocate_id(&mut s.ids).map_err(|e| bad(AUTO, e.to_string()))?;
        balloons.push(Arc::new(Balloon { id, view, edge: c.edge.clone(), at: [place.x, place.y], parts_list: named, along: None, tip: None }));
        added.push(AutoAdded { balloon: ids::encode(id), item });
    }
    s.edit_drawing(AUTO, |d| {
        d.balloons.add(balloons);
        Ok(())
    })?;
    reply(list, added, skipped, warnings)
}

/// For each part `shown` draws, in the view's order of parts, the first of its [`TRIES`] longest
/// edges whose middle lies on a visible stroke of it; and the parts with none. `from` is the session
/// the view drew its lines from ([`ViewEdges::view`]).
fn candidates(from: &Session, shown: &ViewEdges) -> (Vec<Candidate>, Vec<AutoSkipped>) {
    let length = |e: &ViewEdge| e.visible.iter().flatten().map(|seg| seg.length()).sum::<f64>();
    let mut by_part: BTreeMap<usize, Vec<(&ViewEdge, f64)>> = BTreeMap::new();
    for e in &shown.edges {
        by_part.entry(e.body.index).or_default().push((e, length(e)));
    }
    for edges in by_part.values_mut() {
        edges.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    let on_stroke = |e: &ViewEdge, tip: Vec2| e.visible.iter().flatten().any(|seg| seg.point_at(seg.closest_param(tip)).dist(tip) <= ON_STROKE_MM);
    let mut found: BTreeMap<usize, Candidate> = BTreeMap::new();
    // Every part's next edge at once, so one lookup finds the middles of a round: only the parts
    // whose edge missed try their next one.
    for round in 0..TRIES {
        let asked: Vec<(usize, &ViewEdge, f64, ModelEdge)> = by_part
            .iter()
            .filter(|(part, _)| !found.contains_key(*part))
            .filter_map(|(part, edges)| {
                let (e, shows_mm) = edges.get(round)?;
                let pick = EdgePick::Index { body: e.body.body.clone(), index: e.edge };
                Some((*part, *e, *shows_mm, from.doc.edge_reference(&from.model, &pick, &e.body.path).ok()?))
            })
            .collect();
        if asked.is_empty() {
            continue;
        }
        let tips = from.doc.balloon_tips(&from.model, &asked.iter().map(|(.., edge)| (edge, None)).collect::<Vec<_>>());
        for ((part, e, shows_mm, edge), tip) in asked.into_iter().zip(tips) {
            let Some(tip) = tip.point.map(|p| shown.frame.to_paper(p)) else { continue };
            if on_stroke(e, tip) {
                found.insert(part, Candidate { path: e.body.path.clone(), edge, tip, shows_mm });
            }
        }
    }
    let skipped = by_part
        .iter()
        .filter(|(part, _)| !found.contains_key(*part))
        .filter_map(|(_, edges)| edges.first())
        .map(|(e, _)| AutoSkipped { occurrence: e.body.path.clone(), item: None, why: "no edge of it shows its middle".into() })
        .collect();
    (found.into_values().collect(), skipped)
}

/// `drawing.balloon.auto`'s answer.
fn reply(list: u64, added: Vec<AutoAdded>, mut skipped: Vec<AutoSkipped>, warnings: Vec<String>) -> Result<Value> {
    skipped.truncate(MAX_BALLOONS);
    let reply = AutoResult { parts_list: ids::encode(list), added, skipped, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.balloon.0;
    let changed = s.edit_drawing(EDIT, |d| {
        let at = d.balloons.index_of(id).ok_or_else(|| bad(EDIT, format!("the drawing has no balloon {}", ids::encode(id))))?;
        let Some(balloon) = d.balloons.get_mut(at).map(Arc::make_mut) else { return Ok(Vec::new()) };
        let mut changed = Vec::new();
        if let Some(place) = request.set.at.filter(|place| *place != balloon.at) {
            balloon.at = place;
            changed.push("at".to_string());
        }
        if let Some(list) = request.set.parts_list.map(|list| list.map(|id| id.0)).filter(|list| *list != balloon.parts_list) {
            balloon.parts_list = list;
            changed.push("parts_list".to_string());
        }
        if let Some(along) = request.set.along.filter(|along| *along != balloon.along) {
            balloon.along = along;
            changed.push("along".to_string());
        }
        if let Some(tip) = request.set.tip.filter(|tip| *tip != balloon.tip) {
            balloon.tip = tip;
            changed.push("tip".to_string());
        }
        Ok(changed)
    })?;
    let reply = EditResult { balloon: ids::encode(id), changed, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn repair(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RepairParams = crate::schema::read(REPAIR, p)?;
    let id = request.balloon.0;
    let unknown = || bad(REPAIR, format!("the drawing has no balloon {}", ids::encode(id)));
    let d = s.drawing(REPAIR)?;
    let view = d.balloons.by_id(id).ok_or_else(unknown)?.view;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, view)], solidcraft_doc::Document::resolve_balloons)
        .map_err(|e| bad(REPAIR, e.to_string()))?;
    let now = read.into_iter().next().map(|r| r.status).ok_or_else(unknown)?;
    repair_reference(s, REPAIR, now, |s, copy| {
        let balloon = copy.balloons.index_of(id).and_then(|at| copy.balloons.get_mut(at)).map(Arc::make_mut).ok_or_else(unknown)?;
        Slot::Edge(&mut balloon.edge).take(s, REPAIR, &request.pick, None)
    })?;
    answer(s, REPAIR, id)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    answer(s, INSPECT, request.balloon.0)
}

/// Balloon `id` of the open drawing as the model has it now.
fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let balloon = d.balloons.by_id(id).ok_or_else(|| bad(cmd, format!("the drawing has no balloon {}", ids::encode(id))))?;
    let resolved = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, balloon.view)], solidcraft_doc::Document::resolve_balloons)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let r = resolved.into_iter().next().ok_or_else(|| bad(cmd, format!("balloon {} wasn't read", ids::encode(id))))?;
    let (status, why, candidates) = status_words(r.status);
    let row = balloon_rows(d, &[balloon], |source| s.source_design(d, source)).pop().unwrap_or(RowRead::NoList(Vec::new()));
    // Why it has no number, in the sheet's words, when no edit to the balloon gives it one.
    let lasting = matches!(row, RowRead::Unlisted { why: Unlisted::Reference, .. } | RowRead::Unread { .. });
    let mut warnings: Vec<String> = if lasting { crate::drawing_scene::row_why(&row).into_iter().collect() } else { Vec::new() };
    warnings.extend(drawn_warning(s, d, balloon.view, [Reference::Edge(&balloon.edge)]));
    let reply = BalloonResult {
        balloon: ids::encode(id),
        view: ids::encode(balloon.view),
        record: serde_json::to_value(balloon).map_err(|e| EngineError::Other(e.to_string()))?,
        occurrence: balloon.occurrence().to_vec(),
        status: status.to_string(),
        why,
        point: r.point.map(|p| [p.x, p.y, p.z]),
        exact: r.exact,
        candidates,
        parts_list: row.list().map(ids::encode),
        row_status: row_word(&row).to_string(),
        item: row.item().map(str::to_string),
        choices: match row {
            RowRead::NoList(choices) => choices.into_iter().map(ids::encode).collect(),
            _ => Vec::new(),
        },
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// What a balloon reads of its parts list, in a reply's words: `ok`, `no_list`, `not_found`,
/// `reference`, `no_row` or `unread`.
pub(crate) fn row_word(row: &RowRead) -> &'static str {
    match row {
        RowRead::Item { .. } => "ok",
        RowRead::NoList(_) => "no_list",
        RowRead::Unlisted { why: Unlisted::NotFound, .. } => "not_found",
        RowRead::Unlisted { why: Unlisted::Reference, .. } => "reference",
        RowRead::Unlisted { why: Unlisted::NoRow, .. } => "no_row",
        RowRead::Unread { .. } => "unread",
    }
}

#[cfg(test)]
#[path = "drawing_balloon_tests.rs"]
mod tests;
