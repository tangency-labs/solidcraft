//! `drawing.check` (#13054): what makes the open drawing wrong or incomplete, as data that a person
//! or a script acts on. Each finding comes from the rule that already says it: each sheet as an
//! export reads it ([`crate::drawing_scene::as_shown`]), each view's place there ([`crate::drawing_view::Room`]),
//! the balloons', notes' and placed symbols' references as the model has them now, the title blocks'
//! text as the sheet shows it ([`title_block_text::shown`]) and the placed symbols' as their answers
//! fill it, and each parts list's balloon counts as
//! `drawing.inspect` gives them. Beside the findings, each feature's coverage: whether a dimension
//! or note points at a face it made, by the saved names ([`Timeline::covers`]), and whether a view
//! draws one. Nothing is changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_doc::bom::{self, Tree, Unmade};
use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing::coverage;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::fields::Values;
use solidcraft_doc::drawing::table::{Corner, Kind, Place};
use solidcraft_doc::drawing::view::ViewKind;
use solidcraft_doc::drawing::{Drawing, Sheet};
use solidcraft_doc::expr::Kind as ValueKind;
use solidcraft_doc::{Document, FeatureKind, ModelState, ThreadInfo, ThreadRunout, ids};
use solidcraft_geom::cell::{Part, Source, Warning};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, MAX_RECORDS, ObjectKind, Scene};
use solidcraft_geom::table::{Column, Table, TextFilter};
use solidcraft_geom::{Aabb2, EPS};
use solidcraft_sketch::PaperFonts;

use super::CommandSpec;
use crate::drawing_dimension_paper::{path_over, shares_area};
use crate::drawing_scene::{SheetObject, SheetScene, Status as ViewStatus, TableState, ViewState};
use crate::drawing_table_paper::parts_of;
use crate::drawing_view::{Choice, Room, ViewSessions, turned_into};
use crate::params::bad;
use crate::schema::drawing_check::{
    CheckParams, CheckResult, CheckedKind, CheckedObject, Coverage, CoverageState, Finding, FindingKind, KindCount, SheetRecords, StateCount,
    ViewRecords,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::title_block_text::{self, CellText, Note};
use crate::{EngineError, Result, Session};

const CHECK: &str = "drawing.check";
const CONTRACT: TypedContract<CheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CHECK, "Check Drawing", crate::checked!("drawing.check", check))
    .icon("inspect")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CheckResult>)
    .params("sheet?: id or name (default: every sheet) → {sheet?, findings: [{kind, sheet, object: {kind: view|sketch|fill|dimension|centre_line|centre_mark|balloon|note|symbol|table|image|title_block|view_label|revision_tag|feature_frame|datum_feature|weld_annotation, id}, cell?, field?, item?, why}], counts: [{kind, count}], coverage: [{feature, name, state, by?: [{kind: dimension|note, id}], why?}], coverage_counts: [{state, count}], records: [{sheet, records, limit, views: [{view, records}]}]}: what makes the drawing wrong or incomplete, in sheet order, then by the record each names. kind is one of a closed list: lost, ambiguous, unmeasurable, suppressed, failed (a dimension, balloon, note or placed symbol whose reference isn't found as one thing, can't be measured, or depends on a suppressed or failed feature; failed is also a view, centre annotation, feature control frame, datum feature or weld annotation that can't be drawn, a flat pattern view that leaves its perforations' holes out, a shaded view whose part failed to tessellate, a section view whose cutting line no longer crosses its parts, a detail view whose region shows nothing of its parent, or a refused sheet note; an automatic centre mark failure names its view, and so does a cut body that a section view draws unhatched), overridden (a dimension whose text is typed over its value, or a title block cell whose typed text hides a value), out_of_date (a view, a dimension, balloon or note on a view, or a sketch or fill on the sheet, that a deferred drawing shows as it last was), nothing_shown (a view with nothing to measure), empty_field (a title block field with no value, as source.key; a revision field only once the drawing has a revision row; a cell whose typed text fills it is none; or a placed symbol's, each once, a prompt it doesn't answer as prompt.key), text_too_long (a title block cell whose text is too long for it, so its letters are below the least size), not_ballooned (a row of a parts list on the sheet that no balloon points at, by item), outside_sheet (a view or an automatically placed view label outside the drawing space or over the title block; other objects off the paper), overlapping_views (a view whose boundary shares paper area with another view on the same sheet, or a dimension drawn over another view than its own, its lines passing inside that view's boundary or its texts sharing area with it, or a note or placed symbol whose text, or a parts list whose outline, has a view's lines or fills in it, the note's or symbol's own view included: a note's leader, a symbol's lines, a view's blank paper and a view shaded without its edges don't count; why lists the views' ids in numeric order; edge and corner contact is allowed), overlapping_tables (a balloon with its circle or leader inside a parts list's outline, or a note or placed symbol whose text lies on a line or a text of a parts list, or whose lines or fills run through a text of one: a note or symbol on the blank paper of a cell doesn't count; why lists the parts lists' ids in numeric order), missing_datum (a feature control frame naming a datum letter no datum feature has), invalid_frame (a frame whose grammar the drawing's GD&T standard or its pick refuses), duplicate_datum (a datum feature whose letters another has too), other_configuration (a title block cell showing a mass or material, or a parts list showing a quantity, mass or material, that is the active configuration's, while every view on the sheet shows another configuration, where it differs: why gives both values; a parts list once, by its first such row); a frame, datum feature or weld annotation's lost or ambiguous reference is lost or ambiguous as a dimension's is. coverage lists each feature of the design in timeline order, apart from the findings: covered (a dimension or note points at a face it made: an edge covers the latest feature among the faces it separates, a corner the latest among its edges' faces, a pattern's copy the pattern; by lists them), not_covered (a view draws a face it made, named from exact history, and nothing points at it), unknown (the faces a view draws of it aren't named from exact history), not_applicable (it is suppressed or rolled back, only reference parts draw it, or no view draws a face it made: a sketch, a plane). Coverage says a dimension or a note points at a feature, not that it is fully dimensioned. With sheet, the findings and the coverage are of that sheet only, and sheet echoes its id. The sheet is read as an export reads it: a deferred drawing is checked as it shows the model, with what it shows as it last was listed. Read-only: nothing is drawn or saved, and the same drawing always gives the same answer.")];

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CheckParams = crate::schema::read(CHECK, p)?;
    let d = s.drawing(CHECK)?.clone();
    let sheets: Vec<u64> = match &request.sheet {
        Some(named) => vec![crate::drawing_scene::sheet_id(&d, named, CHECK)?],
        None => d.sheets.iter().map(|sheet| sheet.id).collect(),
    };
    // Each sheet read once, as it shows the model: for its findings, for what its views draw, and for
    // what a held sheet shows as it last was, which is out of date and nothing more until Update.
    let (mut findings, mut records) = (Vec::new(), Vec::new());
    let (mut drawn, mut seen, mut held) = (coverage::Drawn::default(), Vec::new(), HashSet::new());
    for &sheet in &sheets {
        let shown = crate::drawing_scene::as_shown(s, &d, sheet)?;
        add_drawn(&mut drawn, &mut seen, &shown);
        held.extend(shown.out_of_date.iter().copied());
        records.push(sheet_records(sheet, &shown));
        findings.extend(on_sheet(&d, sheet, shown)?);
    }
    // One copy of the design for each other state the views draw, for every check that reads one.
    let mut sessions = ViewSessions::new(s);
    findings.extend(references(&mut sessions, &d, &sheets, &held)?);
    findings.extend(other_configuration(s, &mut sessions, &d, &sheets));
    findings.extend(fields_and_rows(s, &d, &sheets));
    findings.extend(gdt(s, &d, &sheets));
    findings.extend(weld(s, &d, &sheets));
    // In sheet order, then by the record each names: ids decode, as every finding's came from one.
    in_order(&mut findings, &sheets);
    let counts = FindingKind::ALL
        .iter()
        .copied()
        .map(|kind| KindCount { kind, count: findings.iter().filter(|f| f.kind == kind).count() })
        .filter(|count| count.count > 0)
        .collect();
    let coverage = feature_coverage(s, &d, &sheets, &drawn);
    let coverage_counts = CoverageState::ALL
        .into_iter()
        .map(|state| StateCount { state, count: coverage.iter().filter(|c| c.state == state).count() })
        .filter(|count| count.count > 0)
        .collect();
    let sheet = request.sheet.as_ref().and(sheets.first()).map(|&id| ids::encode(id));
    let result = CheckResult { sheet, findings, counts, coverage, coverage_counts, records, param_warnings: Vec::new() };
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}

