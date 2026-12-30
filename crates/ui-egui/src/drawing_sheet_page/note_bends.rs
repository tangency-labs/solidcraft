//! A selected note's leaders bent on the sheet (#37703). The one note selected has a square grip on
//! each bend, dragged to move it, and a smaller round one on the middle of each piece, dragged to add
//! a bend there, while the leader takes one more. Only the leader previews while dragging, in the
//! accent colour, laid out by the engine as the release draws it ([`NoteLeader::drawn_as`]): its arrow
//! turns, and its tip and the note's text stay. Letting go runs one `drawing.note.edit`, so a drag is
//! one undo step. The right-click menu adds and removes a bend and makes the leader a curve.
use cad_values::Vec2;
use egui::{CursorIcon, PointerButton, Pos2, Rect, Stroke, StrokeKind, vec2};
use serde_json::json;
use solidcraft_engine::{
    Sel,
    doc::{
        drawing::{
            Drawing,
            note::{LeaderRun, LeaderShape, MAX_BENDS, Note},
        },
        ids::encode,
    },
    drawing_note_paper::NoteLeader,
    drawing_scene::{Hit, NoteState},
    geom::paper::{Group, MAX_SIDE_MM, ObjectKind, Scene},
    geom::prelude::*,
};
use solidcraft_theme::Tokens;

use super::{HOVER_BAND, Marks, OnScreen};
use crate::{SolveApp, ui_kit::Item};

/// How near the pointer must be to a grip to take it (screen points).
const GRAB_PX: f32 = 8.0;

/// How finely a dragged leader's curve is flattened (screen points).
const PREVIEW_PX: f64 = 0.2;

/// The notes the sheet drew, and the views drawn out of date.
#[derive(Clone, Copy)]
pub(super) struct Notes<'a> {
    pub drawing: &'a Drawing,
    pub notes: &'a [NoteState],
    pub stale: &'a [u64],
}

/// What a grip does to its leader's bends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// It is on the bend of this number: dragging moves it.
    Bend(usize),
    /// It is on a piece: dragging adds a bend of this number.
    Add(usize),
}

#[derive(Clone, Debug)]
pub(super) struct Drag {
    note: u64,
    leader: NoteLeader,
    grip: Grip,
    /// Where the grip was taken, and where the press was, on paper.
    from: Vec2,
    pointer: Vec2,
    /// How the leader runs with the grip where the pointer has it.
    live: LeaderRun,
    revision: u64,
}

