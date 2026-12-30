//! What a selected annotation lights on the model, and what a selected face lights of its annotations
//! (RFC 0025, §5.2 and §6.2; #44980).
//!
//! - A tolerance frame, datum feature or dimension selected or under the pointer, in the view or in the
//!   Browser, lights the faces and edges it is on in the selection colour. The datums of a frame light
//!   in the datum colours by their place in it: face, box and cell in the frame, with the datum's letter
//!   on the face, so the colour is never the only sign.
//! - A selected datum also lights the frames that use it, and a selected face or edge what is required of
//!   it, each frame that only names it as a datum in that datum's colour.
//! - What applies but is hidden is counted in one line with a button that shows it. Nothing shows by
//!   itself, and nothing here changes the design or adds an undo step until that button is pressed.
//!
//! The answers are the engine's ([`solidcraft_engine::annotation_links`] and
//! [`solidcraft_engine::annotations_on`], which `annotation.query` shares), kept until the design, the
//! model or the selection changes.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Weak};

use egui::{Align2, Color32, FontId, Pos2, Stroke, vec2};
use serde_json::json;
use solidcraft_engine::doc::annotations::AnnotationId;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::{AnnotationLink, LinkedPart, Sel};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::model_annotations::{self, DATUMS, DIMENSIONS, FRAMES, folder_key, kind_key};
use crate::ui_kit::{Container, Surface};
use crate::viewport::Proj;

/// How far a second click may land from the frame or datum the first one selected and still open it:
/// egui's own reach of a double-click.
const DOUBLE_CLICK_DRIFT: f32 = 6.0;

/// The least contrast of a lit line with the view or panel behind it.
const LINE_CONTRAST: f64 = 2.5;

/// The colour something lights in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Light {
    /// The selection's: the annotation itself, and what it is on.
    Selected,
    /// The datum's at this place of the frame, 0 the first.
    Datum(usize),
}

impl Light {
    /// Its colour for a line or a box over the view, or a bar in a panel: a datum's as on its face, moved
    /// towards the text's until it stands out from what is behind.
    pub(crate) fn colour(self, t: &Tokens) -> Color32 {
        let Light::Datum(place) = self else { return t.accent };
        let base = datum_colour(t, place);
        let reads =
            |c: &Color32| [t.viewport_top, t.viewport_bottom, t.panel].iter().all(|b| solidcraft_theme::contrast_ratio(*c, *b) >= LINE_CONTRAST);
        (0..=20).map(|step| base.lerp_to_gamma(t.text, step as f32 / 20.0)).find(reads).unwrap_or(t.text)
    }

    /// Its colour on a face, or along an edge.
    fn on_model(self, t: &Tokens, edge: bool) -> Color32 {
        match self {
            Light::Selected if edge => t.sel_edge,
            Light::Selected => t.sel_face,
            Light::Datum(place) => datum_colour(t, place),
        }
    }
}

/// The colour of the datum at `place` of a frame. A frame has three at most.
fn datum_colour(t: &Tokens, place: usize) -> Color32 {
    t.datums().get(place).copied().unwrap_or(t.datum_3)
}

/// The annotation selected in the view or the Browser, and the one under the pointer.
#[derive(Default)]
pub(crate) struct State {
    selected: Option<AnnotationId>,
    /// The session the selected one belongs to: another design's of the same id is not it.
    owner: u64,
    /// The one under the pointer, and the view tile it is in.
    hovered: Option<(Option<u64>, AnnotationId)>,
    /// The one whose Browser row is under the pointer.
    pub(crate) row: Option<AnnotationId>,
}

impl State {
    pub(crate) fn clear(&mut self) {
        self.selected = None;
    }
}

/// Everything lit now.
#[derive(Default)]
pub(crate) struct Lights {
    /// The frame, datum or dimension it is about; None when it is about selected faces.
    pub(crate) about: Option<AnnotationId>,
    pub(crate) parts: Vec<(LinkedPart, Light)>,
    pub(crate) annotations: Vec<(AnnotationId, Light)>,
    /// The datum features whose letters stand on their faces, each with its place in the frame.
    pub(crate) letters: Vec<(u64, usize)>,
    /// Why what is selected, or one of its datums, isn't on the model any more.
    pub(crate) lost: Vec<String>,
}

