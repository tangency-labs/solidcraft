//! The open Hole window's sizes as handles in the model (#41261), beside its Depth arrow: the wall
//! of the bore, and in a second colour the edge and the floor of a counterbore, or the edge of a
//! countersink and the angle between its sides. A wall follows the pointer, so a pull of 1 mm is
//! 2 mm of a diameter. They are the base shapes' size arrows (the parent module); which wall
//! moves, and how far it may go, is `place_gizmo::hole::sizes`' to say.
//!
//! The bore and the edge of its recess are pulled a quarter turn apart, and the floor of a
//! counterbore beside the Depth arrow. Seen from so far that two grips would still lie on each
//! other, only the value that has the keyboard keeps its grip, or else Diameter and Depth: the
//! others are typed, or come back with the zoom.

use cad_geom::size_walls::Cone;
use cad_values::{Plane, Vec3};
use egui::{Id, Pos2, Stroke};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::PlaneGeom as _;

use super::{SHORTEST, Stand, arrow_id, first_inks, pull, pulling, side, wall};
use crate::SolveApp;
use crate::canvas::{ARROW_STUB, ARROW_TIP, BoxPlace, arrow_ends, arrow_grab, field_takes_keyboard, px_length, second_inks};
use crate::dialogs::{Dialog, Kind};
use crate::hole_params::{label, text, text_mut};
use crate::place_gizmo::hole::sizes::{CB_DEPTH, CB_DIAMETER, CS_ANGLE, CS_DIAMETER, DIAMETER, Seen, Sides, sizes};
use crate::place_gizmo::primitive::sizes::Size;
use crate::viewport::Proj;

/// The recess's sizes: each has its own value box, once it is pulled. The hole's Diameter box is
/// the window's main one.
const RECESS: [&str; 4] = [CB_DIAMETER, CB_DEPTH, CS_DIAMETER, CS_ANGLE];

/// Grips nearer to each other than this (logical points) cannot be told apart.
pub(super) const APART: f32 = 24.0;

/// How far past the upper edge of a countersink the grip of its angle is (logical points): a step
/// of 5° then moves it by four of them.
const SIDES_OUT: f32 = 90.0;

/// The name the grip of the angle is published under, as [`super::HANDLES`]' arrows are theirs.
const SIDES: &str = "size:cs_angle";

/// The grip of the angle between a countersink's sides.
pub(super) fn sides_id() -> Id {
    Id::unique(("sc_rotator", SIDES))
}

/// What [`show`] drew.
#[derive(Default)]
pub(in crate::canvas) struct Drawn {
    /// What the handles and the recess's value box cover on the screen, for the other boxes to
    /// keep clear of.
    pub covered: Vec<egui::Rect>,
    /// The tip of the Diameter arrow, where its value box hangs.
    pub bore_tip: Option<Pos2>,
    /// The Depth arrow gives way to the handle of the value that has the keyboard.
    pub no_depth: bool,
    /// The diameter is being pulled: its value box keeps the keyboard.
    pub held: bool,
    /// That pull has just ended.
    pub released: bool,
}

/// The size pulled last in the window opened as `opened`; `held` while that pull lasts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pulled {
    opened: u64,
    pub key: &'static str,
    pub held: bool,
}

/// The size pulled last, kept from one frame to the next, while a frame's handles are drawn.
pub(super) struct Pulls {
    before: Option<Pulled>,
    now: Option<Pulled>,
    /// Where its value box hangs: its handle's tail and tip; and whether its field is a plain value.
    hangs: Option<(bool, (Pos2, Pos2))>,
}

impl Pulls {
    fn id() -> Id {
        Id::unique("sc_hole_size_pulled")
    }

    pub(super) fn new(ctx: &egui::Context, d: &Dialog) -> Pulls {
        let before = ctx.data(|m| m.get_temp::<Pulled>(Pulls::id())).filter(|p| p.opened == d.opened);
        Pulls { before, now: before.map(|p| Pulled { held: false, ..p }), hangs: None }
    }

    /// Notes the size `key` once its handle `id` is drawn; `hangs` as in [`Pulls::hangs`].
    pub(super) fn drew(
        &mut self,
        ctx: &egui::Context,
        d: &mut Dialog,
        key: &'static str,
        id: Id,
        hangs: impl FnOnce() -> Option<(bool, (Pos2, Pos2))>,
    ) {
        if pulling(ctx, d, id) {
            self.now = Some(Pulled { opened: d.opened, key, held: true });
        }
        if self.now.is_some_and(|p| p.key == key) {
            self.hangs = hangs();
        }
    }

