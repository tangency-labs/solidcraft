//! `drawing.scene` (#4890 W10): one sheet of the open drawing as one paper scene, drawn at once
//! ([`crate::drawing_scene::build`]): its drawing border, images, views with their dimensions and centre annotations,
//! and sheet sketches, then its title block. The sheet page draws the same scene through the provider, and the drawing export
//! (A7) writes it.
//!
//! `drawing.scene.hit` (#4816 E7b) says what is under a point of a sheet, by the one rule the sheet
//! page's picking uses ([`crate::drawing_scene::hit`]).
//!
//! `drawing.status` (#4894 WE2) says where the drawing open stands: each view as the provider last
//! drew it, and each dimension as the model has it now and whether its sheet shows that yet, in one
//! read. `drawing.update` (#4892) lets a
//! deferred drawing draw from the model as it is now, and `drawing.rebuild` (#4892 gap 7) has the drawing
//! open draw every view again from it.

use serde_json::Value;
use solidcraft_doc::ids;

use super::CommandSpec;
use crate::drawing_scene::{BalloonState, CMD, DimensionState, NoteState, TableState};
use crate::schema::drawing_scene::{
    DimensionStatusResult, DrawingRebuildParams, DrawingRebuildResult, DrawingStatusParams, DrawingStatusResult, DrawingUpdateParams,
    DrawingUpdateResult, HitResult, LineHitResult, SheetHitParams, SheetHitResult, SheetLineParams, SheetLineResult, SheetPaperScene,
    SheetSceneBalloon, SheetSceneDimension, SheetSceneNote, SheetSceneParams, SheetSceneResult, SheetSceneTable, SheetSceneTag, ViewStatusResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<SheetSceneParams> = TypedContract::new();
const HIT: &str = "drawing.scene.hit";
const HIT_CONTRACT: TypedContract<SheetHitParams> = TypedContract::new();
const LINE: &str = "drawing.scene.line";
const LINE_CONTRACT: TypedContract<SheetLineParams> = TypedContract::new();
const STATUS: &str = "drawing.status";
const STATUS_CONTRACT: TypedContract<DrawingStatusParams> = TypedContract::new();
const UPDATE: &str = "drawing.update";
const UPDATE_CONTRACT: TypedContract<DrawingUpdateParams> = TypedContract::new();
const REBUILD: &str = "drawing.rebuild";
const REBUILD_CONTRACT: TypedContract<DrawingRebuildParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(STATUS, "Drawing Status", crate::checked!("drawing.status", status))
    .icon("inspect")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&STATUS_CONTRACT)
    .output(output_schema_for::<DrawingStatusResult>)
    .params("→ {views: [{view, sheet, status: current|out_of_date|placeholder|lost|failed, reason?}], dimensions: [{dimension, status: ok|overridden|ambiguous|suppressed|lost|unmeasurable, why?, out_of_date?: true when its sheet shows it as it last was, or not at all}], waiting: how many views are out of date, held?: true when a deferred drawing's views or dimensions out of date wait for drawing.update}. current: drawn, from the model and with the settings the view has now; lost: it draws nothing because the occurrences, exploded view or configuration row it saved are no longer in the design (undo brings them back). current, out_of_date and waiting say what the sheet page shows: the page draws the views one at a time. drawing.scene and an export of an automatic drawing draw every view from the model at once and don't change them, so without a sheet page (the CLI, MCP) views can stay out_of_date while scenes and exports show them whole. A dimension's status is its reading from the model now; out_of_date says the sheet doesn't show that yet: its view is out of date, or it was read from another model or record than it has now (as drawing.scene's out_of_date lists it). Balloons, centre marks and centre lines are read by their inspect commands. Read-only: nothing is drawn, and each body a dimension names is read once for the call."),
    CommandSpec::new(UPDATE, "Update Drawing", crate::checked!("drawing.update", update))
    .icon("update")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&UPDATE_CONTRACT)
    .output(output_schema_for::<DrawingUpdateResult>)
    .params("→ {waiting}: a deferred drawing's views may draw from the model as it is now, until that moves on; waiting: how many are out of date until they are drawn. Nothing is drawn here: the sheet page draws them, and for a deferred drawing so do drawing.scene and an export of their sheet. A drawing that isn't deferred follows the model already: its scenes and exports draw from the model at once, and waiting counts only what the sheet page hasn't drawn yet."),
    CommandSpec::new(REBUILD, "Rebuild Drawing", crate::checked!("drawing.rebuild", rebuild))
    .icon("update")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&REBUILD_CONTRACT)
    .output(output_schema_for::<DrawingRebuildResult>)
    .params("→ {rebuilt, waiting}: the drawing open draws every view again from the model as it is now. Each view keeps its last lines on its sheet, out of date, until it is drawn again, so a view that failed is tried again; its dimensions, notes and balloons are read again with it, and the sheet sketches, fills, pictures and title blocks are read again too. A deferred drawing takes the model, as drawing.update does. It redraws the drawing from the model as it is; it doesn't evaluate the design again, and other drawings are left as they are. rebuilt: how many views keep their last lines until drawn (a view never drawn has none); waiting: how many views are out of date until they are drawn. Nothing is drawn here: the sheet page draws them, and for a deferred drawing so do drawing.scene and an export of their sheet."),
    CommandSpec::new(HIT, "What Is Under a Point", crate::checked!("drawing.scene.hit", hit))
    .icon("inspect")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&HIT_CONTRACT)
    .output(output_schema_for::<SheetHitResult>)
    .params("sheet: id or name; point_mm: [x, y] on paper; band_mm?: how near a box's edge counts as on it (default 0) → {hit: {object, kind, on_edge} or null}: of the boxes round the objects drawing.scene lists (a view's is its boundary, so one that can't be drawn is there too) that hold the point within the band, the smallest, then the topmost, with its kind as that list gives it. The drawing border is never hit. Read-only; a view of another configuration evaluates a copy of the design; the design is unchanged."),
    CommandSpec::new(LINE, "Line Under a Point", crate::checked!("drawing.scene.line", line))
    .icon("inspect")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&LINE_CONTRACT)
    .output(output_schema_for::<SheetLineResult>)
    .params("sheet: id or name; point_mm: [x, y] on paper; band_mm?: how far from a line the point may be (default 1) → {line: {view, occurrence, body, reference, source: {kind: edge, edge, tangent} or {kind: silhouette, face}, distance_mm} or null}: in the view drawing.scene.hit finds there (over the views alone), the nearest line within the band, of two as near the one drawn on top, named as drawing.view.snapshot names its lines. The sheet's views out of date are drawn first, as the page draws them; a view that can't be drawn has no lines. Read-only; a view of another configuration evaluates a copy of the design; the design is unchanged."),
    CommandSpec::new(CMD, "Draw Sheet", crate::checked!("drawing.scene", scene))
    .icon("export")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<SheetSceneResult>)
    .params("sheet: id or name → {sheet, scene: {size_mm, groups: [{object, kind: drawing_border|sheet_image|view|dimension|note|balloon|centre_mark|centre_line|parts_list|revision_table|revision_tag|fill|sketch|title_block, items: [{kind: stroke, path, closed, width_mm} or {kind: fill, region} or {kind: picture, source, rect: {min, max}, opacity} or {kind: text, font, scale, origin, angle, slant, glyphs, text, clusters, rtl}]}], fonts?: [the fonts its text names, by id, with their glyphs and never their bytes]} in paint order: the sheet's drawing border (object: the sheet), then each image on it by id (object and source: the placement), then each view on it by id (object: the view; its hidden lines dashed, under its visible ones), then the dimensions, notes and balloons of those views by view and id (object: the dimension, note or balloon; lines, arrowheads and text, set in the drawing's font and language, in paper millimetres at any scale; a note's fields read as its sheet's title block's do, its leader to where it points now; a balloon's circle round its number in its parts list, its leader to its edge's middle), then centre marks and lines (automatic marks use the view as their object), then its parts lists and revision tables by id (object: the table; its lines and its words, where its place puts it), then the notes on the sheet by id, then each sheet sketch by id, then its title block's lines (object: the sheet), views: [{view, status: drawn|placeholder|lost|failed, reason?, stats?}], objects: [{object, kind, bounds_mm: {min, max}, boundary_mm?}], where the border, each view, each dimension, each note and each table sit on paper (what draws nothing and has no boundary isn't one), dimensions: [{dimension, view, status: ok|overridden|ambiguous|suppressed|lost|unmeasurable, drawn, why?}], notes?: [{note, view?: none on the sheet, status, drawn, why?}], balloons?: [{balloon, view, status, row_status: ok|no_list|not_found|reference|no_row|unread, item?, drawn, why?}], tables: [{table, status: ok|failed, drawn, why?}], annotation_failures?: [{object, view, kind, reason}], sketches: [{sketch, status: drawn|empty|failed, reason?}]}. A table that can't be read or laid out says why, and the rest of the sheet still draws; one with a word the drawing's fonts can't set leaves that word off and says why. A view with nothing to measure, or one that can't be drawn yet, is left out and says why, and so is a dimension that isn't found again or whose view isn't drawn; one whose text the drawing's font can't set keeps its lines and says why. A note whose reference is lost keeps its text, with no leader, and a lost balloon keeps its circle and number; one with no row keeps an empty circle and says why. Read-only; a view of another configuration evaluates a copy of the design; the design is unchanged. A deferred drawing draws only what drawing.update allows; out_of_date lists the views, dimensions, notes, balloons and sketches it shows as they last were.")];

