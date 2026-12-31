//! A base shape's sizes as arrows in the model (#41195): one on each wall a size
//! moves, while the window is open, for a new shape and in Edit Feature. An arrow and its field
//! are one value: a pull writes the field, and typing moves the arrow. They are the drag arrows
//! every tool has (`drag_arrow_to`), standing on the wall; which wall moves, and what stays in
//! place, is `place_gizmo::primitive::sizes`' to say, for every shape alike.
//!
//! The arrow pulled last has its value beside it, in the canvas value box, to read while it is
//! pulled and to type over afterwards. A parameter's name or a formula is never replaced by a
//! pull: its field has no arrow. An arrow that points at the viewer is not drawn, as it could not
//! be pulled. An arrow whose tip would lie on another one starts further out on its own line, so
//! each can be taken where many stand close together ([`stands`]).
//!
//! The Hole window's sizes are pulled with the same arrows ([`hole`]).

use cad_values::Vec3;
use egui::{Id, Pos2};
use solidcraft_theme::Tokens;

use super::{ArrowLine, ArrowLook, BoxPlace, Wall};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::place_gizmo::primitive::sizes::{Size, sizes, text_mut};
use crate::viewport::Proj;

pub(crate) mod hole;
pub(super) mod profile_offset;

/// An arrow shorter than this on screen (logical points) points at the viewer, or nearly.
pub(super) const SHORTEST: f32 = 10.0;

/// How far out an arrow in the way of another moves at a time (logical points), and how many
/// places it tries, at the arrows' usual size.
const STEP_OUT: f32 = 20.0;
const PLACES: u8 = 8;

/// Where an arrow stands on the screen: at its wall, and how far past it it starts (logical
/// points).
#[derive(Clone, Copy, Debug)]
struct Stand {
    wall: Pos2,
    clear: f32,
    /// It runs there from `wall`, where the size is zero, instead.
    runs: bool,
}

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
const HANDLES: &[(&str, &str)] = &[
    ("length", "size:length"),
    ("width", "size:width"),
    ("height", "size:height"),
    ("diameter", "size:diameter"),
    ("radius", "size:radius"),
    ("top_diameter", "size:top_diameter"),
    ("top_radius", "size:top_radius"),
    ("major", "size:major"),
    ("minor", "size:minor"),
    ("top_x_min", "size:top_x_min"),
    ("top_x_max", "size:top_x_max"),
    ("top_z_min", "size:top_z_min"),
    ("top_z_max", "size:top_z_max"),
    ("pitch", "size:pitch"),
    ("coil_height", "size:height"),
    ("cb_diameter", "size:cb_diameter"),
    ("cb_depth", "size:cb_depth"),
    ("cs_diameter", "size:cs_diameter"),
    ("profile_offset", "size:profile_offset"),
];

fn handle_name(key: &str) -> &'static str {
    HANDLES.iter().find(|(k, _)| *k == key).map_or("size", |(_, name)| name)
}

/// The arrow of the field `key`: one for a diameter and its radius, which are one size.
fn arrow_id(key: &str) -> Id {
    Id::unique("sc_size_arrow").with(match key {
        "radius" => "diameter",
        "top_radius" => "top_diameter",
        key => key,
    })
}

/// A click on an arrow is the view's (`view` is its response), which picks what lies under it: only
/// a pull is the arrow's. egui gives no click to what is under a widget that takes drags.
pub(crate) fn pass_click(app: &SolveApp, view: &mut egui::Response) {
    if !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Primitive { .. } | Kind::Hole { .. } | Kind::Extrude { thin: false, .. })) {
        return;
    }
    let Some(id) = view.ctx.drag_stopped_id() else { return };
    let ours = HANDLES.iter().any(|(key, _)| arrow_id(key) == id) || hole::sides_id() == id;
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

