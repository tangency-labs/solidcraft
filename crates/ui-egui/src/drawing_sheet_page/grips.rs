//! Grips on a drawing sheet (#32740): the handles of what is selected alone, written once for every
//! kind that has them: a section's cutting line ([`cut_line`]), a detail's region ([`detail_region`])
//! a placed symbol's turn and scale ([`symbol_grips`]), a
//! centre mark's or centre line's ends ([`centre_ends`]), and a note's width ([`note_box`]). A
//! kind says where its handles are on paper, how a drag of each reshapes it, and what its release
//! sends or why the drawing would refuse it ([`GripSet`]). This module takes the press, follows the
//! pointer with nothing sent, previews the shape (in the error colour, with the rule's words, while
//! the drawing would refuse it) and on release runs the kind's one command: one undo step, or a status
//! line saying why nothing was sent. Esc, an undo, another selection or the pan and zoom tools drop
//! the drag with nothing sent. The workspace's table of kinds says which record shows which grips
//! ([`kinds::grips`]).
use cad_values::Vec2;
use egui::{CursorIcon, Modifiers, PointerButton, Pos2, Rect, Stroke, StrokeKind, vec2};
use serde_json::Value;
use solidcraft_engine::{
    Sel,
    doc::drawing::Drawing,
    drawing_scene::{self, CentreState, CutState, NoteState, SheetObject, SheetView},
};
use solidcraft_theme::Tokens;

use super::{OnScreen, centre_ends, cut_line, detail_region, note_box, symbol_grips, view_tools};
use crate::{SolveApp, drawing_workspace::kinds};

/// How near the pointer must be to a handle to take it (screen points).
pub(super) const GRAB_PX: f32 = 8.0;

/// How a handle is drawn: a point of the shape, a slide along a side, a flip, or a see-through dot
/// that leaves what is under it showing (what moves a whole region).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Square,
    Diamond,
    Round,
    Clear,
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
    fn command(&self) -> &'static str;
    /// The record it is: what must stay selected alone while it is dragged.
    fn object(&self) -> u64;
    fn handles(&self, at: OnScreen) -> Vec<Handle<Self::Grip>>;
    /// What a press at `screen` on no handle takes, if anything: a line, an inside.
    fn off_handle(&self, at: OnScreen, screen: Pos2) -> Option<Self::Grip>;
    /// Whether a press on `grip` is left to a note, a dimension or a table placed under it, which
    /// then drags by itself: none but a detail's move.
    fn yields(&self, _grip: Self::Grip) -> bool {
        false
    }
    /// This shape as a press takes it: one whose drag lays it out reads what it needs here, once.
    fn pressed(self, _app: &SolveApp) -> Self {
        self
    }
    /// This shape as the pointer, pressed at `press` on `grip`, has moved `by` on paper, with `held` keys.
    fn reshape(&self, grip: Self::Grip, press: Vec2, by: Vec2, held: Modifiers) -> Self;
    /// [`GripSet::reshape`], given the shape the drag showed `last`, for one that keeps what it laid out.
    fn reshape_on(&self, _last: &Self, grip: Self::Grip, press: Vec2, by: Vec2, held: Modifiers) -> Self {
        self.reshape(grip, press, by, held)
    }
    /// The parameters of the command that keeps this shape, or why the drawing would refuse it, in its
    /// rule's words.
    fn release(&self) -> Result<Value, String>;
    /// The shape while it is dragged, in `colour`.
    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: egui::Color32);
    /// The pointer over `grip`; a grab is shown grabbing while it drags.
    fn cursor(grip: Self::Grip) -> CursorIcon;
    /// Whether [`GripSet::paint_live`] draws all of the record's own ink, so the sheet leaves it out
    /// while it is dragged.
    fn draws_itself(&self) -> bool {
        false
    }
    /// The record's own ink on the frame its drag ends, whose sheet left it out ([`GripSet::draws_itself`]).
    fn paint_let_go(&self, _painter: &egui::Painter, _at: OnScreen, _colour: egui::Color32) {}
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
    Region(Drag<detail_region::Region>),
    Symbol(Drag<symbol_grips::Placed>),
    Centre(Drag<centre_ends::Ends>),
    Note(Drag<note_box::NoteBox>),
}

/// What became of a drag this frame ([`follow`]).
pub(super) enum Followed {
    Held(Live),
    /// Let go, and its command run: the shape it sent.
    Sent(Live),
    /// Over with nothing kept: nothing changed, or it was refused, or something else ended it.
    Dropped,
}

