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
//! puts the tool away. One hole is the Center Mark tool's (#25430). Both tools pick face-on
//! circles and open model arcs, including projected ones ([`super::centre_mark::markable`]).
//!
//! A set that starts with a straight edge is a centre line between two edges instead (#32487): the
//! second straight edge places it at once, from `drawing.center_line.between`, and the next click
//! starts a new set. A set takes one kind of pick: a hole in a set of edges, or an edge in a set of
//! holes, is refused, saying why ([`placing_for`]).
//!
//! With no set started, a click on one outline of a whole cylinder seen from the side places its
//! axis at once: the centre line from one rim's centre to the other's ([`place_axis`]). A straight
//! outline of part of a cylinder, such as a rounded corner's, is no axis: it is picked as the edge
//! it runs along, a straight edge like any other ([`as_edge`], #45604).
//!
//! A line on an axis or between two edges that its view already has isn't placed again, and the tool
//! says so ([`check_new`]).
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::drawing::centre_circle::HoleFit;
use solidcraft_engine::doc::drawing::centre_line::LineEnds;
use solidcraft_engine::doc::drawing::dimension::{CornerPick, EdgePick};
use solidcraft_engine::doc::{Document, expr::Kind, ids};
use solidcraft_engine::drawing_scene::SheetObject;
use solidcraft_kernel::api::record::Vec2;

use super::close_panel;
use super::edge_pick::{self, Picked, Shape};
use crate::{
    SolveApp,
    drawing_sheet_page::{OnScreen, active_sheet},
    ui_kit,
};

const FROM_HOLES: &str = "drawing.center_marks.from_holes";
const BETWEEN: &str = "drawing.center_line.between";
const AXIS: &str = "drawing.center_line.add";
const REMOVE_CIRCLE: &str = "drawing.center_circle.remove";

/// The tool's overshoot and option, kept while it is in hand, and the set being made.
pub(super) struct Draft {
    overshoot: String,
    /// The Lines from Center option: a pitch circle's radial lines start at the circle's centre.
    from_centre: bool,
    picks: Option<Picks>,
    /// Why the last change to the set was refused, shown until the set changes.
    refused: Option<String>,
}

impl Draft {
    /// A tool just taken up: its overshoot starts at the drawing's centre style's extension
    /// ([`super::centre_mark::centre_style`]), 2 mm unless the drawing sets another. A length on
    /// paper, so in millimetres whatever the design's unit.
    fn new(app: &SolveApp) -> Self {
        let overshoot = format!("{} mm", super::centre_mark::centre_style(app).extension_mm);
        Self { overshoot, from_centre: false, picks: None, refused: None }
    }
}

/// The set being made: holes, or edges, picked on one view of one sheet, as of the revision of the
/// design the tool last changed it at (their strokes are the view's as it was drawn then), and the
/// records they are on the sheet as.
struct Picks {
    sheet: u64,
    revision: u64,
    view: u64,
    kind: SetOf,
    picked: Vec<Picked>,
    /// The steps that take the set's records off the sheet again, one for each record.
    removes: Vec<(&'static str, Value)>,
    /// The overshoot the records were placed with, in millimetres on paper.
    overshoot_mm: f64,
    /// Whether they were placed with their radial lines from the circle's centre.
    from_centre: bool,
}

/// What a set is made of: its first pick decides, and every pick after it is of the same kind.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SetOf {
    /// Holes: a centre mark on each and a centre line through them, or a pitch circle.
    Holes,
    /// Straight edges: the centre line between two of them.
    Edges,
}

/// How a set goes on the sheet ([`placing_for`]).
enum Placing {
    /// A centre line between the holes at these places in the set, and a centre mark on each hole.
    Line([usize; 2]),
    /// All the holes to `drawing.center_marks.from_holes` at once: a pitch circle.
    Circle,
    /// The centre line between the set's two edges, from `drawing.center_line.between`.
    Between,
}