    /// Keeps the size pulled last for the next frame. That size and whether its pull has just ended.
    /// A formula typed in its box stays there to be finished; one the field gets elsewhere, whose
    /// handle is gone, takes the box with it.
    pub(super) fn keep(&self, ctx: &egui::Context) -> Option<(Pulled, bool)> {
        let released = self.before.is_some_and(|p| p.held) && !self.now.is_some_and(|p| p.held);
        let typing = |key: &str| ctx.memory(|m| m.has_focus(box_ids(key).1) || m.had_focus_last_frame(box_ids(key).1));
        let now = self.now.filter(|p| typing(p.key) || self.hangs.is_some_and(|(plain, _)| plain));
        ctx.data_mut(|m| match now {
            Some(p) => {
                m.insert_temp(Pulls::id(), p);
            }
            None => m.remove::<Pulled>(Pulls::id()),
        });
        now.map(|p| (p, released))
    }

    /// Shows the value of `pulled` beside its handle, or at `at` in the model while that is not
    /// drawn. What it covers is added to `covered`.
    pub(super) fn show_value(
        &self,
        app: &SolveApp,
        ui: &mut egui::Ui,
        proj: &Proj,
        d: &mut Dialog,
        (pulled, released): (Pulled, bool),
        at: Vec3,
        covered: &mut Vec<egui::Rect>,
    ) {
        let line = self.hangs.map(|(_, line)| line).or_else(|| proj.to_screen(at).map(|at| (at, at)));
        if let Some(line) = line {
            field_takes_keyboard(ui.ctx(), d, box_ids(pulled.key).1, pulled.held, released);
            let rect = value_box(app, ui, proj, d, pulled, line, covered);
            covered.extend(rect);
        }
    }
}

/// Draw the handles of a hole at `centre` on a face that `out` (unit) points out of, take their
/// drags, and show the value of the recess's size pulled last.
pub(in crate::canvas) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    (centre, out): (Vec3, Vec3),
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Drawn {
    let mut drawn = Drawn::default();
    let Some(way) = side(app, proj, centre, Some(out)) else { return drawn };
    let (_, up, back) = app.cam.basis();
    let sight = proj.to_screen(centre).map_or(-back, |p| proj.ray(p).1);
    let sizes = sizes(app, d, centre, out, Seen { side: way, sight, up });
    let ctx = ui.ctx().clone();
    let stands: Vec<_> = sizes.walls.iter().map(|size| stand(app, &ctx, proj, d, size, size.key == CB_DEPTH)).collect();
    let grip = sizes.sides.and_then(|sides| Grip::new(app, proj, sides));
    let depth = depth_line(app, proj, d, centre, out);
    // The handles that would be drawn, by their tips.
    let mut tips: Vec<(&str, Pos2)> = sizes.walls.iter().zip(&stands).filter_map(|(size, s)| Some((size.key, s.as_ref()?.1))).collect();
    tips.extend(grip.as_ref().map(|grip| (CS_ANGLE, grip.tip)));
    let only = alone(&tips, depth.map(|(_, tip)| tip), || held(&ctx).or_else(|| focused(&ctx)));
    let shown = |key: &str| match only {
        Alone::No => true,
        Alone::Hole => key == DIAMETER,
        Alone::Size(size) => key == size,
    };
    drawn.no_depth = matches!(only, Alone::Size(_));
    if !drawn.no_depth {
        drawn.covered.extend(depth.map(|(tail, tip)| arrow_grab(tail, tip)));
    }
    let mut pulls = Pulls::new(&ctx, d);
    for (size, stand) in sizes.walls.iter().zip(stands) {
        let line = stand.filter(|_| shown(size.key)).and_then(|(stand, _)| {
            let ink = if size.key == DIAMETER { first_inks() } else { second_inks() };
            keep_parameter(app, d, size.key, ValueKind::Length, |d| pull(app, ui, painter, proj, d, size, stand, ink, grid_ctx))
        });
        drawn.covered.extend(line.map(|(tail, tip)| arrow_grab(tail, tip)));
        if size.key == DIAMETER {
            drawn.bore_tip = line.map(|(_, tip)| tip);
        }
        pulls.drew(&ctx, d, size.key, arrow_id(size.key), || hangs(proj, size, line));
    }
    if let Some(mut grip) = grip {
        if shown(CS_ANGLE) {
            keep_parameter(app, d, CS_ANGLE, ValueKind::Angle, |d| grip.turn(ui, painter, proj, d));
            drawn.covered.push(egui::Rect::from_center_size(grip.tip, egui::Vec2::splat(ARROW_TIP)));
        }
        pulls.drew(&ctx, d, CS_ANGLE, sides_id(), || Some((true, (grip.edge, grip.tip))));
    }
    let Some((pulled, released)) = pulls.keep(&ctx) else { return drawn };
    if pulled.key == DIAMETER {
        (drawn.held, drawn.released) = (pulled.held, released);
        return drawn;
    }
    pulls.show_value(app, ui, proj, d, (pulled, released), centre, &mut drawn.covered);
    drawn
}

