//! Place by highlight: the selected light follows its reflection under the pointer while the
//! camera stays still. The draft pose lives here until the gesture ends, which is one
//! `render.lights.set`. What a place means is decided in `solidcraft_engine::render_lights::place`.
use super::{ImageMethod, RenderSelection, light};
use crate::viewport::Proj;
use crate::{SolveApp, gizmo, plane_resize, ui_kit};
use cad_geom::det::DetMath;
use cad_geom::mirrored_source::{MirrorPoint, Panel};
use cad_values::{Vec2, Vec3};
use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::render_lights::place::{self, Contact, NoContact, Shape};
use solidcraft_engine::schema::render_lights::{Estimate, Geometry, Light, LightPatch, PlaceOperation};
use solidcraft_theme::Tokens;
use std::sync::{Arc, Weak};

/// How near the pointer must be to a handle to take it (screen points).
const GRAB: f32 = 9.0;
/// The roll handle stands this far off the strip's end.
const ROLL_OFF: f32 = 26.0;
/// The arrow along the normal, on screen.
const NORMAL: f32 = 56.0;
/// The wheel has stopped when it stays still for this long: what it did is then one edit.
const WHEEL_REST: f64 = 0.4;
/// Wheel points that change the distance by a factor of e.
const WHEEL_POINTS: f64 = 400.0;
/// The shortest side a handle drags a light to, and the limits of its distance, as the command's.
const LEAST_SIDE_MM: f64 = 0.01;
const MOST_SIDE_MM: f64 = 1e6;
const DISTANCE_MM: std::ops::RangeInclusive<f64> = 0.001..=1e6;

#[derive(Clone, Debug, Default)]
pub(super) struct View {
    active: Option<Active>,
    /// A cancelled gesture's button is still down: nothing takes it until it is released.
    suppress_primary: bool,
}

#[derive(Clone, Debug)]
struct Active {
    id: String,
    document: Weak<solidcraft_engine::doc::Document>,
    operation: PlaceOperation,
    contact: Option<Contact>,
    notice: Option<Notice>,
    gesture: Option<Gesture>,
    /// The picture the last frame placed in.
    rect: egui::Rect,
}

#[derive(Clone, Debug, PartialEq)]
enum Notice {
    Refused(NoContact),
    Blocked(String),
}

#[derive(Clone, Debug)]
struct Gesture {
    take: Take,
    start: Light,
    live: Light,
    /// What the light faced when the gesture began: a cancelled one faces it again.
    before: Option<Contact>,
    distance: f64,
    at: Option<(egui::Pos2, f64)>,
}

/// What a gesture took hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Take {
    /// The model: the point under the pointer.
    Model,
    /// A side or corner of the strip, held this far off it in the light's own plane.
    Side(plane_resize::Side, Vec2),
    /// The roll handle, at this angle about the light's axis.
    Roll(f64),
    /// A ring about the target.
    Ring,
    /// The wheel, until it has rested.
    Wheel(f64),
}

/// The light that can be placed now: the selected one, in a picture that has lights.
fn selected(app: &SolveApp) -> Option<Light> {
    let view = &app.render_workspace.view;
    let RenderSelection::Light(id) = &view.selection else { return None };
    if view.method == ImageMethod::Raster || view.result || view.compare.is_some() {
        return None;
    }
    light::rows(app).ok()?.into_iter().find(|light| &light.id == id)
}

pub(super) fn active(app: &SolveApp) -> bool {
    app.render_workspace.view.lights.place.active.is_some()
}

/// A gesture is under way: the picture is the quick preview with the light where it is dragged to.
pub(super) fn previewing(app: &SolveApp) -> bool {
    app.render_workspace.view.lights.place.active.as_ref().is_some_and(|a| a.gesture.is_some())
}

/// `light` as the gesture under way has it.
pub(super) fn live(app: &SolveApp, light: Light) -> Light {
    let gesture = app.render_workspace.view.lights.place.active.as_ref().and_then(|a| a.gesture.as_ref());
    gesture.map(|g| &g.live).filter(|live| live.id == light.id).cloned().unwrap_or(light)
}

/// Turn placing on for the selected light, or off.
pub(super) fn toggle(app: &mut SolveApp) {
    let next = if active(app) { None } else { selected(app).map(|light| started(app, light.id)) };
    app.render_workspace.view.lights.place.active = next;
}

