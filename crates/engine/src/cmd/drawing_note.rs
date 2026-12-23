//! `drawing.note.add`, `.edit`, `.delete` and `.inspect` (W19e, #4896): a note on a sheet, a view, or an edge or
//! corner of a view's model, and where it stands with the model now. What it points at is picked as
//! a dimension's is and saved by name ([`solidcraft_doc::Document::edge_reference`]). Adding and
//! editing are one undo step of the drawing each, and none of the commands evaluates the model. A
//! note is deleted by `drawing.note.delete`, or as a drawing's other objects are (`selection.delete`).

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::bom::Tree;
use solidcraft_doc::drawing::dimension::{ModelPoint, Reference, Status};
use solidcraft_doc::drawing::fields::{FieldState, Values, no_field};
use solidcraft_doc::drawing::note::{Anchor, Branch, End, Note, Resolved, WRAP_MM, leaders_refused};
use solidcraft_doc::drawing::{ByNumber, Drawing, OnSheet, kept_by_number};
use solidcraft_doc::{DocError, ids};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{Content, HAlign, Part};
use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::LineKind;
use solidcraft_kernel::api::Vec2;
use solidcraft_sketch::{LineBreaks, PaperFonts, Rich};

use super::CommandSpec;
use super::drawing_dimension::{alone_scene, centre_annotation, status_words};
use super::drawing_view::{check_drawn, drawn_warning};
use crate::drawing_dimension_paper::OnPaper;
use crate::drawing_note_paper::{SetNote, note_tips};
use crate::drawing_scene::sheet_note_line_mm;
use crate::drawing_view::view_on_sheet;
use crate::params::bad;
use crate::schema::drawing_balloon::AtEdge;
use crate::schema::drawing_dimension::ArrowResult;
use crate::schema::drawing_note::{
    AddParams, AnchorParam, BranchParam, BranchResult, BranchesSet, DeleteParams, DeleteResult, EditParams, EditResult, FieldResult, InspectParams,
    NoteLayoutResult, NoteResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.note.add";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const DELETE: &str = "drawing.note.delete";
const DELETE_CONTRACT: TypedContract<DeleteParams> = TypedContract::new();
const EDIT: &str = "drawing.note.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const INSPECT: &str = "drawing.note.inspect";
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Note", crate::checked!("drawing.note.add", add)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<NoteResult>)
        .params(
            "anchor: {sheet: id or name}, {view: id}, {edge: {view, edge}} or {corner: {view, corner}} (an edge or a corner as drawing.dimension.add \
             takes it; its leader ends there), or {centre: {view, centre: {mark}, {line}, {line_end: {line, end: a or b}} or {circle}}} (a centre \
             annotation of the view by id; its leader ends on the mark's or circle's centre, the line's own end, or the line's middle); at: [x, y] on paper in mm, from the sheet's lower-left corner or the view's centre; content: text, \
             or [{text} or {field: {source: component|drawing|sheet|revision|parameter (key: the parameter's name), key, format?}}]; cap_mm?: 0.5..100, its text height; wrap_mm?: 1..5000, the width on paper its lines wrap to, broken between words, and between the characters of Japanese and Chinese text (a word wider than it stands alone; its own line breaks stay; default: none, each line as long as its text); align?: left (default: the text starts at `at`), centre (the text is centred on `at`) or right (the text ends at `at`), each line of several standing the same way; at_edge?: middle (default) or picked, where an edge anchor's leader ends: on the edge's middle, or at its `point`, kept as a part of the edge's length; branches?: [{edge}, \
             {corner} or {centre: a centre annotation as the anchor names one}], more leaders of a note on a view, 16 leaders in all, its anchor's included → what drawing.note.inspect answers \
             for it. Saved by name, never the point picked; an edge or a corner on a part its view doesn't \
             draw is refused. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(DELETE, "Delete Note", crate::checked!("drawing.note.delete", delete)).begins_edit()
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params("note: its id → {note}. One undo step; no model is evaluated."),
    CommandSpec::new(EDIT, "Edit Note", crate::checked!("drawing.note.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(
            "note: its id; set: {at?: [x, y], content?, cap_mm?: a height, or null for the drawing's, wrap_mm?: a width, or null for lines as long as their text, align?: left, centre or right, branches?: {remove?: [numbers from 0 \
             as the list is now, each once], add?: [{edge}, {corner} or {centre}], after those that stay}} → {note, changed: [fields]}. What it \
             belongs to stays: to point at something else, add a new one. One undo step, none when nothing changes; no model is evaluated.",
        ),
    CommandSpec::new(INSPECT, "Inspect Note", crate::checked!("drawing.note.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<NoteResult>)
        .params(
            "note: its id → {note, align?: left, centre or right (none for a note saved before alignments, whose block is centred on at), record: as saved, status: ok, ambiguous, suppressed or lost, why?, point?: where its leader ends, in the \
             design's frame, exact, candidates?: [{edge: {body, index}}], branches?: [{status, why?, point?, exact, candidates?}] \
             (a lost one loses only its own leader), text: what it says now, its fields read for its sheet, \
             fields?: [{source, key, state: shown, empty, lost (its sheet documents a component the design no longer has) or unknown \
             (its source has no such field), value?, why?}], \
             warnings?: its view edited since to leave out a part a leader points at, or its text, by its alignment at `at`, running off the paper, layout?: where it sits on its sheet now, in \
             paper mm from the sheet's lower-left corner: {leaders: [[[x, y], ..]] each from its arrow's tip through its elbow to \
             its end by the text, its landing included, arrows: [{tip, points: the unit direction}], text_box?: [4 corners]: start \
             and end along its foot, then end and start along its top} (none when it isn't drawn; none while its text \
             waits for a font, which is never waited for here), layout_why?: why it has no layout, or no box for its text, or a \
             leader, when status doesn't say}. A lost reference keeps the note and its text in place, without a leader. \
             Read-only; no model is evaluated.",
        ),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    // Counted before anything is looked up.
    let (on_view, own) = match request.anchor {
        AnchorParam::Sheet(_) => (false, 0),
        AnchorParam::View(_) => (true, 0),
        AnchorParam::Edge { .. } | AnchorParam::Corner { .. } | AnchorParam::Centre { .. } => (true, 1),
    };
    if let Some(why) = leaders_refused(on_view, request.branches.len(), own + request.branches.len()) {
        return Err(bad(ADD, why));
    }
    let record = s.drawing(ADD)?.clone();
    let anchor = anchor(s, &record, request.anchor, request.at_edge, ADD)?;
    let branches = request.branches.iter().map(|pick| branch(s, &record, anchor.view(), pick, ADD)).collect::<Result<Vec<_>>>()?;
    let align = Some(request.align.unwrap_or(HAlign::Left));
    let mut note = Note {
        id: 0,
        anchor,
        at: request.at,
        content: request.content.0,
        cap_mm: request.cap_mm,
        wrap_mm: request.wrap_mm,
        align,
        branches,
        hardware: None,
        format: false,
        line_breaks: LineBreaks::default(),
    };
    note.set_line_breaks();
    check_on_view(s, &record, &note.anchor, note.references(), ADD)?;
    note.id = record.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    check_intersection_leaders(s, &record, &note, ADD)?;
    let id = note.id;
    s.edit_drawing(ADD, |d| {
        d.notes.add([Arc::new(note)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

/// The anchor `param` names in `record`: a sheet, a view, an edge or a corner of a view's model,
/// saved by name, an edge's leader ending where `at_edge` says, or a centre annotation of the view, by
/// id. A note's, and anything else placed as a note is.
pub(super) fn anchor(s: &Session, record: &Drawing, param: AnchorParam, at_edge: AtEdge, cmd: &str) -> Result<Anchor> {
    let on_view = |view: u64| record.view(view).map(|_| view).ok_or_else(|| bad(cmd, format!("the drawing has no view {}", ids::encode(view))));
    Ok(match param {
        AnchorParam::Sheet(named) => Anchor::Sheet(crate::drawing_scene::sheet_id(record, &named, cmd)?),
        AnchorParam::View(view) => Anchor::View(on_view(view.0)?),
        AnchorParam::Edge { view, edge: picked } => {
            let edge = s.doc.edge_reference(&s.model, &picked.pick, &picked.path).map_err(|why| bad(cmd, why.to_string()))?;
            let along = super::drawing_balloon::leader_along(s, &edge, &picked.pick, at_edge, cmd)?;
            Anchor::Edge { view: on_view(view.0)?, edge, along }
        }
        AnchorParam::Corner { view, corner } => Anchor::Corner {
            view: on_view(view.0)?,
            point: s.doc.corner_reference(&s.model, &corner.pick, &corner.path).map_err(|why| bad(cmd, why.to_string()))?,
        },
        AnchorParam::Centre { view, centre } => {
            let view = on_view(view.0)?;
            Anchor::Centre { view, on: centre_annotation(record, Some(view), &centre, cmd)? }
        }
    })
}

/// Refuses a note whose intersection anchor or branch cannot be measured in its view (for example,
/// skew lines that project parallel or end-on in that view).
fn check_intersection_leaders(s: &Session, record: &Drawing, note: &Note, cmd: &str) -> Result<()> {
    let has_intersection = matches!(&note.anchor, Anchor::Corner { point: ModelPoint::Intersection(_), .. })
        || note.branches.iter().any(|b| matches!(b, Branch::Corner(ModelPoint::Intersection(_))));
    if !has_intersection {
        return Ok(());
    }
    let Some(view) = note.anchor.view() else { return Ok(()) };
    let mut probe = record.clone();
    probe.notes.add([Arc::new(note.clone())]);
    let resolved = crate::drawing_view::ViewSessions::new(s)
        .read_on(&probe, &[(note.id, view)], solidcraft_doc::Document::resolve_notes)
        .map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(read) = resolved.into_iter().next() {
        for end in std::iter::once(&read.anchor).chain(&read.branches) {
            if let Status::Unmeasurable(why) = &end.status {
                return Err(bad(cmd, why.clone()));
            }
        }
    }
    Ok(())
}

/// Refuses an object anchored at `anchor` whose leaders point at the model through `references`,
/// when its view doesn't draw a part they point at. A note's, and anything else placed as a note is.
pub(super) fn check_on_view<'a>(
    s: &Session,
    record: &Drawing,
    anchor: &Anchor,
    references: impl IntoIterator<Item = Reference<'a>>,
    cmd: &str,
) -> Result<()> {
    match anchor.view() {
        Some(view) => check_drawn(s, record, view, references, cmd),
        None => Ok(()),
    }
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DeleteParams = crate::schema::read(DELETE, p)?;
    let id = request.note.0;
    s.edit_drawing(DELETE, |d| {
        let note = d.notes.by_id(id).ok_or_else(|| bad(DELETE, format!("the drawing has no note {}", ids::encode(id))))?;
        refuse_format(note, DELETE)?;
        d.remove_objects(&OnSheet { notes: vec![id], ..Default::default() });
        Ok(())
    })?;
    serde_json::to_value(DeleteResult { note: ids::encode(id) }).map_err(|e| EngineError::Other(e.to_string()))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.note.0;
    let branches = request.set.branches.map(|set| new_branches(s, id, set)).transpose()?;
    let changed = s.edit_drawing(EDIT, |d| {
        let at = d.notes.index_of(id).ok_or_else(|| bad(EDIT, format!("the drawing has no note {}", ids::encode(id))))?;
        let Some(note) = d.notes.get_mut(at).map(Arc::make_mut) else { return Ok(Vec::new()) };
        refuse_format(note, EDIT)?;
        let mut changed = Vec::new();
        if let Some(place) = request.set.at.filter(|place| *place != note.at) {
            note.at = place;
            changed.push("at".to_string());
        }
        if let Some(content) = request.set.content.map(|content| content.0).filter(|content| *content != note.content) {
            note.content = content;
            changed.push("content".to_string());
        }
        if let Some(cap) = request.set.cap_mm.filter(|cap| *cap != note.cap_mm) {
            note.cap_mm = cap;
            changed.push("cap_mm".to_string());
        }
        if let Some(width) = request.set.wrap_mm.filter(|width| *width != note.wrap_mm) {
            note.wrap_mm = width;
            changed.push("wrap_mm".to_string());
        }
        if !changed.iter().all(|what| what == "at") {
            note.set_line_breaks();
        }
        if let Some(align) = request.set.align.filter(|align| note.align != Some(*align)) {
            note.align = Some(align);
            changed.push("align".to_string());
        }
        if let Some(branches) = branches.filter(|branches| *branches != note.branches) {
            note.branches = branches;
            changed.push("branches".to_string());
        }
        Ok(changed)
    })?;
    let reply = EditResult { note: ids::encode(id), changed, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Refuses `note` when it is part of its sheet's format (#3875): only a template changes that.
pub(super) fn refuse_format(note: &Note, cmd: &str) -> Result<()> {
    if note.format {
        return Err(bad(
            cmd,
            format!(
                "note {} is part of its sheet's format, so it can't be changed or deleted: apply another template to change it",
                ids::encode(note.id)
            ),
        ));
    }
    Ok(())
}

/// `pick` as a branch of a note on view `view` of `record`, saved as an anchor's edge, corner or
/// centre annotation is.
fn branch(s: &Session, record: &Drawing, view: Option<u64>, pick: &BranchParam, cmd: &str) -> Result<Branch> {
    let named = |why: DocError| bad(cmd, why.to_string());
    match pick {
        BranchParam::Edge(edge) => s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map(Branch::Edge).map_err(named),
        BranchParam::Corner(corner) => s.doc.corner_reference(&s.model, &corner.pick, &corner.path).map(Branch::Corner).map_err(named),
        BranchParam::Centre(centre) => centre_annotation(record, view, centre, cmd).map(Branch::Centre),
    }
}

/// Note `id`'s branches after `set`: those it takes out by number as the list is now, each once,
/// then those it adds, found as an add finds them. The numbers and the count are checked before
/// anything is looked up, as a dimension set's targets edit checks them ([`kept_by_number`]), and
/// each branch it adds is on a part its view draws (one kept from before may not be, and can be
/// taken out).
fn new_branches(s: &Session, id: u64, set: BranchesSet) -> Result<Vec<Branch>> {
    let record = s.drawing(EDIT)?;
    let note = record.notes.by_id(id).ok_or_else(|| bad(EDIT, format!("the drawing has no note {}", ids::encode(id))))?;
    let (on_view, own) = (note.anchor.view().is_some(), usize::from(note.anchor.on_model()));
    let count = |n: usize| leaders_refused(on_view, n, own.saturating_add(n)).map_or(Ok(()), |why| Err(DocError::Invalid(why)));
    let kept = kept_by_number(&note.branches, &set.remove, set.add.len(), count).map_err(|why| match why {
        ByNumber::Past { last: Some(last) } => bad(EDIT, format!("`branches.remove` numbers this note's branches, 0 to {last}")),
        ByNumber::Past { last: None } => bad(EDIT, "`branches.remove`: this note has no branches"),
        ByNumber::Twice => bad(EDIT, "`branches.remove` names each branch once"),
        ByNumber::Count(why) => bad(EDIT, why.to_string()),
    })?;
    let added = set.add.iter().map(|pick| branch(s, record, note.anchor.view(), pick, EDIT)).collect::<Result<Vec<_>>>()?;
    if let Some(view) = note.anchor.view() {
        check_drawn(s, record, view, added.iter().flat_map(Branch::references), EDIT)?;
    }
    Ok(kept.into_iter().chain(added).collect())
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    answer(s, INSPECT, request.note.0)
}

/// Note `id` of the open drawing as the model has it now.
pub(super) fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let note = d.notes.by_id(id).ok_or_else(|| bad(cmd, format!("the drawing has no note {}", ids::encode(id))))?;
    let resolved = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, note.anchor.view().unwrap_or_default())], solidcraft_doc::Document::resolve_notes)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let r = resolved.into_iter().next().ok_or_else(|| bad(cmd, format!("note {} wasn't read", ids::encode(id))))?;
    let state = s.model.state();
    let content = note.content.joined();
    // Its styled text is read as the sheet reads it ([`crate::drawing_note_paper::note_text`]).
    let runs = crate::drawing_note_paper::note_contents(note);
    let read = |values: &Values| (values.text(&content), fields(values, &content), runs.iter().map(|run| values.text(run)).collect());
    let at = d.sheet_of(&note.anchor).ok_or_else(|| bad(cmd, format!("note {} is on no sheet", ids::encode(id))))?;
    let contents = std::iter::once(&content).chain(&runs);
    let (text, fields, said) = crate::title_block_text::with_values(s, &mut Tree::new(&s.doc, &state), d, at, contents, read);
    // A hardware callout says what its hole's record says now.
    let (text, rich) = match crate::drawing_hardware_callout::text(s, d, note) {
        Some(text) => (text.clone(), Rich::plain(&text)),
        None => (text, crate::drawing_note_paper::note_text(note, said)),
    };
    // Before `status_words` takes the status: the layout reads the whole reading.
    let (layout, layout_why) = layout_on_sheet(s, d, note, &r, &rich, at);
    let (status, why, candidates) = status_words(r.anchor.status);
    let mut warnings = note.anchor.view().map(|view| drawn_warning(s, d, view, note.references())).unwrap_or_default();
    warnings.extend(off_paper(d, note, &rich, at));
    let reply = NoteResult {
        note: ids::encode(id),
        align: note.align,
        record: serde_json::to_value(note).map_err(|e| EngineError::Other(e.to_string()))?,
        status: status.to_string(),
        why,
        point: r.anchor.point.map(|p| [p.x, p.y, p.z]),
        exact: r.anchor.exact,
        candidates,
        branches: r.branches.into_iter().map(branch_result).collect(),
        text,
        fields,
        layout,
        layout_why,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A warning when `note`'s text, reading `text`, runs off the paper of sheet `at` of `d`: its text
/// starts at, is centred on or ends at its place, so a note placed near the paper's edge can run past it. None while its
/// text isn't set, as while a font to fall back to is still being found.
fn off_paper(d: &solidcraft_doc::drawing::Drawing, note: &Note, text: &Rich<String>, at: usize) -> Option<String> {
    const EPS: f64 = 1e-6;
    let size = d.sheets.get(at)?.sheet.size_mm().ok()?;
    let offset = match note.anchor.view() {
        Some(view) => d.view_centre(view).ok()?,
        None => Vec2::ZERO,
    };
    let fonts = solidcraft_sketch::PaperFonts::new(&d.font, &d.language, false);
    let text_box = crate::drawing_note_paper::text_box(note, text, &fonts)?;
    let (min, max) = (text_box.min + offset, text_box.max + offset);
    let on = min.x >= -EPS && min.y >= -EPS && max.x <= size.x + EPS && max.y <= size.y + EPS;
    let stands = match note.align {
        Some(HAlign::Left) => "starting at",
        Some(HAlign::Centre) | None => "centred on",
        Some(HAlign::Right) => "ending at",
    };
    (!on).then(|| {
        format!(
            "its text runs off the paper: it spans {:.1} to {:.1} mm across and {:.1} to {:.1} mm up a {:.0} x {:.0} mm sheet, {stands} its place (move it with drawing.note.edit)",
            min.x, max.x, min.y, max.y, size.x, size.y
        )
    })
}

/// `note` of `d`, on view `view`, read as `r` and saying `text`, laid out as the sheet draws it
/// ([`SetNote::group`]): its group, through the view's frame, its leaders ending where `r` finds what
/// they point at; its view's centre on the sheet; and the note alone on its sheet, moved there, as a
/// scene that passes the paper scene's checks. Or why not, in the sheet's words: its view isn't
/// drawn, its group alone fails the paper scene's checks, or its text still waits for a font.
/// Inspect's layout ([`layout_on_sheet`]) and the Note tool's preview
/// ([`crate::drawing_scene::note_preview_scene`]) both read it, so a draft and the note placed from
/// it are drawn the one way. It measures the view as the dimension's inspect does ([`view_on_sheet`])
/// and reads the model as it is evaluated.
pub(crate) fn alone_on_view(
    s: &Session,
    d: &Drawing,
    note: &Note,
    r: &Resolved,
    text: &Rich<String>,
    view: u64,
) -> std::result::Result<(OnPaper, Vec2, Scene), String> {
    let laying = Laying::on_view(s, d, note, r, view)?;
    let paper = laying.paper(note, SetNote::of(note, text, &laying.lettering));
    let alone = alone_scene(&paper, laying.centre, laying.size)?;
    Ok((paper, laying.centre, alone))
}

/// What a note is laid out with on its sheet beside its own record and text: read once, so a
/// [`NoteDrag`] lays it out again without the model.
struct Laying {
    /// Where its leaders end, from its view's centre.
    tips: Vec<Vec2>,
    line_mm: f64,
    ends: EndStyle,
    /// Asks for a font to fall back to and doesn't wait: add and its dry run run on the window thread.
    lettering: PaperFonts,
    /// Where its group's origin is on the sheet: its view's centre, or the sheet's corner.
    centre: Vec2,
    /// The sheet's size.
    size: Vec2,
}

impl Laying {
    /// `note` of `d` on view `view`, read as `r`, its leaders ending where `r` finds what they point
    /// at. Or why not, in the sheet's words: its view isn't drawn.
    fn on_view(s: &Session, d: &Drawing, note: &Note, r: &Resolved, view: u64) -> std::result::Result<Laying, String> {
        let on = view_on_sheet(s, d, view, note.paths().next().is_some(), INSPECT).map_err(|why| why.to_string())?;
        Ok(Laying {
            tips: note_tips(s, d, note, r, &on.frame, INSPECT),
            line_mm: LineKind::Thin.width_mm(on.line_group),
            ends: d.view_terminator(view),
            lettering: PaperFonts::new(&d.font, &d.language, false),
            centre: on.centre,
            size: on.size,
        })
    }

    /// A note on sheet `at` of `d`, `size` big: from the sheet's corner, with no leader.
    fn on_sheet(d: &Drawing, at: usize, size: Vec2) -> Laying {
        Laying {
            tips: Vec::new(),
            line_mm: sheet_note_line_mm(d, at),
            ends: d.sheet_terminator(at),
            lettering: PaperFonts::new(&d.font, &d.language, false),
            centre: Vec2::ZERO,
            size,
        }
    }

    /// `note` with its text `set`, as the sheet draws it.
    fn paper(&self, note: &Note, set: SetNote) -> OnPaper {
        set.group(note, &self.tips, self.line_mm, self.ends)
    }
}

/// The side of a note's text box a drag takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteSide {
    Left,
    Right,
}

/// A note laid out with a side of its text box dragged ([`NoteDrag::laid`]).
#[derive(Clone, Debug)]
pub struct NoteLaid {
    /// Its place, as `drawing.note.edit` takes it: moved when the side not dragged would move else.
    pub at: [f64; 2],
    /// The box its text takes on the sheet, in millimetres.
    pub text_box_mm: Aabb2,
    /// It alone on its sheet, drawn as the sheet draws it once the edit is made.
    pub scene: Scene,
}

/// One note of the drawing open made ready for a drag of a side of its text box: its text and what
/// it points at are read once, and [`NoteDrag::laid`] is then one layout of this note alone, so the
/// window reflows it under the pointer.
pub struct NoteDrag {
    note: Note,
    text: Rich<String>,
    laying: Laying,
    /// The box its text takes now, from where its place is measured from.
    kept: Aabb2,
    narrowest_mm: f64,
}

impl NoteDrag {
    /// Note `id` of the drawing open, refused as `drawing.note.edit` refuses to edit it, and in the
    /// sheet's words when it isn't drawn or its text isn't set.
    pub fn new(s: &Session, id: u64) -> Result<NoteDrag> {
        let d = s.drawing(EDIT)?;
        let note = d.notes.by_id(id).ok_or_else(|| bad(EDIT, format!("the drawing has no note {}", ids::encode(id))))?;
        refuse_format(note, EDIT)?;
        let laying = match note.anchor.view() {
            Some(view) => {
                let read = crate::drawing_view::ViewSessions::new(s)
                    .read_on(d, &[(id, view)], solidcraft_doc::Document::resolve_notes)
                    .map_err(|e| bad(EDIT, e.to_string()))?;
                let read = read.into_iter().next().ok_or_else(|| bad(EDIT, format!("note {} wasn't read", ids::encode(id))))?;
                Laying::on_view(s, d, note, &read, view).map_err(|why| bad(EDIT, why))?
            }
            None => {
                let at = d.sheet_of(&note.anchor).ok_or_else(|| bad(EDIT, format!("note {} is on no sheet", ids::encode(id))))?;
                let sheet = d.sheets.get(at).ok_or_else(|| bad(EDIT, format!("note {} is on no sheet", ids::encode(id))))?;
                Laying::on_sheet(d, at, sheet.sheet.size_mm().map_err(|e| bad(EDIT, e.to_string()))?)
            }
        };
        let text = crate::drawing_scene::note_text(s, d, note, &mut Tree::new(&s.doc, &s.model.state()));
        NoteDrag::of(note.clone(), text, laying)
    }

    fn of(note: Note, text: Rich<String>, laying: Laying) -> Result<NoteDrag> {
        let unset = || bad(EDIT, "its text has no box on the sheet to resize");
        let kept = SetNote::of(&note, &text, &laying.lettering).text_box(&note).ok_or_else(unset)?;
        // Wrapped as narrow as a note may be, each word stands alone: the box is the widest one's.
        let mut narrow = Note { wrap_mm: Some(*WRAP_MM.start()), ..note.clone() };
        narrow.set_line_breaks();
        let widest_word = SetNote::of(&narrow, &text, &laying.lettering).text_box(&narrow).ok_or_else(unset)?;
        // Up to the next step, so the word itself still fits.
        let narrowest = in_steps((widest_word.size().x / WRAP_STEP_MM - 1e-6).ceil());
        let narrowest_mm = if narrowest.is_finite() { narrowest.clamp(*WRAP_MM.start(), *WRAP_MM.end()) } else { *WRAP_MM.start() };
        Ok(NoteDrag { note, text, laying, kept, narrowest_mm })
    }

    /// The width its lines wrap to with a side of its box dragged `out_mm` away from the other: to a
    /// tenth of a millimetre, no narrower than its widest word (a field's words too) and in a note's
    /// own limits ([`WRAP_MM`]). None until the side has gone half a step, so a press alone sets no width.
    pub fn width_dragged(&self, out_mm: f64) -> Option<f64> {
        let width = self.kept.size().x + out_mm;
        (out_mm.abs() >= WRAP_STEP_MM * 0.5 && !width.is_nan())
            .then(|| in_steps((width / WRAP_STEP_MM).round()).clamp(self.narrowest_mm, *WRAP_MM.end()))
    }

    /// It with `side` of its text box dragged so its lines wrap to `wrap_mm` (`None`: as it is now).
    /// The box's other side stays where it is, whichever way the text is aligned: its place moves by
    /// what that takes, which is nothing where its alignment holds that side already.
    pub fn laid(&self, dragged: Option<(NoteSide, f64)>) -> Result<NoteLaid> {
        let mut note = self.note.clone();
        if let Some((_, wrap_mm)) = dragged {
            note.wrap_mm = Some(wrap_mm);
            // As the edit the release makes breaks them.
            note.set_line_breaks();
        }
        let set = SetNote::of(&note, &self.text, &self.laying.lettering);
        let mut text_box = set.text_box(&note).ok_or_else(|| bad(EDIT, "its text has no box on the sheet to resize"))?;
        let slip = match dragged {
            None => 0.0,
            Some((NoteSide::Left, _)) => (self.kept.max - text_box.max).x,
            Some((NoteSide::Right, _)) => (self.kept.min - text_box.min).x,
        };
        if slip.abs() > SLIP_MM {
            note.at[0] += slip;
            text_box = set.text_box(&note).unwrap_or(text_box);
        }
        let paper = self.laying.paper(&note, set);
        let scene = alone_scene(&paper, self.laying.centre, self.laying.size).map_err(|why| bad(EDIT, why))?;
        let centre = self.laying.centre;
        Ok(NoteLaid { at: note.at, text_box_mm: Aabb2 { min: text_box.min + centre, max: text_box.max + centre }, scene })
    }
}

/// The steps a dragged side sets a note's wrap width in, in millimetres: what the Wrap field shows.
const WRAP_STEP_MM: f64 = 0.1;
/// How far a box's side may slip before its note's place is moved to hold it: rounding.
const SLIP_MM: f64 = 1e-9;

/// `steps` of [`WRAP_STEP_MM`] in millimetres, as the shortest number that says it (62.3).
fn in_steps(steps: f64) -> f64 {
    steps / (1.0 / WRAP_STEP_MM).round()
}

/// Where `note` of `d`, read as `r` and saying `text`, sits on its sheet now (sheet `at` of `d`), as
/// the sheet draws it ([`SetNote::group`]): on a view, as [`alone_on_view`] lays it out, moved to the
/// view's centre; on a sheet, from the sheet's corner. Or none, with why when its status doesn't say
/// it, in the sheet's words: its view isn't drawn, or its group alone fails the paper scene's checks;
/// or its text still waits for a font. A text that can't be set has no box, and a leader too near its
/// text none, and say why.
fn layout_on_sheet(
    s: &Session,
    d: &Drawing,
    note: &Note,
    r: &Resolved,
    text: &Rich<String>,
    at: usize,
) -> (Option<NoteLayoutResult>, Option<String>) {
    let (paper, centre) = match note.anchor.view() {
        Some(view) => match alone_on_view(s, d, note, r, text, view) {
            Ok((paper, centre, _)) => (paper, centre),
            Err(why) => return (None, Some(why)),
        },
        None => {
            let size = match d.sheets.get(at).map(|sheet| sheet.sheet.size_mm()) {
                Some(Ok(size)) => size,
                Some(Err(e)) => return (None, Some(e.to_string())),
                None => return (None, None),
            };
            let laying = Laying::on_sheet(d, at, size);
            let paper = laying.paper(note, SetNote::of(note, text, &laying.lettering));
            if let Err(why) = alone_scene(&paper, Vec2::ZERO, size) {
                return (None, Some(why));
            }
            (paper, Vec2::ZERO)
        }
    };
    // Each point plus the centre, as the sheet moves the group, so the two are the same numbers.
    let at = |p: &Vec2| {
        let p = *p + centre;
        [p.x, p.y]
    };
    let layout = &paper.layout;
    let reply = NoteLayoutResult {
        leaders: layout.lines.iter().map(|(_, line)| line.iter().map(at).collect()).collect(),
        arrows: layout.arrows.iter().map(|(tip, dir)| ArrowResult { tip: at(tip), points: [dir.x, dir.y], end: None }).collect(),
        text_box: layout.text_boxes.first().map(|corners| corners.each_ref().map(at)),
    };
    (Some(reply), paper.why)
}

/// A branch's end in a reply's words.
fn branch_result(end: End) -> BranchResult {
    let point = end.point.map(|p| [p.x, p.y, p.z]);
    let (status, why, candidates) = status_words(end.status);
    BranchResult { status: status.into(), why, point, exact: end.exact, candidates }
}

/// Each field `content` reads, in order, as `values` read it: a note's, and a placed symbol's texts'.
pub(super) fn fields(values: &Values, content: &Content) -> Vec<FieldResult> {
    let field = |part: &Part| {
        let Part::Field { source, key, .. } = part else { return None };
        let (state, value) = match values.state(*source, key) {
            FieldState::Shown(value) => ("shown", Some(value)),
            FieldState::Empty => ("empty", None),
            FieldState::Lost => ("lost", None),
            FieldState::Unknown => ("unknown", None),
        };
        Some(FieldResult { source: *source, key: key.clone(), state: state.into(), value, why: no_field(*source, key) })
    };
    content.0.iter().filter_map(field).collect()
}

#[cfg(test)]
#[path = "drawing_note_tests.rs"]
mod tests;