/// One command's worth of a set ([`groups`]).
enum Step<'a> {
    /// Holes to `drawing.center_marks.from_holes`.
    Holes(Vec<&'a Picked>),
    /// Two straight edges to `drawing.center_line.between`.
    Between([&'a Picked; 2]),
}

/// The tool at paper point `point` of sheet `sheet`, whose objects the page drew are `objects`: a
/// click within `band` millimetres of a hole or a straight edge adds it to the set or drops it from
/// the set, and a click that picks nothing says why ([`super::centre_mark::say_why_nothing`]).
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
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_else(|| Draft::new(app));
    if draft.picks.as_ref().is_some_and(|picks| !current(picks, sheet, revision)) {
        draft.picks = None;
    }
    if clicked {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((view, pick))) => match as_edge(app, view, pick, point) {
                pick if pick.is_outline() => place_axis(app, &mut draft, view, pick),
                pick => match kind_of(app, view, &pick) {
                    Some(kind) => click_pick(app, &mut draft, (sheet, view), kind, pick),
                    None => app.set_status(tr!("ui.drawing_centre_line_tool.not_a_pick").to_owned(), true),
                },
            },
            Ok(None) => super::centre_mark::say_why_nothing(app, objects, point, band),
            Err(error) => app.set_status(error, true),
        }
    }
    // What a click would take is shaded before the click: a hole or a straight edge of the set's
    // view and kind, not in the set yet, or with no set started, an outline seen from the side.
    let hovered = edge_pick::hovered(app, at, sheet, point, band, true);
    // An outline is shaded with no set started whatever it is; a started set asks what it is.
    let hovered = hovered.map(|(on, pick)| if draft.picks.is_some() { (on, as_edge(app, on, pick, point)) } else { (on, pick) });
    if let Some((on, pick)) = hovered
        && match (kind_of(app, on, &pick), &draft.picks) {
            (Some(kind), Some(picks)) => picks.view == on && picks.kind == kind && !picks.picked.iter().any(|picked| picked.same(&pick)),
            (Some(_), None) => true,
            (None, picks) => picks.is_none() && pick.is_outline() && matches!(pick.shape, Shape::Straight(_)),
        }
    {
        edge_pick::paint_pick(painter, at, pick.shape, &pick.stroke);
    }
    for picked in draft.picks.iter().flat_map(|picks| &picks.picked) {
        edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
    }
    app.drawing_workspace.centre_line = Some(draft);
}

/// A straight outline of part of a cylinder as the edge it runs along, where the flat face beside
/// the round meets it, at `point`: a side of the part, not the side of a cylinder with an axis to
/// draw. Any other pick, or an outline that runs along no edge, as it is.
fn as_edge(app: &SolveApp, view: u64, pick: Picked, point: Vec2) -> Picked {
    if !pick.is_outline() || !matches!(pick.shape, Shape::Straight(_)) {
        return pick;
    }
    let read = edge_pick::with_traced(app, view, edge_pick::with_outline(app, view, pick.clone()), point);
    read.traced_edge().unwrap_or(pick)
}

/// What a set the pick can join is made of: a hole, or a straight edge (an edge-on rim draws as one
/// too, and is read as the line it draws). An open arc seen obliquely is a hole even where its stroke
/// is drawn as a chord, as the Center Mark tool reads it. `None` for anything else the sheet draws.
fn kind_of(app: &SolveApp, view: u64, pick: &Picked) -> Option<SetOf> {
    if super::centre_mark::markable(app, view, pick) {
        Some(SetOf::Holes)
    } else if matches!(pick.shape, Shape::Straight(_)) && !pick.is_outline() {
        Some(SetOf::Edges)
    } else {
        None
    }
}

/// A click on a hole or straight edge (`kind`) of view `view` on sheet `sheet`: a pick of the set
/// leaves it, any other joins it, and the set on the sheet changes to match ([`change_set`]). Every
/// pick is on the set's view and of its kind: a new set starts after Finish.
fn click_pick(app: &mut SolveApp, draft: &mut Draft, (sheet, view): (u64, u64), kind: SetOf, pick: Picked) {
    let mut picked = match &draft.picks {
        Some(picks) if picks.view != view => {
            app.set_status(tr!("ui.drawing_centre_line_tool.one_view").to_owned(), true);
            return;
        }
        Some(picks) if picks.kind != kind => {
            say_mixed(app, picks.kind);
            return;
        }
        Some(picks) => picks.picked.clone(),
        None => Vec::new(),
    };
    match picked.iter().position(|p| p.same(&pick)) {
        Some(at) => {
            picked.remove(at);
        }
        None => picked.push(pick),
    }
    change_set(app, draft, (sheet, view), kind, picked);
}