fn started(app: &SolveApp, id: String) -> Active {
    Active {
        id,
        document: Arc::downgrade(&app.session.doc),
        operation: PlaceOperation::default(),
        contact: None,
        notice: None,
        gesture: None,
        rect: egui::Rect::NOTHING,
    }
}

/// Escape gives up the gesture under way and its light is where it was; the next one ends placing.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let place = &mut app.render_workspace.view.lights.place;
    let Some(active) = &mut place.active else { return false };
    let Some(gesture) = active.gesture.take() else {
        place.active = None;
        return true;
    };
    place.suppress_primary = !matches!(gesture.take, Take::Wheel(_));
    active.contact = gesture.before;
    active.notice = None;
    true
}

/// Own the canvas while a light is placed: what is not taken here still moves the camera.
pub(super) fn input(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect, response: &egui::Response) -> bool {
    let down = ui.input(|i| i.pointer.primary_down());
    if app.render_workspace.view.lights.place.suppress_primary {
        app.render_workspace.view.lights.place.suppress_primary = down;
        return true;
    }
    let Some(mut active) = app.render_workspace.view.lights.place.active.take() else { return false };
    let light = selected(app);
    let same = light.as_ref().is_some_and(|light| light.id == active.id) && Weak::ptr_eq(&active.document, &Arc::downgrade(&app.session.doc));
    // Another light, or something else changed the design, an undo for one: a gesture under way is
    // given up, and the contact may be gone.
    app.render_workspace.view.lights.place.suppress_primary = !same && down && active.gesture.is_some();
    let Some(light) = light else { return app.render_workspace.view.lights.place.suppress_primary };
    if !same {
        active = Active { operation: active.operation, ..started(app, light.id.clone()) };
    }
    if light.geometry.kind() == "directional" && active.operation == PlaceOperation::Aim {
        active.operation = PlaceOperation::Reflection;
    }
    active.rect = rect;
    let proj = crate::viewport::projection(app, rect);
    let (pointer, pressed, released, scroll, now) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.button_released(egui::PointerButton::Primary),
            f64::from(i.smooth_scroll_delta.y),
            i.time,
        )
    });
    let free = ui.is_enabled()
        && response.contains_pointer()
        && app.dialog.is_none()
        && !(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx()));
    let over = pointer.filter(|p| free && rect.contains(*p) && !crate::shell::covered(app, *p));
    if pressed && let Some(pos) = over {
        // A wheel still turning is done as soon as something else begins.
        if active.gesture.as_ref().is_some_and(|g| matches!(g.take, Take::Wheel(_))) {
            commit(app, &mut active);
        }
        let light = selected(app).unwrap_or_else(|| light.clone());
        if let Some(other) = light_at(app, &proj, pos, &active, &light) {
            app.render_workspace.view.selection = RenderSelection::Light(other.clone());
            app.render_workspace.view.lights.place.active = Some(Active { operation: active.operation, ..started(app, other) });
            app.render_workspace.view.lights.place.suppress_primary = true;
            return true;
        }
        let take = taken(app, &proj, pos, &active, &light);
        active.gesture = Some(begun(app, take, &active, light));
    }
    let mut wheeled = false;
    if scroll != 0.0 && over.is_some() && active.contact.is_some() && place::source(&light).is_some() {
        let until = now + WHEEL_REST;
        match &mut active.gesture {
            Some(Gesture { take: Take::Wheel(rest), .. }) => *rest = until,
            Some(_) => {}
            None => active.gesture = Some(begun(app, Take::Wheel(until), &active, light.clone())),
        }
        if let Some(gesture) = &mut active.gesture {
            gesture.distance = (gesture.distance * (scroll / WHEEL_POINTS).det_exp()).clamp(*DISTANCE_MM.start(), *DISTANCE_MM.end());
        }
        wheeled = true;
    }
    let owns = active.gesture.is_some();
    if owns {
        app.begin_external_navigation();
        app.viewport.orbit_from = None;
        app.viewport.primary_nav = None;
        app.viewport.modifier_nav = None;
        app.viewport.key_hold = None;
        app.viewport.device_motion = None;
        if let Some(pos) = pointer {
            follow(app, &mut active, &proj, pos);
        }
        let take = active.gesture.as_ref().map(|g| g.take);
        let done = match take {
            Some(Take::Wheel(rest)) => now >= rest && !wheeled,
            // The ring's own drag says when it ends ([`overlay`]).
            Some(Take::Ring) => false,
            _ => released || !down,
        };
        if done {
            commit(app, &mut active);
        }
        ui.ctx().request_repaint();
        ui.ctx().set_cursor_icon(if take == Some(Take::Model) { egui::CursorIcon::Crosshair } else { egui::CursorIcon::Grabbing });
    } else if let Some(pos) = over {
        let held = taken(app, &proj, pos, &active, &light) != Take::Model || light_at(app, &proj, pos, &active, &light).is_some();
        ui.ctx().set_cursor_icon(if held { egui::CursorIcon::Grab } else { egui::CursorIcon::Crosshair });
    }
    app.render_workspace.view.lights.place.active = Some(active);
    owns
}

