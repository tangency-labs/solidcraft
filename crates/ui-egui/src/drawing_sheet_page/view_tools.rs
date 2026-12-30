//! Selection and move interaction on a drawing sheet. What is selected is the session's
//! selection (`Sel::Drawing`), picked with the same click, Shift/Ctrl and box rules as the model,
//! so Delete, Escape and Select All work on it through the shared paths.
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec2;
use egui::{Align2, PointerButton, Pos2, Rect, Stroke, pos2};
use serde_json::json;
use solidcraft_engine::{
    Sel,
    cmd::DimensionDrag,
    doc::{drawing::Drawing, ids::encode},
    drawing_scene::{self, BalloonState, CentreState, CutState, NoteState, SheetObject},
    geom::{Aabb2, paper::ObjectKind, prelude::*},
};
use solidcraft_theme::Tokens;

use super::grips::{self, Sheet};
use super::{HOVER_BAND, Marks, OnScreen, text_snap::TextSnap};
use crate::drawing_workspace::edge_pick::RELAYOUT_PX;
use crate::{SolveApp, drawing_workspace};

#[derive(Default)]
pub(super) struct State {
    drag: Option<Drag>,
    /// A grip of the record selected alone being dragged ([`grips`]): a section's cutting line, a
    /// detail's region, a placed symbol, a centre mark's or line's end.
    grip: Option<grips::Live>,
    /// A bend of the selected note's leader being dragged, or added.
    bend: Option<super::note_bends::Drag>,
    /// The box round a dimension's text on paper, as of a revision: looked up once while the
    /// pointer stays over that dimension with the Dimension tool in hand ([`over_text`]).
    text_box: Option<(u64, u64, Vec<Aabb2>)>,
    /// The dimensions a sheet drag lays out where they go ([`live_dimensions`]), kept between frames.
    live: Vec<Live>,
    /// Where the text of the one dimension being dragged snaps.
    snap: Option<TextSnap>,
}

/// A dimension a sheet drag shows laid out where it goes, alone ([`Canvas::paint_live`]): made ready
/// once ([`DimensionDrag`]), then laid out again only as the pointer moves on.
struct Live {
    id: u64,
    /// The session's revision it was made ready at: a change under the drag, such as an undo, makes it
    /// ready again.
    revision: u64,
    /// None when it can't be dragged, in the move's words: it shows where it is, as the release leaves it.
    drag: Option<DimensionDrag>,
    /// Its first frame, whose sheet still draws it where it is: shown there, not laid out.
    picked_up: bool,
    /// Where it was last laid out ([`Shown`]); none until it is laid out.
    shown: Option<Shown>,
}

/// The way a dragged dimension was last laid out for, at which tolerance of the sheet's, and its
/// marks there: none where the drag can't put it, so it shows where it is.
struct Shown {
    way: Vec2,
    tolerance: f64,
    marks: Option<Marks>,
}

#[cfg(test)]
impl State {
    /// The way dragged dimension `id` was last laid out for, and its marks there (none: where it is).
    pub(super) fn live_shown(&self, id: u64) -> Option<(Vec2, Option<&Marks>)> {
        self.live.iter().find(|one| one.id == id)?.shown.as_ref().map(|shown| (shown.way, shown.marks.as_ref()))
    }
}

/// Counts the dimension layouts a sheet drag asks for on this thread, for tests of when it lays out.
#[cfg(test)]
pub(super) mod live_layouts {
    use std::cell::Cell;

    thread_local! {
        static LAID: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        LAID.with(|laid| laid.set(laid.get() + 1));
    }

    /// The layouts since the last ask.
    pub(crate) fn take() -> usize {
        LAID.with(|laid| laid.replace(0))
    }
}

/// Counts the `drawing.dimension.inspect` runs [`over_text`] makes on this thread.
#[cfg(test)]
pub(super) mod inspects {
    use std::cell::Cell;

    thread_local! {
        static RUN: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        RUN.with(|run| run.set(run.get() + 1));
    }

    /// The runs since the last ask.
    pub(crate) fn take() -> usize {
        RUN.with(|run| run.replace(0))
    }
}

#[derive(Clone, Copy)]
struct Drag {
    view: u64,
    from: Vec2,
    pointer: Vec2,
    revision: u64,
}

/// Hit radius on screen (px) for grabbing a balloon's leader arrow tip.
const BALLOON_TIP_HIT_PX: f32 = 8.0;

/// The lines a table snaps to on `sheet` of `drawing`, placed or dragged (#32740): the drawing border's
/// inside, the title block and every other table on it (all but `except`, the one moving), from the boxes
/// the sheet drew. Placing and dragging both snap by these, so a table lands where a drag would put it.
/// The border and the block are the sheet's as drawn: its zones can move them in (#26830).
pub(crate) fn table_snap_lines(drawing: &Drawing, sheet: u64, objects: &[SheetObject], except: Option<u64>) -> cad_geom::EdgeSnap {
    let drawn = drawing.sheets.iter().find(|record| record.id == sheet).and_then(|record| drawing.resolved_sheet(record).ok());
    let space = drawn.as_ref().and_then(|sheet| sheet.drawing_space().ok());
    // The title block is drawn with the border, not as an object of its own, so its box comes from the sheet.
    let block = drawn.as_ref().and_then(|sheet| sheet.title_block_outline().ok().flatten());
    let tables = objects.iter().filter(|o| Some(o.object) != except && o.kind.is_table()).map(|o| o.bounds_mm);
    cad_geom::EdgeSnap::new(space.into_iter().chain(block).chain(tables))
}

fn view_at(objects: &[SheetObject], point: Vec2, at: OnScreen) -> Option<u64> {
    drawing_scene::hit(objects, point, HOVER_BAND / at.scale).filter(|hit| hit.kind == ObjectKind::View).map(|hit| hit.object)
}

/// The single selected balloon of `drawing`, if exactly one object is selected and it is a balloon.
/// Tip dragging only activates on a sole-selected balloon so hover, click, view drag, box-select,
/// and multi-object group drag keep their existing defaults everywhere else.
pub(super) fn sole_selected_balloon(app: &SolveApp, drawing: &Drawing) -> Option<u64> {
    let mut ids = app.session.selection.iter().filter_map(|s| match s {
        Sel::Drawing { drawing: d, object } if *d == drawing.id => Some(*object),
        _ => None,
    });
    let first = ids.next()?;
    if ids.next().is_some() {
        return None;
    }
    drawing.balloons.by_id(first).map(|_| first)
}

/// Arrow tip of the sole-selected drawn balloon if within [`BALLOON_TIP_HIT_PX`] of `screen`.
pub(super) fn balloon_tip_at(balloons: &[BalloonState], only: Option<u64>, screen: egui::Pos2, at: OnScreen) -> Option<(u64, Vec2)> {
    let target = only?;
    let b = balloons.iter().find(|b| b.drawn && b.balloon == target)?;
    let tip = b.tip_mm?;
    let hit = Rect::from_center_size(at.screen(tip), egui::Vec2::splat(BALLOON_TIP_HIT_PX * 2.0));
    hit.contains(screen).then_some((b.balloon, tip))
}