impl Lights {
    fn add_part(&mut self, part: &LinkedPart, light: Light) {
        if !self.parts.iter().any(|(p, _)| p == part) {
            self.parts.push((part.clone(), light));
        }
    }

    fn add(&mut self, id: AnnotationId, light: Light) {
        if !self.annotations.iter().any(|(a, _)| *a == id) {
            self.annotations.push((id, light));
        }
    }

    pub(crate) fn of(&self, id: &AnnotationId) -> Option<Light> {
        self.annotations.iter().find(|(a, _)| a == id).map(|(_, light)| *light)
    }

    /// As [`Lights::of`], for dimension `constraint` of annotation plane `plane`.
    pub(crate) fn of_dimension(&self, plane: u64, constraint: &str) -> Option<Light> {
        let is = |id: &AnnotationId| matches!(id, AnnotationId::Dimension { plane: p, constraint: c } if *p == plane && c == constraint);
        self.annotations.iter().find(|(id, _)| is(id)).map(|(_, light)| *light)
    }
}

/// What the lights are worked out for.
#[derive(Clone, PartialEq)]
enum About {
    Annotation(AnnotationId),
    Picked(Vec<LinkedPart>),
}

type Links = (Weak<Document>, Weak<ModelState>, Arc<Vec<AnnotationLink>>);
type Last = (Weak<Document>, Weak<ModelState>, About, Arc<Lights>);

