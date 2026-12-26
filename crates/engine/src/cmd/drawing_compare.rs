//! `drawing.compare` (#39285): a sheet of the open drawing against an older one, from the design's own
//! file or another, with every change named. Both sheets are drawn as their designs draw them, and
//! [`solidcraft_geom::paper::compare`] tells what differs. The older design is read into a session of
//! its own, so its file stays as it is and it never joins the open one, and nothing here makes an undo
//! step.
//!
//! What one of the two can't draw, or neither, is never a change: it is listed as not compared, with
//! its reason ([`known`]). A design with features that don't rebuild draws its views without their
//! bodies, so none of its views is compared unless the other design fails the same way: the same
//! features, each for the same cause.

use std::cell::Cell;
use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status as ReferenceStatus;
use solidcraft_doc::drawing::table::Kind as TableKind;
use solidcraft_doc::{FeatureResult, ids};
use solidcraft_geom::drawing_sheet::SheetSize;
use solidcraft_geom::paper::compare::{Change, Known, Sheet, State, Uncompared, Why, Work, compare};
use solidcraft_geom::paper::{ObjectKind, Picture};

use super::CommandSpec;
use super::compare::within_time;
use crate::drawing_picture::ViewPictures;
use crate::drawing_scene::{FillStatus, SheetScene, SketchStatus, Status};
use crate::params::bad;
use crate::schema::drawing_compare::{
    ChangeCounts, ChangeState, CompareParams, CompareResult, ComparedSheet, NotCompared, OlderSheetParams, SheetChange, SheetTextChange,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const COMPARE: &str = "drawing.compare";
const CONTRACT: TypedContract<CompareParams> = TypedContract::new();

/// How far apart on paper two lines still are the same one, well under any line's width.
const TOLERANCE_MM: f64 = 0.02;
/// How long the older design may take to rebuild, to draw its sheet and to mesh the bodies its shaded
/// pictures show.
const TIME_LIMIT: Duration = Duration::from_secs(120);
#[cfg(test)]
thread_local! {
    /// What [`TIME_LIMIT`] leaves for the pictures on this thread, for tests (`None`: what it does).
    pub(super) static TEST_LEFT: Cell<Option<Duration>> = const { Cell::new(None) };
}
/// What comparing the two sheets may cost: a few seconds.
const MAX_WORK: u64 = 400_000_000;
const MAX_CHANGES: usize = 1000;
const MAX_TEXTS: usize = 100;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(COMPARE, "Compare Sheets", crate::checked!("drawing.compare", run))
    .icon("inspect")
    .in_drawing()
    .noundo()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CompareResult>)
    .params("sheet?: the newer sheet, one of the open drawing, by id or name (default: its one sheet); with?: {path?: a design file or a .scdwg drawing file (default: the open design's own file, so its last saved state), drawing?: the drawing in it, by id or name (default: the open drawing as that file has it, else the one of its name, else its one drawing), sheet?: by id or name (default: the newer sheet as that drawing has it, else the one of its name, else its one sheet)}: the older sheet; tolerance_mm?: how far apart on paper two lines or texts still are in the same place (0.001 to 1, default 0.02) → {identical: nothing differs and all of both sheets was compared, counts: {changed, added, removed, moved}, changes: [{kind: as drawing.scene names its groups (view, dimension, note, title_block, …), state: changed|added|removed|moved, object: its id, view?, view_number?: its place among the sheet's views from 1, was?, is?: what it said and says, at_mm?: where to look for it, moved_mm?, moved_by_mm?, lines_removed?, lines_added?, lines_restyled?: whole lines, however they are cut into pieces (a circle is one), centre_marks_removed?, centre_marks_added?: a view's automatic ones, texts?: [{was?, is?, at_mm}], the texts of a table or title block that differ (`was` like `is`: in another font or size, or a little off), texts_left_out?, picture_changed?}], each object once, at most 1000, changes_left_out?, not_compared: [{kind, object, view?, view_number?, why}], notes?: such as that the sheets have different sizes, older, newer: {path?, drawing, drawing_name, sheet, sheet_name, size_mm}}. What changed on a sheet since an older revision. Objects are paired by id, as two states of one drawing keep them; two drawings that share no id are paired by kind, then by equal text or look, then by place. What an object says is compared first, then where it stands, then its lines: a dimension with another value is changed, one that only stands elsewhere is moved, and one that went along with its view is neither. A view that moved as a whole is one move, and its lines are compared after it. A line cut into other pieces is no change. What one of the two sheets can't draw, or neither, is in not_compared with its reason, never among the changes, and so is a shaded picture that isn't provably the same. Read-only: the older file is not opened, changed or added to the design, and there is no undo step. A deferred drawing is compared as it shows the model.")];

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CompareParams = crate::schema::read(COMPARE, p)?;
    let tolerance = request.tolerance_mm.unwrap_or(TOLERANCE_MM);
    if !(0.001..=1.0).contains(&tolerance) {
        return Err(bad(COMPARE, "`tolerance_mm` is from 0.001 to 1"));
    }
    let d = s.drawing(COMPARE)?.clone();
    let sheet = match &request.sheet {
        Some(named) => crate::drawing_scene::sheet_id(&d, named, COMPARE)?,
        None => only_sheet(&d, "`sheet`")?,
    };
    let with = request.with.unwrap_or_default();
    let started = web_time::Instant::now();
    let (older, late) = within_time(TIME_LIMIT, || Older::read(s, &d, sheet, &with));
    if late {
        // Stopped part way it may have left bodies out: no answer rather than a wrong one.
        return Err(too_long());
    }
    let left = TIME_LIMIT.saturating_sub(started.elapsed());
    #[cfg(test)]
    let left = TEST_LEFT.get().unwrap_or(left);
    let older = older?;
    let shown = crate::drawing_scene::as_shown(s, &d, sheet)?;
    let newer = Side { s, d: &d, sheet, shown: &shown };
    let reply = differences(&older, &newer, tolerance, left)?;
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The refusal of an older sheet that isn't drawn within [`TIME_LIMIT`].
fn too_long() -> EngineError {
    bad(COMPARE, format!("the older sheet took more than {} s to draw, so nothing is compared", TIME_LIMIT.as_secs()))
}