/// Puts `findings` in the order of `sheets`, then by the record each names.
fn in_order(findings: &mut [Finding], sheets: &[u64]) {
    let at = |id: &str| ids::decode(id).and_then(|id| sheets.iter().position(|sheet| *sheet == id));
    let key = |f: &Finding| (at(&f.sheet), ids::decode(&f.object.id), f.kind, f.cell.clone(), f.field.clone(), f.item.clone());
    findings.sort_by_cached_key(key);
}

/// What sheet `sheet` holds of a paper scene's record limit as it is shown, and what each view's
/// lines count: a view refused at the limit is counted in its own number, not in the sheet's.
fn sheet_records(sheet: u64, shown: &SheetScene) -> SheetRecords {
    let scene = &shown.scene;
    let fonts = Scene::new(scene.size_mm, Vec::new()).font_records_beyond(&scene.fonts);
    let records = scene.groups.iter().map(Group::records).fold(fonts, usize::saturating_add);
    let views = shown.views.iter().filter_map(|v| Some(ViewRecords { view: ids::encode(v.view), records: v.records? })).collect();
    SheetRecords { sheet: ids::encode(sheet), records, limit: MAX_RECORDS, views }
}

fn finding(kind: FindingKind, sheet: u64, object: CheckedObject, why: String) -> Finding {
    Finding { kind, sheet: ids::encode(sheet), object, cell: None, field: None, item: None, why }
}

fn object(kind: CheckedKind, id: u64) -> CheckedObject {
    CheckedObject { kind, id: ids::encode(id) }
}

/// What sheet `sheet` shows (`shown`): its views that draw nothing, its dimensions that don't stand
/// with the model, what it shows as it last was, and what lies outside it or overlaps another view.
fn on_sheet(d: &Drawing, sheet: u64, shown: SheetScene) -> Result<Vec<Finding>> {
    let outside = outside_sheet(d, sheet, &shown, CHECK)?;
    let own: BTreeMap<u64, u64> = shown.dimensions.iter().map(|state| (state.dimension, state.view)).collect();
    let mut out: Vec<Finding> = shown.views.iter().filter_map(|view| view_finding(sheet, view)).collect();
    out.extend(shown.views.iter().flat_map(|view| unhatched_findings(sheet, view)));
    out.extend(shown.views.iter().filter_map(|view| empty_detail_finding(d, sheet, view, &shown.scene)));
    let dimensions =
        shown.dimensions.into_iter().filter_map(|state| status_finding(sheet, object(CheckedKind::Dimension, state.dimension), state.status));
    out.extend(dimensions);
    out.extend(shown.tables.iter().filter_map(|table| table_finding(sheet, table)));
    out.extend(shown.notes.into_iter().filter_map(|note| {
        if note.view.is_some() || note.drawn {
            return None;
        }
        note.why.map(|why| finding(FindingKind::Failed, sheet, object(CheckedKind::Note, note.note), why))
    }));
    // These failures belong to the accepted sheet, including a deferred sheet's held frame.
    // Automatic marks belong to the view; manual annotations name their own records. A frame whose
    // grammar is refused is listed once, as invalid_frame by [`gdt`].
    let invalid: HashSet<u64> = d
        .gdt_findings()
        .into_iter()
        .filter_map(|found| match found {
            solidcraft_doc::drawing::gdt::Attention::InvalidFrame { frame, .. } => Some(frame),
            _ => None,
        })
        .collect();
    out.extend(shown.annotation_failures.into_iter().filter_map(|failure| {
        let kind = match failure.kind {
            ObjectKind::CentreLine => CheckedKind::CentreLine,
            ObjectKind::CentreMark if failure.object == failure.view => CheckedKind::View,
            ObjectKind::CentreMark => CheckedKind::CentreMark,
            ObjectKind::PlacedSymbol => CheckedKind::Symbol,
            ObjectKind::FeatureFrame if !invalid.contains(&failure.object) => CheckedKind::FeatureFrame,
            ObjectKind::DatumFeature => CheckedKind::DatumFeature,
            ObjectKind::WeldAnnotation => CheckedKind::WeldAnnotation,
            _ => return None,
        };
        Some(finding(FindingKind::Failed, sheet, object(kind, failure.object), failure.reason))
    }));
    // Out of date as a deferred drawing shows it as it last was, by the kind the scene listed it as.
    let last = "the sheet shows it as it last was: drawing.update draws it from the model as it is now";
    for (id, kind) in shown.out_of_date {
        if let Some(kind) = checked_kind(kind) {
            out.push(finding(FindingKind::OutOfDate, sheet, object(kind, id), last.into()));
        }
    }
    out.extend(automatic_labels_outside_room(d, sheet, &shown.objects, &outside)?);
    out.extend(tables_over_frame(d, sheet, &shown.objects, &outside)?);
    out.extend(outside);
    // Compare the boundaries shown on this sheet, apart from view labels and annotations. List
    // each view once, with peers in numeric id order; edge and corner contact share no paper area.
    let mut views: Vec<_> = shown
        .objects
        .iter()
        .filter(|placed| placed.kind == ObjectKind::View)
        .filter_map(|placed| placed.boundary_mm.map(|boundary| (placed.object, boundary)))
        .collect();
    views.sort_unstable_by_key(|(view, _)| *view);
    for (view, boundary) in &views {
        let peers: Vec<_> = views
            .iter()
            .filter(|(peer, other)| {
                let shared = boundary.intersection(other).size();
                peer != view && !turned_into(d, *view, *peer) && shared.x > EPS && shared.y > EPS
            })
            .map(|(peer, _)| ids::encode(*peer))
            .collect();
        if !peers.is_empty() {
            let why = format!("its boundary overlaps views: {}", peers.join(", "));
            out.push(finding(FindingKind::OverlappingViews, sheet, object(CheckedKind::View, *view), why));
        }
    }
    out.extend(over_views(sheet, &shown.scene));
    out.extend(over_lists(sheet, &shown.scene));
    // A dimension drawn over another view than its own, by its lines and its texts' ink: what an
    // ordinate set that finds no place clear of the other views is left doing.
    for group in shown.scene.groups.iter().filter(|group| group.kind == ObjectKind::Dimension) {
        let Some(&home) = own.get(&group.object) else { continue };
        let over: Vec<_> = views
            .iter()
            .filter(|(view, boundary)| {
                *view != home && !turned_into(d, *view, home) && group.items.iter().any(|item| drawn_over(item, &shown.scene.fonts, boundary))
            })
            .map(|(view, _)| ids::encode(*view))
            .collect();
        if !over.is_empty() {
            let why = format!("it is drawn over views: {}", over.join(", "));
            out.push(finding(FindingKind::OverlappingViews, sheet, object(CheckedKind::Dimension, group.object), why));
        }
    }
    Ok(out)
}

/// Whether `item` of a dimension lies over `area`: a straight piece of its lines passes inside it, or
/// another piece's, an arrowhead's or a text's box shares area with it, as two views do.
fn drawn_over(item: &Item, fonts: &[Font], area: &Aabb2) -> bool {
    match item {
        Item::Stroke { path, .. } => path_over(path, area),
        _ => shares_area(&crate::drawing_scene::item_bounds(item, fonts), area),
    }
}

/// The notes, placed symbols and parts lists on `scene` that lie over what a view draws ([`draws_in`]),
/// each once, naming the views in numeric id order (#34905). A note or a symbol counts by the ink of
/// each of its texts, so a note's leader may cross its view and a symbol's lines may lie on the line
/// they mark; a parts list by its outline. Unlike a dimension, a note or a symbol is held to its own
/// view too, and only to its lines: a view's box holds blank paper that a note may use.
fn over_views(sheet: u64, scene: &Scene) -> Vec<Finding> {
    let bounds = |group: &Group| crate::drawing_scene::group_bounds(group, &scene.fonts);
    let mut views: Vec<_> = scene.groups.iter().filter(|group| group.kind == ObjectKind::View).map(|view| (view, bounds(view))).collect();
    views.sort_unstable_by_key(|(view, _)| view.object);
    let mut out = Vec::new();
    for group in &scene.groups {
        let (kind, areas): (_, Vec<Aabb2>) = match group.kind {
            ObjectKind::Note => (CheckedKind::Note, text_areas(group, &scene.fonts)),
            ObjectKind::PlacedSymbol => (CheckedKind::Symbol, text_areas(group, &scene.fonts)),
            ObjectKind::PartsList => (CheckedKind::Table, vec![bounds(group)]),
            _ => continue,
        };
        let over: Vec<_> = views
            .iter()
            .filter(|(view, reach)| areas.iter().any(|area| area.meets(reach) && draws_in(view, area)))
            .map(|(view, _)| ids::encode(view.object))
            .collect();
        if !over.is_empty() {
            let why = format!("it is drawn over the lines of views: {}", over.join(", "));
            out.push(finding(FindingKind::OverlappingViews, sheet, object(kind, group.object), why));
        }
    }
    out
}

