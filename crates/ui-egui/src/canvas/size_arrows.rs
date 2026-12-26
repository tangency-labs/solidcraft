//! A base shape's sizes as arrows in the model (#41195): one on each wall a size
//! moves, while the window is open, for a new shape and in Edit Feature. An arrow and its field
//! are one value: a pull writes the field, and typing moves the arrow. They are the drag arrows
//! every tool has (`drag_arrow_to`), standing on the wall; which wall moves, and what stays in
//! place, is `place_gizmo::primitive::sizes`' to say, for every shape alike.
//!
//! The arrow pulled last has its value beside it, in the canvas value box, to read while it is
//! pulled and to type over afterwards. A parameter's name or a formula is never replaced by a
//! pull: its field has no arrow. An arrow that points at the viewer is not drawn, as it could not
//! be pulled.

use cad_values::Vec3;
use egui::{Id, Pos2};
use solidcraft_theme::Tokens;

use super::{ArrowLine, ArrowLook, BoxPlace, Wall};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::place_gizmo::primitive::sizes::{Size, sizes, text_mut};
use crate::viewport::Proj;

/// An arrow shorter than this on screen (logical points) points at the viewer, or nearly.
const SHORTEST: f32 = 10.0;

/// The size whose arrow ([`arrow_id`]) was pulled last, in the window opened as `opened`; `held`
/// while that pull lasts.
#[derive(Clone, Copy, Debug)]
struct Pulled {
    opened: u64,
    arrow: Id,
    held: bool,
}

fn pulled_id() -> Id {
    Id::unique("sc_size_pulled")
}

/// The fields that can have an arrow, and the name it is published under for scenarios and the
/// control channel.
const HANDLES: [(&str, &str); 5] =
    [("length", "size:length"), ("width", "size:width"), ("height", "size:height"), ("diameter", "size:diameter"), ("radius", "size:radius")];

fn handle_name(key: &str) -> &'static str {
    HANDLES.iter().find(|(k, _)| *k == key).map_or("size", |(_, name)| name)
}

/// The arrow of the field `key`: one for a diameter and its radius, which are one size.
fn arrow_id(key: &str) -> Id {
    Id::unique("sc_size_arrow").with(match key {
        "radius" => "diameter",
        key => key,
    })
}

/// A click on an arrow is the view's (`view` is its response), which picks what lies under it: only
/// a pull is the arrow's. egui gives no click to what is under a widget that takes drags.
pub(crate) fn pass_click(app: &SolveApp, view: &mut egui::Response) {
    if !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Primitive { .. })) {
        return;
    }
    let Some(id) = view.ctx.drag_stopped_id() else { return };
    let ours = HANDLES.iter().any(|(key, _)| arrow_id(key) == id);
    if ours && view.contains_pointer() && view.ctx.input(|i| i.pointer.primary_clicked()) {
        view.flags.insert(egui::response::Flags::CLICKED);
    }
}

/// The way a round size's arrow points: to the side of the shape's outline as this view shows it,
/// up or to the right, so it never points at the viewer.
fn side(app: &SolveApp, proj: &Proj, at: Vec3, axis: Option<Vec3>) -> Option<Vec3> {
    let (right, up, back) = app.cam.basis();
    let Some(axis) = axis else { return Some(right) };
    let sight = proj.to_screen(at).map_or(-back, |p| proj.ray(p).1);
    let toward = right + up * 2.0;
    let arr = |v: Vec3| [v.x, v.y, v.z];
    cad_geom::dimension::outline_side(arr(axis), arr(sight), arr(toward)).map(|[x, y, z]| Vec3::new(x, y, z))
}

