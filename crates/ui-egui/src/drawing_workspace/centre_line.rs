//! The Drawing workspace's Center Line tool (#19942). Each click on a hole of one view adds it to
//! the set being made, and the set is on the sheet at once, each change one undo step. Two holes
//! make a centre mark on each and a centre line between them. More holes on that line make it
//! longer, through all of them. A third hole off the line turns the set into a pitch circle, which
//! more holes on it join. A hole on neither is refused, saying why ([`placing_for`]). Every record
//! comes from `drawing.center_marks.from_holes`. A click on a hole of the set drops it from the set.
//! Finish, on the card or as a right-click on the sheet, keeps the set and starts the next one, the
//! tool still in hand; with no set started, Finish puts the tool away. Apply and Enter keep a set
//! of two or more holes too. What is kept has the Overshoot field's length, even one typed after
//! the holes were picked. Esc drops the set being made and takes it off the sheet; with none, it
//! puts the tool away. One hole is the Center Mark tool's (#25430). A hole is a circle or an arc in
//! the model seen face on, picked and shaded with the drawing tools' shared pick ([`edge_pick`]). A
//! click on a hole's or a shaft's outline seen side on takes its axis in place of holes: its centre
//! line goes on the sheet at once, between its two rims' centres (`drawing.center_line.add`), and a
//! second click takes it off (#32740).
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::drawing::centre_circle::HoleFit;
use solidcraft_engine::doc::{Document, expr::Kind, ids};
use solidcraft_engine::drawing_scene::SheetObject;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_ui_text::tr;

use super::close_panel;
use super::edge_pick::{self, Picked, Shape};
use crate::{
    SolveApp,
    drawing_sheet_page::{OnScreen, active_sheet},
    ui_kit,
};

const OVERSHOOT: &str = "ui.drawing_centre_line_tool.overshoot";
const FROM_HOLES: &str = "drawing.center_marks.from_holes";
const REMOVE_CIRCLE: &str = "drawing.center_circle.remove";
const ADD_LINE: &str = "drawing.center_line.add";

/// The tool's overshoot, kept while it is in hand, and the set being made.
pub(super) struct Draft {
    overshoot: String,
    picks: Option<Picks>,
    /// Why the last change to the set was refused, shown until the set changes.
    refused: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        // A length on paper, so in millimetres whatever the design's unit: #16132's tests and
        // ours draw the lines 2 mm past the rim.
        Self { overshoot: "2 mm".into(), picks: None, refused: None }
    }
}

/// The set being made: holes picked on one view of one sheet, as of the revision of the design
/// the tool last changed it at (their strokes are the view's as it was drawn then), and the
/// records they are on the sheet as.
struct Picks {
    sheet: u64,
    revision: u64,
    view: u64,
    holes: Vec<Picked>,
    /// A hole's or a shaft's outline seen side on, in place of holes: its centre line runs along its
    /// axis, between the centres of its face's two rims (#32740).
    axis: Option<Picked>,
    /// The steps that take the set's records off the sheet again, one for each record.
    removes: Vec<(&'static str, Value)>,
    /// The overshoot the records were placed with, in millimetres on paper.
    overshoot_mm: f64,
}

/// How a set's holes go on the sheet ([`placing_for`]).
enum Placing {
    /// A centre line between the holes at these places in the set, and a centre mark on each hole.
    Line([usize; 2]),
    /// All the holes to `drawing.center_marks.from_holes` at once: a pitch circle.
    Circle,
}

/// The tool at paper point `point` of sheet `sheet`, whose objects the page drew are `objects`: a
/// click within `band` millimetres of a hole adds it to the set or drops it from the set, and a
/// click that picks nothing says why ([`super::centre_mark::say_why_nothing`]).
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    objects: &[SheetObject],
    sheet: u64,
    point: Vec2,
    band: f64,
    clicked: bool,
) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_default();
    if draft.picks.as_ref().is_some_and(|picks| !current(picks, sheet, revision)) {
        draft.picks = None;
    }
    if clicked {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((view, hole))) if is_hole(app, &hole) => click_hole(app, &mut draft, (sheet, view), hole),
            Ok(Some((view, line))) if line.is_outline() => {
                let line = edge_pick::with_outline(app, view, line);
                if line.ends.is_some() && !line.is_part_of_cylinder() {
                    click_axis(app, &mut draft, (sheet, view), line);
                } else {
                    app.set_status(tr!("ui.drawing_centre_line_tool.part_round").to_owned(), true);
                }
            }
            Ok(Some(_)) => app.set_status(tr("ui.drawing_centre_line_tool.not_round").to_owned(), true),
            Ok(None) => super::centre_mark::say_why_nothing(app, objects, point, band),
            Err(error) => app.set_status(error, true),
        }
    }
    // The hole a click would take is shaded before the click: a round edge of the set's view,
    // not in the set yet.
    let view = draft.picks.as_ref().map(|picks| picks.view);
    if let Some((on, hole)) = edge_pick::hovered(app, at, sheet, point, band, true)
        && (is_hole(app, &hole) || hole.is_outline())
        && view.is_none_or(|view| view == on)
        && !draft.picks.as_ref().is_some_and(|picks| picks.holes.iter().chain(&picks.axis).any(|picked| picked.same(&hole)))
    {
        edge_pick::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    for hole in draft.picks.iter().flat_map(|picks| picks.holes.iter().chain(&picks.axis)) {
        edge_pick::paint_pick(painter, at, hole.shape, &hole.stroke);
    }
    app.drawing_workspace.centre_line = Some(draft);
}

