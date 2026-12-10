//! Selection and move interaction on a drawing sheet. What is selected is the session's
//! selection (`Sel::Drawing`), picked with the same click, Shift/Ctrl and box rules as the model,
//! so Delete, Escape and Select All work on it through the shared paths.
use cad_geom::dimension_snap::{self, Snap, SnapKind, Snapped};
use cad_values::Vec2;
use egui::{Align2, PointerButton, Rect, Stroke, pos2};
use serde_json::json;
use solidcraft_engine::{
    Sel,
    doc::{drawing::Drawing, ids::encode},
    drawing_scene::{self, SheetObject},
    geom::{Aabb2, paper::ObjectKind},
};
use solidcraft_theme::Tokens;

use super::{HOVER_BAND, OnScreen};
use crate::{SolveApp, drawing_workspace};

#[derive(Default)]
pub(super) struct State {
    drag: Option<Drag>,
    /// A selected detail's region being reshaped on its parent.
    region: Option<super::detail_region::Drag>,
    /// The box round a dimension's text on paper, as of a revision: looked up once while the
    /// pointer stays over that dimension with the Dimension tool in hand ([`over_text`]).
    text_box: Option<(u64, u64, Vec<Aabb2>)>,
    /// Where the text of the one dimension being dragged snaps.
    snap: Option<TextSnap>,
}

/// The snapped dimension line's dashes on screen, in points: dash, then gap. Shown while the
/// dragged text sits on a snap, so the line reads as placed there.
const SNAP_DASH: [f32; 2] = [6.0, 3.0];

/// A dimension's text being dragged and where it snaps (`drawing.dimension.snaps`, asked once
/// when the drag starts): from its text's centre and the pointer's press then, in paper mm.
struct TextSnap {
    press: Vec2,
    text: Vec2,
    unit: Vec2,
    across: Vec<Snap>,
    along: Vec<Snap>,
    /// Its dimension line when the drag started, each piece its two ends.
    lines: Vec<[Vec2; 2]>,
    /// What the last step snapped to, if anything.
    now: Option<Snapped>,
}

impl TextSnap {
    /// Dimension `id`'s snaps for a drag pressed at `press`; none for a dimension without any.
    fn ask(app: &mut SolveApp, id: u64, press: Vec2) -> Option<TextSnap> {
        let read = app.run("drawing.dimension.snaps", json!({"dimension": encode(id)})).ok()?;
        let point = |v: &serde_json::Value| serde_json::from_value::<[f64; 2]>(v.clone()).ok().map(Vec2::from);
        let list = |key: &str| read[key].as_array().into_iter().flatten().filter_map(snap_of).collect();
        let lines = read["lines_mm"].as_array().into_iter().flatten().filter_map(|l| Some([point(&l[0])?, point(&l[1])?])).collect();
        Some(TextSnap {
            press,
            text: point(&read["text_mm"])?,
            unit: point(&read["unit"])?,
            across: list("across"),
            along: list("along"),
            lines,
            now: None,
        })
    }

    /// Where the pointer at `paper` goes for the text to land on the nearest snap within `zone`
    /// (paper mm), each way on its own; `free` (Alt held) leaves it where it is.
    fn pointer(&mut self, paper: Vec2, zone: f64, free: bool) -> Vec2 {
        let text = self.text + (paper - self.press);
        let snapped = dimension_snap::snapped(text, self.unit, &self.across, &self.along, zone);
        self.now = Some(snapped).filter(|s| !free && (s.across.is_some() || s.along.is_some()));
        self.now.map_or(paper, |s| paper + (s.at - text))
    }
}

/// A snap as `drawing.dimension.snaps` answers it.
fn snap_of(v: &serde_json::Value) -> Option<Snap> {
    let kind = match v["kind"].as_str()? {
        "part_offset" => SnapKind::PartOffset,
        "spacing" => SnapKind::Spacing { steps: u8::try_from(v["steps"].as_u64()?).ok()? },
        "fraction" => {
            let [num, den]: [u8; 2] = serde_json::from_value(v["fraction"].clone()).ok()?;
            SnapKind::Fraction { num, den }
        }
        "centre" => SnapKind::Centre,
        _ => return None,
    };
    Some(Snap { at: v["at_mm"].as_f64()?, kind })
}

#[derive(Clone, Copy)]
struct Drag {
    view: u64,
    from: Vec2,
    pointer: Vec2,
    revision: u64,
}

fn view_at(objects: &[SheetObject], point: Vec2, at: OnScreen) -> Option<u64> {
    drawing_scene::hit(objects, point, HOVER_BAND / at.scale).filter(|hit| hit.kind == ObjectKind::View).map(|hit| hit.object)
}

fn origin(app: &SolveApp, response: &egui::Response, at: OnScreen, objects: &[SheetObject]) -> Option<(u64, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let pointer = at.paper(screen);
    Some((view_at(objects, pointer, at)?, pointer))
}