/// Says on the status line that a set of `kind` takes only picks of its own kind.
fn say_mixed(app: &mut SolveApp, kind: SetOf) {
    let why = match kind {
        SetOf::Holes => tr!("ui.drawing_centre_line_tool.mixed_holes"),
        SetOf::Edges => tr!("ui.drawing_centre_line_tool.mixed_edges"),
    };
    app.set_status(why.to_owned(), true);
}

/// A click on an outline (`pick`) of view `view`: with no set started, the centre line on the axis
/// of the whole cylinder it outlines, from one rim's centre to the other's, in one undo step. It is
/// refused, saying why, for the outline of part of a cylinder (a fillet's quarter round, which has
/// no rim to rim length), of a face on no cylinder, or of one without two rims, and on an axis that
/// has its line already ([`check_new`]).
fn place_axis(app: &mut SolveApp, draft: &mut Draft, view: u64, pick: Picked) {
    if let Some(picks) = &draft.picks {
        say_mixed(app, picks.kind);
        return;
    }
    let pick = edge_pick::with_outline(app, view, pick);
    let rims = pick.ends.filter(|_| pick.outline.is_some() && !pick.is_part_of_cylinder());
    let Some([a, b]) = rims else {
        app.set_status(tr!("ui.drawing_centre_line_tool.not_axis").to_owned(), true);
        return;
    };
    let centre = |rim: usize| {
        let rim = CornerPick::Centre(EdgePick::Index { body: pick.body.clone(), index: rim });
        app.session.doc.corner_reference(&app.session.model, &rim, &pick.path).ok()
    };
    let runs = centre(a).zip(centre(b)).map(|(a, b)| LineEnds::Points { a, b });
    let new = check_new(app, view, runs).and_then(|()| overshoot_mm(&app.session.doc, &draft.overshoot));
    let placed = new.and_then(|overshoot_mm| {
        let line = json!({"view": ids::encode(view), "a": pick.centre_of(a), "b": pick.centre_of(b), "overshoot_mm": overshoot_mm});
        app.run(AXIS, line).map_err(|error| super::refusal(AXIS, &error))
    });
    match placed {
        Ok(_) => draft.refused = None,
        Err(why) => {
            app.set_status(why.clone(), true);
            draft.refused = Some(why);
        }
    }
}

/// Refuses the centre line between `runs` in view `view`, in words, when the view has it already
/// ([`Document::centre_line_there`]): another on top of it would show as one line and take two
/// deletes. Ends that aren't found are left to the command, which says why.
fn check_new(app: &SolveApp, view: u64, runs: Option<LineEnds>) -> Result<(), String> {
    let (s, Some(runs)) = (&app.session, runs) else { return Ok(()) };
    let drawing = s.drawing("drawing.inspect").map_err(|error| error.to_string())?;
    match s.doc.centre_line_there(&s.model, drawing, view, &runs) {
        Some(_) => Err(tr!("ui.drawing_centre_line_tool.already").to_owned()),
        None => Ok(()),
    }
}

/// Changes the set being made to `picked`, of `kind`, on view `view` of sheet `sheet`, in one undo
/// step: the set's records come off the sheet and what `picked` make goes on ([`place`]). A line
/// between two edges is done once it is on the sheet, and the next click starts a new set. A
/// refusal says why, on the status line and in the card, and leaves the set as it was.
fn change_set(app: &mut SolveApp, draft: &mut Draft, (sheet, view): (u64, u64), kind: SetOf, picked: Vec<Picked>) {
    let removes = draft.picks.as_ref().map(|picks| picks.removes.clone()).unwrap_or_default();
    let overshoot_mm = overshoot_mm(&app.session.doc, &draft.overshoot);
    match place(app, (overshoot_mm, draft.from_centre), view, kind, &picked, removes) {
        Ok((removes, overshoot_mm)) => {
            let revision = app.session.revision;
            draft.refused = None;
            let done = kind == SetOf::Edges && picked.len() == 2;
            draft.picks = (!picked.is_empty() && !done).then_some(Picks {
                sheet,
                revision,
                view,
                kind,
                picked,
                removes,
                overshoot_mm,
                from_centre: draft.from_centre,
            });
        }
        Err(why) => {
            app.set_status(why.clone(), true);
            draft.refused = Some(why);
        }
    }
}