fn stopped() -> EngineError {
    bad(COMPARE, "the comparison was stopped")
}

/// One of the two sheets, drawn.
struct Side<'a> {
    s: &'a Session,
    d: &'a Drawing,
    sheet: u64,
    shown: &'a SheetScene,
}

/// The older design in a session of its own, with its sheet drawn.
struct Older {
    session: Session,
    path: String,
    drawing: std::sync::Arc<Drawing>,
    sheet: u64,
    shown: SheetScene,
    /// What was put right in it as it was read.
    notes: Vec<String>,
}

impl Older {
    /// Reads the sheet `with` names, the older state of sheet `sheet` of `d`, the drawing open in `s`.
    fn read(s: &Session, d: &Drawing, sheet: u64, with: &OlderSheetParams) -> Result<Older> {
        // A drawing kept in a file of its own is saved there.
        let own = || s.drawing_files.get(&d.id).or(s.path.as_ref()).cloned();
        let path = with
            .path
            .clone()
            .or_else(own)
            .ok_or_else(|| bad(COMPARE, "the design has not been saved yet: name the older file with `with`: {\"path\": …}"))?;
        let mut notes = Vec::new();
        let (session, of_file) = if solidcraft_io::is_drawing_path(&path) {
            let drawing = super::drawing_file::read(COMPARE, &path)?;
            let design = super::drawing_file::design_to_open(COMPARE, &drawing, &path)?;
            let mut session = read_design(&design, s.validation(), &mut notes)?;
            super::drawing_file::attach(COMPARE, &mut session, &path, drawing)?;
            let id = session.open_drawing;
            (session, id)
        } else {
            (read_design(&path, s.validation(), &mut notes)?, None)
        };
        if super::caller_cancelled() {
            // Its model may lack bodies, so there is no sheet to draw from it.
            return Err(stopped());
        }
        let id = match (&with.drawing, of_file) {
            (Some(named), _) => super::drawing::named(COMPARE, &session, &serde_json::json!({ "drawing": named }))?,
            (None, Some(id)) => id,
            (None, None) => same_drawing(&session, d, &path)?,
        };
        let drawing = session.doc.drawing(id).cloned().ok_or_else(|| bad(COMPARE, format!("{path}: no drawing {}", ids::encode(id))))?;
        let sheet = match &with.sheet {
            Some(named) => crate::drawing_scene::sheet_id(&drawing, named, COMPARE)?,
            None => same_sheet(&drawing, d, sheet)?,
        };
        let shown = crate::drawing_scene::build(&session, &drawing, sheet).map_err(|e| bad(COMPARE, format!("{path}: {e}")))?;
        Ok(Older { session, path, drawing, sheet, shown, notes })
    }