fn begun(app: &SolveApp, take: Take, active: &Active, light: Light) -> Gesture {
    let faced = active.contact.as_ref().map(|c| c.at.point()).unwrap_or_else(|| light::aim(app).into());
    let distance = place::source(&light).map_or(1.0, |from| from.dist(faced)).clamp(*DISTANCE_MM.start(), *DISTANCE_MM.end());
    Gesture { take, start: light.clone(), live: light, before: active.contact.clone(), distance, at: None }
}

/// The handle at `pos`, or the model.
fn taken(app: &SolveApp, proj: &Proj, pos: egui::Pos2, active: &Active, light: &Light) -> Take {
    let Some(contact) = &active.contact else { return Take::Model };
    if active.operation == PlaceOperation::Aim && gizmo::contains_pointer(proj, &rings(contact), pos) {
        return Take::Ring;
    }
    let Some(strip) = Strip::of(app, proj, contact, light) else { return Take::Model };
    if crate::selection::nearest_glyph(strip.roll.map(|at| ((), at)), pos, GRAB).is_some()
        && let Some(local) = strip.local(proj, pos)
    {
        return Take::Roll(local.angle());
    }
    let sides = strip.handles();
    match crate::selection::nearest_glyph(sides, pos, GRAB) {
        Some((side, _)) => strip.local(proj, pos).map_or(Take::Model, |local| Take::Side(side, local - plane_resize::handle_at(strip.extent, side))),
        None => Take::Model,
    }
}

/// Another light whose own handle is at `pos`.
fn light_at(app: &SolveApp, proj: &Proj, pos: egui::Pos2, active: &Active, light: &Light) -> Option<String> {
    if taken(app, proj, pos, active, light) != Take::Model {
        return None;
    }
    crate::selection::nearest_glyph(others(app, proj, &light.id), pos, GRAB).map(|(id, _)| id)
}

/// The places of the lights other than `id` on screen.
fn others(app: &SolveApp, proj: &Proj, id: &str) -> Vec<(String, egui::Pos2)> {
    let lights = light::rows(app).unwrap_or_default();
    lights.into_iter().filter(|l| l.id != id).filter_map(|l| Some((l.id.clone(), proj.to_screen(place::source(&l)?)?))).collect()
}

fn rings(contact: &Contact) -> gizmo::Triad {
    gizmo::Triad::world(contact.at.point(), false, true)
}