/// A sole-selected balloon's arrow tip a drag starts on: `(balloon_id, tip_mm_on_sheet, press_mm_on_sheet)`.
fn balloon_tip_origin(
    app: &SolveApp,
    response: &egui::Response,
    at: OnScreen,
    drawing: &Drawing,
    balloons: &[BalloonState],
) -> Option<(u64, Vec2, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let only = sole_selected_balloon(app, drawing);
    let (id, tip) = balloon_tip_at(balloons, only, screen, at)?;
    Some((id, tip, at.paper(screen)))
}

fn origin(app: &SolveApp, response: &egui::Response, at: OnScreen, objects: &[SheetObject]) -> Option<(u64, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let pointer = at.paper(screen);
    Some((view_at(objects, pointer, at)?, pointer))
}

// As in navigation::handle, a latched tool takes precedence over a mapped left
// drag. Orbit can stay latched after leaving Design and permits sheet edits.
fn camera_drag(app: &SolveApp) -> bool {
    use crate::viewport::NavMode;
    matches!(app.viewport.nav.or(app.viewport.primary_nav), Some(NavMode::Pan | NavMode::Zoom))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn owns_drag(
    app: &SolveApp,
    response: &egui::Response,
    at: OnScreen,
    drawing: &Drawing,
    objects: &[SheetObject],
    cuts: &[CutState],
    stale: &[u64],
    (balloons, centres, notes): (&[BalloonState], &[CentreState], &[NoteState]),
) -> bool {
    let bends = super::note_bends::Notes { drawing, notes, stale };
    // With the Dimension tool in hand what is placed on the sheet still drags, as a sketch's
    // dimension text does; a view does not.
    let tool = drawing_workspace::placing_dimension(app);
    !camera_drag(app)
        && !drawing_workspace::placing_view(app)
        && !drawing_workspace::placing_note(app)
        && !drawing_workspace::placing_balloon(app)
        && !drawing_workspace::placing_revision_tag(app)
        && !drawing_workspace::placing_centre_mark(app)
        && !drawing_workspace::placing_centre_line(app)
        && !drawing_workspace::placing_image(app)
        && !drawing_workspace::placing_break(app)
        && !drawing_workspace::placing_parts_list(app)
        && ((!tool && app.drawing_workspace.page.view_tools.drag.is_some())
            || (!tool && app.drawing_workspace.page.view_tools.bend.is_some())
            || (!tool && bends.owns(app, response, at))
            || (!tool && app.drawing_workspace.page.view_tools.grip.is_some())
            || (!tool && grips::owns(app, response, at, Sheet { drawing, objects, cuts, centres, stale }))
            || dragging_dimension()
            || (response.dragged_by(PointerButton::Primary)
                && ((!tool
                    && (origin(app, response, at, objects).is_some()
                        || selected_origin(app, response, at, objects, cuts).is_some()
                        || balloon_tip_origin(app, response, at, drawing, balloons).is_some()))
                    || placed_origin(app, response, at, objects)
                        .is_some_and(|(hit, pointer)| !tool || in_tool(app, &hit, pointer, HOVER_BAND / at.scale)))))
}

/// With the Dimension tool in hand, whether a press at `point` on `hit` is on what drags there:
/// anything placed but a dimension, or the dimension's text as the pointer's hover last found it
/// ([`over_text`] keeps it). Elsewhere on a dimension the press is the tool's, or navigation's.
fn in_tool(app: &SolveApp, hit: &drawing_scene::Hit, point: Vec2, band: f64) -> bool {
    let texts = app.drawing_workspace.page.view_tools.text_box.as_ref().filter(|(of, at, _)| *of == hit.object && *at == app.session.revision);
    hit.kind != ObjectKind::Dimension || texts.is_some_and(|(.., texts)| texts.iter().any(|text| text.inflated(band).contains(point)))
}

/// Whether `kind` is placed on a sheet by a place of its own, so a drag moves it by itself
/// (`drawing.object.move`), as the workspace's table of kinds says ([`drawing_workspace::kinds::drags_alone`]).
pub(super) fn placed(kind: ObjectKind) -> bool {
    drawing_workspace::kinds::drags_alone(kind)
}

/// The dimensions among `items` that a sheet drag by `way` lays out where they go, each alone
/// ([`DimensionDrag`]): every dragged dimension but one whose view moves too, dragged or lined up with
/// a dragged view that follows it ([`views_moved`]). That one goes with its view as it is, as
/// `drawing.object.move` takes it.
pub(super) fn live_dimensions(drawing: &Drawing, items: &[(crate::dim_view::Dragged, Vec2)], way: Vec2) -> Vec<u64> {
    use crate::dim_view::Dragged;
    let ids: Vec<u64> = items.iter().filter_map(|(item, _)| if let Dragged::Drawing(id) = item { Some(*id) } else { None }).collect();
    let moved = views_moved(drawing, &ids, way);
    let stays = |view: u64| !ids.contains(&view) && !moved.contains_key(&view);
    ids.iter().copied().filter(|id| drawing.dimension(*id).is_some_and(|dimension| stays(dimension.view))).collect()
}

/// Keeps `live` to the dimensions of `items` that `drawing`'s sheet drag by `way` lays out alone, each
/// made ready once, and again once the session changes under the drag.
fn sync_live(app: &SolveApp, drawing: &Drawing, live: &mut Vec<Live>, items: &[(crate::dim_view::Dragged, Vec2)], way: Vec2) {
    let revision = app.session.revision;
    let ids = live_dimensions(drawing, items, way);
    live.retain(|one| ids.contains(&one.id));
    for id in ids {
        let ready = || DimensionDrag::new(&app.session, id).ok();
        match live.iter_mut().find(|one| one.id == id) {
            Some(one) if one.revision == revision => {}
            Some(one) => *one = Live { id, revision, drag: ready(), picked_up: false, shown: None },
            None => live.push(Live { id, revision, drag: ready(), picked_up: true, shown: None }),
        }
    }
}

/// How far each view a sheet drag by `way` moves goes: each view of `owners` asked for moves from
/// where those before it left it, as `drawing.object.move` moves them, and the views lined up with it
/// follow by [`Drawing::move_view`]'s rule. It runs on a copy that shares every record but the views it
/// moves (the drawing's lists hold `Arc`s): no model is read and nothing is laid out. Empty when no
/// view is dragged.
fn views_moved(drawing: &Drawing, owners: &[u64], way: Vec2) -> BTreeMap<u64, Vec2> {
    let listed: BTreeSet<u64> = owners.iter().copied().filter(|id| drawing.view(*id).is_some()).collect();
    if listed.is_empty() {
        return BTreeMap::new();
    }
    let mut draft = drawing.clone();
    let mut moved = BTreeSet::new();
    for id in listed {
        if moved.contains(&id) {
            continue;
        }
        let Ok(centre) = draft.view_centre(id) else { continue };
        if let Ok(views) = draft.move_view(id, centre + way, false) {
            moved.extend(views);
        }
    }
    moved.into_iter().filter_map(|view| Some((view, draft.view_centre(view).ok()? - drawing.view_centre(view).ok()?))).collect()
}

/// What a sheet drag shown as a preview moves, and how far, as the one `drawing.object.move` on
/// release moves it: each way with the objects of `objects` that go it. The first goes the whole
/// `way`: what of `owners` (the drag's objects) goes by itself. Then one for each view that moves,
/// in id order: the view and what sits on it that goes with it ([`Drawing::view_under`]). The views
/// go by [`Drawing::move_view`]'s rule, run on a copy as the move runs it, so the views lined up
/// with a dragged one follow it and one lined up with its parent keeps to its free axis. The copy
/// shares every record but the views it moves (the drawing's lists hold `Arc`s): no model is read
/// and nothing is laid out, once a frame of the drag.
pub(super) fn preview_moves(drawing: &Drawing, objects: &[SheetObject], owners: &[u64], way: Vec2) -> Vec<(Vec2, Vec<u64>)> {
    let dragged: BTreeSet<u64> = owners.iter().copied().collect();
    let listed: BTreeSet<u64> = dragged.iter().copied().filter(|id| drawing.view(*id).is_some()).collect();
    // With no view in it, everything dragged goes the whole way and nothing else moves.
    if listed.is_empty() {
        return vec![(way, dragged.into_iter().collect())];
    }
    let went = views_moved(drawing, owners, way);
    let mut whole = Vec::new();
    let mut with: BTreeMap<u64, Vec<u64>> = went.keys().map(|&view| (view, Vec::new())).collect();
    let mut seen = BTreeSet::new();
    // A view's sketches too, by the drawing's own list: one with no strokes has no object on the sheet.
    let sketches = drawing.sketches.iter().filter(|sketch| sketch.owner.view().is_some_and(|view| went.contains_key(&view))).map(|sketch| sketch.id);
    for object in objects.iter().map(|o| o.object).chain(owners.iter().copied()).chain(sketches) {
        if !seen.insert(object) {
            continue;
        }
        // What sits on a view that moved goes with it, unless it is dragged itself and its view only
        // followed: then it goes the whole way, as the move makes up the rest. What a move never
        // takes by itself (a centre mark, a sketch) only ever goes as its view goes.
        let alone = drawing.never_moved_alone(object);
        let under = drawing.view_under(object).filter(|view| went.contains_key(view));
        let goes_with =
            if went.contains_key(&object) { Some(object) } else { under.filter(|view| alone || !dragged.contains(&object) || listed.contains(view)) };
        match goes_with.and_then(|view| with.get_mut(&view)) {
            Some(group) => group.push(object),
            None if dragged.contains(&object) && !alone => whole.push(object),
            None => {}
        }
    }
    std::iter::once((way, whole)).chain(with.into_iter().filter_map(|(view, group)| Some((*went.get(&view)?, group)))).collect()
}

/// The arrow of balloon `id` with its tip at `tip` on paper, as a preview's `groups`
/// ([`preview_moves`]) show it: its head goes as the group that holds the balloon goes, and its tip,
/// on the part, as its view goes.
pub(super) fn balloon_arrow(drawing: &Drawing, groups: &[(Vec2, Vec<u64>)], id: u64, tip: Vec2) -> Option<[Vec2; 2]> {
    let balloon = drawing.balloons.by_id(id)?;
    let head = drawing.view_centre(balloon.view).ok()? + Vec2::from(balloon.at);
    let shift = |object: u64| groups.iter().find(|(_, group)| group.contains(&object)).map_or(Vec2::ZERO, |(went, _)| *went);
    Some([tip + shift(balloon.view), head + shift(id)])
}

/// What a drag from `hit` moves.
fn dragged(hit: &drawing_scene::Hit) -> crate::dim_view::Dragged {
    match hit.kind {
        ObjectKind::ViewLabel => crate::dim_view::Dragged::Label(hit.object),
        _ => crate::dim_view::Dragged::Drawing(hit.object),
    }
}

/// Whether something on the sheet is being dragged by the drag sketch dimensions use: a
/// dimension's text, a note, or a selection of things together.
pub(super) fn dragging_dimension() -> bool {
    crate::dim_view::dragged().is_some_and(|item| !matches!(item, crate::dim_view::Dragged::Sketch(_) | crate::dim_view::Dragged::Plane { .. }))
}

/// A selected object of the sheet a drag starts on, by its line (a section's cutting line on its
/// parent) or its box, and where on paper.
fn selected_origin(app: &SolveApp, response: &egui::Response, at: OnScreen, objects: &[SheetObject], cuts: &[CutState]) -> Option<(u64, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let pointer = at.paper(screen);
    let band = HOVER_BAND / at.scale;
    let chosen = |hit: &drawing_scene::Hit| is_selected(app, hit.object);
    let hit = drawing_scene::hit_sheet(objects, cuts, pointer, band)
        .filter(chosen)
        .or_else(|| drawing_scene::hit(objects, pointer, band).filter(chosen))?;
    Some((hit.object, pointer))
}

/// Whether the sheet's `object` is selected, alone or with others.
pub(super) fn is_selected(app: &SolveApp, object: u64) -> bool {
    app.session.selection.iter().any(|s| matches!(s, Sel::Drawing { object: one, .. } if *one == object))
}

/// What placed on the sheet a drag starts on ([`placed`]), and where on paper.
fn placed_origin(app: &SolveApp, response: &egui::Response, at: OnScreen, objects: &[SheetObject]) -> Option<(drawing_scene::Hit, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let pointer = at.paper(screen);
    let hit = drawing_scene::hit(objects, pointer, HOVER_BAND / at.scale).filter(|hit| placed(hit.kind))?;
    Some((hit, pointer))
}

/// Whether `point` on paper is on dimension `id`'s text, within `band`: with the Dimension tool in
/// hand the text is the dimension's, as in a sketch, and the rest of its box (its lines, and the
/// edge it measures between them) stays the tool's to pick.
pub(super) fn over_text(app: &mut SolveApp, id: u64, point: Vec2, band: f64) -> bool {
    let revision = app.session.revision;
    let kept = app.drawing_workspace.page.view_tools.text_box.take().filter(|(of, at, _)| *of == id && *at == revision);
    let (.., texts) = kept.unwrap_or_else(|| {
        // Each of its texts' boxes: a chain has one for each member.
        #[cfg(test)]
        inspects::count();
        let read = app.run("drawing.dimension.inspect", json!({"dimension": encode(id)})).ok();
        let boxes = read.as_ref().and_then(|read| read["layout"]["text_boxes"].as_array()).into_iter().flatten();
        let texts = boxes
            .filter_map(|corners| {
                let corners: Vec<Vec2> =
                    corners.as_array()?.iter().filter_map(|p| serde_json::from_value::<[f64; 2]>(p.clone()).ok().map(Vec2::from)).collect();
                (corners.len() == 4).then(|| corners.iter().fold(Aabb2::EMPTY, |all, p| all.union(&Aabb2 { min: *p, max: *p })))
            })
            .collect();
        (id, revision, texts)
    });
    let over = texts.iter().any(|text| text.inflated(band).contains(point));
    app.drawing_workspace.page.view_tools.text_box = Some((id, revision, texts));
    over
}

/// Cancel a view's drag; the selection stays (Escape clears it next).
pub(super) fn clear(app: &mut SolveApp) -> bool {
    let tools = &mut app.drawing_workspace.page.view_tools;
    tools.snap = None;
    let grip = tools.grip.take().is_some();
    let bend = cancel_bend(app);
    app.drawing_workspace.page.view_tools.drag.take().is_some() || grip || bend
}

/// Drops the bend being dragged, its leader as it was. Whether one was.
pub(super) fn cancel_bend(app: &mut SolveApp) -> bool {
    app.drawing_workspace.page.view_tools.bend.take().is_some()
}

/// The note whose leader is being bent: its sheet's leader isn't lit then, only the one that follows
/// the pointer is.
pub(super) fn bending(app: &SolveApp) -> Option<u64> {
    app.drawing_workspace.page.view_tools.bend.as_ref().map(super::note_bends::Drag::note)
}

/// The objects of drawing `drawing` selected now.
pub(super) fn selected(app: &SolveApp, drawing: u64) -> Vec<u64> {
    app.session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Drawing { drawing: d, object } if *d == drawing => Some(*object),
            _ => None,
        })
        .collect()
}