    fn side(&self) -> Side<'_> {
        Side { s: &self.session, d: &self.drawing, sheet: self.sheet, shown: &self.shown }
    }
}

/// The design at `path` evaluated in a session of its own, as a linked design is: its file isn't
/// locked, saved or remembered as opened.
fn read_design(path: &str, validation: solidcraft_kernel::Validation, notes: &mut Vec<String>) -> Result<Session> {
    let refused = |e: solidcraft_io::IoError| bad(COMPARE, format!("{path}: {e}"));
    if !solidcraft_io::is_design_path(path) {
        return Err(bad(COMPARE, format!("{path}: name a design file (.sc) or a drawing file (.scdwg)")));
    }
    let bytes = solidcraft_io::vfs::read(path, solidcraft_io::MAX_DESIGN_BYTES).map_err(|e| bad(COMPARE, format!("{path}: {e}")))?;
    let (doc, saved) = if solidcraft_io::is_design_container(&bytes) {
        solidcraft_io::read_design_with_model(&bytes).map_err(refused)?
    } else {
        (solidcraft_io::read_design(&bytes).map_err(refused)?, None)
    };
    let (session, repairs) = Session::opened_at_validating_with_repairs_no_provenance(doc, saved.as_ref(), Some(path), validation);
    notes.extend(repairs.into_iter().map(|repair| format!("{path}: {repair}")));
    Ok(session)
}

/// The one sheet of `d`, or that `param` must name one.
fn only_sheet(d: &Drawing, param: &str) -> Result<u64> {
    match d.sheets.as_slice() {
        [sheet] => Ok(sheet.id),
        sheets => {
            let names: Vec<&str> = sheets.iter().map(|sheet| sheet.name.as_str()).collect();
            Err(bad(COMPARE, format!("the drawing `{}` has {} sheets: name one with {param} ({})", d.name, names.len(), names.join(", "))))
        }
    }
}

/// The drawing of the design in `older` that is `d`: the one with its id, else the one with its name,
/// else its only one.
fn same_drawing(older: &Session, d: &Drawing, path: &str) -> Result<u64> {
    let drawings = &older.doc.drawings;
    let named: Vec<u64> = drawings.iter().filter(|other| other.name == d.name).map(|other| other.id).collect();
    match (older.doc.drawing(d.id), named.as_slice(), drawings.as_slice()) {
        (Some(same), ..) => Ok(same.id),
        (None, [id], _) => Ok(*id),
        (None, _, []) => Err(bad(COMPARE, format!("{path} has no drawing"))),
        (None, _, [only]) => Ok(only.id),
        (None, _, many) => {
            let names: Vec<String> = many.iter().map(|other| format!("{} ({})", other.name, ids::encode(other.id))).collect();
            Err(bad(COMPARE, format!("{path} has {} drawings: name one with `with`: {{\"drawing\": …}} ({})", many.len(), names.join(", "))))
        }
    }
}

/// The sheet of `older` that is sheet `sheet` of `d`, found as [`same_drawing`] finds the drawing.
fn same_sheet(older: &Drawing, d: &Drawing, sheet: u64) -> Result<u64> {
    if older.sheets.iter().any(|other| other.id == sheet) {
        return Ok(sheet);
    }
    let name = d.sheets.iter().find(|own| own.id == sheet).map(|own| own.name.as_str());
    let named: Vec<u64> = older.sheets.iter().filter(|other| Some(other.name.as_str()) == name).map(|other| other.id).collect();
    match named.as_slice() {
        [id] => Ok(*id),
        _ => only_sheet(older, "`with`: {\"sheet\": …}"),
    }
}

/// Whether features `a` and `b` fail for one cause: by the kernel's code for its failure, which stays
/// when its message is worded otherwise or names other numbers (a file keeps the message it was saved
/// with), and by the message where either has no code.
fn fail_alike(a: &FeatureResult, b: &FeatureResult) -> bool {
    match (&a.error_code, &b.error_code) {
        (Some(a), Some(b)) => (&a.call, a.kind, &a.operation) == (&b.call, b.kind, &b.operation),
        _ => a.error == b.error,
    }
}

