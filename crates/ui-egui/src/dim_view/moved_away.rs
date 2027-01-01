//! Where a point went that a dimension's value moved out of the view (#44756). A point held on two
//! almost parallel lines runs far past what is drawn of them at a small change, which looks as if it
//! had been deleted. The lines are drawn on to it, and a label at the edge of the view says how far
//! past their ends it is. A click on the label shows the point, at the same zoom, and then leads
//! back. The label goes with the next change of the design, or on Esc.

use super::*;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::geom::Aabb2;
use solidcraft_engine::sketch::{Sketch, past_ends};

/// The points of a sketch before the value of one of its dimensions changes. The value keeps it
/// until its own outcome is in, so several can wait at once.
pub(super) struct Before {
    sketch: u64,
    /// The design solved with the value it had.
    world: Arc<ModelState>,
}

/// The points of a sketch around a dimension's new value.
pub(crate) struct MovedAway {
    before: Before,
    /// The design with the new value.
    doc: Arc<Document>,
    /// Once the view is compared.
    found: Option<Found>,
}

#[derive(Clone)]
struct Found {
    from: Vec2,
    to: Vec2,
    /// The line ends it is past, and by how much (mm).
    past: Vec<(Vec2, f64)>,
}

/// Where the points are before the value of a dimension of `sketch` changes.
pub(super) fn before(app: &SolveApp, sketch: u64) -> Before {
    Before { sketch, world: crate::open_meshing::session_world(&app.session) }
}

/// The value that was entered at `before` is in the design.
pub(super) fn applied(app: &mut SolveApp, before: Option<Before>) {
    app.viewport.moved_away = before.map(|before| MovedAway { before, doc: app.session.doc.clone(), found: None });
}

/// Of the points held past the end of a line, the one that went furthest out of the view.
fn find(before: &Sketch, after: &Sketch, in_view: impl Fn(Vec2) -> bool) -> Option<Found> {
    let mut found: Vec<(usize, Found)> = Vec::new();
    for past in past_ends(after) {
        if let Some((_, f)) = found.iter_mut().find(|(point, _)| *point == past.point) {
            f.past.push((past.end_at, past.by));
            continue;
        }
        let Some(to) = after.point(past.point).filter(|to| !in_view(*to)) else { continue };
        let from = after.points.get(past.point).and_then(|p| before.point(before.point_index(&p.id)?));
        if let Some(from) = from.filter(|from| in_view(*from)) {
            found.push((past.point, Found { from, to, past: vec![(past.end_at, past.by)] }));
        }
    }
    found.into_iter().map(|(_, f)| f).max_by(|a, b| a.from.dist(a.to).total_cmp(&b.from.dist(b.to)))
}

/// What of the sketch can be seen: the viewport less the panels and controls over it.
struct View {
    all: Rect,
    covers: Vec<Rect>,
    /// The largest part nothing covers.
    free: Rect,
}

impl View {
    fn of(app: &SolveApp, proj: &Proj) -> View {
        let mut covers = crate::shell::covered_rects(app);
        covers.extend(app.viewport.layout.iter().flat_map(|l| [l.navigation, l.axis_view]));
        View { all: proj.rect, free: crate::viewport_layout::free_rect(proj.rect, &covers), covers }
    }

    fn shows(&self, p: Pos2) -> bool {
        self.all.contains(p) && !self.covers.iter().any(|c| c.contains(p))
    }
}

pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let view = View::of(app, proj);
    // A value being typed for a new dimension: what is drawn is already where it leads.
    if let Some(preview) = preview_world(app) {
        let world = crate::open_meshing::session_world(&app.session);
        let Some(id) = app.session.active_sketch else { return };
        let (Some(before), Some(after)) = (world.sketch(id), preview.sketch(id)) else { return };
        let screen = |p: Vec2| proj.to_screen(after.plane.to_world(p));
        if let Some(found) = find(&before.sketch, &after.sketch, |p| screen(p).is_some_and(|p| view.shows(p))) {
            draw(app, ui, painter, &view, &found, screen, false);
        }
        return;
    }
    if editing() {
        return;
    }
    let Some(moved) = app.viewport.moved_away.take() else { return };
    let sketch = moved.before.sketch;
    let current = Arc::ptr_eq(&moved.doc, &app.session.doc) && app.session.active_sketch.is_none_or(|active| active == sketch);
    if !current || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return;
    }
    let world = crate::open_meshing::session_world(&app.session);
    let Some(solved) = world.sketch(sketch) else { return };
    let plane = solved.plane;
    let screen = |p: Vec2| proj.to_screen(plane.to_world(p));
    let found = moved.found.or_else(|| {
        let before = moved.before.world.sketch(sketch)?;
        find(&before.sketch, &solved.sketch, |p| screen(p).is_some_and(|p| view.shows(p)))
    });
    let Some(found) = found else { return };
    if let Some(to) = draw(app, ui, painter, &view, &found, screen, true)
        && let Some(centre) = on_plane(proj, &plane, view.free.center())
    {
        let mut camera = app.cam;
        camera.target += plane.to_world(to) - plane.to_world(centre);
        app.animate_to(camera);
    }
    app.viewport.moved_away = Some(MovedAway { found: Some(found), ..moved });
}