impl Notes<'_> {
    /// `note`'s leaders as the sheet drew them. None while they aren't where the note has them now: its
    /// view is drawn out of date, or the sheet hasn't drawn its last change yet. A bend read from those
    /// would undo it.
    fn leaders(&self, note: &Note) -> &[NoteLeader] {
        let shown = self.notes.iter().find(|state| state.note == note.id && state.drawn);
        let Some((shown, view)) = shown.and_then(|state| Some((state, state.view?))) else { return &[] };
        let Ok(centre) = self.drawing.view_centre(view) else { return &[] };
        let now = |leader: &NoteLeader| leader.place == centre + Vec2::from(note.at) && leader.run == note.run(leader.leader);
        if self.stale.contains(&view) || !shown.leaders.iter().all(now) { &[] } else { &shown.leaders }
    }

    /// The one note selected, and its leaders.
    fn target(&self, app: &SolveApp) -> Option<(u64, &[NoteLeader])> {
        let [Sel::Drawing { drawing, object }] = app.session.selection.as_slice() else { return None };
        let note = self.drawing.notes.by_id(*object).filter(|_| *drawing == self.drawing.id)?;
        Some((note.id, self.leaders(note))).filter(|(_, leaders)| !leaders.is_empty())
    }

    /// The grip of the note selected that `screen` is on, with its note, its leader and where it is. The
    /// nearest one says which leader it is; on a short piece a bend's grip of that leader lies over the one
    /// that adds.
    fn grip_at(&self, app: &SolveApp, at: OnScreen, screen: Pos2) -> Option<(u64, &NoteLeader, Grip, Vec2)> {
        let (note, leaders) = self.target(app)?;
        let grips: Vec<_> = leaders.iter().flat_map(|leader| grips(leader).map(move |(grip, on)| (leader, grip, on))).collect();
        let nearest = |of: &dyn Fn(&NoteLeader, Grip) -> bool| {
            let among = grips.iter().filter(|(leader, grip, _)| of(leader, *grip));
            crate::selection::nearest_glyph(among.map(|taken| (*taken, at.screen(taken.2))), screen, GRAB_PX).map(|(taken, _)| taken)
        };
        let first = nearest(&|_, _| true)?;
        let bend = nearest(&|leader, grip| leader.leader == first.0.leader && matches!(grip, Grip::Bend(_)));
        let (leader, grip, on) = bend.unwrap_or(first);
        Some((note, leader, grip, on))
    }

    /// The note selected, as what is under `screen` when that is one of its grips: they lie over the
    /// view the leader points into.
    pub(super) fn hit(&self, app: &SolveApp, at: OnScreen, screen: Pos2) -> Option<Hit> {
        self.grip_at(app, at, screen).map(|(note, ..)| Hit { object: note, kind: ObjectKind::Note, on_edge: false })
    }

    /// A drag starting on a grip of the note selected.
    pub(super) fn start(&self, app: &SolveApp, response: &egui::Response, at: OnScreen) -> Option<Drag> {
        let screen = response.ctx.input(|input| input.pointer.press_origin())?;
        if crate::shell::covered(app, screen) {
            return None;
        }
        let (note, leader, grip, from) = self.grip_at(app, at, screen)?;
        let live = bent(leader, grip, from);
        Some(Drag { note, leader: leader.clone(), grip, from, pointer: at.paper(screen), live, revision: app.session.revision })
    }

    /// Whether a primary drag now starts on a grip of the note selected.
    pub(super) fn owns(&self, app: &SolveApp, response: &egui::Response, at: OnScreen) -> bool {
        response.dragged_by(PointerButton::Primary) && self.start(app, response, at).is_some()
    }

    /// The selected note's grips, and while one is dragged its leader as it runs then.
    pub(super) fn paint(&self, app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, at: OnScreen, drag: Option<&Drag>, hover: Option<Pos2>) {
        let Some((note, leaders)) = self.target(app) else { return };
        let accent = Tokens::get().accent;
        let drag = drag.filter(|drag| drag.note == note);
        if let Some(items) = drag.and_then(|drag| drag.leader.drawn_as(&drag.live)) {
            let scene = Scene::new(Vec2::new(MAX_SIDE_MM, MAX_SIDE_MM), vec![Group { object: note, kind: ObjectKind::Note, items }]);
            at.paint_preview(painter, &Marks::of(&scene, 0, PREVIEW_PX / at.scale), Vec2::ZERO, accent);
        }
        let under = match drag {
            Some(drag) => Some((drag.leader.leader, drag.grip)),
            None => hover.and_then(|p| self.grip_at(app, at, p)).map(|(_, leader, grip, _)| (leader.leader, grip)),
        };
        for leader in leaders {
            for (grip, on) in grips(leader) {
                let taken = under == Some((leader.leader, grip));
                let on = drag.filter(|_| taken).map_or(on, |drag| drag.from + drag.by());
                paint_grip(painter, at.screen(on), leader.leader, grip, taken);
            }
        }
        if under.is_some() {
            ui.ctx().set_cursor_icon(if drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
    }
}

impl Drag {
    pub(super) fn note(&self) -> u64 {
        self.note
    }

    /// How far the pointer has taken the grip, from where the leader runs now.
    fn by(&self) -> Vec2 {
        let (Grip::Bend(bend) | Grip::Add(bend)) = self.grip;
        self.live.bends.get(bend).map_or(Vec2::ZERO, |to| self.leader.place + Vec2::from(*to) - self.from)
    }
}

/// `leader`'s grips and where each is: its bends', then, while it takes one more, its pieces'.
fn grips(leader: &NoteLeader) -> impl Iterator<Item = (Grip, Vec2)> {
    let bends = leader.bends().enumerate().map(|(bend, on)| (Grip::Bend(bend), on));
    let pieces = leader.pieces.iter().filter(|_| leader.run.bends.len() < MAX_BENDS);
    bends.chain(pieces.map(|(bend, piece)| (Grip::Add(*bend), piece.mid())))
}

/// How `leader` runs with `grip` at `to` on paper.
fn bent(leader: &NoteLeader, grip: Grip, to: Vec2) -> LeaderRun {
    let mut run = leader.run.clone();
    let to = to - leader.place;
    match grip {
        Grip::Bend(bend) => run.bends.iter_mut().skip(bend).take(1).for_each(|at| *at = [to.x, to.y]),
        Grip::Add(bend) => run.bends.insert(bend.min(run.bends.len()), [to.x, to.y]),
    }
    run
}

fn paint_grip(painter: &egui::Painter, p: Pos2, leader: usize, grip: Grip, taken: bool) {
    let t = Tokens::get();
    let fill = if taken { t.accent } else { t.panel };
    match grip {
        Grip::Bend(bend) => {
            let r = Rect::from_center_size(p, vec2(t.space_8, t.space_8));
            painter.rect_filled(r, 1.0, fill);
            painter.rect_stroke(r, 1.0, Stroke::new(1.5, t.accent), StrokeKind::Middle);
            crate::scenario::publish_handle(&format!("note_bend_{leader}_{bend}"), p);
        }
        Grip::Add(bend) => {
            painter.circle(p, t.space_2 + 1.0, fill, Stroke::new(1.0, t.accent));
            crate::scenario::publish_handle(&format!("note_add_bend_{leader}_{bend}"), p);
        }
    }
}

/// The edit that runs leader `leader` of `note` through `bends`, from its arrow to its text.
fn bends_edit(note: u64, leader: usize, bends: &[[f64; 2]]) -> serde_json::Value {
    json!({"note": encode(note), "set": {"leaders": [{"leader": leader, "bends": bends}]}})
}

/// Follow the pointer; on release the bends are kept, as one undo step. `None`: the drag is over. Esc
/// ends it with the leader as it was.
pub(super) fn drag(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, mut drag: Drag) -> Option<Drag> {
    let still_selected = matches!(app.session.selection.as_slice(), [Sel::Drawing { object, .. }] if *object == drag.note);
    // A drag leaves the keyboard in the note's text when it has it, and Esc comes here alone then.
    if drag.revision != app.session.revision || !still_selected || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        return None;
    }
    let Some(pointer) = super::view_tools::drag_point(ui, response) else {
        return ui.input(|input| input.pointer.primary_down()).then_some(drag);
    };
    drag.live = bent(&drag.leader, drag.grip, drag.from + (at.paper(pointer) - drag.pointer));
    if !response.drag_stopped_by(PointerButton::Primary) {
        return Some(drag);
    }
    if let Err(error) = app.run("drawing.note.edit", bends_edit(drag.note, drag.leader.leader, &drag.live.bends)) {
        app.set_status(error, true);
    }
    None
}

