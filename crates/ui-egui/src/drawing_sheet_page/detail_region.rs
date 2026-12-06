//! A selected detail view's region reshaped on its parent (#25423): a circle has one handle on its
//! edge for the radius, a rectangle its corners and edge middles, and a drag inside the outline
//! moves the region. Only the outline previews while dragging; letting go runs one
//! `drawing.view.edit` with the new region on the sheet, so a drag is one undo step and nothing is
//! measured per frame. The outline on paper is the engine's: the detail's callout object
//! ([`ObjectKind::ViewLabel`] with a boundary) on its parent.
use egui::{CursorIcon, PointerButton, Pos2, Rect, Stroke, StrokeKind, vec2};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{
    doc::{
        drawing::{
            Drawing,
            view::{DetailBoundary, ViewKind},
        },
        ids::encode,
    },
    drawing_scene::SheetObject,
    geom::{Aabb2, paper::ObjectKind},
};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::OnScreen;
use crate::SolveApp;
use crate::plane_resize::{HANDLES, Side, follow, handle_at};

/// How near the pointer must be to a handle to take it (screen points).
const GRAB_PX: f32 = 8.0;
/// The least radius a circle is dragged to, paper millimetres (the detail tool's least size).
const MIN_RADIUS: f64 = 0.5;

/// A region's outline on paper.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Circle { centre: Vec2, radius: f64 },
    Rectangle(Aabb2),
}

/// What a drag took.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Move,
    Radius,
    Side(Side),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    view: u64,
    grip: Grip,
    from: Shape,
    pointer: Vec2,
    live: Shape,
    revision: u64,
}

/// The selected detail view (the only object selected) and its outline on paper.
fn target(app: &SolveApp, drawing: &Drawing, objects: &[SheetObject]) -> Option<(u64, Shape)> {
    let [solidcraft_engine::Sel::Drawing { drawing: of, object }] = app.session.selection.as_slice() else { return None };
    let ViewKind::Detail { boundary, .. } = drawing.view(*object).filter(|_| *of == drawing.id)?.kind else { return None };
    // The detail's own label is a ViewLabel object too, with no boundary, and the sheet lists it first.
    let outline = objects.iter().filter(|o| o.object == *object && o.kind == ObjectKind::ViewLabel).find_map(|o| o.boundary_mm)?;
    let shape = match boundary {
        DetailBoundary::Circle { .. } => Shape::Circle { centre: outline.center(), radius: outline.size().x * 0.5 },
        DetailBoundary::Rectangle { .. } => Shape::Rectangle(outline),
    };
    Some((*object, shape))
}

fn corners(b: Aabb2) -> [f64; 4] {
    [b.min.x, b.min.y, b.max.x, b.max.y]
}

/// A shape's handles on paper.
fn handles(shape: Shape) -> Vec<(Grip, Vec2)> {
    match shape {
        Shape::Circle { centre, radius } => vec![(Grip::Radius, centre + Vec2::new(radius, 0.0))],
        Shape::Rectangle(b) => HANDLES.iter().map(|side| (Grip::Side(*side), handle_at(corners(b), *side))).collect(),
    }
}

fn inside(shape: Shape, p: Vec2) -> bool {
    match shape {
        Shape::Circle { centre, radius } => (p - centre).len() <= radius,
        Shape::Rectangle(b) => b.contains(p),
    }
}

/// What a press at `screen` takes on `shape`: a handle first, else the inside.
fn grip_at(shape: Shape, at: OnScreen, screen: Pos2) -> Option<Grip> {
    let on_screen = handles(shape).into_iter().map(|(grip, p)| (grip, at.screen(p)));
    crate::selection::nearest_glyph(on_screen, screen, GRAB_PX)
        .map(|(grip, _)| grip)
        .or_else(|| inside(shape, at.paper(screen)).then_some(Grip::Move))
}

/// A drag starting on the selected detail's region: its view, what it took and the outline.
fn press(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, objects: &[SheetObject]) -> Option<(u64, Grip, Shape, Vec2)> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let (view, shape) = target(app, drawing, objects)?;
    Some((view, grip_at(shape, at, screen)?, shape, at.paper(screen)))
}

/// Whether a primary drag now is, or starts as, the region's.
pub(super) fn owns(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, objects: &[SheetObject]) -> bool {
    response.dragged_by(PointerButton::Primary) && press(app, response, at, drawing, objects).is_some()
}

/// A drag that starts on the selected detail's region (`None`: it isn't the region's).
pub(super) fn start(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, objects: &[SheetObject]) -> Option<Drag> {
    let (view, grip, from, pointer) = press(app, response, at, drawing, objects)?;
    Some(Drag { view, grip, from, pointer, live: from, revision: app.session.revision })
}