/// Runs, as one undo step, `removes` (the steps that take the set's records off the sheet) and the
/// steps that put on what `picked` (of `kind`) make in view `view` ([`groups`]), with an overshoot
/// in millimetres (or why the card's is refused) and the choice to start a pitch circle's radial
/// lines at the circle's centre. The steps that take the new records off again, and the overshoot
/// they were placed with. One pick or none makes nothing.
fn place(
    app: &mut SolveApp,
    (overshoot_mm, from_centre): (Result<f64, String>, bool),
    view: u64,
    kind: SetOf,
    picked: &[Picked],
    removes: Vec<(&'static str, Value)>,
) -> Result<(Vec<(&'static str, Value)>, f64), String> {
    let groups = if picked.len() < 2 { Vec::new() } else { groups(app, view, kind, picked)? };
    // Only what goes on the sheet reads the overshoot, so a drop is never refused for it.
    let overshoot_mm = if groups.is_empty() { 0.0 } else { overshoot_mm? };
    let view = ids::encode(view);
    let made_from = removes.len();
    let mut steps = removes;
    steps.extend(groups.iter().map(|group| match group {
        Step::Holes(holes) => {
            let holes: Vec<Value> = holes.iter().map(|hole| hole.edge()).collect();
            (FROM_HOLES, json!({"view": view, "holes": holes, "overshoot_mm": overshoot_mm, "from_centre": from_centre}))
        }
        Step::Between([a, b]) => (BETWEEN, json!({"view": view, "a": a.edge(), "b": b.edge(), "overshoot_mm": overshoot_mm})),
    }));
    // A refusal names the tool that refused, or one that doesn't say by what it was making, or
    // else by what it was taking off.
    let tool = steps.get(made_from).or(steps.first()).map_or(BETWEEN, |(command, _)| *command);
    let replies = app.run_as_one_with_replies(&steps).map_err(|error| super::refusal(tool, &error))?;
    Ok((replies.iter().skip(made_from).flat_map(removes_of).collect(), overshoot_mm))
}

/// The steps a set of `kind` takes ([`placing_for`]): its two edges to one centre line between
/// them; or holes to `drawing.center_marks.from_holes`, all of them at once, or a line's two end
/// holes first and then each hole between them alone, for its centre mark.
fn groups<'a>(app: &SolveApp, view: u64, kind: SetOf, picked: &'a [Picked]) -> Result<Vec<Step<'a>>, String> {
    let fit = match kind {
        SetOf::Holes => {
            let drawing = app.session.drawing("drawing.inspect").map_err(|error| error.to_string())?;
            let edges: Option<Vec<_>> = picked.iter().map(|hole| hole.reference(app)).collect();
            edges.and_then(|edges| app.session.doc.hole_centres_fit(&app.session.model, drawing, view, &edges))
        }
        SetOf::Edges => None,
    };
    match placing_for(kind, fit) {
        Some(Placing::Circle) => Ok(vec![Step::Holes(picked.iter().collect())]),
        Some(Placing::Line(ends)) => {
            let ends_first = Step::Holes(ends.iter().filter_map(|end| picked.get(*end)).collect());
            let between = picked.iter().enumerate().filter(|(at, _)| !ends.contains(at)).map(|(_, hole)| Step::Holes(vec![hole]));
            Ok(std::iter::once(ends_first).chain(between).collect())
        }
        Some(Placing::Between) => match picked {
            [a, b] => {
                let runs = a.reference(app).zip(b.reference(app)).map(|(a, b)| LineEnds::Between { a, b });
                check_new(app, view, runs)?;
                Ok(vec![Step::Between([a, b])])
            }
            _ => Ok(Vec::new()),
        },
        None => Err(tr!("ui.drawing_centre_line_tool.on_neither").to_owned()),
    }
}

