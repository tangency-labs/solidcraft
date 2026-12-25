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
use crate::drawing_balloon_paper::{NoLayout, Placement, choose_placements};
use crate::drawing_scene::{ViewEdges, row_why, view_edges};
use crate::drawing_view::{Room, ViewSessions};
use crate::params::bad;
use crate::schema::drawing_balloon::{
    AddParams, AtEdge, AutoAdded, AutoParams, AutoResult, AutoSkipped, BalloonResult, DeleteParams, DeleteResult, EditParams, EditResult,
    InspectParams, RepairParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use solidcraft_geom::paper::ObjectKind;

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
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: the edge its arrow points at, a point on it [x, y, z] in the design's frame, {point} or \
             {body, index}, and `path` INSIDE it (not a top-level field), the occurrences its body is placed through, from the top (the part the \
             balloon numbers; at least one; a design of one part has none, so place it as a component first), e.g. \
             edge: {point: [40, 0, 0], path: [3]}; at: [x, y], the balloon's centre on paper in mm from the view's centre; parts_list?: the table it reads \
             (default its sheet's only parts list, else the drawing's); at_edge?: middle (default: the arrow ends on the edge's middle) or \
             picked (it ends at the edge's `point`, kept as a part of the edge's length) → what drawing.balloon.inspect \
             answers for it. Saved by the edge's name, never the point picked; one on a part its view doesn't draw (its hide or source leaves it out) is refused. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(AUTO, "Auto Balloon", crate::checked!("drawing.balloon.auto", auto)).begins_edit()
        .at("DRAWING PARTS", "ASSEMBLY")
        .icon("drawing_auto_balloon")
        .in_drawing()
        .doc_only()
        .contract(&AUTO_CONTRACT)
        .output(output_schema_for::<AutoResult>)
        .params(
            "view (id or unambiguous view label or name), parts_list? → {parts_list, added: [{balloon, item}], skipped?: [{occurrence, item?, why}]}. Place one balloon per visible parts-list row on an exposed edge. The sheet's only list or the drawing's only list is used if omitted. A repeated run adds nothing. A layout without a complete, clear placement is refused before editing. One undo step.",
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
            "balloon: its id; set: {at?: [x, y], the balloon's centre on paper in mm from the view's centre, tip?: [x, y] or null (manual arrow tip on paper in mm from the view's centre, or null to return it to its edge), along?: 0..1 or null, parts_list?: a table's id, or null to read the only list} → {balloon, changed: [fields]}. The part it numbers stays: to number another part, add \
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
    let view = request.view.resolve(s, ADD)?;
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

/// Bound model lookups and paper comparisons separately, without truncating an occurrence.
const MAX_TIPS: usize = 100_000;
const MAX_WORK: usize = 4_000_000;
/// An arrow on an outline needs its entire head plus 2 mm of visible leader before the rim.
const GAP_MM: f64 = crate::drawing_dimension_paper::ARROW_LEN_MM + 2.0;

/// An edge of a part that an automatic balloon may point at: where its arrow would end on paper, and
/// how long the edge shows.
struct Candidate {
    path: Vec<u64>,
    edge: ModelEdge,
    tip: Vec2,
    stroke: cad_values::Seg2,
    shows_mm: f64,
    along: f64,
}

fn auto(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AutoParams = crate::schema::read(AUTO, p)?;
    let view = request.view.resolve(s, AUTO)?;
    let record = s.drawing(AUTO)?.clone();
    let on = record.view(view).ok_or_else(|| bad(AUTO, format!("the drawing has no view {}", ids::encode(view))))?;
    let sheet = on.sheet;
    // No drawing keeps a balloon on one (`Drawing::check`), so none is looked for a place there.
    if on.breaks.is_some() {
        return Err(bad(AUTO, "not supported yet: balloons on a broken view; remove its break, or number the parts on another view"));
    }
    let named = request.parts_list.map(|list| list.0);
    if let Some(id) = named.filter(|id| !record.tables.by_id(*id).is_some_and(|t| matches!(t.kind, Kind::PartsList(_)))) {
        return Err(bad(AUTO, format!("table {} isn't one of the drawing's parts lists", ids::encode(id))));
    }
    let list = match named {
        Some(id) => id,
        None => {
            record
                .only_parts_list(Some(sheet))
                .map_err(|choices| match choices.as_slice() {
                    [] => bad(AUTO, "the drawing has no parts list to number its balloons by"),
                    _ => bad(
                        AUTO,
                        format!("name the parts list to number by: {}", choices.iter().map(|id| ids::encode(*id)).collect::<Vec<_>>().join(", ")),
                    ),
                })?
                .0
        }
    };
    let shown = view_edges(s, view, AUTO)?;
    // Its edges are found where it drew them: on a posed or exploded view, its own copy of the design.
    let candidates = {
        let mut sessions = ViewSessions::new(s);
        let from = sessions.of(&shown.view).map_err(|why| bad(AUTO, format!("view {} isn't drawn: {why}", ids::encode(view))))?;
        candidates(from, &shown)?
    };
    // One read of the list's rows: the balloons that already read it, then each candidate's.
    let reading: Vec<_> = record.balloons_by_list().remove(&list).unwrap_or_default().into_iter().filter(|b| b.view == view).collect();
    let probes: Vec<Balloon> = candidates
        .iter()
        .map(|c| Balloon { id: 0, view, edge: c.edge.clone(), at: [0.0, 0.0], parts_list: Some(list), along: None, tip: None })
        .collect();
    let all: Vec<&Balloon> = reading.iter().copied().chain(&probes).collect();
    let mut rows = balloon_rows(&record, &all, |source| s.source_design(&record, source));
    let theirs: Vec<RowRead> = rows.drain(..reading.len().min(rows.len())).collect();
    let numbered: HashSet<&str> = theirs.iter().filter_map(RowRead::item).collect();
    let mut skipped = Vec::new();
    let mut seen = HashSet::new();
    let mut groups = BTreeMap::<&str, Vec<&Candidate>>::new();
    for (c, row) in candidates.iter().zip(&rows) {
        if let Some(item) = row.item().filter(|item| !numbered.contains(*item)) {
            groups.entry(item).or_default().push(c);
        } else if seen.insert(&c.path) {
            let why = row_why(row).unwrap_or_else(|| "it has a balloon".into());
            skipped.push(AutoSkipped { occurrence: c.path.clone(), item: row.item().map(str::to_owned), why });
        }
    }
    let reply = |added| {
        let reply = AutoResult { parts_list: ids::encode(list), added, skipped, param_warnings: Vec::new() };
        serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
    };
    if groups.is_empty() {
        return reply(Vec::new());
    }
    if groups.len() > MAX_FRAMED || record.balloons.len().saturating_add(groups.len()) > MAX_BALLOONS {
        return Err(bad(AUTO, format!("one call adds at most {MAX_FRAMED} balloons, and a drawing has at most {MAX_BALLOONS}")));
    }
    let lettering = PaperFonts::new(&record.font, &record.language, true);
    let radius = one_size(groups.keys().copied(), &lettering);
    let tips: Vec<_> = groups.values().filter_map(|group| group.first().map(|c| c.tip)).collect();
    let slots = frame(&tips, shown.boundary, radius, GAP_MM).map_err(|why| bad(AUTO, why))?;
    let centre = crate::drawing_scene::views_on(s, &record, sheet)?
        .into_iter()
        .find(|(id, ..)| *id == view)
        .map(|(.., centre)| centre)
        .ok_or_else(|| bad(AUTO, "the view has no place on the sheet"))?;
    let room = Room::on(crate::drawing_view::sheet(&record, sheet, AUTO)?, AUTO)?;
    let page = crate::drawing_scene::as_shown(s, &record, sheet)?;
    let obstacles: Vec<_> = page
        .objects
        .iter()
        .filter(|o| !matches!(o.kind, ObjectKind::SheetBorder | ObjectKind::DrawingBorder) && !(o.kind == ObjectKind::View && o.object == view))
        .map(|o| o.boundary_mm.unwrap_or(o.bounds_mm).inflated(0.25))
        .collect();
    let mut choices = Vec::new();
    let mut placements = Vec::new();
    let mut budget = MAX_WORK;
    let failure = |why| bad(AUTO, no_layout(why, &groups.keys().copied().collect::<Vec<_>>().join(", ")));
    for ((item, group), preferred) in groups.iter().zip(&slots) {
        let mut options = Vec::new();
        let mut paths = Vec::new();
        let size = one_size([*item], &lettering);
        for c in group {
            let alternatives = crate::drawing_balloon_paper::sides(c.tip, shown.boundary, radius, GAP_MM);
            for at in std::iter::once(*preferred).chain(alternatives) {
                budget = budget.checked_sub(1 + obstacles.len()).ok_or_else(|| failure(NoLayout::SearchLimit))?;
                let Some(place) = Placement::new(c.tip, at, size, &c.stroke, centre) else { continue };
                if !place.fits(&room, &obstacles) {
                    continue;
                }
                options.push((*c, at));
                paths.push(place);
            }
        }
        if options.is_empty() {
            return Err(failure(NoLayout::NoRoom));
        }
        choices.push(options);
        placements.push(paths);
    }
    let selected = choose_placements(&placements, &[], budget).map_err(failure)?;
    let mut balloons = Vec::new();
    let mut added = Vec::new();
    for ((item, options), index) in groups.keys().zip(&choices).zip(selected) {
        let &(c, at) = options.get(index).ok_or_else(|| failure(NoLayout::NoRoom))?;
        let id = record.allocate_id(&mut s.ids).map_err(|e| bad(AUTO, e.to_string()))?;
        balloons.push(Arc::new(Balloon {
            id,
            view,
            edge: c.edge.clone(),
            at: [at.x, at.y],
            parts_list: Some(list),
            along: Some(c.along),
            tip: None,
        }));
        added.push(AutoAdded { balloon: ids::encode(id), item: (*item).into() });
    }
    check_drawn(s, &record, view, balloons.iter().map(|b| Reference::Edge(&b.edge)), AUTO)?;
    s.edit_drawing(AUTO, |d| {
        d.balloons.add(balloons);
        Ok(())
    })?;
    reply(added)
}

/// Why no balloons were placed for the rows `items`, and what to do about it.
fn no_layout(why: NoLayout, items: &str) -> String {
    match why {
        NoLayout::NoRoom => format!("no complete clear layout for items {items}: make room on the sheet"),
        NoLayout::SearchLimit => format!(
            "the search for a clear layout of items {items} reached its limit before it finished, so there may still be room: add some of these balloons with {ADD}, then run it again"
        ),
    }
}

/// Project the directed endpoints of a straight edge. Each exposed run then supplies an
/// interior fraction even when both its ends and its midpoint are behind another part.
/// Curved edges use length stations, verified against their own visible strokes. Where a detail's
/// window leaves only a part of a run, the stations are read back from what is left of it.
fn candidates(from: &Session, shown: &ViewEdges) -> Result<Vec<Candidate>> {
    let mut asks = Vec::new();
    let mut work = MAX_WORK;
    let basis = shown.frame.basis();
    for e in &shown.edges {
        let pick = EdgePick::Index { body: e.body.body.clone(), index: e.edge };
        let edge = from.doc.edge_reference(&from.model, &pick, &e.body.path).map_err(|why| bad(AUTO, why.to_string()))?;
        let mut stations = Vec::new();
        for &interval in &e.intervals {
            if let Some([start, end]) = from.doc.edge_span_fractions(&from.model, &pick, &e.body.path, interval) {
                stations.extend([0.5, 0.25, 0.75].map(|f| start + (end - start) * f));
            }
        }
        let pieces: Vec<_> = e.visible.iter().flatten().collect();
        if let Ok([a, b]) = from.doc.edge_line(&from.model, &pick, &e.body.path) {
            let line = cad_values::Seg2::Line { a: shown.frame.to_paper(a), b: shown.frame.to_paper(b) };
            for piece in &pieces {
                stations.extend([0.5, 0.25, 0.75].map(|f| line.closest_param(piece.point_at(f))));
            }
        } else if shown.view.detail.is_some() {
            let drawn = pieces.iter().flat_map(|piece| [0.5, 0.25, 0.75].map(|f| piece.point_at(f)));
            let on_plane = drawn.filter_map(|paper| solidcraft_feature_drawing::view_break::model_point(&shown.frame, None, paper).ok().flatten());
            let at: Vec<_> = on_plane.map(|p| basis.to_world(p)).collect();
            work = work.checked_sub(at.len()).ok_or_else(|| bad(AUTO, "too many visible edge pieces"))?;
            stations.extend(from.doc.edge_fractions_seen_at(&from.model, &pick, &e.body.path, &at, basis.normal()).into_iter().flatten());
        }
        let shows_mm = pieces.iter().map(|p| p.length()).sum::<f64>();
        work = work.checked_sub(stations.len().saturating_mul(pieces.len())).ok_or_else(|| bad(AUTO, "too many visible edge pieces"))?;
        let mut distinct = HashSet::new();
        for along in stations {
            if along > 0.0 && along < 1.0 && distinct.insert(along.to_bits()) {
                if asks.len() >= MAX_TIPS {
                    return Err(bad(AUTO, "too many edge positions to place balloons"));
                }
                asks.push((e, edge.clone(), along, shows_mm));
            }
        }
    }
    let tips = from.doc.balloon_tips(&from.model, &asks.iter().map(|(_, edge, along, _)| (edge, Some(*along))).collect::<Vec<_>>());
    let mut out = Vec::new();
    let mut missing: HashSet<_> = shown.edges.iter().map(|e| &e.body.path).collect();
    for ((e, edge, along, shows_mm), tip) in asks.into_iter().zip(tips) {
        let Some(tip) = tip.point.map(|p| shown.frame.to_paper(p)) else { continue };
        if let Some(stroke) = e.visible.iter().flatten().find(|seg| seg.distance_to(tip) <= crate::drawing_view::CHORD_MM) {
            missing.remove(&e.body.path);
            out.push(Candidate { path: e.body.path.clone(), edge, tip, stroke: *stroke, shows_mm, along });
        }
    }
    if !missing.is_empty() {
        return Err(bad(AUTO, "a visible occurrence has no resolvable edge position"));
    }
    out.sort_by(|a, b| b.shows_mm.total_cmp(&a.shows_mm));
    Ok(out)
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