/// Whether a pick is a hole: a round edge seen face on with a centre in the model, as the Center
/// Mark tool asks. A curved face's round outline (a sphere's) is no edge, and a curve round only as
/// the view sees it has no centre ([`Picked::has_centre`]).
fn is_hole(app: &SolveApp, pick: &Picked) -> bool {
    matches!(pick.shape, Shape::Round(_)) && !pick.is_outline() && pick.has_centre(app)
}

/// A click on a hole of view `view` on sheet `sheet`: a hole of the set leaves it, any other joins
/// it, and the set on the sheet changes to match ([`change_set`]). Every hole is on the set's view:
/// a new set starts after Finish.
fn click_hole(app: &mut SolveApp, draft: &mut Draft, (sheet, view): (u64, u64), hole: Picked) {
    let mut holes = match &draft.picks {
        Some(picks) if picks.view != view => {
            app.set_status(tr!("ui.drawing_centre_line_tool.one_view").to_owned(), true);
            return;
        }
        // Holes and an axis make different lines: a hole picked starts again from the axis.
        Some(picks) => picks.holes.clone(),
        None => Vec::new(),
    };
    match holes.iter().position(|picked| picked.same(&hole)) {
        Some(at) => {
            holes.remove(at);
        }
        None => holes.push(hole),
    }
    change_set(app, draft, (sheet, view), holes, None);
}

/// A click on a round's outline seen side on, on view `view` of sheet `sheet`: its axis takes the
/// set's place, or leaves it if it is the axis there, and the sheet changes to match
/// ([`change_set`]). Every pick is on the set's view, as a hole's is.
fn click_axis(app: &mut SolveApp, draft: &mut Draft, (sheet, view): (u64, u64), line: Picked) {
    if draft.picks.as_ref().is_some_and(|picks| picks.view != view) {
        app.set_status(tr!("ui.drawing_centre_line_tool.one_view").to_owned(), true);
        return;
    }
    let again = draft.picks.as_ref().and_then(|picks| picks.axis.as_ref()).is_some_and(|axis| axis.same(&line));
    change_set(app, draft, (sheet, view), Vec::new(), (!again).then_some(line));
}

/// Changes the set being made to `holes`, or to `axis`, on view `view` of sheet `sheet`, in one undo
/// step: the set's records come off the sheet and what the new picks make goes on ([`place`]). A
/// refusal says why, on the status line and in the card, and leaves the set as it was.
fn change_set(app: &mut SolveApp, draft: &mut Draft, (sheet, view): (u64, u64), holes: Vec<Picked>, axis: Option<Picked>) {
    let removes = draft.picks.as_ref().map(|picks| picks.removes.clone()).unwrap_or_default();
    match place(app, &draft.overshoot, view, (&holes, axis.as_ref()), removes) {
        Ok((removes, overshoot_mm)) => {
            let revision = app.session.revision;
            draft.refused = None;
            draft.picks = (!holes.is_empty() || axis.is_some()).then_some(Picks { sheet, revision, view, holes, axis, removes, overshoot_mm });
        }
        Err(why) => {
            app.set_status(why.clone(), true);
            draft.refused = Some(why);
        }
    }
}