fn status(s: &mut Session, p: &Value) -> Result<Value> {
    let _: DrawingStatusParams = crate::schema::read(STATUS, p)?;
    let d = s.drawing(STATUS)?.clone();
    let standing = crate::drawing_scene::standing(s, &d);
    let views: Vec<ViewStatusResult> = standing
        .views
        .into_iter()
        .map(|v| ViewStatusResult { view: ids::encode(v.view), sheet: ids::encode(v.sheet), status: v.status, reason: v.reason })
        .collect();
    let wanted: Vec<(u64, u64)> = d.dimensions.iter().map(|dimension| (dimension.id, dimension.view)).collect();
    // Each on the session its view draws from (#13048), as the sheet reads it.
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(&d, &wanted, solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| crate::params::bad(STATUS, e.to_string()))?;
    let dimensions = wanted
        .iter()
        .zip(read)
        .map(|((id, _), r)| {
            let (status, why, _) = super::drawing_dimension::status_words(r.status);
            DimensionStatusResult { dimension: ids::encode(*id), status, why, out_of_date: standing.annotations.contains(id) }
        })
        .collect();
    let waiting = views.iter().filter(|v| v.status == "out_of_date").count();
    let held = (waiting > 0 || !standing.annotations.is_empty()) && crate::drawing_scene::held(s, &d);
    let reply = DrawingStatusResult { views, dimensions, waiting, held, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let _: DrawingUpdateParams = crate::schema::read(UPDATE, p)?;
    let d = s.drawing(UPDATE)?.clone();
    crate::drawing_scene::update(s);
    let waiting = views_waiting(s, &d);
    serde_json::to_value(DrawingUpdateResult { waiting, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()))
}

fn rebuild(s: &mut Session, p: &Value) -> Result<Value> {
    let _: DrawingRebuildParams = crate::schema::read(REBUILD, p)?;
    let d = s.drawing(REBUILD)?.clone();
    let rebuilt = crate::drawing_scene::rebuild(s, &d);
    let waiting = views_waiting(s, &d);
    serde_json::to_value(DrawingRebuildResult { rebuilt, waiting, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()))
}

/// How many views of `d`, the drawing open, are out of date on the sheet page.
fn views_waiting(s: &mut Session, d: &solidcraft_doc::drawing::Drawing) -> usize {
    crate::drawing_scene::standing(s, d).views.iter().filter(|v| v.status == "out_of_date").count()
}

fn hit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SheetHitParams = crate::schema::read(HIT, p)?;
    if !request.band_mm.is_finite() || request.band_mm < 0.0 {
        return Err(crate::params::bad(HIT, "band_mm is a finite number, 0 or more"));
    }
    let d = s.drawing(HIT)?.clone();
    let sheet = crate::drawing_scene::sheet_id(&d, &request.sheet, HIT)?;
    let built = crate::drawing_scene::as_shown(s, &d, sheet)?;
    let found = crate::drawing_scene::hit(&built.objects, request.point_mm.0, request.band_mm);
    let hit = found.map(|h| HitResult { object: ids::encode(h.object), kind: h.kind, on_edge: h.on_edge });
    serde_json::to_value(SheetHitResult { hit, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()))
}