fn pick(drawing: u64, object: u64) -> Sel {
    Sel::Drawing { drawing, object }
}

/// The model's box selection on the sheet: a primary drag from empty paper, a window to the right
/// and a crossing box to the left (or the lasso, when it is on), adding with Shift or Ctrl.
#[allow(clippy::too_many_arguments)]
pub(super) fn box_select(
    app: &mut SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    response: &egui::Response,
    at: OnScreen,
    drawing: &Drawing,
    objects: &[SheetObject],
    balloons: &[BalloonState],
    canvas: Rect,
    free: bool,
) {
    let tools = &app.drawing_workspace.page.view_tools;
    if !free || tools.drag.is_some() || tools.grip.is_some() {
        app.viewport.boxsel = None;
        return;
    }
    let origin = ui.input(|input| input.pointer.press_origin());
    if response.dragged_by(PointerButton::Primary)
        && let (Some(a), Some(b)) = (origin, response.interact_pointer_pos())
        && canvas.contains(a)
        && !crate::shell::covered(app, a)
        && balloon_tip_at(balloons, sole_selected_balloon(app, drawing), a, at).is_none()
        && drawing_scene::hit(objects, at.paper(a), HOVER_BAND / at.scale).is_none()
    {
        let lasso = app.ui.lasso_select;
        app.viewport.boxsel = Some(match app.viewport.boxsel.take() {
            Some(mut drawn) if lasso && drawn.is_lasso() => {
                drawn.extend(b);
                drawn
            }
            _ if lasso => crate::selection::BoxSel::lasso(&[a, b]),
            _ => crate::selection::BoxSel::from_drag(a, b),
        });
    }
    if let Some(bx) = &app.viewport.boxsel {
        crate::viewport::paint_box_selection(painter, bx, false);
    }
    if response.drag_stopped()
        && let Some(bx) = app.viewport.boxsel.take()
    {
        let mods = ui.input(|input| input.modifiers);
        let (add, _) =
            crate::tool_modifiers::selection_click(crate::tool_modifiers::Held::from_modifiers(mods), app.preferences.selection_shift_add_only);
        let items: Vec<Sel> = objects
            .iter()
            .filter(|object| drawing.has_object(object.object))
            .filter(|object| {
                let r = at.rect(&object.boundary_mm.unwrap_or(object.bounds_mm));
                bx.takes(&[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()])
            })
            .map(|object| pick(drawing.id, object.object))
            .collect();
        if let Err(error) = app.run("select.set", json!({"items": items, "add": add})) {
            app.set_status(error, true);
        }
    } else if !ui.input(|input| input.pointer.primary_down()) {
        app.viewport.boxsel = None;
    }
}