impl<S: GripSet> Drag<S> {
    /// The record whose own ink the drag draws, for the sheet to leave out.
    fn drawn_alone(&self) -> Option<u64> {
        self.live.draws_itself().then(|| self.live.object())
    }

    /// The record's own ink where the drag left it (`sent`), or as it was.
    fn paint_let_go(&self, painter: &egui::Painter, at: OnScreen, sent: bool) {
        let set = if sent { &self.live } else { &self.from };
        set.paint_let_go(painter, at, Tokens::get().accent);
    }

    /// The drag with what its shape reads once read ([`GripSet::pressed`]).
    fn pressed(self, app: &SolveApp) -> Self {
        let from = self.from.pressed(app);
        Drag { live: from.clone(), from, grip: self.grip, pointer: self.pointer, revision: self.revision }
    }

    /// The shape the drag shows now.
    #[cfg(test)]
    pub(super) fn live(&self) -> &S {
        &self.live
    }
}

impl Live {
    /// The record the sheet leaves out while this drag draws it ([`GripSet::draws_itself`]).
    pub(super) fn drawn_alone(&self) -> Option<u64> {
        match self {
            Self::Cut(drag) => drag.drawn_alone(),
            Self::Region(drag) => drag.drawn_alone(),
            Self::Symbol(drag) => drag.drawn_alone(),
            Self::Centre(drag) => drag.drawn_alone(),
            Self::Note(drag) => drag.drawn_alone(),
        }
    }

    /// Draws what the sheet left out, on the frame the drag ends: as `sent`, or as it was.
    pub(super) fn paint_let_go(&self, painter: &egui::Painter, at: OnScreen, sent: bool) {
        match self {
            Self::Cut(drag) => drag.paint_let_go(painter, at, sent),
            Self::Region(drag) => drag.paint_let_go(painter, at, sent),
            Self::Symbol(drag) => drag.paint_let_go(painter, at, sent),
            Self::Centre(drag) => drag.paint_let_go(painter, at, sent),
            Self::Note(drag) => drag.paint_let_go(painter, at, sent),
        }
    }

    /// The drag with what its shape reads once read ([`GripSet::pressed`]).
    fn pressed(self, app: &SolveApp) -> Live {
        match self {
            Self::Cut(drag) => Self::Cut(drag.pressed(app)),
            Self::Region(drag) => Self::Region(drag.pressed(app)),
            Self::Symbol(drag) => Self::Symbol(drag.pressed(app)),
            Self::Centre(drag) => Self::Centre(drag.pressed(app)),
            Self::Note(drag) => Self::Note(drag.pressed(app)),
        }
    }

    /// Counts the drag from the session's `revision`.
    fn restart_at(&mut self, revision: u64) {
        match self {
            Self::Cut(drag) => drag.revision = revision,
            Self::Region(drag) => drag.revision = revision,
            Self::Symbol(drag) => drag.revision = revision,
            Self::Centre(drag) => drag.revision = revision,
            Self::Note(drag) => drag.revision = revision,
        }
    }
}

/// The grips shown, of the record selected alone.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Cut(cut_line::Cut),
    Region(detail_region::Region),
    Symbol(symbol_grips::Placed),
    Centre(centre_ends::Ends),
    Note(note_box::NoteBox),
}

/// What of the sheet the grips read: the drawing, what the sheet draws (its objects, its sections'
/// cutting lines, its centre marks' and lines' ends, its notes' text boxes) and the views and notes
/// drawn out of date.
#[derive(Clone, Copy)]
pub(super) struct Sheet<'a> {
    pub drawing: &'a Drawing,
    pub objects: &'a [SheetObject],
    pub cuts: &'a [CutState],
    pub centres: &'a [CentreState],
    pub stale: &'a [u64],
    pub notes: &'a [NoteState],
    pub stale_notes: &'a [u64],
}

impl<'a> Sheet<'a> {
    /// What the grips read of `view`, a sheet of `drawing` as it is drawn now.
    pub(super) fn of(drawing: &'a Drawing, view: &'a SheetView) -> Sheet<'a> {
        Sheet {
            drawing,
            objects: &view.objects,
            cuts: &view.cuts,
            centres: &view.centres,
            stale: &view.stale,
            notes: &view.notes,
            stale_notes: &view.stale_notes,
        }
    }
}