/// Draw the arrows, take their drags, and show the value of the one pulled last. Returns what they
/// cover on the screen, for the other value boxes to keep clear of.
pub(super) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Vec<egui::Rect> {
    let mut covered = Vec::new();
    let sizes = sizes(app, d, &|at, axis| side(app, proj, at, axis));
    if sizes.is_empty() {
        return covered;
    }
    let ctx = ui.ctx().clone();
    let before = ctx.data(|m| m.get_temp::<Pulled>(pulled_id())).filter(|p| p.opened == d.opened);
    let mut pulled = before.map(|p| Pulled { held: false, ..p });
    // Where the value box of the size pulled last hangs: the arrow's tail and tip.
    let mut hangs = None;
    for size in &sizes {
        let drawn = pull(app, ui, painter, proj, d, size, grid_ctx);
        if let Some(line) = drawn {
            covered.push(super::arrow_grab(line.0, line.1));
        }
        let id = arrow_id(size.key);
        // Only once it moves: a press alone is a click, and picks what is under it.
        let moved = ctx.data(|m| m.get_temp::<bool>(id.with("stem moved"))).unwrap_or(false);
        if moved && !d.drag_undo.rests() && crate::motion::primary_dragging(&ctx, id) {
            d.drag_undo.pulls();
            pulled = Some(Pulled { opened: d.opened, arrow: id, held: true });
            hangs = None;
        }
        if pulled.is_some_and(|p| p.arrow == id) {
            hangs = drawn.or_else(|| proj.to_screen(wall(size, size.mm)).map(|at| (at, at))).map(|line| (*size, line));
        }
    }
    let released = before.is_some_and(|p| p.held) && !pulled.is_some_and(|p| p.held);
    let value = Id::unique("sc_canvas_value");
    // A formula typed in the box stays there to be finished; one the field gets elsewhere, whose
    // arrow is gone, takes the box with it.
    let typing = ctx.memory(|m| m.has_focus(value) || m.had_focus_last_frame(value));
    let shown = hangs.zip(pulled).filter(|((size, _), _)| size.plain || typing);
    ctx.data_mut(|m| match shown {
        Some((_, p)) => {
            m.insert_temp(pulled_id(), p);
        }
        None => m.remove::<Pulled>(pulled_id()),
    });
    let Some(((size, (tail, tip)), pulled)) = shown else { return covered };
    super::box_takes_keyboard(&ctx, d, pulled.held, released);
    let area = Id::unique("sc_canvas_area");
    let label = crate::dialogs::primitive_label(size.key);
    let mut obstacles = crate::place_gizmo::value_box_obstacles(app, d);
    obstacles.extend_from_slice(&covered);
    let place = BoxPlace { handles: Some(super::arrow_grab(tail, tip)), handle_obstacles: &obstacles, ..super::box_place(app, proj) };
    let rect = super::keep_in_view(super::past_arrow(tail, tip, super::box_size(ui, area, label, None)), place.view);
    let at = crate::place_gizmo::yield_box(ui, tip, super::clear_of_dialog(rect, place).min);
    if let Some(text) = text_mut(d, size.key) {
        super::value_box_with(ui, label, text, at, pulled.held, false, BoxPlace { dialog: None, ..place });
    }
    if super::boxes_shown(&ctx)
        && let Some(rect) = ctx.memory(|m| m.area_rect(area))
    {
        covered.push(rect);
    }
    covered
}

/// The point of the wall `size` moves that its arrow stands on, for a size of `mm`.
fn wall(size: &Size, mm: Option<f64>) -> Vec3 {
    size.base + size.dir * (mm.unwrap_or(0.0) * size.share)
}

/// One size's arrow: its drag writes the field. Its tail and tip on the screen; `None` when the
/// field holds a formula, or the arrow points at the viewer.
fn pull(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    size: &Size,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Option<(Pos2, Pos2)> {
    let l = size.mm.filter(|_| size.plain)?;
    let id = arrow_id(size.key);
    let half_height = app.cam.half_height();
    let at = wall(size, Some(l));
    let tail = proj.to_screen(at)?;
    let stub = proj.to_screen(at + size.dir * super::px_length(proj, half_height, super::ARROW_STUB))? - tail;
    if stub.length() < SHORTEST && !crate::motion::primary_dragging(ui.ctx(), id) {
        return None;
    }
    // On a small shape the wall is at the placement marker: the arrow starts past it.
    let clear_px = if crate::place_gizmo::drawn_at(tail) { crate::place_gizmo::arrow_clearance(app, d) } else { 0.0 };
    let rests = d.drag_undo.rests();
    let text = text_mut(d, size.key)?;
    let t = Tokens::get();
    let line = ArrowLine {
        base: size.base,
        bs: tail,
        n: size.dir,
        l,
        signed: false,
        clear_px,
        look: ArrowLook::Plain,
        max: None,
        head_on_value: false,
        give_way: None,
        base_dot: false,
        wall: Some(Wall { share: size.share, range: size.range, handle: handle_name(size.key), rests }),
    };
    let decimals = app.preferences.length_decimals;
    let ink = [t.manipulator, t.accent];
    let (tip, ..) = super::drag_arrow_to(&app.session.doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, text, ink)?;
    // The wall as it is now: a pull has just moved it.
    let now = crate::length_input::eval(&app.session.doc, text, solidcraft_engine::doc::expr::Kind::Length).ok();
    Some((proj.to_screen(wall(size, now))?, tip))
}