/// A leader of the note selected under the pointer, on the sheet as it was last drawn: what of it, and
/// where on paper.
#[derive(Clone, Debug)]
pub(crate) struct Under {
    pub(crate) note: u64,
    leader: NoteLeader,
    grip: Grip,
    on: Vec2,
}

/// What a right-click at `screen` on the note selected is on: a grip, or the nearest leader between them.
pub(super) fn under(app: &SolveApp, notes: &Notes<'_>, at: OnScreen, screen: Pos2) -> Option<Under> {
    if let Some((note, leader, grip, on)) = notes.grip_at(app, at, screen) {
        return Some(Under { note, leader: leader.clone(), grip, on });
    }
    let (note, leaders) = notes.target(app)?;
    let on = at.paper(screen);
    let band = HOVER_BAND / at.scale;
    let near = leaders.iter().filter_map(|leader| leader.bend_at(on, band).map(|(bend, far)| (leader, bend, far)));
    let (leader, bend, _) = near.min_by(|(.., a), (.., b)| a.total_cmp(b))?;
    Some(Under { note, leader: leader.clone(), grip: Grip::Add(bend), on })
}

/// The rows of the Leader submenu of the sheet's menu for the leader under the right-click: the bend there taken out, or one
/// added there while the leader takes one more, and the leader as a curve or straight.
pub(crate) fn menu(app: &SolveApp, under: &Under) -> Vec<Item> {
    let edit = |icon: &str, label: &str, params| {
        let row = crate::context_menu::cmd(app, "drawing.note.edit", label).with(params);
        Item { icon: icon.into(), ..row }
    };
    let number = under.leader.leader;
    let mut rows = Vec::new();
    match under.grip {
        Grip::Bend(bend) => {
            let mut bends = under.leader.run.bends.clone();
            if bend < bends.len() {
                bends.remove(bend);
            }
            rows.push(edit("delete", tr!(app, "ui.drawing_note.remove_bend"), bends_edit(under.note, number, &bends)));
        }
        Grip::Add(_) => {
            let run = bent(&under.leader, under.grip, under.on);
            let row = edit("plus", tr!(app, "ui.drawing_note.add_bend"), bends_edit(under.note, number, &run.bends));
            let full = run.bends.len() > MAX_BENDS;
            rows.push(row.off_because(full.then(|| tr!(app, "ui.drawing_note.bends_full", most = &MAX_BENDS.to_string()))));
        }
    }
    let curved = under.leader.run.shape == LeaderShape::Curve;
    let shape = if curved { LeaderShape::Straight } else { LeaderShape::Curve };
    let set = json!({"note": encode(under.note), "set": {"leaders": [{"leader": number, "shape": shape}]}});
    // With no icon its place shows the tick.
    rows.push(edit("", tr!(app, "ui.drawing_note.curved_leader"), set).checked(curved));
    rows
}