/// How a set of `kind` goes on the sheet. Two straight edges make the centre line between them.
/// Holes go by how their centres lie (`fit`, by the pitch circle's own test and tolerance:
/// [`Document::hole_centres_fit`]). Cam's rule (14 Dec): holes on one line, as two always are, make
/// a centre line between the end holes; holes on one circle off that line, as a third hole off the
/// line makes them, a pitch circle; a hole on neither is refused, because a new line or circle
/// starts after Finish. Holes not found face on go to the engine as a circle, so that it says why.
fn placing_for(kind: SetOf, fit: Option<HoleFit>) -> Option<Placing> {
    match (kind, fit) {
        (SetOf::Edges, _) => Some(Placing::Between),
        (SetOf::Holes, Some(HoleFit::Line(ends))) => Some(Placing::Line(ends)),
        (SetOf::Holes, Some(HoleFit::Circle) | None) => Some(Placing::Circle),
        (SetOf::Holes, Some(HoleFit::Neither)) => None,
    }
}

/// The steps that take off the records a `drawing.center_marks.from_holes` reply names.
fn removes_of(reply: &Value) -> Vec<(&'static str, Value)> {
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

/// OK (Apply or Enter): keeps a set of two or more holes at the Overshoot field's value
/// ([`keep_set`]), and the next click starts a new set. One hole stays picked, waiting for another.
pub(crate) fn apply(app: &mut SolveApp) {
    drop_stale(app);
    if app.drawing_workspace.centre_line.as_ref().and_then(|draft| draft.picks.as_ref()).is_some_and(|picks| picks.picked.len() >= 2) {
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
    match place_as_shown(app, &mut draft) {
        Ok(()) => (draft.picks, draft.refused) = (None, None),
        Err(why) => {
            app.set_status(why.clone(), true);
            draft.refused = Some(why);
        }
    }
    app.drawing_workspace.centre_line = Some(draft);
}

/// Puts a set of two or more holes on the sheet again, in one undo step, when the Overshoot field's
/// length differs from the one its records have, or a pitch circle's radial lines start elsewhere
/// than the card says. One hole has no records to change.
fn place_as_shown(app: &mut SolveApp, draft: &mut Draft) -> Result<(), String> {
    let Some(picks) = draft.picks.as_ref().filter(|picks| picks.picked.len() >= 2) else { return Ok(()) };
    let same_lines = draft.from_centre == picks.from_centre || !is_circle(picks);
    let overshoot_mm = overshoot_mm(&app.session.doc, &draft.overshoot)?;
    if overshoot_mm.to_bits() == picks.overshoot_mm.to_bits() && same_lines {
        return Ok(());
    }
    place_again(app, draft, overshoot_mm)
}

/// Puts the set on the sheet again, in one undo step, at `overshoot_mm` and with its pitch circle's
/// radial lines starting where the card says.
fn place_again(app: &mut SolveApp, draft: &mut Draft, overshoot_mm: f64) -> Result<(), String> {
    let Some(picks) = &draft.picks else { return Ok(()) };
    let (sheet, view, kind, picked) = (picks.sheet, picks.view, picks.kind, picks.picked.clone());
    let (removes, overshoot_mm) = place(app, (Ok(overshoot_mm), draft.from_centre), view, kind, &picked, picks.removes.clone())?;
    let revision = app.session.revision;
    draft.picks = Some(Picks { sheet, revision, view, kind, picked, removes, overshoot_mm, from_centre: draft.from_centre });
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
    let ready = app.drawing_workspace.centre_line.as_ref().and_then(|draft| draft.picks.as_ref()).is_some_and(|picks| picks.picked.len() >= 2);
    if ready {
        apply(app);
    }
    ready
}

/// The overshoot field's length on paper in millimetres: a number, a parameter or a formula, 0 while
/// the field is empty. Anything else is refused in the card's own words.
fn overshoot_mm(doc: &Document, text: &str) -> Result<f64, String> {
    // The field keeps no expression, so `name = value` defines nothing here (#4071).
    let length = match (crate::length_input::no_definition(text, ""), text.trim()) {
        (Err(_), _) => None,
        (Ok(()), "") => Some(0.0),
        (Ok(()), typed) => doc.eval(typed, Kind::Length).ok(),
    };
    length.filter(|mm| *mm >= 0.0).ok_or_else(|| tr!("ui.drawing_centre_line_tool.not_a_length").to_owned())
}

/// Whether the set is on the sheet as a pitch circle.
fn is_circle(picks: &Picks) -> bool {
    picks.removes.iter().any(|(remove, _)| *remove == REMOVE_CIRCLE)
}

/// What the set is on the sheet, or why its last change was refused; with nothing picked, what to pick.
fn result_line(draft: &Draft) -> String {
    if let Some(why) = &draft.refused {
        return why.clone();
    }
    let Some(picks) = &draft.picks else { return tr!("ui.drawing_centre_line_tool.start").to_owned() };
    let circle = is_circle(picks);
    // A set of edges waits with its one edge: the second places the line and ends the set.
    let key = match (picks.kind, circle, picks.picked.len()) {
        (SetOf::Edges, ..) => "ui.drawing_centre_line_tool.one_edge",
        (SetOf::Holes, true, _) => "ui.drawing_centre_line_tool.circle",
        (SetOf::Holes, false, 0 | 1) => "ui.drawing_centre_line_tool.one",
        (SetOf::Holes, false, 2) => "ui.drawing_centre_line_tool.line",
        (SetOf::Holes, false, _) => "ui.drawing_centre_line_tool.long_line",
    };
    solidcraft_ui_text::format(key, &[("count", &picks.picked.len().to_string())])
}

/// The tool's card, drawn every frame while the tool is in hand ([`crate::drawing_center_line_tool_panel`]
/// builds it). Apply keeps the set and starts the next; Finish does too, or puts the tool away with
/// no set started; the Holes or edges selector's × drops the set; Escape drops it first, then puts the tool
/// away; the close button drops it and puts the tool away.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    drop_stale(app);
    let mut draft = app.drawing_workspace.centre_line.take().unwrap_or_else(|| Draft::new(app));
    let holes = draft.picks.as_ref().map_or(0, |picks| picks.picked.len());
    let edges = draft.picks.as_ref().is_some_and(|picks| picks.kind == SetOf::Edges);
    let result = result_line(&draft);
    let mut clear = false;
    let rows = crate::drawing_center_line_tool_panel::Rows {
        holes,
        edges,
        result: &result,
        refused: draft.refused.is_some(),
        overshoot: &mut draft.overshoot,
        from_centre: &mut draft.from_centre,
        clear: &mut clear,
    };
    let answer = crate::drawing_center_line_tool_panel::placing(app, ctx, rows);
    // The option changes the pitch circle on the sheet at once, at the overshoot it has: a length
    // typed since waits for Apply or Finish.
    let switched = draft.picks.as_ref().filter(|picks| is_circle(picks) && picks.from_centre != draft.from_centre);
    if let Some(overshoot_mm) = switched.map(|picks| picks.overshoot_mm) {
        draft.refused = place_again(app, &mut draft, overshoot_mm).err();
        if let Some(why) = &draft.refused {
            draft.from_centre = !draft.from_centre;
            app.set_status(why.clone(), true);
        }
    }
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

/// Drops the set being made, keeping the tool: the first Esc, or the Holes or edges selector's ×. Its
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
        Err(why) => super::say_refused(app, removes.first().map_or(REMOVE_CIRCLE, |(command, _)| *command), &why),
    }
    true
}

/// How many holes, or edges, are in the set being made, for tests.
#[cfg(test)]
pub(crate) fn picked(app: &SolveApp) -> usize {
    app.drawing_workspace.centre_line.as_ref().and_then(|draft| draft.picks.as_ref()).map_or(0, |picks| picks.picked.len())
}

/// The panel's result line, for tests.
#[cfg(test)]
pub(crate) fn result(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.centre_line.as_ref().map(result_line)
}

/// What the Overshoot field holds, for tests.
#[cfg(test)]
pub(crate) fn overshoot(app: &SolveApp) -> Option<String> {
    app.drawing_workspace.centre_line.as_ref().map(|draft| draft.overshoot.clone())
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