fn line(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SheetLineParams = crate::schema::read(LINE, p)?;
    if !request.band_mm.is_finite() || request.band_mm < 0.0 {
        return Err(crate::params::bad(LINE, "band_mm is a finite number, 0 or more"));
    }
    let sheet = crate::drawing_scene::sheet_id(s.drawing(LINE)?, &request.sheet, LINE)?;
    let found = crate::drawing_scene::line_at(s, sheet, request.point_mm.0, request.band_mm)?;
    let line = found.map(|l| LineHitResult {
        view: ids::encode(l.view),
        occurrence: l.body.path,
        body: l.body.body,
        reference: l.body.reference,
        source: l.source.into(),
        distance_mm: l.distance_mm,
    });
    serde_json::to_value(SheetLineResult { line, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()))
}

/// Each dimension of a scene in the words of a reply.
pub(super) fn dimension_results(states: Vec<DimensionState>) -> Vec<SheetSceneDimension> {
    let one = |state: DimensionState| {
        let (status, why, _) = super::drawing_dimension::status_words(state.status);
        SheetSceneDimension {
            dimension: ids::encode(state.dimension),
            view: ids::encode(state.view),
            status,
            drawn: state.drawn,
            why: why.or(state.why),
        }
    };
    states.into_iter().map(one).collect()
}

