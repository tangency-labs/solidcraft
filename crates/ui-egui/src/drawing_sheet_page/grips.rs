//! Grips on a drawing sheet (#32740): the handles of what is selected alone, written once for every
//! kind that has them. A kind says where its handles are on paper, how a drag of each reshapes it,
//! and what its release sends or why the drawing would refuse it ([`GripSet`]). This module takes the
//! press, follows the pointer with nothing sent, previews the shape (in the error colour, with the
//! rule's words, while the drawing would refuse it) and on release runs the kind's one command: one
//! undo step, or a status line saying why nothing was sent. Esc, an undo, another selection or the
//! pan and zoom tools drop the drag with nothing sent. The workspace's table of kinds says which
//! record shows which grips ([`kinds::grips`]).
use cad_values::Vec2;
use egui::{Align2, CursorIcon, Modifiers, PointerButton, Pos2, Rect, Stroke, StrokeKind, vec2};
use serde_json::Value;
use solidcraft_engine::{Sel, doc::drawing::Drawing, drawing_scene::CutState};
use solidcraft_theme::Tokens;

use super::{OnScreen, cut_line};
use crate::{SolveApp, drawing_workspace::kinds};

/// How near the pointer must be to a handle to take it (screen points).
pub(super) const GRAB_PX: f32 = 8.0;

/// How a handle is drawn: a point of the shape, a slide along a side, or a flip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Square,
    Diamond,
    Round,
}

/// One handle on paper: what a press on it takes, and its name for scenarios ([`crate::scenario::publish_handle`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Handle<G> {
    pub grip: G,
    pub at: Vec2,
    pub look: Look,
    pub name: String,
}

/// What one kind of gripped object offers.
pub(super) trait GripSet: Clone + PartialEq {
    type Grip: Copy + PartialEq + std::fmt::Debug;
    /// The command a release runs, and whose name a refusal's words carry.
    const COMMAND: &'static str;
    /// The record it is: what must stay selected alone while it is dragged.
    fn object(&self) -> u64;
    fn handles(&self, at: OnScreen) -> Vec<Handle<Self::Grip>>;
    /// What a press at `screen` on no handle takes, if anything: a line, an inside.
    fn off_handle(&self, at: OnScreen, screen: Pos2) -> Option<Self::Grip>;
    /// This shape as the pointer, pressed at `press` on `grip`, has moved `by` on paper, with `held` keys.
    fn reshape(&self, grip: Self::Grip, press: Vec2, by: Vec2, held: Modifiers) -> Self;
    /// The parameters of the command that keeps this shape, or why the drawing would refuse it, in its
    /// rule's words.
    fn release(&self) -> Result<Value, String>;
    /// The shape while it is dragged, in `colour`.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: egui::Color32);
    fn cursor(grip: Self::Grip) -> CursorIcon;
}

/// A drag of one grip: the shape it started from, what it took and where, and the shape now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drag<S: GripSet> {
    from: S,
    grip: S::Grip,
    pointer: Vec2,
    live: S,
    revision: u64,
}

/// The drag under way, of whichever kind.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Live {
    Cut(Drag<cut_line::Cut>),
}

/// The grips shown, of the record selected alone.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Cut(cut_line::Cut),
}

/// What of the sheet the grips read: the drawing, its sections' cutting lines as drawn, and the views
/// drawn out of date.
#[derive(Clone, Copy)]
pub(super) struct Sheet<'a> {
    pub drawing: &'a Drawing,
    pub cuts: &'a [CutState],
    pub stale: &'a [u64],
}

/// The grips of the record selected alone, if it has any here.
fn shown(app: &SolveApp, sheet: Sheet) -> Option<Shown> {
    let [Sel::Drawing { drawing, object }] = app.session.selection.as_slice() else { return None };
    if *drawing != sheet.drawing.id {
        return None;
    }
    match kinds::grips(sheet.drawing, *object)? {
        kinds::Grips::CuttingLine => cut_line::Cut::of(sheet, *object).map(Shown::Cut),
    }
}

/// What a press at `screen` takes of `set`: the nearest handle, else what lies under it off the handles.
pub(super) fn grip_at<S: GripSet>(set: &S, at: OnScreen, screen: Pos2) -> Option<S::Grip> {
    let on_screen = set.handles(at).into_iter().map(|handle| (handle.grip, at.screen(handle.at)));
    crate::selection::nearest_glyph(on_screen, screen, GRAB_PX).map(|(grip, _)| grip).or_else(|| set.off_handle(at, screen))
}

fn drag<S: GripSet>(app: &SolveApp, from: S, grip: S::Grip, pointer: Vec2) -> Drag<S> {
    Drag { live: from.clone(), from, grip, pointer, revision: app.session.revision }
}