/// The features of `side`'s design that don't rebuild, unless those of `other`'s are the same and
/// fail for the same causes. One that fails there for another cause is named with its own.
fn failed(side: &Side<'_>, other: &Side<'_>) -> Option<String> {
    let failing = |side: &Side<'_>| -> Vec<FeatureResult> { side.s.model.results.iter().filter(|result| result.error.is_some()).cloned().collect() };
    let (own, others) = (failing(side), failing(other));
    let alike = |a: &FeatureResult, b: &FeatureResult| a.name == b.name && fail_alike(a, b);
    if own.is_empty() || own.len() == others.len() && own.iter().zip(&others).all(|(a, b)| alike(a, b)) {
        return None;
    }
    let named = |result: &FeatureResult| {
        let there = others.iter().find(|there| there.name == result.name);
        match result.error.as_ref().filter(|_| there.is_some_and(|there| !fail_alike(result, there))) {
            Some(why) => format!("{} ({why})", result.name),
            None => result.name.clone(),
        }
    };
    Some(format!("features that don't rebuild: {}", own.iter().map(named).collect::<Vec<_>>().join(", ")))
}

/// What differs between the two sheets, as the reply says it: within `left` of now, as far as the
/// bodies in shaded pictures have to be meshed for it.
fn differences(older: &Older, newer: &Side<'_>, tolerance: f64, left: Duration) -> Result<CompareResult> {
    let old = older.side();
    let known = (known(&old, newer, failed(&old, newer)), known(newer, &old, failed(newer, &old)));
    let prepared = |side: &Side<'_>, called: &str| {
        side.shown.scene.prepare().map(|p| p.groups().to_vec()).map_err(|e| bad(COMPARE, format!("the {called} sheet can't be drawn: {e}")))
    };
    let (old_groups, new_groups) = (prepared(&old, "older")?, prepared(newer, "newer")?);
    let pictures = Shaded::of(&old, newer, left);
    let found = compare(
        &Sheet { size_mm: old.shown.scene.size_mm, groups: &old_groups, known: known.0 },
        &Sheet { size_mm: newer.shown.scene.size_mm, groups: &new_groups, known: known.1 },
        tolerance,
        &|a, b| pictures.same(a, b, tolerance),
        &mut Work::new(MAX_WORK),
    )
    .map_err(|_| bad(COMPARE, "the two sheets hold too many lines or texts close together to compare"))?;
    if super::caller_cancelled() {
        return Err(stopped());
    }
    if pictures.late.get() {
        return Err(too_long());
    }

    let count = |state: State| found.changes.iter().filter(|change| change.state == state).count();
    let counts =
        ChangeCounts { changed: count(State::Changed), added: count(State::Added), removed: count(State::Removed), moved: count(State::Moved) };
    let mut notes = older.notes.clone();
    notes.extend(sizes(&old, newer));
    let left_out = found.changes.len().saturating_sub(MAX_CHANGES);
    Ok(CompareResult {
        identical: found.changes.is_empty() && found.uncompared.is_empty(),
        counts,
        changes: found.changes.into_iter().take(MAX_CHANGES).map(|change| row(change, &old, newer)).collect(),
        changes_left_out: (left_out > 0).then_some(left_out),
        not_compared: found.uncompared.into_iter().map(|left| not_compared(left, &old, newer)).collect(),
        notes,
        older: old.named(Some(older.path.clone())),
        newer: newer.named(None),
        param_warnings: Vec::new(),
    })
}

impl Side<'_> {
    fn named(&self, path: Option<String>) -> ComparedSheet {
        let size = self.shown.scene.size_mm;
        ComparedSheet {
            path,
            drawing: ids::encode(self.d.id),
            drawing_name: self.d.name.clone(),
            sheet: ids::encode(self.sheet),
            sheet_name: self.d.sheets.iter().find(|sheet| sheet.id == self.sheet).map(|sheet| sheet.name.clone()).unwrap_or_default(),
            size_mm: [size.x, size.y],
        }
    }

    /// The place of view `view` among the sheet's, from 1, as the browser counts them.
    fn view_number(&self, view: u64) -> Option<usize> {
        self.d.views.iter().filter(|other| other.sheet == self.sheet).position(|other| other.id == view).map(|at| at + 1)
    }

    /// Its paper as a person names it: `A4`, or its sides.
    fn paper(&self) -> String {
        let size = self.shown.scene.size_mm;
        match self.d.sheets.iter().find(|sheet| sheet.id == self.sheet).map(|sheet| &sheet.sheet.size) {
            Some(SheetSize::Standard(size)) => size.label().into(),
            _ => format!("{} × {} mm", size.x, size.y),
        }
    }
}