/// The balloons, notes and placed symbols on `scene` drawn over a parts list, each once, naming the
/// lists in numeric id order (#34905). A balloon belongs beside a list, so its circle or its leader
/// anywhere inside the list's outline counts. A note or a symbol may be put in a list on purpose, as a
/// remark in a cell: it counts only where one makes the other hard to read, a text of its own on a line
/// or a text of the list, or its lines or fills through a text of the list.
fn over_lists(sheet: u64, scene: &Scene) -> Vec<Finding> {
    let bounds = |group: &Group| crate::drawing_scene::group_bounds(group, &scene.fonts);
    let lists = scene.groups.iter().filter(|group| group.kind == ObjectKind::PartsList);
    let mut lists: Vec<_> = lists.map(|list| (list, bounds(list), text_areas(list, &scene.fonts))).collect();
    if lists.is_empty() {
        return Vec::new();
    }
    lists.sort_unstable_by_key(|(list, ..)| list.object);
    let mut out = Vec::new();
    for group in &scene.groups {
        let kind = match group.kind {
            ObjectKind::Balloon => CheckedKind::Balloon,
            ObjectKind::Note => CheckedKind::Note,
            ObjectKind::PlacedSymbol => CheckedKind::Symbol,
            _ => continue,
        };
        let (reach, texts) = (bounds(group), text_areas(group, &scene.fonts));
        let over: Vec<_> = lists
            .iter()
            .filter(|(_, outline, _)| outline.meets(&reach))
            .filter(|(list, outline, words)| {
                if kind == CheckedKind::Balloon {
                    return draws_in(group, outline);
                }
                texts.iter().any(|text| draws_in(list, text) || words.iter().any(|word| shares_area(word, text)))
                    || words.iter().any(|word| word.meets(&reach) && draws_in(group, word))
            })
            .map(|(list, ..)| ids::encode(list.object))
            .collect();
        if !over.is_empty() {
            let why = format!("it is drawn over parts lists: {}", over.join(", "));
            out.push(finding(FindingKind::OverlappingTables, sheet, object(kind, group.object), why));
        }
    }
    out
}

/// The paper the texts of `group` take: the box round each one's ink, or the box round each of its
/// glyphs when it is set at a slant, whose one box would hold the blank paper on both sides of it.
fn text_areas(group: &Group, fonts: &[Font]) -> Vec<Aabb2> {
    use solidcraft_geom::{paper::text::font_in, prelude::*};
    let mut areas = Vec::new();
    for item in &group.items {
        let Item::Text(run) = item else { continue };
        let quarters = run.angle / std::f64::consts::FRAC_PI_2;
        match font_in(fonts, &run.font).filter(|_| (quarters - quarters.round()).abs() > EPS) {
            Some(font) => areas.extend(run.outlines(font).map(|ring| ring.segs.iter().fold(Aabb2::EMPTY, |ink, seg| ink.union(&seg.bounds())))),
            None => areas.push(crate::drawing_scene::item_bounds(item, fonts)),
        }
    }
    areas
}

/// Whether `group` draws a line or a fill inside `area`, not only along its edge: what is left of them
/// cut to it, so an arc counts where it runs and not by the box round it. A picture doesn't count:
/// its rectangle holds the blank paper round the part too.
fn draws_in(group: &Group, area: &Aabb2) -> bool {
    use solidcraft_geom::paper::{Clip, clip::clipped};
    // The cut keeps what lies along its edge within EPS.
    let inside = area.inflated(-2.0 * EPS);
    if inside.is_empty() {
        return false;
    }
    let near = |item: &&Item| match item {
        Item::Stroke { .. } | Item::Fill { .. } => crate::drawing_scene::item_bounds(item, &[]).meets(&inside),
        Item::Text(_) | Item::Picture(_) => false,
    };
    let items: Vec<Item> = group.items.iter().filter(near).cloned().collect();
    if items.is_empty() {
        return false;
    }
    // Refused is a fill that crosses the area's edge or lies round it, or a curve too close along it.
    let near = Group { object: group.object, kind: group.kind, items };
    !clipped(&near, &Clip::Rect { min: inside.min, max: inside.max }).is_ok_and(|cut| cut.items.is_empty())
}

/// Check Drawing holds automatic labels to the drawing space, too. Preserve the paper-edge rule
/// for labels placed by hand and reuse the existing finding if a label is already off the paper.
fn automatic_labels_outside_room(d: &Drawing, sheet: u64, objects: &[SheetObject], outside: &[Finding]) -> Result<Vec<Finding>> {
    let room = Room::on(crate::drawing_view::paper(d, sheet, CHECK)?.as_ref(), CHECK)?;
    let off_paper: HashSet<_> =
        outside.iter().filter(|f| f.object.kind == CheckedKind::ViewLabel).filter_map(|f| ids::decode(&f.object.id)).collect();
    let mut findings = Vec::new();
    // A detail's outline shares the ViewLabel kind but has a boundary of its own.
    for placed in objects.iter().filter(|object| object.kind == ObjectKind::ViewLabel && object.boundary_mm.is_none()) {
        if room.holds(&placed.bounds_mm) || off_paper.contains(&placed.object) {
            continue;
        }
        if d.view(placed.object).and_then(|view| view.label.as_ref()).is_some_and(|label| label.offset.is_none()) {
            findings.push(finding(
                FindingKind::OutsideSheet,
                sheet,
                object(CheckedKind::ViewLabel, placed.object),
                "its automatic position lies outside the drawing space or over the title block".into(),
            ));
        }
    }
    Ok(findings)
}

/// The tables that reach past the drawing space on a side across from the corner they are placed by
/// (#44556): what a table lists sets its size, so it grows over the frame there without being moved.
/// The sides at its corner are where they were put, and may be in the margin. One off the paper
/// has its finding already (`outside`).
fn tables_over_frame(d: &Drawing, sheet: u64, objects: &[SheetObject], outside: &[Finding]) -> Result<Vec<Finding>> {
    let space = Room::on(crate::drawing_view::paper(d, sheet, CHECK)?.as_ref(), CHECK)?.space;
    let off_paper: HashSet<_> = outside.iter().filter(|f| f.object.kind == CheckedKind::Table).filter_map(|f| ids::decode(&f.object.id)).collect();
    let mut findings = Vec::new();
    for placed in objects.iter().filter(|object| matches!(object.kind, ObjectKind::PartsList | ObjectKind::RevisionTable)) {
        let Some(table) = d.tables.iter().find(|table| table.id == placed.object && !off_paper.contains(&table.id)) else { continue };
        let corner = match table.place {
            Place::At(_) => Corner::TopLeft,
            Place::Anchor { corner, .. } => corner,
        };
        let bounds = placed.bounds_mm;
        // Across the frame's line, not beyond it: a table wholly in the margin was put there.
        let below = |low: f64, high: f64, line: f64| low < line - EPS && high > line;
        let above = |low: f64, high: f64, line: f64| low < line && high > line + EPS;
        let sideways = match corner {
            Corner::TopLeft | Corner::BottomLeft => above(bounds.min.x, bounds.max.x, space.max.x),
            Corner::TopRight | Corner::BottomRight => below(bounds.min.x, bounds.max.x, space.min.x),
        };
        let upright = match corner {
            Corner::TopLeft | Corner::TopRight => below(bounds.min.y, bounds.max.y, space.min.y),
            Corner::BottomLeft | Corner::BottomRight => above(bounds.min.y, bounds.max.y, space.max.y),
        };
        if sideways || upright {
            let why = "it reaches past the edge of its sheet's drawing space".into();
            findings.push(finding(FindingKind::OutsideSheet, sheet, object(CheckedKind::Table, placed.object), why));
        }
    }
    Ok(findings)
}