/// Where the value box of `size` hangs: at its arrow's `line`, or at its wall while that is not
/// drawn; and whether its field is a plain value.
pub(super) fn hangs(proj: &Proj, size: &Size, line: Option<(Pos2, Pos2)>) -> Option<(bool, (Pos2, Pos2))> {
    line.or_else(|| proj.to_screen(wall(size, size.mm)).map(|at| (at, at))).map(|line| (size.plain, line))
}

/// Draws the handle of the size `key` with `pull`, which may write a number to its field, of the
/// kind `kind`. Over the name of a parameter that is the parameter's new value (`hole_params`).
pub(super) fn keep_parameter<R>(app: &SolveApp, d: &mut Dialog, key: &str, kind: ValueKind, pull: impl FnOnce(&mut Dialog) -> R) -> R {
    let was = text(&d.kind, key).map(str::to_owned);
    let name = was.as_deref().and_then(|text| crate::hole_params::parameter(&app.session.doc, &d.kind, text, kind)).map(str::to_owned);
    let drawn = pull(d);
    if let Some(name) = name
        && text(&d.kind, key) != was.as_deref()
    {
        crate::hole_params::write(&mut d.kind, key, &name);
    }
    drawn
}

/// Where the arrow of `size` stands, and its tip: at its wall, past the marker that moves the hole
/// where that is drawn over it, or, when it `runs`, from the face down to the floor it moves. `None` for a field
/// that holds a formula, or an arrow that points at the viewer. While it is pulled it keeps the gap
/// to its wall it had.
pub(super) fn stand(app: &SolveApp, ctx: &egui::Context, proj: &Proj, d: &Dialog, size: &Size, runs: bool) -> Option<(Stand, Pos2)> {
    let l = size.mm.filter(|_| size.plain)?;
    let min = |clear: f32| px_length(proj, app.cam.half_height(), ARROW_STUB + clear);
    let held = crate::motion::primary_dragging(ctx, arrow_id(size.key));
    if runs {
        let (tail, tip) = arrow_ends(size.wall.base, size.wall.dir, l, min(0.0), false);
        let (tail, tip) = (proj.to_screen(tail)?, proj.to_screen(tip)?);
        return (held || (tip - tail).length() >= SHORTEST).then_some((Stand { wall: tail, clear: 0.0, runs: true }, tip));
    }
    let at = wall(size, Some(l));
    let tail = proj.to_screen(at)?;
    let kept = arrow_id(size.key).with("clear");
    let clear = match ctx.data(|m| m.get_temp::<f32>(kept)).filter(|_| held) {
        Some(clear) => clear,
        None if crate::place_gizmo::drawn_at(tail) => crate::place_gizmo::arrow_clearance(app, d),
        None => 0.0,
    };
    ctx.data_mut(|m| m.insert_temp(kept, clear));
    let short = proj.to_screen(at + size.wall.dir * min(0.0))?;
    let tip = proj.to_screen(at + size.wall.dir * min(clear))?;
    (held || (short - tail).length() >= SHORTEST).then_some((Stand { wall: tail, clear, runs: false }, tip))
}

/// The Depth arrow the window has beside these (`canvas::draw`): its tail and its tip, unless it
/// points at the viewer.
fn depth_line(app: &SolveApp, proj: &Proj, d: &Dialog, centre: Vec3, out: Vec3) -> Option<(Pos2, Pos2)> {
    let l = crate::hole_params::depth(&app.session.doc, &d.kind)?;
    let (tail, tip) = arrow_ends(centre, -out, l, px_length(proj, app.cam.half_height(), ARROW_STUB), false);
    let (tail, tip) = (proj.to_screen(tail)?, proj.to_screen(tip)?);
    ((tip - tail).length() >= SHORTEST).then_some((tail, tip))
}

/// Which handles stand where two grips would lie on each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alone {
    /// All of them: no two are that near.
    No,
    /// Diameter and Depth.
    Hole,
    /// The one of the recess's size that has the keyboard.
    Size(&'static str),
}