/// That the sheets have different sizes, when they do.
fn sizes(old: &Side<'_>, new: &Side<'_>) -> Option<String> {
    let (was, is) = (old.shown.scene.size_mm, new.shown.scene.size_mm);
    (was != is).then(|| {
        let (was, is) = (old.paper(), new.paper());
        let how =
            if was == is { format!("The sheets lie different ways ({is})") } else { format!("The sheets have different sizes ({was} and {is})") };
        format!("{how}. They are laid on top of each other at the lower left corner.")
    })
}

/// What `side`'s objects are beside their marks: the view each is drawn for, what a GD&T record says,
/// and why one isn't on the sheet as it should be. `failed` says that none of its views is whole.
fn known(side: &Side<'_>, other: &Side<'_>, failed: Option<String>) -> Vec<Known> {
    let Side { d, sheet, shown, .. } = *side;
    let mut out: Vec<Known> = Vec::new();
    // A view both sheets show with one reservation is compared as they show it.
    let others: HashMap<u64, _> = other.shown.views.iter().map(|view| (view.view, view)).collect();
    for view in &shown.views {
        let reserved = view.why.clone().or(view.left_out.clone());
        let same = others.get(&view.view);
        let missing = match &view.status {
            Status::Drawn => {
                failed.clone().or(reserved.clone().filter(|_| !same.is_some_and(|same| same.why.clone().or(same.left_out.clone()) == reserved)))
            }
            Status::Placeholder(_) | Status::Failed(_) => view.status.reason(),
        };
        let place = shown.objects.iter().find(|object| object.kind == ObjectKind::View && object.object == view.view).map(|object| object.bounds_mm);
        out.push(Known { missing, place, ..Known::new(view.view, ObjectKind::View, None) });
        if let Some(label) = view.label.as_ref().filter(|label| !label.drawn || label.why.is_some()) {
            let missing = Some(label.why.clone().unwrap_or_else(|| "its view isn't drawn".into()));
            out.push(Known { missing, ..Known::new(view.view, ObjectKind::ViewLabel, Some(view.view)) });
        }
    }
    let on_sheet = |view: u64| d.view(view).is_some_and(|view| view.sheet == sheet);
    let mut of_view = |kind: ObjectKind, records: &mut dyn Iterator<Item = (u64, u64, Option<String>)>| {
        out.extend(records.filter(|(_, view, _)| on_sheet(*view)).map(|(id, view, words)| Known { words, ..Known::new(id, kind, Some(view)) }));
    };
    let standard = d.gdt_standard_in_use();
    of_view(ObjectKind::FeatureFrame, &mut d.feature_frames.iter().map(|frame| (frame.id, frame.view, frame.frame(standard).text().ok())));
    of_view(ObjectKind::DatumFeature, &mut d.datum_features.iter().map(|datum| (datum.id, datum.view, Some(datum.letters.clone()))));
    of_view(ObjectKind::WeldAnnotation, &mut d.weld_annotations.iter().map(|weld| (weld.id, weld.view, None)));
    of_view(ObjectKind::CentreMark, &mut d.centre_marks.iter().map(|mark| (mark.id, mark.view, None)));
    of_view(ObjectKind::CentreLine, &mut d.centre_lines.iter().map(|line| (line.id, line.view, None)));
    of_view(ObjectKind::CentreLine, &mut d.centre_circles.iter().map(|circle| (circle.id, circle.view, None)));
    of_view(ObjectKind::PlacedSymbol, &mut d.placed_symbols.iter().filter_map(|symbol| Some((symbol.id, symbol.anchor.view()?, None))));

    let unshown = |drawn: bool, status: ReferenceStatus, why: Option<String>| {
        let (word, said, _) = super::drawing_dimension::status_words(status);
        (!drawn || why.is_some()).then(|| why.or(said).unwrap_or_else(|| format!("its reference is {word}")))
    };
    for state in &shown.dimensions {
        let missing = unshown(state.drawn, state.status.clone(), state.why.clone());
        out.push(Known { missing, ..Known::new(state.dimension, ObjectKind::Dimension, Some(state.view)) });
    }
    for state in &shown.notes {
        let missing = unshown(state.drawn, state.status.clone(), state.why.clone());
        out.push(Known { missing, ..Known::new(state.note, ObjectKind::Note, state.view) });
    }
    for state in &shown.balloons {
        let missing = unshown(state.drawn, state.status.clone(), state.why.clone());
        out.push(Known { missing, ..Known::new(state.balloon, ObjectKind::Balloon, Some(state.view)) });
    }
    let mut missing =
        |object: u64, kind: ObjectKind, view: Option<u64>, why: String| match out.iter_mut().find(|k| (k.kind, k.object) == (kind, object)) {
            Some(known) => known.missing = Some(why),
            None => out.push(Known { missing: Some(why), ..Known::new(object, kind, view) }),
        };
    let not_drawn = |why: &Option<String>| why.clone().unwrap_or_else(|| "it isn't drawn".into());
    for table in shown.tables.iter().filter(|table| !table.drawn || table.why.is_some()) {
        let parts = d.tables.iter().any(|record| record.id == table.table && matches!(record.kind, TableKind::PartsList(_)));
        missing(table.table, if parts { ObjectKind::PartsList } else { ObjectKind::RevisionTable }, None, not_drawn(&table.why));
    }
    for tag in shown.tags.iter().filter(|tag| !tag.drawn || tag.why.is_some()) {
        missing(tag.tag, ObjectKind::RevisionTag, None, not_drawn(&tag.why));
    }
    for sketch in &shown.sketches {
        if let SketchStatus::Failed(why) = &sketch.status {
            missing(sketch.sketch, ObjectKind::Sketch, None, why.clone());
        }
    }
    for fill in &shown.fills {
        if let FillStatus::LostBoundary(why) | FillStatus::Failed(why) = &fill.status {
            missing(fill.fill, ObjectKind::Fill, None, why.clone());
        }
    }
    for failure in &shown.annotation_failures {
        missing(failure.object, failure.kind, Some(failure.view), failure.reason.clone());
    }
    for (object, kind) in &shown.out_of_date {
        missing(*object, *kind, None, "it is out of date: drawing.update lets it draw from the model as it is now".into());
    }
    out
}