/// What lies outside sheet `sheet` as it is shown (`shown`), in the order of the records named: the
/// one rule for `drawing.check` and for what `drawing.export` and `drawing.print` say of the sheets
/// they write. `cmd` is the command an error names.
pub(super) fn outside_sheet(d: &Drawing, sheet: u64, shown: &SheetScene, cmd: &str) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    // A view belongs where its sheet's Room says, by its boundary as the sheet shows it. Anything
    // else is held to the paper, whose box is display data, as the scene's boxes are: it decides
    // nothing in the model.
    let record = crate::drawing_view::sheet(d, sheet, cmd)?;
    let room = Room::on(d.resolved_sheet(record).map_err(|error| bad(cmd, error.to_string()))?.as_ref(), cmd)?;
    let size = record.sheet.size_mm().map_err(|e| bad(cmd, e.to_string()))?;
    let paper = Aabb2 { min: Vec2::ZERO, max: size }.inflated(EPS);
    let off = |bounds: Aabb2| !(paper.contains(bounds.min) && paper.contains(bounds.max));
    let off_paper = |kind, id| finding(FindingKind::OutsideSheet, sheet, object(kind, id), "it lies off the paper".into());
    for placed in &shown.objects {
        if placed.kind == ObjectKind::View {
            if placed.boundary_mm.is_some_and(|boundary| !room.holds(&boundary)) {
                let why = "it lies outside its sheet's drawing space or over its title block".into();
                out.push(finding(FindingKind::OutsideSheet, sheet, object(CheckedKind::View, placed.object), why));
            }
            continue;
        }
        if let Some(kind) = checked_kind(placed.kind)
            && off(placed.bounds_mm)
        {
            out.push(off_paper(kind, placed.object));
        }
    }
    // Automatic marks are not selectable objects. Check their accepted scene groups directly,
    // naming their owning view once even if several marks cross the paper edge.
    let views: HashSet<_> = shown.views.iter().map(|view| view.view).collect();
    let mut off_marks = HashSet::new();
    for group in &shown.scene.groups {
        if group.kind == ObjectKind::CentreMark && views.contains(&group.object) {
            let bounds = crate::drawing_scene::group_bounds(group, &shown.scene.fonts);
            if !bounds.is_empty() && off(bounds) && off_marks.insert(group.object) {
                out.push(finding(
                    FindingKind::OutsideSheet,
                    sheet,
                    object(CheckedKind::View, group.object),
                    "its automatic centre marks lie off the paper".into(),
                ));
            }
        }
    }
    // By the record each names, as the check lists them; a view's two findings keep their order.
    out.sort_by_cached_key(|f| ids::decode(&f.object.id));
    Ok(out)
}

/// How a finding names a sheet object of `kind`: the one map for every finding on the objects a sheet
/// lists, so a kind added to the sheet is a compile error here, not a refusal at run time. None for
/// a border, title block or provenance mark, which isn't checked as a placed object.
fn checked_kind(kind: ObjectKind) -> Option<CheckedKind> {
    match kind {
        ObjectKind::View => Some(CheckedKind::View),
        ObjectKind::Dimension => Some(CheckedKind::Dimension),
        ObjectKind::CentreLine => Some(CheckedKind::CentreLine),
        ObjectKind::CentreMark => Some(CheckedKind::CentreMark),
        ObjectKind::Sketch => Some(CheckedKind::Sketch),
        ObjectKind::Fill => Some(CheckedKind::Fill),
        // A placed symbol isn't a sheet object: its failures are reported as the scene gives them.
        ObjectKind::PlacedSymbol => None,
        ObjectKind::Note => Some(CheckedKind::Note),
        ObjectKind::ViewLabel => Some(CheckedKind::ViewLabel),
        ObjectKind::Balloon => Some(CheckedKind::Balloon),
        ObjectKind::RevisionTag => Some(CheckedKind::RevisionTag),
        ObjectKind::FeatureFrame => Some(CheckedKind::FeatureFrame),
        ObjectKind::DatumFeature => Some(CheckedKind::DatumFeature),
        ObjectKind::WeldAnnotation => Some(CheckedKind::WeldAnnotation),
        ObjectKind::PartsList | ObjectKind::RevisionTable => Some(CheckedKind::Table),
        ObjectKind::SheetImage => Some(CheckedKind::Image),
        ObjectKind::SheetBorder | ObjectKind::DrawingBorder | ObjectKind::TitleBlock | ObjectKind::Provenance => None,
    }
}

/// A view's finding: one that draws nothing, or that leaves out parts or perforation holes, with why.
fn view_finding(sheet: u64, view: &ViewState) -> Option<Finding> {
    let (kind, why) = match view.status {
        ViewStatus::Drawn => {
            let missed = view.cuts_nothing.then(|| crate::drawing_view::CUT_MISSES.to_owned());
            let left_out = view.left_out.as_ref().map(crate::drawing_scene::ViewOmission::reason);
            (FindingKind::Failed, Some(missed.into_iter().chain(left_out).reduce(|a, b| format!("{a}; {b}"))?))
        }
        ViewStatus::Placeholder(_) => (FindingKind::NothingShown, view.status.reason()),
        ViewStatus::Failed(_) => (FindingKind::Failed, view.status.reason()),
    };
    Some(finding(kind, sheet, object(CheckedKind::View, view.view), why.unwrap_or_default()))
}

/// A detail view whose region holds nothing of its parent is blank on the sheet, with only its label
/// left: the model may have moved out from under it.
fn empty_detail_finding(d: &Drawing, sheet: u64, view: &ViewState, scene: &Scene) -> Option<Finding> {
    let ViewKind::Detail { border, .. } = d.view(view.view)?.kind else { return None };
    let drawn = scene.groups.iter().filter(|group| group.kind == ObjectKind::View && group.object == view.view);
    // With its border, the one item a blank detail still draws is its own outline.
    if view.status != ViewStatus::Drawn || drawn.map(|group| group.items.len()).sum::<usize>() > usize::from(border) {
        return None;
    }
    let why = "the detail's region shows nothing of its parent view: move or resize it onto the part";
    Some(finding(FindingKind::Failed, sheet, object(CheckedKind::View, view.view), why.into()))
}

/// A finding for each body a section view cuts but draws unhatched: on the sheet, only the missing hatch shows it.
fn unhatched_findings(sheet: u64, view: &ViewState) -> impl Iterator<Item = Finding> {
    view.unhatched.iter().map(move |why| finding(FindingKind::Failed, sheet, object(CheckedKind::View, view.view), why.clone()))
}

/// A reference's finding, by where it stands with the model: none when it is found and measured.
/// A table the sheet doesn't draw, a parts list among them: it can't be read or laid out, or its
/// lines would take the sheet past a paper scene's limits. An export still writes the sheet without it.
fn table_finding(sheet: u64, table: &TableState) -> Option<Finding> {
    let why = || table.why.clone().unwrap_or_else(|| "the sheet doesn't draw it".into());
    (!table.drawn).then(|| finding(FindingKind::Failed, sheet, object(CheckedKind::Table, table.table), why()))
}

fn status_finding(sheet: u64, object: CheckedObject, status: Status) -> Option<Finding> {
    let (kind, why) = match status {
        Status::Ok => return None,
        Status::Overridden => (FindingKind::Overridden, "its text is typed over its measured value".into()),
        Status::Ambiguous(_) => (FindingKind::Ambiguous, "its reference finds more than one thing, and none is chosen".into()),
        Status::Suppressed => (FindingKind::Suppressed, "a feature it depends on is suppressed or rolled back".into()),
        Status::Failed(why) => (FindingKind::Failed, why),
        Status::Lost(why, _) => (FindingKind::Lost, why),
        Status::Unmeasurable(why) => (FindingKind::Unmeasurable, why),
    };
    Some(finding(kind, sheet, object, why))
}