/// Each note of a scene in the words of a reply.
pub(super) fn note_results(states: Vec<NoteState>) -> Vec<SheetSceneNote> {
    let one = |state: NoteState| {
        let (status, why, _) = super::drawing_dimension::status_words(state.status);
        SheetSceneNote { note: ids::encode(state.note), view: state.view.map(ids::encode), status, drawn: state.drawn, why: why.or(state.why) }
    };
    states.into_iter().map(one).collect()
}

/// Each balloon of a scene in the words of a reply.
pub(super) fn balloon_results(states: Vec<BalloonState>) -> Vec<SheetSceneBalloon> {
    let one = |state: BalloonState| {
        let (status, why, _) = super::drawing_dimension::status_words(state.status);
        SheetSceneBalloon {
            balloon: ids::encode(state.balloon),
            view: ids::encode(state.view),
            status,
            row_status: super::drawing_balloon::row_word(&state.row),
            item: state.row.item().map(str::to_string),
            drawn: state.drawn,
            why: why.or(state.why),
        }
    };
    states.into_iter().map(one).collect()
}

/// Each table of a scene in the words of a reply.
pub(super) fn table_results(states: Vec<TableState>) -> Vec<SheetSceneTable> {
    let one = |state: TableState| SheetSceneTable {
        table: ids::encode(state.table),
        status: if state.failed { "failed" } else { "ok" },
        drawn: state.drawn,
        why: state.why,
    };
    states.into_iter().map(one).collect()
}

fn scene(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SheetSceneParams = crate::schema::read(CMD, p)?;
    let d = s.drawing(CMD)?.clone();
    let sheet = crate::drawing_scene::sheet_id(&d, &request.sheet, CMD)?;
    let built = crate::drawing_scene::as_shown(s, &d, sheet)?;
    let out_of_date = built.out_of_date.iter().map(|(id, _)| ids::encode(*id)).collect();
    let views = built.views.into_iter().map(Into::into).collect();
    let objects = built.objects.into_iter().map(Into::into).collect();
    let dimensions = dimension_results(built.dimensions);
    let notes = note_results(built.notes);
    let balloons = balloon_results(built.balloons);
    let tables = table_results(built.tables);
    let tags = built.tags.into_iter().map(|t| SheetSceneTag { tag: ids::encode(t.tag), drawn: t.drawn, why: t.why }).collect();
    let sketches = built.sketches.into_iter().map(Into::into).collect();
    let fills = built.fills.into_iter().map(Into::into).collect();
    let reply = SheetSceneResult {
        sheet: ids::encode(sheet),
        scene: SheetPaperScene(built.scene),
        views,
        objects,
        dimensions,
        notes,
        annotation_failures: built.annotation_failures.into_iter().map(Into::into).collect(),
        balloons,
        tables,
        tags,
        out_of_date,
        sketches,
        fills,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}