/// Where a drag on the sheet has its pointer: on the frame that ends it, where the button came up. The
/// pointer may have moved on in that same frame, and what was dragged stays where it was let go (#39113).
pub(super) fn drag_point(ui: &egui::Ui, response: &egui::Response) -> Option<egui::Pos2> {
    let let_go = response.drag_stopped().then(|| {
        ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        })
    });
    let_go.flatten().or_else(|| response.interact_pointer_pos())
}

pub(super) struct Canvas<'a> {
    pub interactive: bool,
    pub at: OnScreen,
    pub painter: &'a egui::Painter,
    pub response: &'a egui::Response,
    pub drawing: &'a Drawing,
    pub sheet: u64,
    pub objects: &'a [SheetObject],
    /// Each section's cutting line as the sheet draws it ([`drawing_scene::SheetView::cuts`]).
    pub cuts: &'a [CutState],
    /// The views drawn out of date ([`drawing_scene::SheetView::stale`]).
    pub stale: &'a [u64],
    pub balloons: &'a [BalloonState],
    /// The manual centre marks and lines drawn, with their ends ([`drawing_scene::SheetView::centres`]).
    pub centres: &'a [CentreState],
    /// The notes, with the leaders drawn ([`drawing_scene::SheetView::notes`]).
    pub notes: &'a [NoteState],
    pub free: Rect,
}