/// The drag a press at the press origin starts, and the record it selects first, if any: a grip of
/// the record selected alone, else the line of a section not selected, which takes the section and
/// moves its whole line (as a detail's outline takes its detail).
fn taken(app: &SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet) -> Option<(Option<u64>, Live)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let press = at.paper(screen);
    if let Some(Shown::Cut(cut)) = shown(app, sheet)
        && let Some(grip) = grip_at(&cut, at, screen)
    {
        return Some((None, Live::Cut(drag(app, cut, grip, press))));
    }
    let cut = cut_line::unselected_at(sheet, press, super::HOVER_BAND / at.scale)?;
    // One of several selected things: the drag moves them all together, as from anything selected.
    if app.session.selection.iter().any(|s| matches!(s, Sel::Drawing { object, .. } if *object == cut.object())) {
        return None;
    }
    Some((Some(cut.object()), Live::Cut(drag(app, cut, cut_line::Grip::Whole, press))))
}

/// Whether a primary drag now starts as a grip's.
pub(super) fn owns(app: &SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet) -> bool {
    response.dragged_by(PointerButton::Primary) && taken(app, response, at, sheet).is_some()
}

/// A drag that starts on a grip (`None`: it isn't a grip's). A press on the line of a section not
/// selected selects that section first.
pub(super) fn start(app: &mut SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet) -> Option<Live> {
    let (select, live) = taken(app, response, at, sheet)?;
    if let Some(object) = select {
        crate::viewport::select(app, Some(Sel::Drawing { drawing: sheet.drawing.id, object }), false, false);
    }
    Some(live)
}

/// Follow the pointer; on release keep the shape, as one undo step. `None`: the drag is over.
pub(super) fn follow(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, live: Live) -> Option<Live> {
    match live {
        Live::Cut(drag) => follow_set(app, ui, response, at, drag).map(Live::Cut),
    }
}

fn follow_set<S: GripSet>(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, mut drag: Drag<S>) -> Option<Drag<S>> {
    let still_selected = matches!(app.session.selection.as_slice(), [Sel::Drawing { object, .. }] if *object == drag.from.object());
    if drag.revision != app.session.revision || !still_selected {
        return None;
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return ui.input(|input| input.pointer.primary_down()).then_some(drag);
    };
    let held = ui.input(|input| input.modifiers);
    drag.live = drag.from.reshape(drag.grip, drag.pointer, at.paper(pointer) - drag.pointer, held);
    if !response.drag_stopped_by(PointerButton::Primary) {
        return Some(drag);
    }
    if drag.live != drag.from {
        match drag.live.release() {
            Ok(params) => {
                if let Err(error) = app.run(S::COMMAND, params) {
                    app.set_status(error, true);
                }
            }
            Err(why) => app.set_status(crate::friendly_error(S::COMMAND, &why), true),
        }
    }
    None
}

/// The grips of the record selected alone, its shape while a grip drags it, and the refusal's words
/// beside the pointer while the drawing would refuse that shape.
pub(super) fn paint(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, at: OnScreen, sheet: Sheet, live: Option<&Live>, hover: Option<Pos2>) {
    let Some(Shown::Cut(shown)) = shown(app, sheet) else { return };
    let drag = match live {
        Some(Live::Cut(drag)) if drag.from.object() == shown.object() => Some(drag),
        _ => None,
    };
    paint_set(ui, painter, at, &shown, drag, hover);
}

fn paint_set<S: GripSet>(ui: &egui::Ui, painter: &egui::Painter, at: OnScreen, shown: &S, drag: Option<&Drag<S>>, hover: Option<Pos2>) {
    let tk = Tokens::get();
    let set = drag.map_or(shown, |drag| &drag.live);
    if let Some(drag) = drag {
        let refused = drag.live.release().err();
        drag.live.paint_live(painter, at, if refused.is_some() { tk.error } else { tk.accent });
        if let (Some(why), Some(pointer)) = (refused, hover) {
            let words = tr!("ui.drawing_section.refused", why = &why);
            painter.text(pointer + vec2(tk.space_8, tk.space_8), Align2::LEFT_TOP, words, egui::FontId::proportional(tk.font_label), tk.error);
        }
    }
    let under = drag.map(|drag| drag.grip).or_else(|| hover.and_then(|p| grip_at(set, at, p)));
    for handle in set.handles(at) {
        let p = at.screen(handle.at);
        let fill = if under == Some(handle.grip) { tk.accent } else { tk.panel };
        let line = Stroke::new(1.5, tk.accent);
        match handle.look {
            Look::Square => {
                let r = Rect::from_center_size(p, vec2(8.0, 8.0));
                painter.rect_filled(r, 1.0, fill);
                painter.rect_stroke(r, 1.0, line, StrokeKind::Middle);
            }
            Look::Diamond => {
                let corners = vec![p + vec2(0.0, -5.0), p + vec2(5.0, 0.0), p + vec2(0.0, 5.0), p + vec2(-5.0, 0.0)];
                painter.add(egui::Shape::convex_polygon(corners, fill, line));
            }
            Look::Round => {
                painter.circle(p, 4.0, fill, line);
            }
        }
        crate::scenario::publish_handle(&handle.name, p);
    }
    if let Some(grip) = under {
        ui.ctx().set_cursor_icon(S::cursor(grip));
    }
}