/// Runs, as one undo step, `removes` (the steps that take the set's records off the sheet) and the
/// steps that put on what the picks make in view `view`: an axis's centre line from one rim's centre
/// to the other's, or what the holes make ([`groups`]). The steps that take the new records off
/// again, and the overshoot they were placed with. One hole or none, and no axis, makes nothing.
fn place(
    app: &mut SolveApp,
    overshoot: &str,
    view: u64,
    (holes, axis): (&[Picked], Option<&Picked>),
    removes: Vec<(&'static str, Value)>,
) -> Result<(Vec<(&'static str, Value)>, f64), String> {
    let groups = if holes.len() < 2 || axis.is_some() { Vec::new() } else { groups(app, view, holes)? };
    let rims = axis.and_then(|axis| axis.ends.map(|[a, b]| [axis.centre_of(a), axis.centre_of(b)]));
    // Only what goes on the sheet reads the overshoot, so a drop is never refused for it.
    let overshoot_mm = if groups.is_empty() && rims.is_none() { 0.0 } else { overshoot_mm(&app.session.doc, overshoot)? };
    let view = ids::encode(view);
    let made_from = removes.len();
    let mut steps = removes;
    steps.extend(rims.map(|[a, b]| (ADD_LINE, json!({"view": view, "a": a, "b": b, "overshoot_mm": overshoot_mm}))));
    steps.extend(groups.iter().map(|group| {
        let holes: Vec<Value> = group.iter().map(|hole| hole.edge()).collect();
        (FROM_HOLES, json!({"view": view, "holes": holes, "overshoot_mm": overshoot_mm}))
    }));
    let replies = app.run_as_one_with_replies(&steps)?;
    Ok((replies.iter().skip(made_from).flat_map(removes_of).collect(), overshoot_mm))
}

/// The holes each `drawing.center_marks.from_holes` step takes ([`placing_for`]): all of them, or a
/// line's two end holes first and then each hole between them alone, for its centre mark.
fn groups<'a>(app: &SolveApp, view: u64, holes: &'a [Picked]) -> Result<Vec<Vec<&'a Picked>>, String> {
    let drawing = app.session.drawing("drawing.inspect").map_err(|error| error.to_string())?;
    let edges: Option<Vec<_>> = holes.iter().map(|hole| hole.reference(app)).collect();
    let fit = edges.and_then(|edges| app.session.doc.hole_centres_fit(&app.session.model, drawing, view, &edges));
    match placing_for(fit) {
        Some(Placing::Circle) => Ok(vec![holes.iter().collect()]),
        Some(Placing::Line(ends)) => {
            let ends_first = ends.iter().filter_map(|end| holes.get(*end)).collect();
            let between = holes.iter().enumerate().filter(|(at, _)| !ends.contains(at)).map(|(_, hole)| vec![hole]);
            Ok(std::iter::once(ends_first).chain(between).collect())
        }
        None => Err(tr!("ui.drawing_centre_line_tool.on_neither").to_owned()),
    }
}

/// How a set's holes go on the sheet, from how their centres lie (`fit`, by the pitch circle's own
/// test and tolerance: [`Document::hole_centres_fit`]). Cam's rule (14 Dec): holes on one line, as
/// two always are, make a centre line between the end holes; holes on one circle off that line, as
/// a third hole off the line makes them, a pitch circle; a hole on neither is refused, because a
/// new line or circle starts after Finish. Holes not found face on go to the engine as a circle,
/// so that it says why.
fn placing_for(fit: Option<HoleFit>) -> Option<Placing> {
    match fit {
        Some(HoleFit::Line(ends)) => Some(Placing::Line(ends)),
        Some(HoleFit::Circle) | None => Some(Placing::Circle),
        Some(HoleFit::Neither) => None,
    }
}

/// The steps that take off the records a `drawing.center_marks.from_holes` reply names, or the line
/// a `drawing.center_line.add` reply names.
fn removes_of(reply: &Value) -> Vec<(&'static str, Value)> {
    if let Some(line) = reply.get("line").filter(|line| line.is_string()) {
        return vec![("drawing.center_line.remove", json!({"line": line}))];
    }
    let kinds =
        [("marks", "drawing.center_mark.remove", "mark"), ("lines", "drawing.center_line.remove", "line"), ("circles", REMOVE_CIRCLE, "circle")];
    kinds
        .into_iter()
        .flat_map(|(list, remove, key)| {
            reply
                .get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(move |id| (remove, Value::Object(Map::from_iter([(key.to_owned(), id.clone())]))))
        })
        .collect()
}