/// What the pictures on both sheets show.
struct Shaded<'a> {
    old: Pictured<'a>,
    new: Pictured<'a>,
    /// When their bodies must be meshed by, and whether they weren't. The clock is looked at before
    /// each body, as meshing one doesn't stop part way.
    until: Option<web_time::Instant>,
    late: Cell<bool>,
}

/// The pictures on one sheet, by source.
struct Pictured<'a> {
    /// An image's file, as it is stored.
    files: HashMap<u64, &'a [u8]>,
    views: Option<ViewPictures<'a>>,
}

impl<'a> Shaded<'a> {
    fn of(old: &'a Side<'a>, new: &'a Side<'a>, left: Duration) -> Shaded<'a> {
        let side = |side: &'a Side<'a>| {
            let placed = crate::drawing_pictures::placed(side.d, side.sheet);
            let files = placed.iter().filter_map(|image| Some((image.source, side.d.images.by_id(image.file)?.data.as_bytes()))).collect();
            Pictured { files, views: ViewPictures::new(side.s, side.d, side.sheet).ok() }
        };
        Shaded { old: side(old), new: side(new), until: web_time::Instant::now().checked_add(left), late: Cell::new(false) }
    }

    /// Whether another body may be meshed: there is time left, and the answer is still wanted.
    fn go_on(&self) -> bool {
        self.late.set(self.late.get() || self.until.is_some_and(|until| web_time::Instant::now() >= until));
        !self.late.get() && !super::caller_cancelled()
    }

    /// Whether `a`, on the older sheet, shows what `b` does on the newer; none when it can't be told.
    fn same(&self, a: &Picture, b: &Picture, tolerance: f64) -> Option<bool> {
        if let (Some(a), Some(b)) = (self.old.files.get(&a.source), self.new.files.get(&b.source)) {
            return Some(a == b);
        }
        let (old, new) = (self.old.views.as_ref()?, self.new.views.as_ref()?);
        // Another model can still look the same, and no pixels are compared here.
        old.shows_the_same(a, new, b, tolerance, &|| self.go_on()).then_some(true)
    }
}