/// The balloons, notes and placed symbols in views on `sheets` whose references don't stand with the
/// model: one read of each kind for each state of the assembly the views draw, each body's names
/// worked out once per state. A note or a placement on a sheet reads no model, so it is never read
/// here, and nor is what a held sheet lists out of date (`held`, by id and kind): the sheet shows it
/// as it last was. A placement isn't drawn on paper yet, so no sheet holds one.
fn references(sessions: &mut ViewSessions, d: &Drawing, sheets: &[u64], held: &HashSet<(u64, ObjectKind)>) -> Result<Vec<Finding>> {
    let on = |view: u64| d.view(view).map(|v| v.sheet).filter(|sheet| sheets.contains(sheet));
    let read = |id: u64, kind: ObjectKind| !held.contains(&(id, kind));
    let balloons = d.balloons.iter().filter(|b| read(b.id, ObjectKind::Balloon));
    let balloons: Vec<(u64, u64, u64)> = balloons.filter_map(|b| Some((b.id, b.view, on(b.view)?))).collect();
    let notes = d.notes.iter().filter(|n| read(n.id, ObjectKind::Note));
    let notes: Vec<(u64, u64, u64)> = notes.filter_map(|n| Some((n.id, n.anchor.view()?, on(n.anchor.view()?)?))).collect();
    let placed: Vec<(u64, u64, u64)> = d.placed_symbols.iter().filter_map(|p| Some((p.id, p.anchor.view()?, on(p.anchor.view()?)?))).collect();
    let wanted = |records: &[(u64, u64, u64)]| records.iter().map(|(id, view, _)| (*id, *view)).collect::<Vec<_>>();
    // Each on the session its view draws from (#13048), as the sheet reads its dimensions.
    let read_balloons = sessions.read_on(d, &wanted(&balloons), solidcraft_doc::Document::resolve_balloons).map_err(|e| bad(CHECK, e.to_string()))?;
    let read_notes = sessions.read_on(d, &wanted(&notes), solidcraft_doc::Document::resolve_notes).map_err(|e| bad(CHECK, e.to_string()))?;
    let read_placed = sessions.read_on(d, &wanted(&placed), solidcraft_doc::Document::resolve_placements).map_err(|e| bad(CHECK, e.to_string()))?;
    let balloons = balloons.iter().zip(read_balloons).map(|((id, _, sheet), r)| (*sheet, object(CheckedKind::Balloon, *id), r.status));
    let mut out: Vec<Finding> = balloons.filter_map(|(sheet, object, status)| status_finding(sheet, object, status)).collect();
    // A note's anchor stands as a reference does; each branch that doesn't is a finding of its own, by
    // its number, as a lost branch loses only itself.
    for ((id, _, sheet), r) in notes.iter().zip(read_notes) {
        out.extend(status_finding(*sheet, object(CheckedKind::Note, *id), r.anchor.status));
        for (n, end) in (1..).zip(r.branches) {
            let branch = status_finding(*sheet, object(CheckedKind::Note, *id), end.status);
            out.extend(branch.map(|f| Finding { why: format!("branch {n}: {}", f.why), ..f }));
        }
    }
    let placed = placed.iter().zip(read_placed).map(|((id, _, sheet), end)| (*sheet, object(CheckedKind::Symbol, *id), end.status));
    out.extend(placed.filter_map(|(sheet, object, status)| status_finding(sheet, object, status)));
    Ok(out)
}

/// The feature control frames and datum features in views on `sheets` that need attention: a lost
/// reference, a datum letter no datum feature has, a grammar the standard or pick refuses, a repeated
/// datum letter ([`super::drawing_gdt::attention`]'s reasons, kinds from [`Drawing::gdt_findings`]).
fn gdt(s: &Session, d: &Drawing, sheets: &[u64]) -> Vec<Finding> {
    use solidcraft_doc::drawing::gdt::Attention;
    let on = |view: u64| d.view(view).map(|v| v.sheet).filter(|sheet| sheets.contains(sheet));
    let mut out = Vec::new();
    let frames = d.feature_frames.iter().map(|f| (CheckedKind::FeatureFrame, f.id, f.view, &f.controls));
    let datums = d.datum_features.iter().map(|x| (CheckedKind::DatumFeature, x.id, x.view, &x.controls));
    for (kind, id, view, controls) in frames.chain(datums) {
        let Some(sheet) = on(view) else { continue };
        out.extend(status_finding(sheet, object(kind, id), s.doc.resolve_controls(&s.model, d, controls).0));
    }
    for found in d.gdt_findings() {
        let (kind, checked, id, why) = match found {
            Attention::MissingDatum { frame, letters } => {
                (FindingKind::MissingDatum, CheckedKind::FeatureFrame, frame, format!("no datum feature on the drawing is lettered {letters}"))
            }
            Attention::InvalidFrame { frame, why } => (FindingKind::InvalidFrame, CheckedKind::FeatureFrame, frame, why),
            Attention::DuplicateDatum { datum, letters } => {
                (FindingKind::DuplicateDatum, CheckedKind::DatumFeature, datum, format!("another datum feature is lettered {letters} too"))
            }
        };
        let view = d.feature_frame(id).map(|f| f.view).or_else(|| d.datum_feature(id).map(|x| x.view));
        if let Some(sheet) = view.and_then(on) {
            out.push(finding(kind, sheet, object(checked, id), why));
        }
    }
    out
}

/// The cells of `sheet`'s title block whose text, as `cells` gives it, is too long for them, their label's too.
fn overfull(d: &Drawing, sheet: &Sheet, cells: &[CellText]) -> BTreeSet<String> {
    // A block with no layout is a drawing's own error, which `Drawing::validate` names.
    let Some((block, placed)) = sheet.title_block.as_ref().zip(d.sheet_title_block_layout(sheet).ok().flatten()) else { return BTreeSet::new() };
    let laid = title_block_text::lay(block, &placed, &PaperFonts::new(&d.font, &d.language, true), cells, &d.language, d.dates, d.prints_as_saved);
    laid.notes.into_iter().filter(|(_, note)| matches!(note, Note::Fit(Warning::Clipped | Warning::TooLong))).map(|(cell, _)| cell).collect()
}

/// Why a mass is empty, by the bodies that have no material to weigh them by: nothing when each has one.
pub(super) fn no_material(unmade: &Unmade) -> Option<String> {
    let body = |(body, material): &(String, Option<String>)| match material {
        Some(material) => format!("{body} (its {material} isn't in the design or has no density)"),
        None => body.clone(),
    };
    let named: Vec<String> = unmade.bodies.iter().map(body).collect();
    let more = if unmade.more > 0 { format!(" and {} more", unmade.more) } else { String::new() };
    (!named.is_empty()).then(|| format!("no usable material on {}{more}", named.join(", ")))
}

/// The parts lists on `sheets` that show masses or materials and leave some out, each once: the first row that
/// does, and the bodies in it. Only what the sheet shows is asked: a row its filter leaves out, a column that
/// isn't printed and a cell typed over have nothing missing.
fn lists_without_material(s: &Session, d: &Drawing, sheets: &[u64], tree: &mut Tree<'_>) -> Vec<Finding> {
    if d.prints_as_saved {
        return Vec::new();
    }
    let mut out = Vec::new();
    for table in d.tables.iter().filter(|table| sheets.contains(&table.sheet)) {
        let Kind::PartsList(list) = &table.kind else { continue };
        let printing = |field: &str| -> Vec<&str> {
            let reads = |column: &&Column| column.content.0.iter().any(|part| matches!(part, Part::Field { key, .. } if key == field));
            table.table.columns.iter().filter(|column| column.printed).filter(reads).map(|column| column.name.as_str()).collect()
        };
        let asked = ["mass", "material"].map(|field| (field, printing(field)));
        if asked.iter().all(|(_, columns)| columns.is_empty()) || !s.drawn(d, list.of.source).is_ok_and(|on| std::ptr::eq(on, s)) {
            continue;
        }
        let Ok((rows, listed)) = parts_of(s, d, (table, list), tree) else { continue };
        let Ok(shown) = table.table.rows_shown(&rows) else { continue };
        let shown: HashSet<&str> = shown.into_iter().map(|row| row.key.as_str()).collect();
        let typed: HashSet<(&str, &str)> = table.table.overrides.iter().map(|over| (over.row.as_str(), over.column.as_str())).collect();
        let deep = listed.rows_deep();
        let mut missing = |field: &str, columns: &[&str]| {
            rows.iter().zip(&deep).find_map(|(row, (_, of))| {
                let empty = row.fields.get(field).is_none_or(String::is_empty)
                    && shown.contains(row.key.as_str())
                    && columns.iter().any(|column| !typed.contains(&(row.key.as_str(), *column)));
                if empty { no_material(&tree.unmade_in_row(of)) } else { None }
            })
        };
        if let Some((field, why)) = asked.iter().find_map(|(field, columns)| Some((field, missing(field, columns)?))) {
            let why = format!("a row's {field} has no value: {why}");
            out.push(Finding {
                field: Some(format!("row.{field}")),
                ..finding(FindingKind::EmptyField, table.sheet, object(CheckedKind::Table, table.id), why)
            });
        }
    }
    out
}