/// Whether picks still stand: made on `sheet` at this `revision` of the design. Picks from another
/// sheet, or from before an edit or undo, name holes that may have moved, and records that may be
/// gone.
fn current(picks: &Picks, sheet: u64, revision: u64) -> bool {
    picks.sheet == sheet && picks.revision == revision
}

/// Drops picks that no longer stand ([`current`]) on the sheet shown now.
fn drop_stale(app: &mut SolveApp) {
    let (sheet, revision) = (active_sheet(app), app.session.revision);
    if let Some(draft) = app.drawing_workspace.centre_line.as_mut()
        && draft.picks.as_ref().is_some_and(|picks| sheet.is_none_or(|sheet| !current(picks, sheet, revision)))
    {
        draft.picks = None;
    }
}

/// Whether a set makes something on the sheet: two or more holes, or an axis.
fn makes_something(picks: &Picks) -> bool {
    picks.holes.len() >= 2 || picks.axis.is_some()
}

/// OK (Apply or Enter): keeps a set of two or more holes, or an axis, at the Overshoot field's value
/// ([`keep_set`]), and the next click starts a new set. One hole stays picked, waiting for another.
pub(crate) fn apply(app: &mut SolveApp) {
    drop_stale(app);
    if app.drawing_workspace.centre_line.as_ref().and_then(|draft| draft.picks.as_ref()).is_some_and(makes_something) {
        keep_set(app);
    }
}

/// Finish's question for Center Line ([`super::finish_tool`]): with a set started, Finish keeps it
/// ([`keep_set`]) and the tool stays in hand for the next one (true); with none, the tool may go
/// (false).
pub(super) fn finish_set(app: &mut SolveApp) -> bool {
    drop_stale(app);
    let started = app.drawing_workspace.centre_line.as_ref().is_some_and(|draft| draft.picks.is_some());
    if started {
        keep_set(app);
    }
    started
}

/// Keeps the set being made, put on the sheet again first when the Overshoot field reads other than
/// what the set was placed with, so that what is kept is what the card shows ([`place`]). A refused
/// value keeps the set and says why, on the status line and in the card.
fn keep_set(app: &mut SolveApp) {
    let Some(mut draft) = app.drawing_workspace.centre_line.take() else { return };
    match place_at_overshoot(app, &mut draft) {
        Ok(()) => (draft.picks, draft.refused) = (None, None),
        Err(why) => {
            app.set_status(why.clone(), true);
            draft.refused = Some(why);
        }
    }
    app.drawing_workspace.centre_line = Some(draft);
}

/// Puts a set of two or more holes, or an axis, on the sheet again, in one undo step, when the
/// Overshoot field's length differs from the one its records have. One hole has no records to change.
fn place_at_overshoot(app: &mut SolveApp, draft: &mut Draft) -> Result<(), String> {
    let Some(picks) = draft.picks.as_ref().filter(|picks| makes_something(picks)) else { return Ok(()) };
    if overshoot_mm(&app.session.doc, &draft.overshoot)?.to_bits() == picks.overshoot_mm.to_bits() {
        return Ok(());
    }
    let (sheet, view, holes, axis) = (picks.sheet, picks.view, picks.holes.clone(), picks.axis.clone());
    let (removes, overshoot_mm) = place(app, &draft.overshoot, view, (&holes, axis.as_ref()), picks.removes.clone())?;
    let revision = app.session.revision;
    draft.picks = Some(Picks { sheet, revision, view, holes, axis, removes, overshoot_mm });
    Ok(())
}

/// Enter with the sheet, not a field, taking keys: OK, when OK is on (two or more holes in the
/// set, as of this revision). Whether the tool took the key; otherwise Enter is left to the rest of
/// the app, as the Dimension tool's Enter is ([`super::dimension::place_preview`]).
pub(crate) fn apply_by_enter(app: &mut SolveApp) -> bool {
    if !super::placing_centre_line(app) {
        return false;
    }
    drop_stale(app);
    let ready = app.drawing_workspace.centre_line.as_ref().and_then(|draft| draft.picks.as_ref()).is_some_and(makes_something);
    if ready {
        apply(app);
    }
    ready
}

/// The overshoot field's length on paper in millimetres: a number, a parameter or a formula.
fn overshoot_mm(doc: &Document, text: &str) -> Result<f64, String> {
    let label = tr(OVERSHOOT);
    crate::length_input::no_definition(text, label)?;
    doc.eval(text, Kind::Length).map_err(|error| format!("{label}: {error}"))
}