/// Bring the gesture's light to where the pointer has it now.
fn follow(app: &SolveApp, active: &mut Active, proj: &Proj, pos: egui::Pos2) {
    let Some(gesture) = &mut active.gesture else { return };
    if gesture.at == Some((pos, gesture.distance)) {
        return;
    }
    gesture.at = Some((pos, gesture.distance));
    let edit = match gesture.take {
        Take::Model => {
            let (origin, direction) = proj.ray(pos);
            let contact = match place::contact(&app.session, origin, direction) {
                Ok(Ok(contact)) => contact,
                // The light keeps its last place; the card says why it does not follow.
                Ok(Err(why)) => {
                    active.notice = Some(Notice::Refused(why));
                    return;
                }
                Err(_) => {
                    active.notice = Some(Notice::Refused(NoContact::Missed));
                    return;
                }
            };
            let edit = place::placed(&gesture.start, active.operation, &contact, Some(gesture.distance), Shape::default());
            active.contact = Some(contact);
            edit
        }
        Take::Wheel(_) => match &active.contact {
            Some(contact) => place::at_distance(&gesture.start, contact.at.point(), gesture.distance),
            None => return,
        },
        Take::Side(side, off) => {
            let Some((strip, local)) = (active.contact.as_ref())
                .and_then(|contact| Strip::of(app, proj, contact, &gesture.start))
                .and_then(|strip| strip.local(proj, pos).map(|local| (strip, local)))
            else {
                return;
            };
            // Its middle stays at the contact, so both sides move.
            let [x0, y0, x1, y1] = plane_resize::follow_at_least(strip.extent, side, local - off, true, LEAST_SIDE_MM);
            strip.panel.resized([(x1 - x0).min(MOST_SIDE_MM), (y1 - y0).min(MOST_SIDE_MM)]).map(|p| place::panel_edit(&p)).ok_or_else(String::new)
        }
        Take::Roll(from) => {
            let turned = active.contact.as_ref().and_then(|contact| {
                let strip = Strip::of(app, proj, contact, &gesture.start)?;
                let by = strip.local(proj, pos)?.angle() - from;
                let turned = strip.panel.turned(strip.panel.centre, strip.panel.axis()?, by)?;
                turned.rolled(gizmo::sticky_angle(turned.roll()?))
            });
            let Some(panel) = turned else { return };
            Ok(place::panel_edit(&panel))
        }
        Take::Ring => return,
    };
    if let Ok(edit) = edit {
        pose(app, active, &edit);
    }
}

/// Apply `edit` to the gesture's light as it was at the start, and ask what stands in its way.
fn pose(app: &SolveApp, active: &mut Active, edit: &LightPatch) {
    let Some(gesture) = &mut active.gesture else { return };
    let mut light = gesture.start.clone();
    if solidcraft_engine::render_lights::patch(&mut light, edit, light::aim(app), app.cam.distance).is_err() {
        return;
    }
    gesture.live = light;
    active.notice = obstacle(app, active.contact.as_ref(), &gesture.live);
}

fn obstacle(app: &SolveApp, contact: Option<&Contact>, light: &Light) -> Option<Notice> {
    place::blocked(&app.session, &contact?.at, light).ok().flatten().map(Notice::Blocked)
}

/// End the gesture: what it did is one undoable edit, and nothing when it did nothing.
fn commit(app: &mut SolveApp, active: &mut Active) {
    let Some(gesture) = active.gesture.take() else { return };
    if matches!(active.notice, Some(Notice::Refused(_))) {
        active.notice = obstacle(app, active.contact.as_ref(), &gesture.live);
    }
    if gesture.live.geometry == gesture.start.geometry {
        return;
    }
    let set = match gesture.live.geometry {
        Geometry::Directional { direction, .. } => json!({"direction":direction}),
        Geometry::Point { position_mm, .. } => json!({"position_mm":position_mm}),
        Geometry::Spot { position_mm, emitted_axis, .. } => json!({"position_mm":position_mm,"emitted_axis":emitted_axis}),
        Geometry::Area { position_mm, edge_u_mm, edge_v_mm } => json!({"position_mm":position_mm,"edge_u_mm":edge_u_mm,"edge_v_mm":edge_v_mm}),
    };
    if let Err(error) = light::edit(app, "render.lights.set", Some(&active.id), Some(set)) {
        app.set_status(error, true);
        active.contact = gesture.before;
        active.notice = None;
        return;
    }
    // The number fields go on from here: their distance and angles are from the picked point.
    if let Some(contact) = &active.contact {
        light::face(app, contact.at.point().into());
    }
    if let RenderSelection::Light(id) = &app.render_workspace.view.selection {
        active.id.clone_from(id);
    }
    active.document = Arc::downgrade(&app.session.doc);
}

/// An area light's reflection on the plane that touches the model at the contact.
struct Strip {
    mirror: MirrorPoint,
    viewer: cad_geom::mirrored_source::Viewer,
    panel: Panel,
    /// The light's own rectangle from its middle: `[x0, y0, x1, y1]`.
    extent: [f64; 4],
    corners: Vec<egui::Pos2>,
    at: [Option<egui::Pos2>; 8],
    roll: Option<egui::Pos2>,
}