/// `from` as the pointer's way `by` reshapes it; `symmetric` keeps a rectangle's middle.
fn reshape(from: Shape, grip: Grip, press: Vec2, by: Vec2, symmetric: bool) -> Shape {
    match (from, grip) {
        (Shape::Circle { centre, radius }, Grip::Move) => Shape::Circle { centre: centre + by, radius },
        (Shape::Rectangle(b), Grip::Move) => Shape::Rectangle(Aabb2 { min: b.min + by, max: b.max + by }),
        // The edge follows the pointer from where it was taken, not from the handle's centre.
        (Shape::Circle { centre, radius }, Grip::Radius) => {
            let taken = (press - centre).len() - radius;
            Shape::Circle { centre, radius: ((press + by - centre).len() - taken).max(MIN_RADIUS) }
        }
        (Shape::Rectangle(b), Grip::Side(side)) => {
            let e = follow(corners(b), side, handle_at(corners(b), side) + by, symmetric);
            Shape::Rectangle(Aabb2 { min: Vec2::new(e[0], e[1]), max: Vec2::new(e[2], e[3]) })
        }
        (shape, _) => shape,
    }
}

/// The region on the sheet, as `drawing.view.edit`'s `boundary_mm` takes it.
fn boundary_mm(shape: Shape) -> Value {
    match shape {
        Shape::Circle { centre, radius } => json!({"circle": {"centre": [centre.x, centre.y], "radius": radius}}),
        Shape::Rectangle(b) => json!({"rectangle": {"min": [b.min.x, b.min.y], "max": [b.max.x, b.max.y]}}),
    }
}

/// Follow the pointer; on release the region is kept, as one undo step. `None`: the drag is over.
pub(super) fn drag(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, mut drag: Drag) -> Option<Drag> {
    let still_selected = matches!(app.session.selection.as_slice(), [solidcraft_engine::Sel::Drawing { object, .. }] if *object == drag.view);
    if drag.revision != app.session.revision || !still_selected {
        return None;
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return ui.input(|input| input.pointer.primary_down()).then_some(drag);
    };
    let symmetric = ui.input(|input| input.modifiers.shift);
    drag.live = reshape(drag.from, drag.grip, drag.pointer, at.paper(pointer) - drag.pointer, symmetric);
    if !response.drag_stopped_by(PointerButton::Primary) {
        return Some(drag);
    }
    if drag.live != drag.from
        && let Err(error) = app.run("drawing.view.edit", json!({"view": encode(drag.view), "set": {"boundary_mm": boundary_mm(drag.live)}}))
    {
        app.set_status(error, true);
    }
    None
}

/// The selected detail's outline while it is dragged, and its handles.
pub(super) fn paint(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    at: OnScreen,
    drawing: &Drawing,
    objects: &[SheetObject],
    drag: Option<Drag>,
    hover: Option<Pos2>,
) {
    let Some((view, shown)) = target(app, drawing, objects) else { return };
    let drag = drag.filter(|drag| drag.view == view);
    let shape = drag.map_or(shown, |drag| drag.live);
    let tk = Tokens::get();
    if drag.is_some() {
        let line = Stroke::new(1.5, tk.accent);
        match shape {
            Shape::Circle { centre, radius } => painter.circle_stroke(at.screen(centre), (radius * at.scale) as f32, line),
            Shape::Rectangle(b) => painter.rect_stroke(at.rect(&b), 0.0, line, StrokeKind::Middle),
        };
    }
    let under = drag.map(|drag| drag.grip).or_else(|| hover.and_then(|p| grip_at(shape, at, p)));
    for (grip, p) in handles(shape) {
        let p = at.screen(p);
        let r = Rect::from_center_size(p, vec2(8.0, 8.0));
        painter.rect_filled(r, 1.0, if under == Some(grip) { tk.accent } else { tk.panel });
        painter.rect_stroke(r, 1.0, Stroke::new(1.5, tk.accent), StrokeKind::Middle);
        let name = match grip {
            Grip::Side((x, y)) => format!("detail_region_{x}_{y}"),
            _ => "detail_region_radius".to_owned(),
        };
        crate::scenario::publish_handle(&name, p);
    }
    if let Some(grip) = under {
        ui.ctx().set_cursor_icon(match grip {
            Grip::Move => CursorIcon::Move,
            Grip::Radius | Grip::Side((_, 0)) => CursorIcon::ResizeHorizontal,
            Grip::Side((0, _)) => CursorIcon::ResizeVertical,
            Grip::Side(_) => CursorIcon::ResizeNwSe,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radius_handle_keeps_where_it_was_taken_and_a_least_radius() {
        let circle = Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: 5.0 };
        // Taken a millimetre inside the edge: the edge stays a millimetre beyond the pointer.
        let grown = reshape(circle, Grip::Radius, Vec2::new(14.0, 10.0), Vec2::new(4.0, 0.0), false);
        assert_eq!(grown, Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: 9.0 });
        let tiny = reshape(circle, Grip::Radius, Vec2::new(15.0, 10.0), Vec2::new(-5.0, 0.0), false);
        assert_eq!(tiny, Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: MIN_RADIUS });
    }
}