/// The masses, materials and quantities a sheet prints from the design in one place: a title block's
/// cell, or a parts list's row.
struct Printed {
    object: CheckedObject,
    /// The cell's name, or the row's key.
    place: String,
    /// What a row gathers its parts by ([`gathered_by`]).
    part: Option<String>,
    /// A row's item and its name.
    item: Option<String>,
    name: String,
    /// A row's mass, also where no printed column has it: a filter reads every column.
    mass: String,
    /// Each field with its text, and whether text typed over it hides that.
    values: Vec<(&'static str, String, bool)>,
}

/// What each of `rows` and the rows under it, in the order of [`bom::Bom::rows_deep`],
/// gathers its parts by: a part number where the list gathers by those (`by_number`, and `under` for the
/// rows under them), else its definition. A row's key names its lowest definition, which another
/// configuration can leave out while the row stays.
fn gathered_by(rows: &[bom::Row], by_number: bool, under: bool, above: &str, out: &mut Vec<String>) {
    for row in rows {
        let part = match row.components.first() {
            Some(definition) if !by_number || row.part_number.is_empty() => format!("{above}/{definition}:{:?}", row.bom_type),
            _ => format!("{above}/{:?}:{:?}", row.part_number, row.bom_type),
        };
        out.push(part.clone());
        gathered_by(&row.children, under, under, &part, out);
    }
}

/// What the title block of sheet `at` prints of masses and materials, and its parts lists of
/// quantities, masses and materials, as they are in `from`'s design: each cell, and each row of a list
/// in its order. With its modelled threads left `uncut`, a list has its rows whatever their mass, as a
/// filter for that ([`is_of_mass`]) would pick other rows than it does with them cut.
fn printed(from: &Session, d: &Drawing, at: usize, uncut: bool) -> Vec<Printed> {
    let Some(sheet) = d.sheets.get(at) else { return Vec::new() };
    let state = from.model.state();
    let mut tree = Tree::new(&from.doc, &state);
    let mut out = Vec::new();
    title_block_text::shown_with(from, &mut tree, d, at, |cell, content, _| {
        let reads = |field: &&str| content.0.iter().any(|part| matches!(part, Part::Field { source: Source::Component, key, .. } if key == *field));
        if let Some(field) = ["mass", "material"].into_iter().find(reads) {
            let typed = cell.replaced.is_some();
            let values = vec![(field, cell.replaced.unwrap_or(cell.text), typed)];
            out.push(Printed {
                object: object(CheckedKind::TitleBlock, sheet.id),
                place: cell.name,
                part: None,
                item: None,
                name: String::new(),
                mass: String::new(),
                values,
            });
        }
    });
    for table in d.tables.iter().filter(|table| table.sheet == sheet.id) {
        let Kind::PartsList(list) = &table.kind else { continue };
        if !from.drawn(d, list.of.source).is_ok_and(|on| std::ptr::eq(on, from)) {
            continue;
        }
        let Ok((rows, listed)) = parts_of(from, d, (table, list), &mut tree) else { continue };
        let any_mass = uncut.then(|| {
            let mut any_mass = table.table.clone();
            any_mass.filter.text.retain(|filter| !is_of_mass(&table.table, filter));
            any_mass
        });
        let Ok(shown) = any_mass.as_ref().unwrap_or(&table.table).rows_shown(&rows) else { continue };
        let by_number = list.group == bom::Group::PartNumber;
        let mut parts = Vec::with_capacity(rows.len());
        gathered_by(&listed.rows, by_number, by_number || list.view != bom::View::AllLevels, "", &mut parts);
        // The rows after the list's own are press-in hardware, whose keys name the part itself.
        let parts: HashMap<&str, String> = rows.iter().map(|row| row.key.as_str()).zip(parts).collect();
        let typed: HashSet<(&str, &str)> = table.table.overrides.iter().map(|over| (over.row.as_str(), over.column.as_str())).collect();
        let fields = ["quantity", "count", "mass", "material"].map(|field| {
            let reads = |column: &&Column| column.content.0.iter().any(|part| matches!(part, Part::Field { key, .. } if key == field));
            let columns = table.table.columns.iter().filter(|column| column.printed).filter(reads).map(|column| column.name.as_str());
            (field, columns.collect::<Vec<_>>())
        });
        for row in shown {
            let text = |field: &str| row.fields.get(field).cloned().unwrap_or_default();
            let hidden = |columns: &[&str]| columns.iter().all(|column| typed.contains(&(row.key.as_str(), *column)));
            let printed = fields.iter().filter(|(_, columns)| !columns.is_empty());
            out.push(Printed {
                object: object(CheckedKind::Table, table.id),
                place: row.key.clone(),
                part: parts.get(row.key.as_str()).cloned(),
                item: row.fields.get("item").cloned(),
                name: text("name"),
                mass: text("mass"),
                values: printed.map(|(field, columns)| (*field, text(field), hidden(columns))).collect(),
            });
        }
    }
    out
}

/// What [`other_configuration`] finds on `sheets`, the pages `drawing.export` or `drawing.print`
/// writes: as `drawing.check` lists it, in page order, then by the record each names. Only a sheet
/// whose every view shows another configuration makes copies of the design to compare with, one for
/// each and, where views show one only with thread symbols, one of the design itself, and one with the
/// threads cut where only that says what it prints; a sheet of the active configuration evaluates nothing
/// here.
pub(super) fn other_configuration_on(s: &Session, d: &Drawing, sheets: &[u64]) -> Vec<Finding> {
    let mut found = other_configuration(s, &mut ViewSessions::new(s), d, sheets);
    in_order(&mut found, sheets);
    found
}

/// Where each of `now` is in `there`, what the same sheet prints in another configuration: at the same
/// cell or row, else at the row of the same part ([`Printed::part`]) that is no other's.
fn found_in(now: &[Printed], there: &[Printed]) -> Vec<Option<usize>> {
    let places: HashMap<(&str, &str), usize> = there.iter().enumerate().map(|(i, p)| ((p.object.id.as_str(), p.place.as_str()), i)).collect();
    let mut found: Vec<Option<usize>> = now.iter().map(|p| places.get(&(p.object.id.as_str(), p.place.as_str())).copied()).collect();
    let taken: HashSet<usize> = found.iter().flatten().copied().collect();
    let mut parts: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, p) in there.iter().enumerate().rev().filter(|(i, _)| !taken.contains(i)) {
        if let Some(part) = &p.part {
            parts.entry((p.object.id.as_str(), part.as_str())).or_default().push(i);
        }
    }
    for (p, at) in now.iter().zip(&mut found).filter(|(_, at)| at.is_none()) {
        *at = p.part.as_ref().and_then(|part| parts.get_mut(&(p.object.id.as_str(), part.as_str()))?.pop());
    }
    found
}

/// Whether `filter` picks the rows of `table` by the text of a column with a mass in it.
fn is_of_mass(table: &Table, filter: &TextFilter) -> bool {
    let reads = |column: &Column| column.content.0.iter().any(|part| matches!(part, Part::Field { key, .. } if key == "mass"));
    !filter.contains.is_empty() && table.columns.iter().any(|column| column.name == filter.column && reads(column))
}

/// The threads the bodies of `from`'s design have, each by what its groove takes from a mass: where it is on
/// its body isn't told. Each counts as often as its part is placed: a configuration can leave the part out, and
/// the part keeps its threads. `from` has its modelled threads as symbols, which are listed as cosmetic ones are,
/// so the features that cut one are listed too, each with the length its thread fades out over.
fn threads_of(from: &Session) -> Vec<String> {
    let state = from.model.state();
    let mut placements: HashMap<u64, usize> = HashMap::new();
    for (part, ..) in from.doc.placements_as_designed() {
        *placements.entry(part).or_default() += 1;
    }
    let bodies = state.bodies.iter().zip(from.doc.model_body_components(&state));
    let placed: HashMap<&str, usize> = bodies.map(|(body, part)| (body.name.as_str(), placements.get(&part).copied().unwrap_or_default())).collect();
    let one = |t: &ThreadInfo| {
        let times = placed.get(t.body.as_str());
        let sizes = [t.major_diameter, t.radius, t.pitch, (t.end - t.start).abs()].map(|mm| format!("{mm:.6}"));
        format!("{times:?} {:?} {} {:?} {} {} {sizes:?}", t.body, t.designation, t.class, t.internal, t.starts)
    };
    let values = from.doc.param_values().0;
    let cut = from.doc.features.iter().filter(|f| !f.suppressed).filter_map(|f| match &f.kind {
        FeatureKind::Thread { modeled: true, ease_out, .. } | FeatureKind::Hole { modeled: true, ease_out, .. } => {
            let fades = match ease_out {
                Some(ThreadRunout::Length { length }) => Document::eval_in(&values, length.as_str(), ValueKind::Length).ok(),
                _ => None,
            };
            Some(format!("{} {fades:?}", f.id))
        }
        _ => None,
    });
    let mut threads: Vec<String> = state.threads.iter().map(one).chain(cut).collect();
    threads.sort_unstable();
    threads
}

/// Whether a title block or a parts list has the same masses in `a` as in `b`, those with text typed over
/// them left out.
fn same_masses(a: &[Printed], b: &[Printed]) -> bool {
    let masses = |printed: &[Printed]| {
        let mut of: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for place in printed {
            for (_, text, _) in place.values.iter().filter(|(field, _, typed)| *field == "mass" && !typed) {
                of.entry(place.object.id.clone()).or_default().push(text.clone());
            }
        }
        of.values_mut().for_each(|masses| masses.sort_unstable());
        of
    };
    let b = masses(b);
    masses(a).iter().any(|(object, masses)| b.get(object) == Some(masses))
}