thread_local! {
    /// What every annotation points at, for the design and the model it was worked out on (held weakly
    /// so that no other takes their place in memory).
    static LINKS: RefCell<Option<Links>> = const { RefCell::new(None) };
    /// The lights as last worked out, and for what.
    static LAST: RefCell<Option<Last>> = const { RefCell::new(None) };
    /// How often the engine was asked, for tests.
    #[cfg(test)]
    static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn asked() -> usize {
    ASKED.with(std::cell::Cell::get)
}

#[cfg(test)]
fn count() {
    ASKED.with(|n| n.set(n.get() + 1));
}

#[cfg(not(test))]
fn count() {}

fn links(app: &SolveApp) -> Arc<Vec<AnnotationLink>> {
    let (doc, state) = (Arc::downgrade(&app.session.doc), Arc::downgrade(&app.session.model.state()));
    if let Some(hit) = LINKS.with(|c| c.borrow().as_ref().filter(|(d, s, _)| d.ptr_eq(&doc) && s.ptr_eq(&state)).map(|(_, _, l)| l.clone())) {
        return hit;
    }
    count();
    let found = Arc::new(solidcraft_engine::annotation_links(&app.session));
    LINKS.with(|c| *c.borrow_mut() = Some((doc, state, found.clone())));
    found
}

/// Whether the view and the Browser light annotations now: never while a tool, a window or a sketch has
/// the picks.
fn on(app: &SolveApp) -> bool {
    !app.session.doc.annotations.planes.is_empty()
        && app.tool.is_none()
        && app.dialog.is_none()
        && crate::sketch_view::active_sketch(app).is_none()
        && !crate::render_workspace::active(app)
}

/// The annotation selected, while the design has it.
pub(crate) fn selected(app: &SolveApp) -> Option<&AnnotationId> {
    let state = &app.viewport.annotations;
    state.selected.as_ref().filter(|id| state.owner == app.session.uid && exists(&app.session.doc, id))
}

fn exists(doc: &Document, id: &AnnotationId) -> bool {
    match id {
        AnnotationId::Frame(id) => doc.annotations.frame(*id).is_some(),
        AnnotationId::Datum(id) => doc.annotations.datum(*id).is_some(),
        AnnotationId::Dimension { plane, constraint } => {
            doc.annotations.plane(*plane).is_some_and(|p| p.sketch.constraints.iter().any(|c| c.id == *constraint))
        }
    }
}

/// The annotation under the pointer, in the view or as a Browser row.
fn hovered(app: &SolveApp) -> Option<&AnnotationId> {
    let state = &app.viewport.annotations;
    state.row.as_ref().or(state.hovered.as_ref().map(|(_, id)| id)).filter(|id| exists(&app.session.doc, id))
}

/// What is lit now: for the annotation under the pointer, else the selected one, else the selected faces
/// and edges.
pub(crate) fn lights(app: &SolveApp) -> Arc<Lights> {
    if !on(app) {
        return Arc::default();
    }
    let about = match hovered(app).or_else(|| selected(app)) {
        Some(id) => About::Annotation(id.clone()),
        None => About::Picked(app.session.selection.iter().filter_map(picked_part).collect()),
    };
    if matches!(&about, About::Picked(parts) if parts.is_empty()) {
        return Arc::default();
    }
    let (doc, state) = (Arc::downgrade(&app.session.doc), Arc::downgrade(&app.session.model.state()));
    let kept = LAST.with(|c| {
        let last = c.borrow();
        last.as_ref().filter(|(d, s, a, _)| d.ptr_eq(&doc) && s.ptr_eq(&state) && *a == about).map(|(.., lights)| lights.clone())
    });
    if let Some(kept) = kept {
        return kept;
    }
    let lights = Arc::new(match &about {
        About::Annotation(id) => of_annotation(id, &links(app)),
        About::Picked(parts) => of_faces(app, parts),
    });
    LAST.with(|c| *c.borrow_mut() = Some((doc, state, about, lights.clone())));
    lights
}

fn picked_part(sel: &Sel) -> Option<LinkedPart> {
    match sel {
        Sel::Face { body, index, .. } => Some(LinkedPart { body: body.clone(), edge: false, index: *index }),
        Sel::Edge { body, index, .. } => Some(LinkedPart { body: body.clone(), edge: true, index: *index }),
        _ => None,
    }
}

/// What annotation `id` lights.
fn of_annotation(id: &AnnotationId, links: &[AnnotationLink]) -> Lights {
    let mut out = Lights { about: Some(id.clone()), ..Lights::default() };
    let find = |id: &AnnotationId| links.iter().find(|l| l.id == *id);
    let Some(link) = find(id) else { return out };
    out.add(id.clone(), Light::Selected);
    out.lost.extend(link.lost.clone());
    for part in &link.parts {
        out.add_part(part, Light::Selected);
    }
    if let Some(dimension) = &link.dimension {
        out.add(dimension.clone(), Light::Selected);
    }
    for (place, datums) in link.datums.iter().enumerate() {
        for datum in datums {
            let Some(datum_link) = find(&AnnotationId::Datum(*datum)) else { continue };
            out.add(datum_link.id.clone(), Light::Datum(place));
            out.lost.extend(datum_link.lost.clone());
            for part in &datum_link.parts {
                out.add_part(part, Light::Datum(place));
            }
            if datum_link.lost.is_none() && !out.letters.iter().any(|(d, _)| d == datum) {
                out.letters.push((*datum, place));
            }
        }
    }
    if let AnnotationId::Datum(datum) = id {
        for frame in links {
            if let Some(place) = frame.datums.iter().position(|at| at.contains(datum)) {
                out.add(frame.id.clone(), Light::Datum(place));
            }
        }
    }
    out
}

/// What the selected faces and edges light. They are lit already, as the selection.
fn of_faces(app: &SolveApp, parts: &[LinkedPart]) -> Lights {
    count();
    let mut out = Lights::default();
    for on in solidcraft_engine::annotations_on(&app.session, parts) {
        out.add(on.id, on.datum.map_or(Light::Selected, Light::Datum));
    }
    out
}

/// The faces and edges to light on the model, each in its colour, as the view draws its picks.
pub(crate) fn on_model(app: &SolveApp) -> Vec<(Sel, Color32)> {
    let lights = lights(app);
    if lights.parts.is_empty() {
        return Vec::new();
    }
    let t = Tokens::get();
    let world = crate::open_meshing::still_world(app);
    let sel = |part: &LinkedPart| {
        let body = world.body(&part.body)?;
        if !part.edge {
            return Some(Sel::Face { body: part.body.clone(), index: part.index, point: cad_values::Vec3::ZERO });
        }
        let edges = body.body.edge_faces_and_points();
        let (_, points) = edges.get(part.index)?;
        Some(Sel::Edge { body: part.body.clone(), index: part.index, point: *points.get(points.len() / 2)? })
    };
    lights.parts.iter().filter_map(|(part, light)| Some((sel(part)?, light.on_model(&t, part.edge)))).collect()
}

/// Adds what [`on_model`] draws to the key of the view's highlights: they are drawn again only when it
/// changes.
pub(crate) fn hash(app: &SolveApp, h: &mut impl Hasher) {
    let t = Tokens::get();
    for (part, light) in &lights(app).parts {
        (&part.body, part.edge, part.index, light.on_model(&t, part.edge).to_array()).hash(h);
    }
}

/// The annotation whose text or box is under `p` of window `window`, in the view tile being drawn.
fn at(app: &SolveApp, window: egui::ViewportId, proj: &Proj, p: Pos2) -> Option<AnnotationId> {
    if let Some((id, kind)) = model_annotations::hit(app, proj, p) {
        return Some(match kind {
            model_annotations::Kind::Frame => AnnotationId::Frame(id),
            model_annotations::Kind::Datum => AnnotationId::Datum(id),
        });
    }
    crate::dim_view::plane_dimension_in(window, app.viewport.tile, p).map(|(plane, constraint, _)| AnnotationId::Dimension { plane, constraint })
}

/// Notes the annotation under the pointer `p` of the view tile being drawn (None: the pointer isn't on
/// this tile's model). True when there is one: it covers the model behind it, as a joint's symbol does.
pub(crate) fn hover(app: &mut SolveApp, window: egui::ViewportId, proj: &Proj, p: Option<Pos2>) -> bool {
    let tile = app.viewport.tile;
    let found = p.filter(|_| on(app)).and_then(|p| at(app, window, proj, p));
    let state = &mut app.viewport.annotations;
    let here = found.is_some();
    match found {
        Some(id) => state.hovered = Some((tile, id)),
        // Another tile's stays: this one only answers for itself.
        None if state.hovered.as_ref().is_some_and(|(at, _)| *at == tile) => state.hovered = None,
        None => {}
    }
    here
}

/// A click in the view with no tool and no window open: it selects the annotation under it, and the second
/// click of a double-click opens a frame or datum in its tool, also where the hand drifted off the box
/// (#44085). A click elsewhere lets the selected one go. True when it took the click.
pub(crate) fn click(app: &mut SolveApp, window: egui::ViewportId, proj: &Proj, p: Pos2, double: bool) -> bool {
    let found = at(app, window, proj, p).or_else(|| {
        let near = |id: &u64| model_annotations::drawn_box(*id, p).is_some_and(|b| b.expand(DOUBLE_CLICK_DRIFT).contains(p));
        selected(app).filter(|id| double && matches!(id, AnnotationId::Frame(id) | AnnotationId::Datum(id) if near(id))).cloned()
    });
    let Some(id) = found else {
        app.viewport.annotations.clear();
        return false;
    };
    match id {
        AnnotationId::Frame(id) | AnnotationId::Datum(id) if double => crate::model_gdt::edit(app, id),
        id => select(app, id),
    }
    true
}

/// Selects annotation `id` alone: what was selected or picked before goes, as a click on a face replaces it.
pub(crate) fn select(app: &mut SolveApp, id: AnnotationId) {
    crate::browser::let_go_of_picks(app);
    crate::browser::let_go_of_welds(app);
    crate::sketch3d::pick(app, None);
    app.tree.clear_folder_pick();
    app.tree.picked_components.clear();
    app.tree.timeline_anchor = None;
    // Lets go of the selected note, and of the annotation selected before.
    crate::model_notes::select(app, None);
    if !app.session.selection.is_empty() {
        let _ = app.run("select.clear", json!({}));
    }
    app.viewport.annotations.selected = Some(id);
    app.viewport.annotations.owner = app.session.uid;
}

/// [`select`] for the frame or datum `id`.
pub(crate) fn select_placed(app: &mut SolveApp, id: u64) {
    let frame = app.session.doc.annotations.frame(id).is_some();
    select(app, if frame { AnnotationId::Frame(id) } else { AnnotationId::Datum(id) });
}

/// What a right-click on annotation `id` asks for the menu of.
pub(crate) fn menu(id: &AnnotationId) -> crate::context_menu::Target {
    match id {
        AnnotationId::Frame(id) | AnnotationId::Datum(id) => crate::context_menu::Target::Annotation { id: *id },
        AnnotationId::Dimension { plane, constraint } => crate::context_menu::Target::PlaneDimension { plane: *plane, id: constraint.clone() },
    }
}

/// Delete with an annotation selected: it goes, one undo step. True when it took the key.
pub(crate) fn delete_selected(app: &mut SolveApp) -> bool {
    if app.dialog.is_some() || app.tool.is_some() {
        return false;
    }
    let Some(id) = selected(app).cloned() else { return false };
    app.viewport.annotations.clear();
    match id {
        AnnotationId::Frame(id) | AnnotationId::Datum(id) => crate::model_gdt::delete(app, id),
        AnnotationId::Dimension { plane, constraint } => {
            if let Err(why) = app.run("sketch.delete", json!({ "sketch": plane, "entities": [constraint] })) {
                app.set_status(why, true);
            }
        }
    }
    true
}

/// Lets the selected annotation go when it is gone, or when something else was selected or picked since.
fn keep_in_step(app: &mut SolveApp, escape: bool) {
    let state = &app.viewport.annotations;
    if state.selected.is_none() {
        return;
    }
    let t = &app.tree;
    let other = app.session.has_selection()
        || app.viewport.notes.selected.is_some()
        || crate::browser::selected_weld(app).is_some()
        || !t.picked_components.is_empty()
        || !t.picked_canvases.is_empty()
        || !t.picked_joints.is_empty()
        || !t.picked_links.is_empty()
        || !t.picked_timeline_groups.is_empty();
    if other || selected(app).is_none() || (escape && app.dialog.is_none()) {
        app.viewport.annotations.clear();
    }
}

/// Each frame, after the annotations: the datums' letters on their faces, and the line about what is
/// hidden or lost.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    keep_in_step(app, ui.input(|i| i.key_pressed(egui::Key::Escape)));
    let lights = lights(app);
    letters(app, painter, proj, &lights);
    // Only what is selected: a line that comes and goes with the pointer would be noise.
    if hovered(app).is_none() {
        line(app, ui, painter.clip_rect(), &lights);
    }
}