/// The grips of the record selected alone, if it has any here.
fn shown(app: &SolveApp, sheet: Sheet) -> Option<Shown> {
    let [Sel::Drawing { drawing, object }] = app.session.selection.as_slice() else { return None };
    if *drawing != sheet.drawing.id {
        return None;
    }
    match kinds::grips(sheet.drawing, *object)? {
        kinds::Grips::CuttingLine => cut_line::Cut::of(sheet, *object).map(Shown::Cut),
        kinds::Grips::DetailRegion => detail_region::Region::of(sheet, *object).map(Shown::Region),
        kinds::Grips::PlacedSymbol => symbol_grips::Placed::of(sheet, *object).map(Shown::Symbol),
        kinds::Grips::CentreEnds => centre_ends::Ends::of(sheet, *object).map(Shown::Centre),
        kinds::Grips::NoteSides => note_box::NoteBox::of(sheet, *object).map(Shown::Note),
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

/// The drag a press at `screen` (`press` on paper) starts on `set`, unless it is on none of its grips
/// or `placed_under` takes it ([`GripSet::yields`]).
fn take<S: GripSet>(app: &SolveApp, set: S, at: OnScreen, screen: Pos2, press: Vec2, placed_under: bool) -> Option<Drag<S>> {
    let grip = grip_at(&set, at, screen)?;
    (!(placed_under && set.yields(grip))).then(|| drag(app, set, grip, press))
}

/// The drag a press at the press origin starts, and the record it selects first, if any: a grip of
/// the record selected alone, else the line of a section not selected, which takes the section and
/// moves its whole line (as a detail's outline takes its detail). `placed_under`: something placed on
/// the sheet that drags by itself is under the press.
fn taken(app: &SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet, placed_under: bool) -> Option<(Option<u64>, Live)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let press = at.paper(screen);
    let selected = match shown(app, sheet) {
        Some(Shown::Cut(set)) => take(app, set, at, screen, press, placed_under).map(Live::Cut),
        Some(Shown::Region(set)) => take(app, set, at, screen, press, placed_under).map(Live::Region),
        Some(Shown::Symbol(set)) => take(app, set, at, screen, press, placed_under).map(Live::Symbol),
        Some(Shown::Centre(set)) => take(app, set, at, screen, press, placed_under).map(Live::Centre),
        Some(Shown::Note(set)) => take(app, set, at, screen, press, placed_under).map(Live::Note),
        None => None,
    };
    if let Some(live) = selected {
        return Some((None, live));
    }
    let band = super::HOVER_BAND / at.scale;
    let cut = cut_line::unselected_at(sheet, press, band)?;
    // One of several selected things: the drag moves them all together, as from anything selected.
    if view_tools::is_selected(app, cut.object()) {
        return None;
    }
    // Something selected and placed on the sheet that the line crosses (a note, a dimension) keeps its drag.
    if drawing_scene::hit(sheet.objects, press, band).is_some_and(|hit| view_tools::placed(hit.kind) && view_tools::is_selected(app, hit.object)) {
        return None;
    }
    Some((Some(cut.object()), Live::Cut(drag(app, cut, cut_line::Grip::Whole, press))))
}

/// Whether a primary drag now starts as a grip's.
pub(super) fn owns(app: &SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet) -> bool {
    response.dragged_by(PointerButton::Primary) && taken(app, response, at, sheet, false).is_some()
}

/// A drag that starts on a grip (`None`: it isn't a grip's). A press on the line of a section not
/// selected selects that section first. `placed_under`: something placed on the sheet that drags by
/// itself is under the press, and takes a press its grip yields ([`GripSet::yields`]).
pub(super) fn start(app: &mut SolveApp, response: &egui::Response, at: OnScreen, sheet: Sheet, placed_under: bool) -> Option<Live> {
    let (select, mut live) = taken(app, response, at, sheet, placed_under)?;
    if let Some(object) = select {
        crate::viewport::select(app, Some(Sel::Drawing { drawing: sheet.drawing.id, object }), false, false);
        // Selecting runs a command, which moves the session on: the drag starts from there, or
        // [`follow`] would take it for a stale one and end it before it moved.
        live.restart_at(app.session.revision);
    }
    Some(live.pressed(app))
}

/// Follow the pointer; on release keep the shape, as one undo step.
pub(super) fn follow(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, live: Live) -> Followed {
    match live {
        Live::Cut(drag) => follow_set(app, ui, response, at, drag, Live::Cut),
        Live::Region(drag) => follow_set(app, ui, response, at, drag, Live::Region),
        Live::Symbol(drag) => follow_set(app, ui, response, at, drag, Live::Symbol),
        Live::Centre(drag) => follow_set(app, ui, response, at, drag, Live::Centre),
        Live::Note(drag) => follow_set(app, ui, response, at, drag, Live::Note),
    }
}

fn follow_set<S: GripSet>(
    app: &mut SolveApp,
    ui: &egui::Ui,
    response: &egui::Response,
    at: OnScreen,
    mut drag: Drag<S>,
    live: fn(Drag<S>) -> Live,
) -> Followed {
    let still_selected = matches!(app.session.selection.as_slice(), [Sel::Drawing { object, .. }] if *object == drag.from.object());
    if drag.revision != app.session.revision || !still_selected {
        return Followed::Dropped;
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return if ui.input(|input| input.pointer.primary_down()) { Followed::Held(live(drag)) } else { Followed::Dropped };
    };
    let held = ui.input(|input| input.modifiers);
    drag.live = drag.from.reshape_on(&drag.live, drag.grip, drag.pointer, at.paper(pointer) - drag.pointer, held);
    if !response.drag_stopped_by(PointerButton::Primary) {
        return Followed::Held(live(drag));
    }
    if drag.live != drag.from {
        match drag.live.release() {
            Ok(params) => match app.run(drag.live.command(), params) {
                Ok(_) => return Followed::Sent(live(drag)),
                Err(error) => app.set_status(error, true),
            },
            Err(why) => app.set_status(crate::friendly_error(drag.live.command(), &why), true),
        }
    }
    Followed::Dropped
}

/// The grips of the record selected alone and its shape while a grip drags it. Returns the refusal's
/// words while the drawing would refuse that shape, for the page to show beside the pointer.
pub(super) fn paint(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    at: OnScreen,
    sheet: Sheet,
    live: Option<&Live>,
    hover: Option<Pos2>,
) -> Option<String> {
    // The sheet leaves a dragged note out, whatever becomes of its box meanwhile: it is always drawn here.
    if let Some(Live::Note(drag)) = live {
        return paint_set(ui, painter, at, &drag.from, Some(drag), hover);
    }
    let shown = shown(app, sheet)?;
    match (shown, live) {
        (Shown::Cut(set), Some(Live::Cut(drag))) => paint_set(ui, painter, at, &set, Some(drag), hover),
        (Shown::Region(set), Some(Live::Region(drag))) => paint_set(ui, painter, at, &set, Some(drag), hover),
        (Shown::Symbol(set), Some(Live::Symbol(drag))) => paint_set(ui, painter, at, &set, Some(drag), hover),
        (Shown::Centre(set), Some(Live::Centre(drag))) => paint_set(ui, painter, at, &set, Some(drag), hover),
        (Shown::Cut(set), _) => paint_set(ui, painter, at, &set, None, hover),
        (Shown::Region(set), _) => paint_set(ui, painter, at, &set, None, hover),
        (Shown::Symbol(set), _) => paint_set(ui, painter, at, &set, None, hover),
        (Shown::Centre(set), _) => paint_set(ui, painter, at, &set, None, hover),
        (Shown::Note(set), _) => paint_set(ui, painter, at, &set, None, hover),
    }
}

fn paint_set<S: GripSet>(
    ui: &egui::Ui,
    painter: &egui::Painter,
    at: OnScreen,
    shown: &S,
    drag: Option<&Drag<S>>,
    hover: Option<Pos2>,
) -> Option<String> {
    let tk = Tokens::get();
    let drag = drag.filter(|drag| drag.from.object() == shown.object());
    let set = drag.map_or(shown, |drag| &drag.live);
    let refused = drag.and_then(|drag| {
        let refused = drag.live.release().err();
        drag.live.paint_live(painter, at, if refused.is_some() { tk.error } else { tk.accent });
        refused.map(|why| tr!("ui.drawing_section.refused", why = &why))
    });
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
            Look::Clear => {
                painter.circle_filled(p, 5.0, tk.accent.gamma_multiply(if under == Some(handle.grip) { 0.7 } else { 0.35 }));
            }
        }
        crate::scenario::publish_handle(&handle.name, p);
    }
    if let Some(grip) = under {
        let cursor = match S::cursor(grip) {
            CursorIcon::Grab if drag.is_some() => CursorIcon::Grabbing,
            cursor => cursor,
        };
        ui.ctx().set_cursor_icon(cursor);
    }
    refused
}