pub(super) fn owns_drag(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, objects: &[SheetObject], stale: &[u64]) -> bool {
    // With the Dimension tool in hand what is placed on the sheet still drags, as a sketch's
    // dimension text does; a view does not.
    let tool = drawing_workspace::placing_dimension(app);
    !matches!(app.viewport.nav, Some(crate::viewport::NavMode::Pan | crate::viewport::NavMode::Zoom))
        && !drawing_workspace::placing_view(app)
        && !drawing_workspace::placing_note(app)
        && !drawing_workspace::placing_break(app)
        && ((!tool && app.drawing_workspace.page.view_tools.drag.is_some())
            || (!tool && app.drawing_workspace.page.view_tools.region.is_some())
            || (!tool && super::detail_region::owns(app, response, at, drawing, objects, stale))
            || dragging_dimension()
            || (response.dragged_by(PointerButton::Primary)
                && ((!tool && (origin(app, response, at, objects).is_some() || selected_origin(app, response, at, objects).is_some()))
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
/// (`drawing.object.move`): a dimension's text, a note (hole and hardware callouts are notes), a
/// balloon, a GD&T frame or datum feature, a table, a revision tag, an image and a view's label. A
/// view drags by its own drag, which snaps; a centre mark or line sits on what it marks; a sheet
/// sketch moves by editing it; the sheet's borders and title block stay put.
pub(super) fn placed(kind: ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::Dimension
            | ObjectKind::Note
            | ObjectKind::Balloon
            | ObjectKind::FeatureFrame
            | ObjectKind::DatumFeature
            | ObjectKind::PartsList
            | ObjectKind::RevisionTable
            | ObjectKind::RevisionTag
            | ObjectKind::SheetImage
            | ObjectKind::ViewLabel
    )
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

/// A selected object of the sheet a drag starts on, and where on paper.
fn selected_origin(app: &SolveApp, response: &egui::Response, at: OnScreen, objects: &[SheetObject]) -> Option<(u64, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let pointer = at.paper(screen);
    let hit = drawing_scene::hit(objects, pointer, HOVER_BAND / at.scale)?;
    let chosen = app.session.selection.iter().any(|s| matches!(s, Sel::Drawing { object, .. } if *object == hit.object));
    chosen.then_some((hit.object, pointer))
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
    let region = tools.region.take().is_some();
    tools.drag.take().is_some() || region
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
    canvas: Rect,
    free: bool,
) {
    if !free || app.drawing_workspace.page.view_tools.drag.is_some() || app.drawing_workspace.page.view_tools.region.is_some() {
        app.viewport.boxsel = None;
        return;
    }
    let origin = ui.input(|input| input.pointer.press_origin());
    if response.dragged_by(PointerButton::Primary)
        && let (Some(a), Some(b)) = (origin, response.interact_pointer_pos())
        && canvas.contains(a)
        && !crate::shell::covered(app, a)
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

pub(super) struct Canvas<'a> {
    pub interactive: bool,
    pub at: OnScreen,
    pub painter: &'a egui::Painter,
    pub response: &'a egui::Response,
    pub drawing: &'a Drawing,
    pub sheet: u64,
    pub objects: &'a [SheetObject],
    /// The views drawn out of date ([`drawing_scene::SheetView::stale`]).
    pub stale: &'a [u64],
    pub free: Rect,
}

impl Canvas<'_> {
    /// Whether the press that starts this drag is on something placed on the sheet other than a
    /// detail's outline: a note, a dimension, a table, a view's label.
    fn placed_annotation(&self, app: &SolveApp) -> bool {
        placed_origin(app, self.response, self.at, self.objects)
            .is_some_and(|(hit, pointer)| !super::detail_region::is_outline(self.objects, &hit, pointer, HOVER_BAND / self.at.scale))
    }

    pub(super) fn show(self, app: &mut SolveApp, ui: &mut egui::Ui, placing: bool) {
        if !self.interactive {
            app.drawing_workspace.page.view_tools.drag = None;
            app.drawing_workspace.page.view_tools.region = None;
            return;
        }
        let mut state = std::mem::take(&mut app.drawing_workspace.page.view_tools);
        let mods = ui.input(|input| input.modifiers);
        let (add, toggle) =
            crate::tool_modifiers::selection_click(crate::tool_modifiers::Held::from_modifiers(mods), app.preferences.selection_shift_add_only);
        // The Dimension tool leaves what is placed on the sheet draggable, as the sketch's does.
        let tool = placing && drawing_workspace::placing_dimension(app);
        let navigating = matches!(app.viewport.nav, Some(crate::viewport::NavMode::Pan | crate::viewport::NavMode::Zoom));
        if navigating {
            state.drag = None;
            state.region = None;
            state.snap = None;
            if dragging_dimension() {
                crate::dim_view::drag_end();
            }
        }
        if placing && !tool {
            state.drag = None;
            state.region = None;
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some(region) = super::detail_region::start(app, self.response, self.at, self.drawing, self.objects, self.stale)
            // Inside the region, on no handle, a note or dimension placed there is still the drag's.
            && !(region.moves() && self.placed_annotation(app))
        {
            // A drag on the selected detail's region reshapes it, before the parent under it moves.
            state.region = Some(region);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((hit, pointer)) = placed_origin(app, self.response, self.at, self.objects)
            && super::detail_region::is_outline(self.objects, &hit, pointer, HOVER_BAND / self.at.scale)
        {
            // A drag on a detail's outline on its parent takes the detail and moves its region, never
            // the detail's own label beside it.
            crate::viewport::select(app, Some(pick(self.drawing.id, hit.object)), false, false);
            state.region = super::detail_region::start(app, self.response, self.at, self.drawing, self.objects, self.stale);
        } else if !navigating
            && !tool
            && self.response.drag_started_by(PointerButton::Primary)
            && let Some((_, pointer)) = selected_origin(app, self.response, self.at, self.objects)
            && let Some(items) = Some(self.group(app)).filter(|items| items.len() > 1)
        {
            // A drag from one of several selected things moves them all together by the pointer's
            // way, as a sketch drags its selected geometry: one undo step.
            state.snap = None;
            crate::dim_view::begin_group_drag(app, items, pointer);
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
            state.snap = (hit.kind == ObjectKind::Dimension).then(|| TextSnap::ask(app, hit.object, pointer)).flatten();
            crate::dim_view::begin_drag(app, dragged(&hit), Vec2::ZERO, pointer);
        } else if tool {
            // Nothing else of the sheet's own with the tool in hand: its clicks are picks.
            state.drag = None;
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
        } else if self.response.clicked() {
            // The model's click: replace, or add and toggle with Shift and Ctrl; nothing clears.
            let hover = self.response.hover_pos().filter(|point| !crate::shell::covered(app, *point));
            let hit = hover
                .and_then(|point| drawing_scene::hit(self.objects, self.at.paper(point), HOVER_BAND / self.at.scale))
                .filter(|hit| self.drawing.has_object(hit.object));
            crate::viewport::select(app, hit.map(|hit| pick(self.drawing.id, hit.object)), add, toggle);
        }

        if let Some(region) = state.region {
            state.region = super::detail_region::drag(app, ui, self.response, self.at, region);
        }
        if !tool {
            let hover = self.response.hover_pos().filter(|point| !crate::shell::covered(app, *point));
            super::detail_region::paint(app, ui, self.painter, self.at, self.drawing, self.objects, self.stale, state.region, hover);
        }
        if dragging_dimension() {
            if let Some(pointer) = self.response.interact_pointer_pos()
                && (self.response.dragged_by(PointerButton::Primary) || self.response.drag_stopped())
            {
                let paper = self.at.paper(pointer);
                let zone = f64::from(Tokens::get().space_8) / self.at.scale;
                let free = ui.input(|input| input.modifiers.alt);
                let to = state.snap.as_mut().map_or(paper, |snap| snap.pointer(paper, zone, free));
                crate::dim_view::drag_to(app, to);
            }
            if let Some(snap) = &state.snap {
                self.paint_snapped(app, snap);
            }
            if self.response.drag_stopped() || !ui.input(|input| input.pointer.primary_down()) {
                // Let go on the middle, the text stays centred as the model changes.
                let centred = state.snap.take().and_then(|snap| snap.now?.along).is_some();
                if centred && let Some(crate::dim_view::Dragged::Drawing(id)) = crate::dim_view::dragged() {
                    let set = json!({"dimension": encode(id), "set": {"text": "centred"}});
                    if let Err(error) = crate::dim_view::finish_drag_with(app, "drawing.dimension.edit", &set) {
                        app.set_status(error, true);
                    }
                }
                crate::dim_view::drag_end();
            }
        } else if let Some(drag) = state.drag {
            if drag.revision != app.session.revision || !selected(app, self.drawing.id).contains(&drag.view) {
                state.drag = None;
            } else if let Some(pointer) = self.response.interact_pointer_pos() {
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
        app.drawing_workspace.page.view_tools = state;
    }

    /// The selection as the shared drag moves it: each selected thing of the drawing, each moving its
    /// own place by `drawing.object.move`, which takes what sits on a selected view along with it once.
    fn group(&self, app: &SolveApp) -> Vec<(crate::dim_view::Dragged, Vec2)> {
        selected(app, self.drawing.id).into_iter().map(|id| (crate::dim_view::Dragged::Drawing(id), Vec2::ZERO)).collect()
    }

    /// The dragged dimension's line drawn dashed while its text sits on a snap across: over the
    /// line in the paper's colour, then dashed in its ink, where the line stands now.
    fn paint_snapped(&self, app: &SolveApp, snap: &TextSnap) {
        let Some(across) = snap.now.filter(|now| now.across.is_some()) else { return };
        let shift = dimension_snap::line_moved_by(snap.unit, across.at - snap.text);
        let (_, paper, ink) = super::sheet_colours(app);
        let width = (0.25 * self.at.scale as f32).max(1.0);
        for [a, b] in &snap.lines {
            let ends = [self.at.screen(*a + shift), self.at.screen(*b + shift)];
            self.painter.line_segment(ends, Stroke::new(width + 2.0, paper));
            self.painter.extend(egui::Shape::dashed_line(&ends, Stroke::new(width, ink), SNAP_DASH[0], SNAP_DASH[1]));
        }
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