/// Each lit datum's letter in its colour, on its face past the end of its leader.
fn letters(app: &SolveApp, painter: &egui::Painter, proj: &Proj, lights: &Lights) {
    let t = Tokens::get();
    let scale = model_annotations::view_pixels_per_mm(app, proj) / model_annotations::BASE_PIXELS_PER_MM;
    let radius = 9.0 * scale;
    for (datum, place) in &lights.letters {
        let Some((_, record)) = app.session.doc.annotations.datum(*datum) else { continue };
        let Some(end) = model_annotations::end_of(app, *datum).and_then(|p| proj.to_screen(p)) else { continue };
        // Past the leader's triangle, so neither covers the other; right on the point when the datum isn't drawn.
        let sheet = |p: egui::Pos2| cad_values::Vec2::new(f64::from(p.x), f64::from(p.y));
        let at = model_annotations::drawn_box(*datum, painter.clip_rect().center())
            .and_then(|b| cad_geom::circle_points::moved_along(sheet(b.center()), sheet(end), f64::from(radius + 3.0 * scale)))
            .map_or(end, |p| egui::pos2(p.x as f32, p.y as f32));
        let fill = datum_colour(&t, *place);
        let font = FontId::proportional(t.font_small * scale);
        // Black or white, whichever reads better on it.
        let (_, ink) = solidcraft_theme::tinted(fill, fill);
        let text = painter.layout_no_wrap(record.letters.clone(), font, ink);
        let half = vec2((text.size().x / 2.0 + 4.0 * scale).max(radius), radius);
        let tag = egui::Rect::from_center_size(at, half * 2.0);
        painter.rect(tag, radius, fill, Stroke::new(1.5, t.panel), egui::StrokeKind::Outside);
        painter.galley(Align2::CENTER_CENTER.align_size_within_rect(text.size(), tag).min, text, ink);
        crate::scenario::publish_target(&format!("annotation:letter:{}", record.letters), tag);
    }
}