/// What each row of the parts list `list` in `printed` gathers its parts by, with its mass: what a filter for the
/// mass picks its rows from.
fn rows_of<'a>(printed: &'a [Printed], list: &str) -> Vec<(&'a str, &'a str)> {
    let rows = printed.iter().filter(|row| row.object.id == list);
    let mut rows: Vec<(&str, &str)> = rows.map(|row| (row.part.as_deref().unwrap_or(&row.place), row.mass.as_str())).collect();
    rows.sort_unstable();
    rows
}

/// What the title blocks and parts lists on `sheets` print of the design as it is while every view on
/// the sheet shows another configuration (#43638), where the number is none of those the views show:
/// each cell, and each list once, by its first such row. A sheet with no view, or with one of the active
/// configuration, or of a configuration the design can't be put in (its view says so), has none.
///
/// A configuration whose views all draw its modelled threads as symbols is read as they draw it, with no
/// thread cut: cutting them can take a hundred times as long as the sheet does. Its masses are those of
/// uncut threads, so they are compared with the design's own read the same way, and are told to be
/// different, not given. Threads change no quantity and no material. A configuration that suppresses every
/// modelled thread has nothing uncut: its masses are the ones it prints, and are given. One with other threads
/// than the design's that has the same masses while they are uncut is read with them cut. So is one with other
/// threads, parts or masses where a list picks its rows by their mass, as only the cut ones say which it has.
fn other_configuration(s: &Session, sessions: &mut ViewSessions, d: &Drawing, sheets: &[u64]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (at, sheet) in d.sheets.iter().enumerate().filter(|(_, sheet)| sheets.contains(&sheet.id)) {
        // Each configuration its views show, by its row and whether its threads are symbols; none where one shows the
        // design's own. A position only moves parts, so its copy is read as it is; a motion study can
        // change the model itself, so a view of one is read without it. Where the design as it is has no
        // modelled thread, a configuration's are read cut: uncut, they would weigh what the design does (#46919).
        let views = d.views.iter().filter(|view| view.sheet == sheet.id);
        let shown: Option<BTreeSet<(u64, bool)>> = views
            .map(|view| {
                let mut view = d.resolve_view(view.id).ok()?;
                view.thread_symbols.value &= s.doc.has_modelled_threads();
                let choice = sessions.choice(&view);
                // (the copy read is the configuration's alone, with its parts in place: an exploded view only moves
                // them too, so no copy is made for that or for a position)
                Some((choice.row()?, choice.thread_symbols()))
            })
            .collect();
        let Some(shown) = shown.filter(|shown| !shown.is_empty()) else { continue };
        let rows: BTreeSet<u64> = shown.iter().map(|(row, _)| *row).collect();
        let now = printed(s, d, at, false);
        if now.is_empty() && !d.tables.iter().any(|table| table.sheet == sheet.id) {
            continue;
        }
        // What the sheet prints in each, and whether that is with threads left uncut: where a view has
        // them cut they are read so, unless that copy can't be made, whichever view is first.
        let mut there: Vec<(Vec<Printed>, bool)> = rows
            .iter()
            .map_while(|row| {
                [false, true].into_iter().filter(|symbols| shown.contains(&(*row, *symbols))).find_map(|symbols| {
                    let (from, _) = sessions.drawing(&Choice::placed(Some(*row), symbols)).ok()?;
                    let uncut = symbols && from.doc.has_modelled_threads();
                    Some((printed(from, d, at, uncut), uncut))
                })
            })
            .collect();
        if there.len() < rows.len() {
            continue;
        }
        // The lists that pick their rows by their mass.
        let by_mass = |table: &Table| table.filter.text.iter().any(|filter| is_of_mass(table, filter));
        let tables = d.tables.iter().filter(|table| table.sheet == sheet.id && by_mass(&table.table));
        let picked: HashSet<String> = tables.map(|table| ids::encode(table.id)).collect();
        // The design's own with no thread cut either, for the masses read so.
        let weighs = now.iter().any(|place| place.values.iter().any(|(field, _, typed)| *field == "mass" && !typed));
        let mut uncut: Vec<Printed> = Vec::new();
        if (weighs || !picked.is_empty())
            && there.iter().any(|(_, symbols)| *symbols)
            && let Ok((own, _)) = sessions.drawing(&Choice::placed(None, true))
        {
            uncut = printed(own, d, at, true);
            let threads = threads_of(own);
            // With one of two threads suppressed, or a shorter one, a configuration has the design's masses while
            // they are uncut. Only there it is read with them cut, which takes as long as cutting them does, and
            // where a list picks its rows by their mass and the configuration has other parts, masses or threads.
            for (row, read) in rows.iter().zip(&mut there).filter(|(_, (_, symbols))| *symbols) {
                let others = sessions.drawing(&Choice::placed(Some(*row), true)).is_ok_and(|(from, _)| threads_of(from) != threads);
                let picks = !picked.is_empty() && (others || picked.iter().any(|list| rows_of(&read.0, list) != rows_of(&uncut, list)));
                if (picks || (others && same_masses(&read.0, &uncut)))
                    && let Ok((from, _)) = sessions.drawing(&Choice::placed(Some(*row), false))
                {
                    *read = (printed(from, d, at, false), false);
                }
            }
        }
        let found: Vec<Vec<Option<usize>>> = there.iter().map(|(there, _)| found_in(&now, there)).collect();
        let found_uncut = found_in(&now, &uncut);
        let names: Vec<String> =
            rows.iter().map(|row| s.doc.configs.row(RowKey::Id(*row)).map_or_else(String::new, |row| format!("`{}`", row.name))).collect();
        let (show, activate) = match names.as_slice() {
            [one] => (format!("every view on the sheet shows {one}"), format!("activate {one}")),
            _ => (format!("the views on the sheet show {}", names.join(", ")), "activate the configuration this sheet is of".to_string()),
        };
        let active = match s.doc.configs.active_row().filter(|_| sessions.matches()) {
            Some(row) => format!("the active configuration `{}`", row.name),
            None => "the design as it is now".to_string(),
        };
        let advice = format!("{activate} before the drawing is printed or exported, or show in the views what is active");
        // Each list's finding so far, with the place of its row: a list is told of by its first. A row
        // `n` it has is at (n + 1, 0), one it lacks after that row at (n + 1, 1), and at (0, 0) before all.
        let mut lists: BTreeMap<String, ((usize, usize), Finding)> = BTreeMap::new();
        for (n, place) in now.iter().enumerate() {
            let others: Vec<Option<&Printed>> =
                there.iter().zip(&found).map(|((there, _), found)| found.get(n).copied().flatten().and_then(|i| there.get(i))).collect();
            let own = found_uncut.get(n).copied().flatten().and_then(|i| uncut.get(i));
            let text_in = |other: Option<&&Printed>, field: &str| other?.values.iter().find(|(f, ..)| *f == field).map(|(_, text, _)| text.clone());
            let differing = place.values.iter().filter(|(_, _, typed)| !typed).find_map(|(field, text, _)| {
                // For each configuration, whether it has the same, and what the finding says it has.
                let each = others.iter().zip(&there).map(|(other, (_, symbols))| {
                    let other = text_in(other.as_ref(), field);
                    if *symbols && *field == "mass" {
                        // One that can't be compared isn't told of.
                        let own = text_in(own.as_ref(), field);
                        (other.is_some() && (own.is_none() || other == own), other.map(|_| "different".to_string()))
                    } else {
                        (other.as_ref() == Some(text), other.map(|other| format!("\"{other}\"")))
                    }
                });
                let (same, texts): (Vec<bool>, Vec<Option<String>>) = each.unzip();
                (!same.contains(&true)).then_some((*field, text, texts))
            });
            let Some((field, text, texts)) = differing else { continue };
            let row = place.item.as_ref().map_or_else(String::new, |item| format!(" in row {item}"));
            let differs = match texts.as_slice() {
                [Some(text)] => format!("where it is {text}"),
                [None] => "where the list has no such row".to_string(),
                _ => {
                    let each = texts.iter().zip(&names).map(|(text, name)| match text {
                        Some(text) => format!("{text} in {name}"),
                        None => format!("no such row in {name}"),
                    });
                    format!("where it is {}", each.collect::<Vec<_>>().join(", "))
                }
            };
            let why = format!("its {field}{row} is \"{text}\", from {active}, but {show}, {differs}: {advice}");
            let told = finding(FindingKind::OtherConfiguration, sheet.id, place.object.clone(), why);
            if place.object.kind == CheckedKind::Table {
                lists.entry(place.object.id.clone()).or_insert(((n + 1, 0), Finding { item: place.item.clone(), ..told }));
            } else {
                out.push(Finding { cell: Some(place.place.clone()), ..told });
            }
        }
        // A row every configuration shown has, and the list doesn't: the active one leaves its part
        // out. Its place is after the row before it there. One still read with its threads uncut has every row of a
        // list picked by mass, also those the list leaves out for it, in the design as there.
        let mut missing = there.iter().zip(&found).map(|((there, symbols), found)| {
            let at: HashMap<usize, usize> = found.iter().enumerate().filter_map(|(n, i)| Some(((*i)?, n))).collect();
            let mut before: Option<usize> = None;
            let mut rows = Vec::new();
            for (i, row) in there.iter().enumerate().filter(|(_, row)| row.object.kind == CheckedKind::Table) {
                match at.get(&i) {
                    Some(n) => before = Some(*n),
                    None if *symbols && picked.contains(&row.object.id) => {}
                    None => rows.push((before, row)),
                }
            }
            rows
        });
        let first = missing.next().unwrap_or_default();
        let rest: Vec<_> = missing.collect();
        let is = |a: &Printed, b: &Printed| a.object.id == b.object.id && (a.place == b.place || a.part.is_some() && a.part == b.part);
        for (before, row) in first {
            let place = before.filter(|n| now.get(*n).is_some_and(|before| before.object.id == row.object.id)).map_or((0, 0), |n| (n + 1, 1));
            if lists.get(&row.object.id).is_some_and(|(told, _)| *told <= place)
                || !rest.iter().all(|rows| rows.iter().any(|(_, other)| is(row, other)))
            {
                continue;
            }
            let why = format!("it has no row for `{}`, which is in the views: it lists {active}, but {show}: {advice}", row.name);
            let told = finding(FindingKind::OtherConfiguration, sheet.id, row.object.clone(), why);
            lists.insert(row.object.id.clone(), (place, told));
        }
        out.extend(lists.into_values().map(|(_, told)| told));
    }
    out
}