/// Whether two of the grips at `tips`, and Depth's at `depth`, are nearer than [`APART`], and which
/// then stay: that of the size `wanted` names, if it is a recess's that has one.
fn alone(tips: &[(&str, Pos2)], depth: Option<Pos2>, wanted: impl FnOnce() -> Option<&'static str>) -> Alone {
    let mut all: Vec<Pos2> = tips.iter().map(|(_, tip)| *tip).collect();
    // A simple hole's two arrows, and the Depth arrow alone, are as they are.
    if !tips.iter().any(|(key, _)| *key != DIAMETER) {
        return Alone::No;
    }
    all.extend(depth);
    let near = all.iter().enumerate().any(|(i, a)| all.iter().skip(i + 1).any(|b| (*a - *b).length() < APART));
    if !near {
        return Alone::No;
    }
    wanted().filter(|key| *key != DIAMETER && tips.iter().any(|(k, _)| k == key)).map_or(Alone::Hole, Alone::Size)
}

/// The recess's size whose handle is pressed.
fn held(ctx: &egui::Context) -> Option<&'static str> {
    RECESS.into_iter().find(|key| crate::motion::primary_dragging(ctx, if *key == CS_ANGLE { sides_id() } else { arrow_id(key) }))
}

fn field_id() -> Id {
    Id::unique("sc_hole_size_field")
}

/// The recess's size whose value has the keyboard.
fn focused(ctx: &egui::Context) -> Option<&'static str> {
    focused_of(ctx, &RECESS)
}

