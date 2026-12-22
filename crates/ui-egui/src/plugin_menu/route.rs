//! A route picked with the mouse in a plugin dialog: a `vertex` field with more than one item,
//! which keeps its points in order (`SelInput::ordered_points`). Besides the model's own points,
//! a route takes points in free space along X, Y or Z from the last one, and a point already in
//! it can be dragged somewhere else. Nothing here runs the plugin: the dialog's Preview follows
//! the field, as for any other change of it.

use super::next_point_of;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelInput;
use crate::viewport::{Hit, Proj};
use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

/// How near the pointer a point of the route is taken (screen points), as a drawn 3D point is.
const POINT_REACH: f32 = 8.0;

/// A point of a route being dragged: its place in the field, and the route when it was taken.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drag {
    index: usize,
    start: Vec<Sel>,
}

/// The field a route is being picked into, if the open picker is on one.
fn input_of(picker: &Dialog) -> Option<&SelInput> {
    matches!(picker.kind, Kind::PluginPick { .. }).then(|| picker.active_input()).flatten().filter(|input| input.ordered_points)
}

fn place(sel: &Sel) -> Option<Vec3> {
    if let Sel::Vertex { point, .. } = sel { Some(*point) } else { None }
}

/// The route's point under the pointer, the nearest one and the last of several in one place.
fn point_under(input: &SelInput, proj: &Proj, pos: Pos2) -> Option<usize> {
    let near = |(i, sel): (usize, &Sel)| {
        let gap = proj.to_screen(place(sel)?)?.distance(pos);
        (gap <= POINT_REACH).then_some((i, gap))
    };
    input.items.iter().enumerate().rev().filter_map(near).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// `along` in whole steps of the grid, or `None` when that is no distance at all.
pub(super) fn whole_steps(along: f64, step: f64) -> Option<f64> {
    let steps = (along / step).round();
    (steps.is_finite() && steps != 0.0).then_some(steps * step)
}

/// The point under the pointer on the X, Y or Z line through one of `anchors`, a whole number of
/// grid steps from it: of the lines in reach, the one nearest the pointer.
fn axis_point(app: &SolveApp, proj: &Proj, pos: Pos2, anchors: &[Vec3]) -> Option<Vec3> {
    let step = solidcraft_engine::view::grid_step(proj.cam.half_height()).0;
    let on_axis = |anchor: &Vec3| {
        let (at, _) = crate::sketch3d::axis_point(app, proj, pos, *anchor)?;
        let gap = proj.to_screen(at)?.distance(pos);
        let along = at - *anchor;
        let length = along.len();
        Some((gap, *anchor + along * (whole_steps(length, step)? / length)))
    };
    anchors.iter().filter_map(on_axis).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, at)| at)
}

fn free_point(point: Vec3) -> (Hit, Sel) {
    (Hit::Vertex { body: String::new(), point }, Sel::Vertex { body: String::new(), point })
}