/// The weld annotations in views on `sheets` whose model reference is lost, ambiguous or suppressed.
fn weld(s: &Session, d: &Drawing, sheets: &[u64]) -> Vec<Finding> {
    let on = |view: u64| d.view(view).map(|v| v.sheet).filter(|sheet| sheets.contains(sheet));
    d.weld_annotations
        .iter()
        .filter_map(|w| {
            let sheet = on(w.view)?;
            status_finding(sheet, object(CheckedKind::WeldAnnotation, w.id), s.doc.resolve_weld(&s.model, d, w).0)
        })
        .collect()
}

/// The title block fields on `sheets` with no value, the cells whose typed text hides one or whose text
/// is too long for them ([`overfull`]), the placed symbols' fields with no value, and the rows of their parts lists that no balloon points
/// at: one tree for the drawing, so each component is weighed and listed once.
fn fields_and_rows(s: &Session, d: &Drawing, sheets: &[u64]) -> Vec<Finding> {
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    let mut out = Vec::new();
    for (at, sheet) in d.sheets.iter().enumerate().filter(|(_, sheet)| sheets.contains(&sheet.id)) {
        let mut cells = Vec::new();
        let no_material = no_material(&title_block_text::unmade_on(s, &mut tree, d, at));
        title_block_text::shown_with(s, &mut tree, d, at, |cell, content, values| {
            let block = object(CheckedKind::TitleBlock, sheet.id);
            cells.push(cell.clone());
            match cell.replaced {
                // Typed text over an empty value fills the cell: nothing is hidden.
                Some(hidden) if !hidden.is_empty() => {
                    let why = format!("its typed text \"{}\" hides its value \"{hidden}\"", cell.text);
                    out.push(Finding { cell: Some(cell.name), ..finding(FindingKind::Overridden, sheet.id, block, why) });
                }
                Some(_) => {}
                // Read only here: the sheet itself never needs them.
                None => out.extend(values.empty_fields(content).into_iter().map(|field| {
                    let made = ["component.mass", "component.material"].contains(&field.as_str());
                    let why = match no_material.as_ref().filter(|_| made) {
                        Some(why) => format!("{field} has no value: {why}"),
                        None => format!("{field} has no value"),
                    };
                    Finding { cell: Some(cell.name.clone()), field: Some(field), ..finding(FindingKind::EmptyField, sheet.id, block.clone(), why) }
                })),
            }
        });
        for name in overfull(d, sheet, &cells) {
            let block = object(CheckedKind::TitleBlock, sheet.id);
            let why = "its text is too long for the cell: shorten it, or make the cell larger".into();
            out.push(Finding { cell: Some(name), ..finding(FindingKind::TextTooLong, sheet.id, block, why) });
        }
    }
    // A placement's texts read their sheet's fields as a note's do, and its prompts from its answers:
    // each field with no value once, however many of its texts read it.
    for placed in d.placed_symbols.iter() {
        let Some(at) = d.sheet_of(&placed.anchor) else { continue };
        let Some(sheet) = d.sheets.get(at).map(|sheet| sheet.id).filter(|sheet| sheets.contains(sheet)) else { continue };
        let Some(symbol) = d.symbols.by_id(placed.symbol) else { continue };
        let empty = title_block_text::with_values(s, &mut tree, d, at, symbol.texts(), |values| {
            let values = Values { answers: Some(&placed.answers), ..*values };
            symbol.texts().flat_map(|content| values.empty_fields(content)).collect::<BTreeSet<_>>()
        });
        for field in empty {
            let why = format!("{field} has no value");
            out.push(Finding { field: Some(field), ..finding(FindingKind::EmptyField, sheet, object(CheckedKind::Symbol, placed.id), why) });
        }
    }
    out.extend(lists_without_material(s, d, sheets, &mut tree));
    // A parts list that can't be made has no rows to count.
    for (table, rows) in super::drawing::ballooned(s, d, &mut tree) {
        let Some(sheet) = d.tables.by_id(table).map(|t| t.sheet).filter(|sheet| sheets.contains(sheet)) else { continue };
        for (item, _) in rows.into_iter().flatten().filter(|(_, balloons)| *balloons == 0) {
            let why = format!("no balloon points at row {item}");
            out.push(Finding { item: Some(item), ..finding(FindingKind::NotBallooned, sheet, object(CheckedKind::Table, table), why) });
        }
    }
    out
}

/// Each feature of the design, in timeline order, and whether the dimensions and notes on `sheets`
/// point at a face it made ([`coverage::of`]), with what the views on them draw (`drawn`).
fn feature_coverage(s: &Session, d: &Drawing, sheets: &[u64], drawn: &coverage::Drawn) -> Vec<Coverage> {
    let on = |view: u64| d.view(view).is_some_and(|v| sheets.contains(&v.sheet));
    let dimensions = d.dimensions.iter().filter(|dim| on(dim.view));
    let dimensions = dimensions.map(|dim| (object(CheckedKind::Dimension, dim.id), dim.kind.references()));
    let notes = d.notes.iter().filter(|n| n.anchor.view().is_some_and(on));
    let notes = notes.map(|n| (object(CheckedKind::Note, n.id), n.references().collect()));
    let state = |state: coverage::State| match state {
        coverage::State::Covered => CoverageState::Covered,
        coverage::State::NotCovered => CoverageState::NotCovered,
        coverage::State::Unknown => CoverageState::Unknown,
        coverage::State::NotApplicable => CoverageState::NotApplicable,
    };
    let features = coverage::of(&s.doc, dimensions.chain(notes), drawn).into_iter();
    features.map(|f| Coverage { feature: f.feature, name: f.name, state: state(f.state), by: f.by, why: f.why.map(str::to_string) }).collect()
}

/// What the views in `shown` draw, as the sheet shows it, each body once however many views and
/// sheets draw it ([`first_read`]). A view that draws no lines draws nothing here; its finding says
/// why.
fn add_drawn(drawn: &mut coverage::Drawn, seen: &mut Vec<(Arc<ModelState>, HashSet<usize>)>, shown: &SheetScene) {
    for (state, shown) in shown.bodies_drawn() {
        if first_read(seen, state, shown.index)
            && let Some(body) = state.bodies.get(shown.index)
        {
            drawn.body(body, shown.reference);
        }
    }
}

/// Whether body `index` of `state` is read for the first time, by the bodies `seen` read of each
/// world state. A state is told by its identity, so each is held here: none freed while it is
/// compared can lend its address to another. What is read never depends on this, only how often.
fn first_read(seen: &mut Vec<(Arc<ModelState>, HashSet<usize>)>, state: &Arc<ModelState>, index: usize) -> bool {
    let at = seen.iter().position(|(held, _)| Arc::ptr_eq(held, state)).unwrap_or_else(|| {
        seen.push((state.clone(), HashSet::new()));
        seen.len() - 1
    });
    seen.get_mut(at).is_some_and(|(_, read)| read.insert(index))
}

#[cfg(test)]
#[path = "drawing_check_tests.rs"]
mod tests;