/// Whether the handle `id` is being pulled, which Esc then takes back: only once it moves, as a
/// press alone is a click, and picks what is under it.
fn pulling(ctx: &egui::Context, d: &mut Dialog, id: Id) -> bool {
    let moved = ctx.data(|m| m.get_temp::<bool>(id.with("stem moved"))).unwrap_or(false);
    let pulls = moved && !d.drag_undo.rests() && crate::motion::primary_dragging(ctx, id);
    if pulls {
        d.drag_undo.pulls();
    }
    pulls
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
    let scale = super::arrow_scale(&ctx);
    let before = ctx.data(|m| m.get_temp::<Pulled>(pulled_id())).filter(|p| p.opened == d.opened);
    let mut pulled = before.map(|p| Pulled { held: false, ..p });
    // Where the value box of the size pulled last hangs: the arrow's tail and tip.
    let mut hangs = None;
    let stands = stands(app, &ctx, proj, d, &sizes);
    for (size, stand) in sizes.iter().zip(stands) {
        let drawn = stand.and_then(|stand| pull(app, ui, painter, proj, d, size, stand, first_inks(), grid_ctx));
        if let Some(line) = drawn {
            covered.push(super::arrow_grab(line.0, line.1, scale));
        }
        let id = arrow_id(size.key);
        if pulling(&ctx, d, id) {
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
    let place = BoxPlace { handles: Some(super::arrow_grab(tail, tip, scale)), handle_obstacles: &obstacles, ..super::box_place(app, proj) };
    let rect = super::keep_in_view(super::past_arrow(tail, tip, super::box_size(ui, area, label, None), scale), place.view);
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
    size.wall.at(mm.unwrap_or(0.0))
}

/// Where each arrow stands; `None` for a field that holds a formula, or an arrow that points at
/// the viewer. An arrow whose tip would lie on another, or on the placement marker, starts
/// further out on its own line until it is free. The one being pulled keeps its place, and the
/// others make room for it.
fn stands(app: &SolveApp, ctx: &egui::Context, proj: &Proj, d: &Dialog, sizes: &[Size]) -> Vec<Option<Stand>> {
    let half_height = app.cam.half_height();
    let held = |size: &Size| crate::motion::primary_dragging(ctx, arrow_id(size.key));
    // As near as a press on one arrow's tip and one on another's stem come.
    let scale = super::arrow_scale(ctx);
    let apart = (super::ARROW_TIP * 0.5 + super::ARROW_STEM_REACH) * scale;
    let mut taken: Vec<(Pos2, Pos2)> = Vec::new();
    let mut order: Vec<(usize, &Size)> = sizes.iter().enumerate().collect();
    order.sort_by_key(|(_, size)| !held(size));
    let mut found: Vec<(usize, Stand)> = Vec::new();
    for (i, size) in order {
        let Some(l) = size.mm.filter(|_| size.plain) else { continue };
        let at = wall(size, Some(l));
        let Some(tail) = proj.to_screen(at) else { continue };
        let line = |clear: f32| {
            let tip = proj.to_screen(at + size.wall.dir * super::px_length(proj, half_height, super::ARROW_SHORTEST * scale + clear))?;
            Some((super::arrow_start(tail, tip, clear), tip))
        };
        if line(0.0).is_none_or(|(_, tip)| (tip - tail).length() < SHORTEST) && !held(size) {
            continue;
        }
        // On a small shape the wall is at the placement marker: the arrow starts past it.
        let first = if crate::place_gizmo::drawn_at(tail) { crate::place_gizmo::arrow_clearance(app, d) } else { 0.0 };
        let free = |(from, tip): (Pos2, Pos2)| {
            !crate::place_gizmo::drawn_at(tip)
                && taken.iter().all(|(a, b)| super::to_segment(tip, *a, *b) > apart && super::to_segment(*b, from, tip) > apart)
        };
        let kept = arrow_id(size.key).with("clear");
        let clear = if held(size) {
            ctx.data(|m| m.get_temp::<f32>(kept)).unwrap_or(first)
        } else {
            (0..PLACES).map(|k| first + STEP_OUT * scale * f32::from(k)).find(|clear| line(*clear).is_some_and(free)).unwrap_or(first)
        };
        ctx.data_mut(|m| m.insert_temp(kept, clear));
        taken.extend(line(clear));
        found.push((i, Stand { wall: tail, clear, runs: false }));
    }
    (0..sizes.len()).map(|i| found.iter().find(|(k, _)| *k == i).map(|(_, stand)| *stand)).collect()
}

/// An arrow's colours at rest and while hovered or pulled, as every tool's main arrow has them.
pub(super) fn first_inks() -> [egui::Color32; 2] {
    let t = Tokens::get();
    [t.manipulator, t.accent]
}

/// One size's arrow: its drag writes the field. Where it starts and its tip on the screen.
#[allow(clippy::too_many_arguments)]
fn pull(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    size: &Size,
    stand: Stand,
    ink: [egui::Color32; 2],
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Option<(Pos2, Pos2)> {
    let l = size.mm?;
    let id = arrow_id(size.key);
    let half_height = app.cam.half_height();
    let rests = d.drag_undo.rests();
    let text = if size.key == "profile_offset" {
        let Kind::Extrude { profile_offset, .. } = &mut d.kind else { return None };
        profile_offset
    } else {
        text_mut(d, size.key)?
    };
    let before = text.clone();
    let line = ArrowLine {
        base: size.wall.base,
        bs: stand.wall,
        n: size.wall.dir,
        l,
        signed: false,
        clear_px: stand.clear,
        keep_clear: false,
        look: ArrowLook::Plain,
        max: None,
        head_on_value: false,
        give_way: None,
        base_dot: false,
        rests,
        wall: Some(Wall { share: size.wall.share, range: size.range, runs: stand.runs, handle: handle_name(size.key) }),
    };
    let decimals = app.preferences.length_decimals;
    let (tip, ..) = super::drag_arrow_to(&app.session.doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, text, ink)?;
    if stand.runs {
        return Some((stand.wall, tip));
    }
    // The wall as it is now: a pull may just have moved it. Before that it can stand further out than
    // the field says, by a hole's print allowance.
    let now =
        if *text == before { size.mm } else { crate::length_input::eval(&app.session.doc, text, solidcraft_engine::doc::expr::Kind::Length).ok() };
    Some((super::arrow_start(proj.to_screen(wall(size, now))?, tip, stand.clear), tip))
}