/// What the set is on the sheet, or why its last change was refused.
fn result_line(draft: &Draft) -> String {
    if let Some(why) = &draft.refused {
        return why.clone();
    }
    let Some(picks) = &draft.picks else { return tr!("ui.drawing_centre_line_tool.none").to_owned() };
    if picks.axis.is_some() {
        return tr!("ui.drawing_centre_line_tool.axis").to_owned();
    }
    let circle = picks.removes.iter().any(|(remove, _)| *remove == REMOVE_CIRCLE);
    let key = match (circle, picks.holes.len()) {
        (true, _) => "ui.drawing_centre_line_tool.circle",
        (false, 0 | 1) => "ui.drawing_centre_line_tool.one",
        (false, 2) => "ui.drawing_centre_line_tool.line",
        (false, _) => "ui.drawing_centre_line_tool.long_line",
    };
    solidcraft_ui_text::format(key, &[("count", &picks.holes.len().to_string())])
}

/// The tool's card, drawn every frame while the tool is in hand ([`crate::drawing_center_line_tool_panel`]
/// builds it). Apply keeps the set and starts the next; Finish does too, or puts the tool away with
/// no set started; the Holes selector's × drops the set; Escape drops it first, then puts the tool
/// away; the close button drops it and puts the tool away.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    drop_stale(app);
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_default();
    let holes = draft.picks.as_ref().map_or(0, |picks| picks.holes.len() + usize::from(picks.axis.is_some()));
    let result = result_line(&draft);
    let mut clear = false;
    let rows = crate::drawing_center_line_tool_panel::Rows {
        holes,
        result: &result,
        refused: draft.refused.is_some(),
        overshoot: &mut draft.overshoot,
        clear: &mut clear,
    };
    let answer = crate::drawing_center_line_tool_panel::placing(app, ctx, rows);
    app.drawing_workspace.centre_line = Some(draft);
    if clear {
        clear_picks(app);
    }
    match answer {
        Some(ui_kit::Action::Apply) => apply(app),
        Some(ui_kit::Action::Ok) => {
            super::finish_tool(app);
        }
        // The first Escape only drops the set; the next puts the tool away.
        Some(ui_kit::Action::Cancel) if app.esc_handled && clear_picks(app) => {}
        Some(ui_kit::Action::Cancel) => {
            clear_picks(app);
            close_panel(app);
        }
        _ => {}
    }
}

/// Drops the set being made, keeping the tool: the first Esc, or the Holes selector's ×. Its
/// records come off the sheet in one undo step. A removal the engine refuses (a save under way)
/// keeps the set, so the next Esc tries again. Whether there was a set.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    drop_stale(app);
    let Some(draft) = app.drawing_workspace.centre_line.as_mut() else { return false };
    draft.refused = None;
    let Some(removes) = draft.picks.as_ref().map(|picks| picks.removes.clone()) else { return false };
    match app.run_as_one(&removes) {
        Ok(()) => {
            if let Some(draft) = app.drawing_workspace.centre_line.as_mut() {
                draft.picks = None;
            }
        }
        Err(why) => app.set_status(why, true),
    }
    true
}

/// How many holes are in the set being made, for tests.
#[cfg(test)]
pub(crate) fn picked(app: &SolveApp) -> usize {
    app.drawing_workspace
        .centre_line
        .as_ref()
        .and_then(|draft| draft.picks.as_ref())
        .map_or(0, |picks| picks.holes.len() + usize::from(picks.axis.is_some()))
}

/// The panel's result line, for tests.
#[cfg(test)]
pub(crate) fn result(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.centre_line.as_ref().map(result_line)
}

/// Makes the set's removal fail, as a refused command does, for tests: its first step names a mark
/// that isn't there.
#[cfg(test)]
pub(crate) fn refuse_removal(app: &mut SolveApp) {
    if let Some(picks) = app.drawing_workspace.centre_line.as_mut().and_then(|draft| draft.picks.as_mut())
        && let Some(first) = picks.removes.first_mut()
    {
        *first = ("drawing.center_mark.remove", json!({"mark": ids::encode(u64::MAX >> 12)}));
    }
}

/// Types `text` into the Overshoot field, for tests.
#[cfg(test)]
pub(crate) fn set_overshoot(app: &mut SolveApp, text: &str) {
    if let Some(draft) = app.drawing_workspace.centre_line.as_mut() {
        draft.overshoot = text.into();
    }
}