/// What hides an annotation: its plane, or the Browser folders' eyes.
#[derive(Default, Debug, PartialEq)]
struct Hiding {
    planes: Vec<u64>,
    folders: Vec<String>,
}

/// How many of the lit annotations are hidden, and what hides them.
fn hidden(app: &SolveApp, lights: &Lights) -> (usize, Hiding) {
    let annotations = &app.session.doc.annotations;
    let mut by = Hiding::default();
    let mut count = 0;
    for (id, _) in &lights.annotations {
        let (plane, kind) = match id {
            AnnotationId::Frame(id) => (annotations.frame(*id).map(|(p, _)| p), FRAMES),
            AnnotationId::Datum(id) => (annotations.datum(*id).map(|(p, _)| p), DATUMS),
            AnnotationId::Dimension { plane, .. } => (annotations.plane(*plane), DIMENSIONS),
        };
        let Some(plane) = plane else { continue };
        let eyes = [folder_key(plane.component), kind_key(plane.component, kind)];
        let closed: Vec<String> = eyes.into_iter().filter(|key| app.session.folder_hidden(key)).collect();
        if !plane.hidden && closed.is_empty() {
            continue;
        }
        count += 1;
        if plane.hidden && !by.planes.contains(&plane.id) {
            by.planes.push(plane.id);
        }
        by.folders.extend(closed.into_iter().filter(|key| !by.folders.contains(key)).collect::<Vec<_>>());
    }
    (count, by)
}