/// The size of `keys` whose value has the keyboard: in its box here, or in its field in the window
/// ([`note_field`]).
pub(super) fn focused_of(ctx: &egui::Context, keys: &[&'static str]) -> Option<&'static str> {
    let id = ctx.memory(|m| m.focused())?;
    let field = || ctx.data(|m| m.get_temp::<(Id, &'static str)>(field_id())).filter(|(field, _)| *field == id).map(|(_, key)| key);
    keys.iter().copied().find(|key| box_ids(key).1 == id).or_else(field).filter(|key| keys.contains(key))
}

/// Notes which of the Hole's or a plastic feature's fields has the keyboard, once the window is drawn: the view
/// comes before it, so its handles ask in the next frame.
pub(crate) fn note_field(ctx: &egui::Context, d: &Dialog) {
    let ours: &[&'static str] = match &d.kind {
        Kind::Hole { kind: 1, .. } => &[CB_DIAMETER, CB_DEPTH],
        Kind::Hole { kind: 2, .. } => &[CS_DIAMETER, CS_ANGLE],
        Kind::Plastic(pl) => pl.sizes(),
        _ => return,
    };
    let Some((id, field)) = ctx.memory(|m| m.focused()).and_then(|id| Some((id, ctx.read_response(id)?.rect))) else { return };
    let at = |key: &&str| crate::scenario::rect_of(&format!("dialog:widget:{}", label(&d.kind, key))).is_some_and(|r| r.contains(field.center()));
    let noted = ours.iter().copied().find(at);
    let was = ctx.data_mut(|m| {
        let was = m.get_temp::<(Id, &'static str)>(field_id());
        match noted {
            Some(key) => {
                m.insert_temp(field_id(), (id, key));
            }
            None => m.remove::<(Id, &'static str)>(field_id()),
        }
        was
    });
    if was != noted.map(|key| (id, key)) {
        ctx.request_repaint();
    }
}

/// The value box of the recess's size `key`: its area and its field.
fn box_ids(key: &str) -> (Id, Id) {
    (Id::unique(("sc_hole_size_area", key)), Id::unique(("sc_hole_size", key)))
}

/// The value of the recess's size pulled last, past its handle's tip. Where it is.
fn value_box(
    app: &SolveApp,
    ui: &mut egui::Ui,
    proj: &Proj,
    d: &mut Dialog,
    pulled: Pulled,
    (tail, tip): (Pos2, Pos2),
    covered: &[egui::Rect],
) -> Option<egui::Rect> {
    use crate::canvas::{box_place, box_size, clear_of_dialog, keep_in_view, past_arrow, value_box_in};
    let ids = box_ids(pulled.key);
    let label = label(&d.kind, pulled.key);
    let mut obstacles = crate::place_gizmo::value_box_obstacles(app, d);
    obstacles.extend_from_slice(covered);
    let place = BoxPlace { handles: Some(arrow_grab(tail, tip)), handle_obstacles: &obstacles, ..box_place(app, proj) };
    let rect = keep_in_view(past_arrow(tail, tip, box_size(ui, ids.0, label, None)), place.view);
    let rect = crate::place_gizmo::yield_box_in(ui, ids.0, tip, clear_of_dialog(rect, place));
    let text = text_mut(&mut d.kind, pulled.key)?;
    let field = value_box_in(ui, ids, label, text, (rect.min, egui::Align2::LEFT_TOP), pulled.held, false, BoxPlace { dialog: None, ..place })?;
    crate::scenario::publish_handle(&format!("canvas:{label}"), field.center());
    ui.ctx().memory(|m| m.area_rect(ids.0))
}

/// The grip of a countersink's angle: on an arc between the cone's two sides, where the side
/// through the upper edge goes on past it. It turns that side about the edge, so the diameter
/// stays.
struct Grip {
    sides: Sides,
    /// The upper edge and the grip on the screen.
    edge: Pos2,
    tip: Pos2,
    /// From the edge to the grip, in the model.
    out: f64,
}

impl Grip {
    fn new(app: &SolveApp, proj: &Proj, sides: Sides) -> Option<Grip> {
        let out = px_length(proj, app.cam.half_height(), SIDES_OUT);
        // The arc starts on the side through the edge.
        let tip = *sides.cone.arc(out).first()?;
        Some(Grip { sides, edge: proj.to_screen(sides.cone.edge)?, tip: proj.to_screen(tip)?, out })
    }

    /// Draws the arc and the grip; its drag writes the angle.
    fn turn(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
        let ctx = ui.ctx().clone();
        let ink = second_inks();
        let Cone { edge, out: axis, away, half, .. } = self.sides.cone;
        let on_screen = |line: Vec<Vec3>| line.into_iter().filter_map(|p| proj.to_screen(p)).collect::<Vec<_>>();
        let (rims, arc) = (on_screen(self.sides.cone.arc(0.0)), on_screen(self.sides.cone.arc(self.out)));
        let thin = Stroke::new(1.2, ink[0]);
        for (rim, end) in [(rims.first(), arc.first()), (rims.last(), arc.last())] {
            if let (Some(rim), Some(end)) = (rim, end) {
                painter.line_segment([*rim, *end], thin);
            }
        }
        painter.add(egui::Shape::line(arc, thin));
        let id = sides_id();
        let rests = d.drag_undo.rests();
        let Some(text) = text_mut(&mut d.kind, CS_ANGLE) else { return };
        let mut turned = text.clone();
        let square = Plane { origin: edge, x: axis, y: away }.normal();
        let (low, high) = self.sides.range;
        let tip = crate::canvas::rotation_handle(
            ui,
            painter,
            proj,
            edge,
            axis,
            away,
            square,
            self.out,
            half,
            2.0,
            0.0,
            (low, high),
            SIDES,
            crate::dialogs_move::Increments::Automatic,
            &mut turned,
            ink,
        );
        // A press alone is a click, and Esc's pull rests: only a pull writes.
        let held = crate::motion::primary_dragging(&ctx, id);
        let decided = ctx.input(|i| i.pointer.is_decidedly_dragging());
        let moved = ctx.data_mut(|m| {
            let moved = m.get_temp_mut_or_default::<bool>(id.with("stem moved"));
            *moved = held && (*moved || decided);
            *moved
        });
        if held && (moved || rests) {
            crate::tool_modifiers::set_manipulator_dragging(true);
        }
        if moved && !rests {
            *text = turned;
        }
        if let Some(tip) = tip {
            self.tip = tip;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_grips_meet_only_the_value_with_the_keyboard_or_the_holes_own_stay() {
        let at = |x: f32, y: f32| Pos2::new(x, y);
        let depth = Some(at(0.0, 40.0));
        let far = [(DIAMETER, at(50.0, 0.0)), (CB_DIAMETER, at(0.0, -50.0)), (CB_DEPTH, at(-24.0, 40.0))];
        assert_eq!(alone(&far, depth, || Some(CB_DEPTH)), Alone::No, "24 apart is enough");
        let mut near = far;
        near[2].1.x = -23.0;
        assert_eq!(alone(&near, depth, || None), Alone::Hole);
        assert_eq!(alone(&near, depth, || Some(CB_DEPTH)), Alone::Size(CB_DEPTH));
        assert_eq!(alone(&near, depth, || Some(CS_ANGLE)), Alone::Hole, "a value without a handle here");
        // Without the Depth arrow (seen along the hole) nothing meets.
        assert_eq!(alone(&near, None, || None), Alone::No);
        // A simple hole keeps both of its arrows, however near they come.
        assert_eq!(alone(&[(DIAMETER, at(0.0, 30.0))], depth, || None), Alone::No);
    }
}
