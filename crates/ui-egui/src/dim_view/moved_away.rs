//! Where a point went that a dimension's value moved out of the view (#44756). A point held on two
//! almost parallel lines runs far past what is drawn of them at a small change, which looks as if it
//! had been deleted. The lines are drawn on to it, and a label at the edge of the view says how far
//! past their ends it is. A click on the label shows the point, at the same zoom, and then leads
//! back. The label goes with the next change of the design, or on Esc.

use super::*;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::geom::Aabb2;
use solidcraft_engine::sketch::{Sketch, past_ends};

/// The points of a sketch around a dimension's new value.
pub(crate) struct MovedAway {
    sketch: u64,
    /// The design solved with the value it had.
    before: Arc<ModelState>,
    after: After,
}

enum After {
    /// The new value is not in yet.
    Waiting,
    /// It is, in this design; the view is not compared yet.
    Applied(Arc<Document>),
    Found(Arc<Document>, Found),
}

#[derive(Clone)]
struct Found {
    from: Vec2,
    to: Vec2,
    /// The line ends it is past, and by how much (mm).
    past: Vec<(Vec2, f64)>,
}

/// Remember where the points are before the value of a dimension of `sketch` changes.
pub(super) fn remember(app: &mut SolveApp, sketch: Option<u64>) {
    let before = crate::open_meshing::session_world(&app.session);
    app.viewport.moved_away = sketch.map(|sketch| MovedAway { sketch, before, after: After::Waiting });
}

/// The value is in the design, or was refused.
pub(super) fn answered(app: &mut SolveApp, applied: bool) {
    if !applied {
        app.viewport.moved_away = None;
    } else if let Some(moved) = app.viewport.moved_away.as_mut() {
        moved.after = After::Applied(app.session.doc.clone());
    }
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
    let MovedAway { sketch, after: After::Applied(doc) | After::Found(doc, _), .. } = &moved else {
        app.viewport.moved_away = Some(moved);
        return;
    };
    let current = Arc::ptr_eq(doc, &app.session.doc) && app.session.active_sketch.is_none_or(|active| active == *sketch);
    if !current || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return;
    }
    let world = crate::open_meshing::session_world(&app.session);
    let Some(solved) = world.sketch(*sketch) else { return };
    let plane = solved.plane;
    let screen = |p: Vec2| proj.to_screen(plane.to_world(p));
    let found = match &moved.after {
        After::Found(_, found) => Some(found.clone()),
        _ => moved.before.sketch(*sketch).and_then(|b| find(&b.sketch, &solved.sketch, |p| screen(p).is_some_and(|p| view.shows(p)))),
    };
    let Some(found) = found else { return };
    let doc = doc.clone();
    if let Some(to) = draw(app, ui, painter, &view, &found, screen, true)
        && let Some(centre) = on_plane(proj, &plane, view.free.center())
    {
        let mut camera = app.cam;
        camera.target += plane.to_world(to) - plane.to_world(centre);
        app.animate_to(camera);
    }
    app.viewport.moved_away = Some(MovedAway { after: After::Found(doc, found), ..moved });
}

/// Where the way from the centre of `r` towards `to` leaves it, and the way it goes.
fn edge_towards(r: Rect, to: Pos2) -> Option<(Pos2, egui::Vec2)> {
    let at = |p: Pos2| Vec2::new(p.x.into(), p.y.into());
    let (edge, way) = Aabb2 { min: at(r.min), max: at(r.max) }.edge_towards(at(to))?;
    Some((egui::pos2(edge.x as f32, edge.y as f32), vec2(way.x as f32, way.y as f32)))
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
    // The arrow lies between the label and the edge of the view.
    let (tip_at, towards) = edge_towards(view.free.shrink(t.space_12), at)?;
    let arrow = t.space_24;
    painter.arrow(tip_at - towards * arrow, towards * arrow, Stroke::new(t.space_2, t.sketch_accent));
    // The label's own edge on that side meets the arrow's tail.
    let label = Rect::from_center_size(tip_at - towards * (arrow + t.space_8), size);
    let (side, _) = edge_towards(label, tip_at)?;
    let rect = label.translate(label.center() - side);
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