/// How many annotations that belong to what is selected are hidden.
#[cfg(test)]
pub(crate) fn hidden_count(app: &SolveApp) -> usize {
    hidden(app, &lights(app)).0
}

/// The line at the view's foot: what is lost, and how much more is hidden, with Show.
fn line(app: &mut SolveApp, ui: &mut egui::Ui, view: egui::Rect, lights: &Lights) {
    let (count, by) = hidden(app, lights);
    if count == 0 && lights.lost.is_empty() {
        return;
    }
    let t = Tokens::get();
    let mut free = crate::shell::bottom_readout_rect(app, crate::shell::workspace_content(app, view));
    if let Some(bar) = crate::canvas::nav_bar_in(ui.ctx(), free).filter(|bar| bar.center().y > free.center().y) {
        free.max.y = bar.top().max(free.top());
    }
    let container = Container::new(ui.ctx(), Surface::ViewportStatus);
    let mut clicked = false;
    let shown = container
        .area(egui::Id::unique(("annotation_lights", app.viewport.tile)))
        .order(egui::Order::Background)
        .movable(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(free.center_bottom() - vec2(0.0, t.space_12))
        .show(ui.ctx(), |ui| {
            let frame = container.frame(ui.ctx(), t.overlay, crate::frame::Side::Left).inner_margin(t.space_8);
            container.show_frame(ui, frame, free, |ui| {
                for why in &lights.lost {
                    crate::ui_kit::text(ui, why, crate::ui_kit::Text::Note("annotation:lost"));
                }
                if count > 0 {
                    let row = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), t.control_height), row, |ui| {
                        let text = if count == 1 {
                            tr!(app, "ui.annotation_one_hidden").to_owned()
                        } else {
                            tr!(app, "ui.annotation_more_hidden", count = &count.to_string())
                        };
                        crate::ui_kit::text(ui, &text, crate::ui_kit::Text::Inline);
                        let button = crate::ui_kit::text_button(ui, tr!(app, "ui.annotation_show_hidden"), true);
                        crate::scenario::publish_target("annotation:show_hidden", button.rect);
                        clicked = button.clicked();
                    });
                }
            });
        });
    crate::scenario::publish_target("annotation:line", shown.response.rect);
    if clicked {
        show_hidden(app, by);
    }
}

/// Opens the eyes that hide what is lit, one undo step.
fn show_hidden(app: &mut SolveApp, by: Hiding) {
    let undo = std::mem::take(&mut app.session.undo);
    let mut commands: Vec<(&str, serde_json::Value)> =
        by.planes.iter().map(|plane| ("annotation.plane.edit", json!({"plane": plane, "set": {"hidden": false}}))).collect();
    if !by.folders.is_empty() {
        commands.push(("browser.visibility", json!({"tree_folders": by.folders, "visible": true})));
    }
    for (command, params) in commands {
        if let Err(why) = app.run(command, params) {
            app.set_status(why, true);
            break;
        }
    }
    // The first change's step goes back to the design from before them all.
    let pushed = std::mem::take(&mut app.session.undo);
    app.session.undo = undo;
    app.session.undo.extend(pushed.into_iter().take(1));
}