impl Strip {
    fn of(app: &SolveApp, proj: &Proj, contact: &Contact, light: &Light) -> Option<Strip> {
        if app.render_workspace.view.lights.place.suppress_primary {
            return None;
        }
        let panel = place::panel(light)?;
        let [width, height] = panel.sides.map(|side| side.len() * 0.5);
        let extent = [-width, -height, width, height];
        let (mirror, viewer) = (contact.at, place::viewer(&proj.cam));
        let seen = |local: Vec2| proj.to_screen(mirror.seen_at(viewer, panel.point(local)?)?).filter(|p| p.is_finite());
        let at = plane_resize::HANDLES.map(|side| seen(plane_resize::handle_at(extent, side)));
        let corners: Vec<egui::Pos2> =
            [(-1, -1), (1, -1), (1, 1), (-1, 1)].into_iter().filter_map(|side| seen(plane_resize::handle_at(extent, side))).collect();
        let roll = seen(Vec2::ZERO).zip(seen(Vec2::new(width, 0.0))).and_then(|(middle, end)| {
            let out = end - middle;
            let [x, y] = cad_geom::dimension::screen_unit([out.x.into(), out.y.into()])?;
            Some(end + egui::vec2(x as f32, y as f32) * ROLL_OFF)
        });
        (corners.len() == 4).then_some(Strip { mirror, viewer, panel, extent, corners, at, roll })
    }

    fn handles(&self) -> Vec<(plane_resize::Side, egui::Pos2)> {
        plane_resize::HANDLES.into_iter().zip(self.at).filter_map(|(side, at)| Some((side, at?))).collect()
    }

    /// The place of the light that is seen under `pos`, from its middle.
    fn local(&self, proj: &Proj, pos: egui::Pos2) -> Option<Vec2> {
        let on = gizmo::on_plane(proj, pos, self.mirror.point(), self.mirror.normal())?;
        self.panel.local(self.mirror.source_seen(self.viewer, on, &self.panel)?)
    }
}

/// What of the picture is between the panels.
fn room(app: &SolveApp, viewport: egui::Rect) -> egui::Rect {
    let mut room = crate::shell::workspace_content(app, crate::shell::panel_bounds(app, viewport));
    let (middle, gap) = (room.center().x, Tokens::get().space_8);
    for panel in crate::shell::side_panels(app) {
        if panel.center().x < middle {
            room.min.x = room.min.x.max(panel.right() + gap);
        } else {
            room.max.x = room.max.x.min(panel.left() - gap);
        }
    }
    crate::shell::bottom_readout_rect(app, room)
}

pub(super) fn overlay(app: &mut SolveApp, ui: &mut egui::Ui, viewport: egui::Rect) {
    let Some(mut active) = app.render_workspace.view.lights.place.active.clone() else { return };
    let Some(light) = selected(app).filter(|light| light.id == active.id) else { return };
    let t = Tokens::get();
    let proj = crate::viewport::projection(app, active.rect);
    let free = room(app, viewport).intersect(active.rect);
    if !free.is_positive() {
        // Turned on in this frame: where the picture is comes with the next one ([`input`]).
        if active.rect == egui::Rect::NOTHING {
            ui.ctx().request_repaint();
        }
        return;
    }
    let painter = ui.painter().with_clip_rect(free);
    for (id, at) in others(app, &proj, &light.id) {
        painter.circle(at, t.space_6, t.panel, t.control_border_stroke(t.form_primary));
        crate::scenario::publish_target(&format!("render:light:handle:{id}"), egui::Rect::from_center_size(at, egui::Vec2::splat(t.space_16)));
    }
    if active.operation == PlaceOperation::Aim
        && let Some(contact) = active.contact.clone()
    {
        turn(app, ui, &painter, &proj, &mut active, &contact, &light);
        app.render_workspace.view.lights.place.active = Some(active.clone());
    }
    let light = live(app, light);
    let mut below = None;
    if let Some(contact) = &active.contact {
        below = marks(app, &painter, &proj, contact, &light, active.operation);
    }
    card(app, ui, free, below, &active, &light);
}