/// The label of `size` whole inside `r`, and the arrow (tail, tip) from it towards `to`.
fn label_towards(r: Rect, size: egui::Vec2, to: Pos2) -> Option<(Rect, Option<(Pos2, Pos2)>)> {
    let t = Tokens::get();
    let at = |p: Pos2| Vec2::new(p.x.into(), p.y.into());
    let pos = |p: Vec2| egui::pos2(p.x as f32, p.y as f32);
    let placed = Aabb2 { min: at(r.min), max: at(r.max) }.label_towards(at(size.to_pos2()), t.space_8.into(), t.space_24.into(), at(to))?;
    Some((Rect::from_min_max(pos(placed.label.min), pos(placed.label.max)), placed.arrow.map(|(tail, tip)| (pos(tail), pos(tip)))))
}

/// The lines drawn on to the point, a ring where it was, and the label at the edge of the view it
/// is past: the point, or once that is in view, where it was. The place to show when it is clicked.
fn draw(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    view: &View,
    found: &Found,
    screen: impl Fn(Vec2) -> Option<Pos2>,
    clickable: bool,
) -> Option<Vec2> {
    let t = Tokens::get();
    let (from, to) = (screen(found.from)?, screen(found.to)?);
    let stroke = Stroke::new(MODEL_LINE_PX, t.sketch_accent);
    for end in found.past.iter().filter_map(|(end, _)| screen(*end)) {
        painter.extend(crate::ui_kit::dashed_line(&[end, to], painter.clip_rect(), stroke, t.space_8, t.space_4));
    }
    painter.circle_stroke(from, t.space_4, stroke);
    let (target, at, text, tip) = if !view.shows(to) {
        let nearest = found.past.iter().map(|(_, by)| *by).fold(f64::INFINITY, f64::min);
        let distance = crate::prefs::format_length(nearest, &app.session.doc.units, app.preferences.length_decimals);
        (found.to, to, tr!("sketch.point_past_line", distance = &distance), tr!("sketch.point_past_line.show"))
    } else if !view.shows(from) {
        (found.from, from, tr!("sketch.point_past_line.back").to_string(), tr!("sketch.point_past_line.back_hint"))
    } else {
        return None;
    };
    let galley = painter.layout_no_wrap(text.clone(), egui::TextStyle::Button.resolve(ui.style()), t.text);
    let size = galley.size() + vec2(t.space_24, t.space_12);
    let (rect, arrow) = label_towards(view.free.shrink(t.space_12), size, at)?;
    if let Some((tail, tip)) = arrow {
        painter.arrow(tail, tip - tail, Stroke::new(t.space_2, t.sketch_accent));
    }
    crate::scenario::publish_target("sketch:point_past_line", rect);
    if !clickable {
        // The value box is open: a press here places the dimension, as anywhere in the view.
        painter.rect_filled(rect, t.radius_sm, t.viewport_top);
        painter.galley(rect.center() - galley.size() * 0.5, galley, t.text);
        return None;
    }
    let mut clicked = false;
    Container::new(ui.ctx(), Surface::Canvas).area(egui::Id::unique("sc_point_past_line")).fixed_pos(rect.min).order(egui::Order::Background).show(
        ui.ctx(),
        |ui| {
            crate::ui_kit::scope(ui, |ui| {
                let rect = ui.allocate_space(size).1;
                let response = crate::ui_kit::button_at(ui, "point_past_line", rect, &text, crate::ui_kit::Button::Normal).backing_on_hover_text(tip);
                clicked = response.clicked();
            });
        },
    );
    clicked.then_some(target)
}