/// What the pointer is on for a route where the model has no point under it: a point the route
/// already has (picked again it closes a loop, with Ctrl it is taken out), else the point on the
/// X, Y or Z line through the route's last point.
pub(crate) fn candidate(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<(Hit, Sel)> {
    let input = input_of(app.dialog.as_ref()?)?;
    if let Some(sel) = point_under(input, proj, pos).and_then(|i| input.items.get(i)) {
        let Sel::Vertex { body, point } = sel else { return None };
        return Some((Hit::Vertex { body: body.clone(), point: *point }, sel.clone()));
    }
    let last = place(input.items.last()?)?;
    axis_point(app, proj, pos, &[last]).map(free_point)
}

/// Whether a point of a route is being dragged.
pub(crate) fn dragging(app: &SolveApp) -> bool {
    app.plugin_menu.route_drag.is_some()
}

/// A drag that starts at `press` on a point of the route takes hold of that point.
pub(crate) fn drag_start(app: &mut SolveApp, proj: &Proj, press: Pos2) {
    if app.applying.is_some() {
        return;
    }
    let held =
        app.dialog.as_ref().and_then(input_of).and_then(|input| Some(Drag { index: point_under(input, proj, press)?, start: input.items.clone() }));
    app.plugin_menu.route_drag = held;
}

/// The route `start` with its point `index` moved to `to`. Its legs keep their directions: each
/// next free point goes with the part of the move that is square to the leg before it, until
/// nothing is left of the move or a point is on the model, which stays. So a corner pulled up
/// lifts the whole run between two risers.
pub(super) fn moved(start: &[Sel], index: usize, to: &Sel) -> Vec<Sel> {
    let mut route = start.to_vec();
    let (Some(from), Some(target)) = (start.get(index).and_then(place), place(to)) else { return route };
    let by = target - from;
    // A loop's first and last items are one point: the walk below goes round through it.
    let closed = start.len() > 3 && start.first() == start.last();
    let count = if closed { start.len() - 1 } else { start.len() };
    let index = index % count;
    // The move the free point `b` takes from the move `by` of the point `a` before it.
    let follows = |a: usize, b: usize, by: Vec3| {
        let (p, q) = (place(start.get(a)?)?, place(start.get(b)?)?);
        let free = matches!(start.get(b), Some(Sel::Vertex { body, .. }) if body.is_empty());
        let leg = q - p;
        let square = by - leg * (leg.dot(by) / leg.dot(leg));
        // Not a number for two points in one place: no direction to keep.
        (free && square.len() > 1e-9).then_some(square)
    };
    let next = |i: usize| if i + 1 < count { Some(i + 1) } else { closed.then_some(0) };
    let previous = |i: usize| if i > 0 { Some(i - 1) } else { closed.then_some(count - 1) };
    let mut gone = vec![false; count];
    gone[index] = true;
    for step in [&next as &dyn Fn(usize) -> Option<usize>, &previous] {
        let (mut at, mut by) = (index, by);
        while let Some((i, move_by)) = step(at).filter(|&i| !gone[i]).and_then(|i| Some((i, follows(at, i, by)?))) {
            if let Some(Sel::Vertex { point, .. }) = route.get_mut(i) {
                *point = *point + move_by;
            }
            gone[i] = true;
            (at, by) = (i, move_by);
        }
    }
    route[index] = to.clone();
    if closed {
        route[count] = route[0].clone();
    }
    route
}

/// The dragged point goes to the model's point under the pointer, else along X, Y or Z from
/// where it was or from the points next to it in the route; with neither in reach it stays.
pub(crate) fn drag_to(app: &mut SolveApp, proj: &Proj, pos: Pos2) {
    let Some(drag) = app.plugin_menu.route_drag.clone() else { return };
    // The dialog's Undo keeps the route from before the press, as for a canvas handle.
    crate::tool_modifiers::set_manipulator_dragging(true);
    let Some(input) = app.dialog.as_ref().and_then(input_of) else { return };
    let on_model = crate::viewport::pick(app, proj, pos)
        .iter()
        .find_map(|hit| input.accepts(hit, None, |_, _| false))
        .filter(|sel| matches!(sel, Sel::Vertex { .. }));
    let to = on_model.or_else(|| {
        let neighbours = [drag.index.checked_sub(1), Some(drag.index + 1)];
        let mut anchors = vec![place(drag.start.get(drag.index)?)?];
        anchors.extend(neighbours.into_iter().flatten().filter_map(|i| place(drag.start.get(i)?)));
        axis_point(app, proj, pos, &anchors).map(|at| free_point(at).1)
    });
    if let Some(to) = to
        && let Some(picker) = app.dialog.as_mut()
        && let Some(input) = picker.inputs.get_mut(picker.active)
    {
        input.items = moved(&drag.start, drag.index, &to);
    }
}

pub(crate) fn drag_end(app: &mut SolveApp) {
    app.plugin_menu.route_drag = None;
}

/// A route being picked drawn at once in the viewport: a line through its points, and a fainter
/// one on to the point under the pointer that a click would add. The plugin's preview, which may
/// place real parts and take a while, then follows.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj, picker: &Dialog) {
    let Kind::PluginPick { dialog: id } = picker.kind else { return };
    let Some(input) = input_of(picker) else { return };
    let points: Vec<Vec3> = input.items.iter().filter_map(place).collect();
    let Some(&last) = points.last() else { return };
    let tk = solidcraft_theme::Tokens::get();
    crate::tools::paint_sketch_path(&points, 0, 0.0, painter, proj, egui::Stroke::new(2.0, tk.preview_new));
    let next = app.plugin_menu.dialogs.iter().find(|dialog| dialog.id == id).and_then(|dialog| next_point_of(app, picker, dialog));
    if let Some((_, Sel::Vertex { point, .. })) = next {
        crate::tools::paint_sketch_path(&[last, point], 0, 0.0, painter, proj, egui::Stroke::new(1.5, tk.preview_new.gamma_multiply(0.6)));
    }
}