/// The rings about the target: the light turns about it at the distance it has.
fn turn(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, active: &mut Active, contact: &Contact, light: &Light) {
    let id = egui::Id::unique("render_light_orbit");
    let triad = rings(contact);
    if place::source(light).is_none() {
        return;
    }
    let held = active.gesture.as_ref().is_some_and(|g| g.take == Take::Ring);
    if app.render_workspace.view.lights.place.suppress_primary || (active.gesture.is_some() && !held) {
        gizmo::cancel(ui.ctx(), id);
        gizmo::paint_preview(painter, proj, &triad);
        return;
    }
    let step = gizmo::mm_per_px(proj, triad.center).unwrap_or(1.0);
    match gizmo::show_sticky_rings(ui, painter, proj, id, &triad, step) {
        Some(drag) => {
            if let (gizmo::Change::Rotate { axis, angle }, Some(gesture)) = (drag.change, &active.gesture) {
                let about = triad.frame.get(axis).copied().unwrap_or(Vec3::Z);
                let angle = gizmo::sticky_angle(angle);
                if let Ok(edit) = place::orbited(&gesture.start, triad.center, about, angle, Shape::default()) {
                    pose(app, active, &edit);
                }
            }
            if drag.done {
                commit(app, active);
            }
        }
        // The press took a ring and nothing came of it.
        None if held && !ui.input(|i| i.pointer.primary_down()) => commit(app, active),
        None => {}
    }
}

/// The contact, its normal, the way to the light, and the strip with its handles. Gives the place
/// under what the pointer works on, for the card.
fn marks(app: &SolveApp, painter: &egui::Painter, proj: &Proj, contact: &Contact, light: &Light, operation: PlaceOperation) -> Option<egui::Pos2> {
    let t = Tokens::get();
    let middle = proj.to_screen(contact.at.point())?;
    let mm = gizmo::mm_per_px(proj, contact.at.point())?;
    let blocked = matches!(app.render_workspace.view.lights.place.active.as_ref().and_then(|a| a.notice.as_ref()), Some(Notice::Blocked(_)));
    let ink = if blocked { t.warning } else { t.form_primary };
    let way = place::shines_from(light).direction_from(contact.at.point());
    let mut lowest = middle.y;
    let length = mm * f64::from(NORMAL);
    if let Some(tip) = proj.to_screen(contact.at.point() + contact.at.normal() * length) {
        crate::canvas::arrow_wide(painter, middle, tip, t.form_dim, 1.5);
        crate::scenario::publish_target("render:light:place:normal", egui::Rect::from_two_pos(middle, tip));
    }
    if let Some(tip) = way.and_then(|way| proj.to_screen(contact.at.point() + way * (length * 2.0))) {
        painter.extend(egui::Shape::dashed_line(&[middle, tip], egui::Stroke::new(t.space_2, ink), t.space_6, t.space_4));
        crate::canvas::arrow_wide(painter, middle + (tip - middle) * 0.8, tip, ink, 2.0);
    }
    if let Some(strip) = Strip::of(app, proj, contact, light) {
        let stroke = egui::Stroke::new(t.space_2, ink);
        let mut outline = strip.corners.clone();
        outline.extend(strip.corners.first().copied());
        if contact.estimate.is_empty() {
            painter.add(egui::Shape::line(outline, stroke));
        } else {
            painter.extend(egui::Shape::dashed_line(&outline, stroke, t.space_6, t.space_4));
        }
        for ((x, y), at) in strip.handles() {
            painter.rect(
                egui::Rect::from_center_size(at, egui::Vec2::splat(t.space_8)),
                t.radius_sm / 2,
                t.on_accent,
                egui::Stroke::new(1.5, ink),
                egui::StrokeKind::Middle,
            );
            crate::scenario::publish_target(
                &format!("render:light:place:side:{x}:{y}"),
                egui::Rect::from_center_size(at, egui::Vec2::splat(t.space_16)),
            );
            lowest = lowest.max(at.y);
        }
        if let Some(at) = strip.roll {
            if let Some(end) = strip.handles().iter().find(|(side, _)| *side == (1, 0)) {
                painter.line_segment([end.1, at], egui::Stroke::new(1.0, ink));
            }
            painter.circle(at, t.space_6, t.on_accent, egui::Stroke::new(1.5, ink));
            crate::scenario::publish_target("render:light:place:roll", egui::Rect::from_center_size(at, egui::Vec2::splat(t.space_16)));
            lowest = lowest.max(at.y);
        }
    }
    if operation != PlaceOperation::Aim {
        painter.circle(middle, t.space_4, ink, t.control_border_stroke(t.on_accent));
    }
    crate::scenario::publish_target("render:light:place:contact", egui::Rect::from_center_size(middle, egui::Vec2::splat(t.space_16)));
    let low = match operation {
        PlaceOperation::Reflection => lowest,
        // The strip is where the light is seen in this face then, often far off.
        PlaceOperation::Aim => middle.y + gizmo::LEN_PX as f32 * 0.7,
        _ => middle.y,
    };
    Some(egui::pos2(middle.x, low + t.space_16))
}