impl Canvas<'_> {
    /// The notes whose leaders bend here.
    fn bends(&self) -> super::note_bends::Notes<'_> {
        super::note_bends::Notes { drawing: self.drawing, notes: self.notes, stale: self.stale }
    }

    fn sheet(&self) -> Sheet<'_> {
        Sheet { drawing: self.drawing, objects: self.objects, cuts: self.cuts, centres: self.centres, stale: self.stale }
    }

    /// When `object` is a table, snap the drag just begun from it onto the drawing border's inside,
    /// the title block and the other tables, by the placing tool's rule and band. The targets are
    /// worked out once, here, from the boxes the sheet already drew ([`crate::dim_view::snap_drag`]).
    fn snap_table(&self, object: u64) {
        let Some(moving) = self.objects.iter().find(|o| o.object == object && o.kind.is_table()).map(|o| o.bounds_mm) else { return };
        let lines = table_snap_lines(self.drawing, self.sheet, self.objects, Some(object));
        crate::dim_view::snap_drag(lines, moving, super::TABLE_SNAP_BAND / self.at.scale);
    }

    /// Whether the press that starts this drag is on something placed on the sheet other than a
    /// detail's outline: a note, a dimension, a table, a view's label.
    fn placed_annotation(&self, app: &SolveApp) -> bool {
        placed_origin(app, self.response, self.at, self.objects)
            .is_some_and(|(hit, pointer)| !super::detail_region::is_outline(self.objects, &hit, pointer, HOVER_BAND / self.at.scale))
    }

    /// Starts a sheet drag of `items` from `pointer`, shown where it goes. A drag that holds a dimension
    /// laid out alone ([`live_dimensions`]) doesn't move it while the pointer rests: what it shows is
    /// already the dimension's own layout, and each rest's move would lay the whole sheet out again.
    /// It moves once, on release.
    fn begin_preview(&self, app: &SolveApp, items: Vec<(crate::dim_view::Dragged, Vec2)>, pointer: Vec2) {
        let rests = live_dimensions(self.drawing, &items, Vec2::ZERO).is_empty();
        crate::dim_view::begin_preview_drag(app, items, pointer, rests);
    }

    /// Takes the page's clicks and drags, and paints what they move. Returns why the drawing would
    /// refuse what a grip drags now, and the pointer it goes beside: the page paints it last, over the
    /// lit lines ([`say_beside`]).
    pub(super) fn show(self, app: &mut SolveApp, ui: &mut egui::Ui, placing: bool) -> Option<(Pos2, String)> {
        if !self.interactive {
            app.drawing_workspace.page.view_tools.drag = None;
            app.drawing_workspace.page.view_tools.grip = None;
            app.drawing_workspace.page.view_tools.live.clear();
            app.drawing_workspace.page.view_tools.bend = None;
            return None;
        }
        let mut state = std::mem::take(&mut app.drawing_workspace.page.view_tools);
        let mods = ui.input(|input| input.modifiers);
        let (add, toggle) =
            crate::tool_modifiers::selection_click(crate::tool_modifiers::Held::from_modifiers(mods), app.preferences.selection_shift_add_only);
        // The Dimension tool leaves what is placed on the sheet draggable, as the sketch's does.
        let tool = placing && drawing_workspace::placing_dimension(app);
        let navigating = camera_drag(app);
        if navigating {
            state.drag = None;
            state.grip = None;
            state.snap = None;
            state.bend = None;
            if dragging_dimension() {
                crate::dim_view::drag_end();
            }
        }
        // Inside a selected detail's region, on no handle, a note or dimension placed there is still the drag's.
        let placed_under = self.response.drag_started_by(PointerButton::Primary) && self.placed_annotation(app);
        if placing && !tool {
            state.drag = None;
            state.grip = None;
            state.bend = None;
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some(bend) = self.bends().start(app, self.response, self.at)
        {
            // A drag on a grip of the selected note bends its leader, before what lies under it moves:
            // a section's cutting line, the note or a view.
            state.bend = Some(bend);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some(live) = grips::start(app, self.response, self.at, self.sheet(), placed_under)
        {
            // A grip of what is selected alone (a section's cutting line, a detail's region, a
            // placed symbol, a centre mark's or line's end), or a section's cutting line, before what
            // lies under it.
            state.grip = Some(live);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((hit, pointer)) = placed_origin(app, self.response, self.at, self.objects)
            && super::detail_region::is_outline(self.objects, &hit, pointer, HOVER_BAND / self.at.scale)
        {
            // A drag on a detail's outline on its parent takes the detail and moves its region, never
            // the detail's own label beside it.
            crate::viewport::select(app, Some(pick(self.drawing.id, hit.object)), false, false);
            state.grip = grips::start(app, self.response, self.at, self.sheet(), false);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((balloon_id, tip_mm, pointer)) = balloon_tip_origin(app, self.response, self.at, self.drawing, self.balloons)
            && let Some(balloon) = self.drawing.balloons.by_id(balloon_id)
            && let Ok(view_centre) = self.drawing.view_centre(balloon.view)
        {
            // Dragging a sole-selected balloon's leader arrow tip repositions the tip
            // independently of the balloon head, in mm from its view's centre, in one undo step.
            self.begin_preview(app, vec![(crate::dim_view::Dragged::BalloonTip(balloon_id), tip_mm - view_centre)], pointer);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((_, pointer)) = selected_origin(app, self.response, self.at, self.objects, self.cuts)
            && let Some(items) = Some(self.group(app)).filter(|items| items.len() > 1)
        {
            // A drag from one of several selected things moves them all together by the pointer's
            // way, as a sketch drags its selected geometry: one undo step.
            state.snap = None;
            self.begin_preview(app, items, pointer);
        } else if !navigating
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((hit, pointer)) = placed_origin(app, self.response, self.at, self.objects)
            // With the tool in hand only a dimension's text is the dimension's: the rest is the tool's to pick.
            && (!tool || hit.kind != ObjectKind::Dimension || over_text(app, hit.object, pointer, HOVER_BAND / self.at.scale))
        {
            // A drag from anything placed on the sheet moves it by the drag that moves a sketch
            // dimension's text: a dimension's text, a note, a GD&T frame, a table, a view's label.
            if self.drawing.has_object(hit.object) && !selected(app, self.drawing.id).contains(&hit.object) {
                crate::viewport::select(app, Some(pick(self.drawing.id, hit.object)), false, false);
            }
            // One dimension's text snaps as it goes ([`TextSnap`]).
            state.snap = (hit.kind == ObjectKind::Dimension).then(|| TextSnap::ask(app, hit.object, pointer, Vec2::ZERO)).flatten();
            self.begin_preview(app, vec![(dragged(&hit), Vec2::ZERO)], pointer);
            self.snap_table(hit.object);
        } else if tool {
            // Nothing else of the sheet's own with the tool in hand: its clicks are picks.
            state.drag = None;
        } else if !navigating
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((_, pointer)) = origin(app, self.response, self.at, self.objects)
            && super::cut_line::waits_at(self.sheet(), pointer, HOVER_BAND / self.at.scale)
        {
            // The line of a section drawn out of date, lit but with no grips: the view under it stays.
            state.drag = None;
            app.set_status(tr!("ui.drawing_section.out_of_date"), true);
        } else if !navigating
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((view, pointer)) = origin(app, self.response, self.at, self.objects)
            && let Ok(from) = self.drawing.view_centre(view)
        {
            // A drag from a view moves it, as a drag from selected geometry moves it in the model.
            if !selected(app, self.drawing.id).contains(&view) {
                crate::viewport::select(app, Some(pick(self.drawing.id, view)), false, false);
            }
            state.drag = Some(Drag { view, from, pointer, revision: app.session.revision });
        } else if self.response.clicked()
            && let Some(mark) = self.auto_mark_clicked(app)
        {
            // An automatic centre mark or line inside its view is picked on its own (#34859).
            super::auto_marks::pick(app, mark);
        } else if self.response.clicked() {
            // The model's click: replace, or add and toggle with Shift and Ctrl; nothing clears.
            if !add {
                super::auto_marks::clear(app);
            }
            let hover = self.response.hover_pos().filter(|point| !crate::shell::covered(app, *point));
            let only = sole_selected_balloon(app, self.drawing);
            let hit = hover
                .and_then(|point| {
                    balloon_tip_at(self.balloons, only, point, self.at)
                        .map(|(id, _)| id)
                        .or_else(|| self.bends().hit(app, self.at, point).map(|hit| hit.object))
                        .or_else(|| {
                            drawing_scene::hit_sheet(self.objects, self.cuts, self.at.paper(point), HOVER_BAND / self.at.scale).map(|hit| hit.object)
                        })
                })
                .filter(|object| self.drawing.has_object(*object));
            crate::viewport::select(app, hit.map(|object| pick(self.drawing.id, object)), add, toggle);
        }

        if let Some(live) = state.grip.take() {
            state.grip = grips::follow(app, ui, self.response, self.at, live);
        }
        if let Some(bend) = state.bend.take() {
            state.bend = super::note_bends::drag(app, ui, self.response, self.at, bend);
        }
        let mut refused = None;
        if !tool {
            let hover = self.response.hover_pos().filter(|point| !crate::shell::covered(app, *point));
            let words = grips::paint(app, ui, self.painter, self.at, self.sheet(), state.grip.as_ref(), hover);
            refused = hover.zip(words);
            self.bends().paint(app, ui, self.painter, self.at, state.bend.as_ref(), hover);
        }
        if dragging_dimension() {
            if crate::dim_view::preview().is_some() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                // Esc leaves what the drag moves where it was before the drag. This frame's sheet left
                // the dimensions laid out alone out: they show where they are.
                self.paint_live(app, &mut state.live, Vec2::ZERO);
                crate::dim_view::drag_cancel(app);
            } else {
                if let Some(pointer) = drag_point(ui, self.response)
                    && (self.response.dragged_by(PointerButton::Primary) || self.response.drag_stopped())
                {
                    let paper = self.at.paper(pointer);
                    let free = ui.input(|input| input.modifiers.alt);
                    let to = state.snap.as_mut().map_or(paper, |snap| snap.pointer(paper, self.at, free));
                    crate::dim_view::hold_snap(crate::prefs::suppress_sketch_snap_held(app, mods));
                    crate::dim_view::drag_to(app, to);
                    // Moved across what it measures, its line snaps on that side: asked again where it is now,
                    // with the way the sheet shows but hasn't moved yet.
                    if let Some(old) = state.snap.take_if(|snap| snap.crossed(paper))
                        && let Some(crate::dim_view::Dragged::Drawing(id)) = crate::dim_view::dragged()
                    {
                        let unmoved = crate::dim_view::preview().map_or(Vec2::ZERO, |(_, way, _)| way);
                        state.snap = TextSnap::ask(app, id, paper, unmoved).map(|fresh| old.asked_again(fresh));
                    }
                }
                if let Some(snap) = &state.snap {
                    let (_, paper, [ink, ..]) = super::sheet_colours(app);
                    snap.paint(self.painter, self.at, paper, ink);
                }
                if self.response.drag_stopped() || !ui.input(|input| input.pointer.primary_down()) {
                    // This frame's sheet left the dimensions laid out alone out: they show where the
                    // release puts them, until the next frame draws the sheet with them there.
                    if let Some((_, way, _)) = crate::dim_view::preview() {
                        self.paint_live(app, &mut state.live, way);
                    }
                    // Let go on the middle, the text stays centred as the model changes.
                    let centred = state.snap.take().is_some_and(|snap| snap.centred());
                    if centred && let Some(crate::dim_view::Dragged::Drawing(id)) = crate::dim_view::dragged() {
                        let set = json!({"dimension": encode(id), "set": {"text": "centred"}});
                        if let Err(error) = crate::dim_view::finish_drag_with(app, "drawing.dimension.edit", &set) {
                            app.set_status(error, true);
                        }
                    }
                    crate::dim_view::drag_finish(app);
                } else if let Some((items, way, whole)) = crate::dim_view::preview() {
                    self.preview_placed(app, &mut state.live, &items, way, whole);
                }
            }
        } else if let Some(drag) = state.drag {
            if drag.revision != app.session.revision || !selected(app, self.drawing.id).contains(&drag.view) {
                state.drag = None;
            } else if let Some(pointer) = drag_point(ui, self.response) {
                let alt = ui.input(|input| input.modifiers.alt);
                let cursor = drag.from + (self.at.paper(pointer) - drag.pointer);
                let target = if alt { cursor } else { self.snap(drag.view, cursor) };
                self.preview(app, drag, target, cursor);
                if self.response.drag_stopped_by(PointerButton::Primary) {
                    state.drag = None;
                    // One undo step, undone with Ctrl+Z as any other, by the move every drag on the sheet makes.
                    let by = target - drag.from;
                    if let Err(error) = app.run("drawing.object.move", json!({"objects": [encode(drag.view)], "by_mm": [by.x, by.y]})) {
                        app.set_status(error, true);
                    }
                }
            } else if !ui.input(|input| input.pointer.primary_down()) {
                state.drag = None;
            }
        }
        if crate::dim_view::preview().is_none() {
            state.live.clear();
        }
        app.drawing_workspace.page.view_tools = state;
        refused
    }

    /// The automatic centre mark or line a click lands on: one under the pointer inside its view,
    /// with no balloon tip or object placed on the view over it.
    fn auto_mark_clicked(&self, app: &SolveApp) -> Option<drawing_scene::AutoMarkState> {
        let point = self.response.hover_pos().filter(|point| !crate::shell::covered(app, *point))?;
        if balloon_tip_at(self.balloons, sole_selected_balloon(app, self.drawing), point, self.at).is_some()
            || self.bends().hit(app, self.at, point).is_some()
        {
            return None;
        }
        let paper = self.at.paper(point);
        if drawing_scene::hit(self.objects, paper, HOVER_BAND / self.at.scale).is_some_and(|hit| hit.kind != ObjectKind::View) {
            return None;
        }
        super::auto_marks::at(app, paper, self.at)
    }

    /// The selection as the shared drag moves it: each selected thing of the drawing, each moving its
    /// own place by `drawing.object.move`, which takes what sits on a selected view along with it once.
    fn group(&self, app: &SolveApp) -> Vec<(crate::dim_view::Dragged, Vec2)> {
        selected(app, self.drawing.id).into_iter().map(|id| (crate::dim_view::Dragged::Drawing(id), Vec2::ZERO)).collect()
    }

    fn snap(&self, selected: u64, point: Vec2) -> Vec2 {
        let limit = f64::from(Tokens::get().space_8) / self.at.scale;
        let mut best = [limit; 2];
        let mut target = [point.x, point.y];
        for view in self.drawing.views.iter().filter(|view| view.sheet == self.sheet && view.id != selected) {
            let Ok(centre) = self.drawing.view_centre(view.id) else { continue };
            for (axis, (value, cursor)) in [(centre.x, point.x), (centre.y, point.y)].into_iter().enumerate() {
                let distance = (value - cursor).abs();
                if distance < best[axis] {
                    best[axis] = distance;
                    target[axis] = value;
                }
            }
        }
        Vec2::new(target[0], target[1])
    }

    /// Where a sheet drag shown as a preview puts what it moves, as [`Self::preview`] shows a view's:
    /// each thing's own marks moved as far as the move on release moves it ([`preview_moves`]), in the
    /// accent colour, but a dimension whose view stays laid out where it goes ([`Self::paint_live`]):
    /// its lines run from what it measures, which stays. A balloon's arrow still ends on its tip, and a
    /// dragged tip's arrow still starts at its balloon: a line shows each.
    fn preview_placed(&self, app: &SolveApp, live: &mut Vec<Live>, items: &[(crate::dim_view::Dragged, Vec2)], way: Vec2, whole: Vec2) {
        use crate::dim_view::Dragged;
        let t = Tokens::get();
        sync_live(app, self.drawing, live, items, way);
        let page = &app.drawing_workspace.page;
        let alone = |id: &u64| live.iter().any(|one| one.id == *id);
        let owners: Vec<u64> =
            items.iter().filter_map(|(item, _)| if let Dragged::Drawing(id) = item { Some(*id) } else { None }).filter(|id| !alone(id)).collect();
        let labels: Vec<u64> = items.iter().filter_map(|(item, _)| if let Dragged::Label(view) = item { Some(*view) } else { None }).collect();
        let groups = preview_moves(self.drawing, self.objects, &owners, way);
        if let Some(marks) = &page.marks {
            let ppp = self.painter.ctx().pixels_per_point();
            let gpu = app.mesh_pictures.as_ref();
            for (slot, (went, group)) in groups.iter().enumerate() {
                let shifted = OnScreen { target: self.at.target - *went, ..self.at };
                let visible = shifted.visible(self.painter.clip_rect());
                // The first group goes the whole way, with a label dragged by itself; the others go as
                // their views went.
                let labels: &[u64] = if slot == 0 { &labels } else { &[] };
                marks.paint_dragged_group(self.painter, &shifted, visible, ppp, &page.pictures, self.objects, group, labels, t.accent, slot, gpu);
            }
            marks.keep_dragged_groups(groups.len());
        }
        self.paint_live(app, live, way);
        let arrow = Stroke::new(1.0, t.accent);
        let balloon = |id: u64| {
            let balloon = self.drawing.balloons.by_id(id)?;
            let centre = self.drawing.view_centre(balloon.view).ok()?;
            Some((centre, centre + Vec2::from(balloon.at)))
        };
        for (item, from) in items {
            match item {
                Dragged::Drawing(id) => {
                    let tip = self.balloons.iter().find(|state| state.balloon == *id).and_then(|state| state.tip_mm);
                    if let Some([tip, head]) = tip.and_then(|tip| balloon_arrow(self.drawing, &groups, *id, tip)) {
                        self.painter.line_segment([self.at.screen(tip), self.at.screen(head)], arrow);
                    }
                }
                // `from` is where the tip was when the drag began, before any of the way moved: the
                // tip goes the whole way from there, as the release writes it.
                Dragged::BalloonTip(id) => {
                    if let Some((centre, at)) = balloon(*id) {
                        let tip = self.at.screen(centre + *from + whole);
                        self.painter.line_segment([self.at.screen(at), tip], arrow);
                        self.painter.circle_filled(tip, t.space_2, t.accent);
                    }
                }
                _ => {}
            }
        }
    }

    /// Each dimension of `live` laid out where `way` puts it, in the accent: what the release draws
    /// there, at the sheet's tolerance. Laid out again only once the pointer has gone a point past
    /// where it was last laid out for ([`RELAYOUT_PX`], as the Dimension tool's preview is), or the
    /// sheet's tolerance changed. On the frame it is picked up, and where the drag can't put it, it
    /// shows where it is.
    fn paint_live(&self, app: &SolveApp, live: &mut [Live], way: Vec2) {
        let page = &app.drawing_workspace.page;
        let Some(sheet) = &page.marks else { return };
        let accent = Tokens::get().accent;
        let moved_on = |shown: &Shown| shown.tolerance != sheet.tolerance || (way - shown.way).len() * self.at.scale > RELAYOUT_PX;
        for one in live {
            if std::mem::take(&mut one.picked_up) {
                one.shown = Some(Shown { way: Vec2::ZERO, tolerance: sheet.tolerance, marks: None });
            } else if one.shown.as_ref().is_none_or(moved_on) {
                let laid = one.drag.as_ref().and_then(|drag| {
                    #[cfg(test)]
                    live_layouts::count();
                    drag.scene(way).ok()
                });
                one.shown = Some(Shown { way, tolerance: sheet.tolerance, marks: laid.map(|scene| Marks::of(&scene, 0, sheet.tolerance)) });
            }
            match one.shown.as_ref().and_then(|shown| shown.marks.as_ref()) {
                Some(marks) => self.at.paint_preview(self.painter, marks, Vec2::ZERO, accent),
                None => {
                    let visible = self.at.visible(self.painter.clip_rect());
                    let ppp = self.painter.ctx().pixels_per_point();
                    sheet.paint_moving(self.painter, &self.at, visible, ppp, &page.pictures, self.objects, &[one.id], accent);
                }
            }
        }
    }

    fn preview(&self, app: &SolveApp, drag: Drag, to: Vec2, cursor: Vec2) {
        let mut draft = self.drawing.clone();
        let Ok(moved) = draft.move_view(drag.view, to, false) else { return };
        let t = Tokens::get();
        let line = Stroke::new(1.0, t.accent);
        // Each moving view's own lines where it goes, in the accent colour, as a sketch shows what a
        // drag moves: no box round it. A detail's callout on its parent stays where the parent is.
        let page = &app.drawing_workspace.page;
        let ppp = self.painter.ctx().pixels_per_point();
        for object in self.objects.iter().filter(|object| object.kind == ObjectKind::View && moved.contains(&object.object)) {
            let (Ok(before), Ok(after)) = (self.drawing.view_centre(object.object), draft.view_centre(object.object)) else { continue };
            let offset = after - before;
            let shifted = OnScreen { target: self.at.target - offset, ..self.at };
            if let Some(marks) = &page.marks {
                marks.paint_moving(
                    self.painter,
                    &shifted,
                    shifted.visible(self.painter.clip_rect()),
                    ppp,
                    &page.pictures,
                    self.objects,
                    &[object.object],
                    t.accent,
                );
            }
        }
        let Ok(after) = draft.view_centre(drag.view) else { return };
        let from = self.at.screen(drag.from);
        let destination = self.at.screen(after);
        let guide = Stroke::new(1.0, t.accent.gamma_multiply(0.45));
        if to.x != cursor.x && after.x == to.x {
            self.painter.vline(destination.x, self.free.y_range(), guide);
        }
        if to.y != cursor.y && after.y == to.y {
            self.painter.hline(self.free.x_range(), destination.y, guide);
        }
        let corners = [from, pos2(destination.x, from.y), destination];
        self.painter.extend(egui::Shape::dashed_line(&corners, line, t.space_4, t.space_4));
        let offset = after - drag.from;
        let text = tr!("ui.drawing_view_selection.offset", x = &format!("{:+.1}", offset.x), y = &format!("{:+.1}", offset.y));
        self.painter.text(destination + egui::vec2(t.space_8, t.space_8), Align2::LEFT_TOP, text, egui::FontId::proportional(t.font_label), t.accent);
    }
}

/// The widest a refusal's words run before they wrap (screen points).
const WORDS_WIDTH: f32 = 320.0;

/// `words` in the error colour on a plate beside the pointer, wrapped to the room there, within `free`
/// and clear of the panels over it (the options of what is selected are one).
pub(super) fn say_beside(app: &SolveApp, painter: &egui::Painter, free: Rect, pointer: Pos2, words: &str) {
    let t = Tokens::get();
    let usable = crate::shell::host_usable_in(app, Some(free)).ok();
    let mut open = usable.iter().flat_map(|usable| &usable.free).map(|piece| crate::panel_runtime::egui_rect(*piece));
    let room = open.find(|piece| piece.contains(pointer)).unwrap_or(free);
    let width = (room.width() - 2.0 * t.space_8).clamp(1.0, WORDS_WIDTH);
    let galley = wrapped(painter, words, width, t.error);
    let plate = crate::dim_view::beside_pointer(pointer, galley.size() + egui::Vec2::splat(2.0 * t.space_4), free, usable.as_ref());
    painter.rect_filled(plate, t.space_4, t.panel);
    // A right-aligned galley lies left of its position.
    painter.galley(plate.min + egui::Vec2::splat(t.space_4) - egui::vec2(galley.rect.left(), 0.0), galley, t.error);
    crate::scenario::publish_rect("sheet:refused", plate);
}

/// `words` wrapped to `width`. egui would wrap right-to-left words, which come in display order, from
/// their end, so their lines are cut here ([`solidcraft_ui_text::bidi::first_line`]) and lie against
/// the right.
fn wrapped(painter: &egui::Painter, words: &str, width: f32, colour: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let font = egui::FontId::proportional(Tokens::get().font_label);
    if !solidcraft_ui_text::bidi::has_rtl(words) {
        return painter.layout(words.to_owned(), font, colour, width);
    }
    let fits = |line: &str| painter.layout_no_wrap(line.to_owned(), font.clone(), colour).size().x <= width;
    let (mut rest, mut lines) = (words, Vec::new());
    while !rest.is_empty() {
        let (line, left) = solidcraft_ui_text::bidi::first_line(rest, fits);
        lines.push(line);
        rest = left;
    }
    let mut job = egui::text::LayoutJob::simple(lines.join("\n"), font, colour, f32::INFINITY);
    job.halign = egui::Align::RIGHT;
    painter.layout_job(job)
}

/// Sets the grab/grabbing cursor when hovering or dragging a sole-selected balloon's arrow tip,
/// leaving the arrow tip itself unobstructed on the sheet.
pub(super) fn set_balloon_tip_cursor(ui: &egui::Ui, hovering_tip: bool) {
    if matches!(crate::dim_view::dragged(), Some(crate::dim_view::Dragged::BalloonTip(_))) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if hovering_tip {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
}

#[cfg(test)]
mod words_tests {
    use super::*;

    /// A refusal's plate stays within the free part of the sheet and clear of a panel over it,
    /// wherever the pointer is on the sheet, and never lies over the pointer (#32741).
    #[test]
    fn a_refusals_plate_stays_in_the_free_area_and_off_the_pointer() {
        use crate::panel_runtime::{logical_rect, resolve_usable_region};
        let free = Rect::from_min_max(pos2(240.0, 160.0), pos2(1270.0, 660.0));
        let full = Rect::from_min_max(pos2(950.0, 160.0), pos2(1270.0, 660.0));
        let short = Rect::from_min_max(pos2(950.0, 160.0), pos2(1270.0, 420.0));
        for panels in [vec![], vec![full], vec![short]] {
            let covers: Vec<_> = panels.iter().copied().map(logical_rect).collect();
            let usable = resolve_usable_region(logical_rect(free), &covers).unwrap();
            for size in [egui::vec2(30.0, 20.0), egui::vec2(328.0, 40.0), egui::vec2(328.0, 130.0)] {
                for step in 0..=440 {
                    let pointer = free.min + free.size() * egui::vec2((step % 21) as f32 / 20.0, (step / 21) as f32 / 20.0);
                    if panels.iter().any(|panel| panel.contains(pointer)) {
                        continue;
                    }
                    let plate = crate::dim_view::beside_pointer(pointer, size, free, Some(&usable));
                    let case = format!("{pointer:?} {size:?} beside {panels:?}: {plate:?}");
                    assert!(free.expand(0.01).contains_rect(plate), "{case}");
                    assert!(!panels.iter().any(|panel| panel.shrink(0.01).intersects(plate)), "{case}");
                    assert!(!plate.contains(pointer), "{case}");
                }
            }
        }
    }

    /// Wrapped right-to-left words read from the top row down.
    #[test]
    fn wrapped_right_to_left_words_keep_their_reading_order() {
        let ctx = egui::Context::default();
        let logical = "אחת שתיים שלוש ארבע חמש שש שבע שמונה";
        let mut shown = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            shown = Some(wrapped(ui.painter(), &solidcraft_ui_text::bidi::visual(logical), 90.0, egui::Color32::RED));
        });
        out.textures_delta.clear();
        let galley = shown.unwrap();
        assert!(galley.rows.len() > 1 && galley.size().x <= 90.0, "{} rows, {:?}", galley.rows.len(), galley.size());
        let read: Vec<&str> = galley.text().lines().flat_map(|line| line.split(' ').rev()).collect();
        assert_eq!(read, logical.split(' ').collect::<Vec<_>>());
    }
}