/// `mm` as a reply gives it, to the micrometre.
fn rounded(mm: f64) -> f64 {
    // Adding 0 takes the sign off a zero.
    (mm * 1000.0).round() / 1000.0 + 0.0
}

/// `change` as the reply says it.
fn row(change: Change, old: &Side<'_>, new: &Side<'_>) -> SheetChange {
    let gone = change.new.is_none();
    let object = change.new.or(change.old).unwrap_or(if gone { old.sheet } else { new.sheet });
    let view = if change.kind == ObjectKind::View { Some(object) } else { change.view };
    let some = |count: usize| (count > 0).then_some(count);
    let lines = change.lines.unwrap_or_default();
    let (marks_removed, marks_added) = change.marks.unwrap_or_default();
    let point = |p: cad_values::Vec2| [rounded(p.x), rounded(p.y)];
    SheetChange {
        kind: change.kind,
        state: match change.state {
            State::Changed => ChangeState::Changed,
            State::Added => ChangeState::Added,
            State::Removed => ChangeState::Removed,
            State::Moved => ChangeState::Moved,
        },
        object: ids::encode(object),
        view: view.map(ids::encode),
        view_number: view.and_then(|view| if gone { old.view_number(view) } else { new.view_number(view) }),
        at_mm: change.at.map(point),
        moved_mm: change.moved_mm().map(rounded),
        moved_by_mm: change.moved.map(point),
        lines_removed: some(lines.removed),
        lines_added: some(lines.added),
        lines_restyled: some(lines.restyled),
        centre_marks_removed: some(marks_removed),
        centre_marks_added: some(marks_added),
        texts_left_out: some(change.texts.len().saturating_sub(MAX_TEXTS)),
        texts: change.texts.into_iter().take(MAX_TEXTS).map(|text| SheetTextChange { was: text.was, is: text.is, at_mm: point(text.at) }).collect(),
        was: change.was,
        is: change.is,
        picture_changed: change.picture,
    }
}

/// `left`, an object left out, as the reply says it.
fn not_compared(left: Uncompared, old: &Side<'_>, new: &Side<'_>) -> NotCompared {
    let object = left.new.or(left.old).unwrap_or(new.sheet);
    let view = if left.kind == ObjectKind::View { Some(object) } else { left.view };
    // A reservation about an object only the older sheet has names the view there.
    let view_number = view.and_then(|view| if left.new.is_none() { old.view_number(view) } else { new.view_number(view) });
    let named = match (left.kind, view_number) {
        (ObjectKind::View, Some(number)) => format!("View {number}"),
        (ObjectKind::CentreMark, Some(number)) if Some(object) == view => format!("The automatic centre marks of view {number}"),
        (kind, Some(number)) => format!("A {} of view {number}", words(kind)),
        (kind, None) => format!("A {}", words(kind)),
    };
    let named = if left.kind == ObjectKind::CentreMark && Some(object) == view { named } else { named.replace("A a", "An a") };
    let several = named.starts_with("The automatic");
    let (is, it) = if several { ("are", "They") } else { ("is", "It") };
    let why = match left.why {
        Why::Picture => format!("Shaded pictures are not compared. The one of {} isn't provably the same.", named.replace("View", "view")),
        Why::Missing { older: Some(why), newer: None } => {
            format!("{named} couldn't be drawn in the older file. {it} {is} not compared. ({why})")
        }
        Why::Missing { older: None, newer: Some(why) } => {
            format!("{named} couldn't be drawn in the open drawing. {it} {is} not compared. ({why})")
        }
        Why::Missing { older, newer } => {
            let mut why: Vec<String> = older.into_iter().chain(newer).collect();
            why.dedup();
            format!("{named} couldn't be drawn on either sheet. {it} {is} not compared. ({})", why.join("; "))
        }
    };
    NotCompared { kind: left.kind, object: ids::encode(object), view: view.map(ids::encode), view_number, why }
}

/// A kind of object in words: `parts list`.
fn words(kind: ObjectKind) -> String {
    kind.layer().replace('_', " ").to_lowercase()
}