/// What the light is like now, and why it does not follow or does not show.
fn card(app: &SolveApp, ui: &egui::Ui, free: egui::Rect, below: Option<egui::Pos2>, active: &Active, light: &Light) {
    let t = Tokens::get();
    let lines = readout(app, active, light);
    let below = below.unwrap_or(free.center_bottom() - egui::vec2(0.0, free.height() * 0.2));
    let id = egui::Id::unique("render_light_place");
    let most = (free.width() - t.space_24).min(t.form_card_width * 2.0).max(0.0);
    let last = ui.ctx().memory(|m| m.area_rect(id)).filter(|r| r.is_finite());
    let size = egui::vec2(
        last.map_or(most, |r| r.width()).min(most),
        (f32::from(u16::try_from(lines.len()).unwrap_or(u16::MAX)) * t.control_height).max(last.map_or(0.0, |r| r.height())),
    );
    // Under what it tells of, and never out of the picture or over the bar at its bottom.
    let side = ((free.width() - size.x) * 0.5).max(0.0);
    let mut at =
        egui::pos2(below.x.max(free.center().x - side).min(free.center().x + side), below.y.min(free.bottom() - size.y - t.space_8).max(free.top()));
    let navigation = app.viewport.layout.as_ref().map(|layout| layout.navigation);
    for bar in navigation.into_iter().chain(crate::shell::covered_rects(app)) {
        let here = egui::Rect::from_min_size(at - egui::vec2(size.x * 0.5, 0.0), size);
        if bar.top() > free.center().y && bar.intersects(here) {
            at.y = (bar.top() - size.y - t.space_8).max(free.top());
        }
    }
    // The navigation card's look, but a press on it goes through to the model: it is only read.
    let container = ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Navigation);
    let area = container.area(id).movable(false).interactable(false).pivot(egui::Align2::CENTER_TOP).fixed_pos(at);
    let card = area.show(ui.ctx(), |ui| {
        let frame = container.frame(ui.ctx(), t.overlay, crate::frame::Side::Left).inner_margin(t.space_4);
        container.show_frame(ui, frame, free, |ui| {
            // As wide as it has to be, not as wide as what it told before.
            ui.set_max_width(most);
            ui.vertical(|ui| {
                for (key, text, warns) in &lines {
                    // A warning fills its row, so the card's own width bounds it.
                    let wide = ui.min_rect().width().max(t.form_card_width).min(most);
                    let response = ui.scope(|ui| {
                        if *warns {
                            ui.set_max_width(wide);
                        }
                        ui_kit::text(ui, text, if *warns { ui_kit::Text::Error(key) } else { ui_kit::Text::Inline });
                    });
                    crate::scenario::publish_target(key, response.response.rect);
                }
            });
        });
    });
    crate::scenario::publish_target("render:light:place:card", card.response.rect);
}

/// The card's lines: their scenario target, their text and whether they warn.
fn readout(app: &SolveApp, active: &Active, light: &Light) -> Vec<(&'static str, String, bool)> {
    let length = |mm: f64| crate::prefs::format_length(mm, &app.session.doc.units, app.preferences.length_decimals);
    let Some(contact) = &active.contact else {
        let notice = refusal(app, active.notice.as_ref());
        return vec![notice.unwrap_or_else(|| ("render:light:place:start", tr!(app, "render.light_place_start").to_string(), false))];
    };
    let now = place::describe(light, Some(contact), contact.at.point(), None);
    let mut lines = Vec::new();
    for (key, values) in [
        (
            "render:light:place:values",
            [("render.light_distance", now.distance_mm.map(length)), ("render.light_place_roll", now.roll_deg.map(|v| format!("{v:.1}°")))],
        ),
        ("render:light:place:size", [("render.lighting_width", now.width_mm.map(length)), ("render.lighting_height", now.height_mm.map(length))]),
    ] {
        let values: Vec<String> = values.into_iter().filter_map(|(label, value)| Some(format!("{} {}", app.tr_by_id(label), value?))).collect();
        if !values.is_empty() {
            lines.push((key, values.join("  ·  "), false));
        }
    }
    if let Some(notice) = refusal(app, active.notice.as_ref()) {
        lines.push(notice);
    } else if let Some(Notice::Blocked(body)) = &active.notice {
        lines.push(("render:light:place:blocked", tr!("render.light_place_blocked", body = body), true));
    }
    if now.width_mm.is_some() {
        for why in &contact.estimate {
            let key = match why {
                Estimate::Curved => "render.light_place_curved",
                Estimate::Rough => "render.light_place_rough",
            };
            lines.push(("render:light:place:estimate", app.tr_by_id(key).to_string(), false));
        }
    }
    lines
}

fn refusal(app: &SolveApp, notice: Option<&Notice>) -> Option<(&'static str, String, bool)> {
    match notice {
        Some(Notice::Refused(NoContact::Missed)) => Some(("render:light:place:missed", tr!(app, "render.light_place_missed").to_string(), true)),
        Some(Notice::Refused(NoContact::Grazing)) => Some(("render:light:place:grazing", tr!(app, "render.light_place_grazing").to_string(), true)),
        _ => None,
    }
}

/// The control in the light's Position section, with what a drag over the model does.
pub(super) fn control(app: &mut SolveApp, ui: &mut egui::Ui, kind: &str) {
    use crate::ui_kit::BackingTooltipExt as _;
    let on = active(app);
    let look = if on { ui_kit::Button::SmallSelected } else { ui_kit::Button::Normal };
    let response = ui_kit::button(ui, tr!(app, "render.light_place_highlight"), look);
    crate::scenario::publish_target("render:light:place-highlight", response.rect);
    if response.backing_on_hover_text(tr!(app, "render.light_place_help")).clicked() {
        toggle(app);
    }
    let Some(operation) = app.render_workspace.view.lights.place.active.as_ref().map(|a| a.operation) else { return };
    const OPERATIONS: [(PlaceOperation, &str, &str); 3] = [
        (PlaceOperation::Reflection, "render.light_place_reflection", "render.light_place_reflection_help"),
        (PlaceOperation::Normal, "render.light_place_normal", "render.light_place_normal_help"),
        (PlaceOperation::Aim, "render.light_place_target", "render.light_place_target_help"),
    ];
    let mut chosen = OPERATIONS.iter().position(|(o, _, _)| *o == operation).unwrap_or(0);
    let labels = OPERATIONS.map(|(_, label, _)| app.tr_by_id(label).to_string());
    let no_position = tr!(app, "render.light_place_no_position").to_string();
    if ui_kit::segmented(
        ui,
        &mut chosen,
        &labels.each_ref().map(String::as_str),
        ui_kit::Segments {
            compact: true,
            disabled: &[None, None, (kind == "directional").then_some(no_position.as_str())],
            targets: &["render:light:place:reflection", "render:light:place:along-normal", "render:light:place:target"],
            ..Default::default()
        },
    ) && let Some((operation, _, _)) = OPERATIONS.get(chosen)
        && let Some(active) = &mut app.render_workspace.view.lights.place.active
    {
        active.operation = *operation;
    }
    if let Some((_, _, help)) = OPERATIONS.get(chosen) {
        ui_kit::text(ui, app.tr_by_id(help), ui_kit::Text::Note(help));
    }
}

#[cfg(test)]
pub(super) fn state(app: &SolveApp) -> serde_json::Value {
    let Some(active) = &app.render_workspace.view.lights.place.active else { return serde_json::Value::Null };
    json!({
        "id": active.id,
        "gesture": active.gesture.is_some(),
        "contact": active.contact.as_ref().map(|c| <[f64; 3]>::from(c.at.point())),
        "notice": active.notice.as_ref().map(|n| format!("{n:?}")),
    })
}
