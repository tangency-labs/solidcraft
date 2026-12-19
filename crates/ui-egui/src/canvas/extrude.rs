//! Extrude's presentation adapter. Geometry references and expressions come
//! from the same dialog as the panel. Keep its exact-entry boxes, base-dot
//! mode switch and directional double click in the existing canvas pass.
mod exact;
use super::{Dialog, Kind, Pos2, Proj, SolveApp, Vec3};
use crate::extrude_face_snap::{self as faces, Stop};
use crate::extrude_fields::{self as fields, Slot};
use crate::extrude_session as session;
use crate::viewport_manipulation::{
    Index, Key, Owner, Press,
    input::{Input, Navigation, Route, Router},
};
use cad_geom::{affine, extrude, vector};
use solidcraft_engine::{Sel, doc::ObjectEnd, geom::prelude::*};
use solidcraft_manipulation::{Snap, SpanMap};
use solidcraft_ui_intent::{InstanceEpoch, Node, NodeKind, PointerPrecision};
use solidcraft_ui_kit::manipulations::Overlay;
use std::sync::Arc;

fn stop_height(app: &SolveApp, d: &Dialog, plane: &cad_values::Plane, base: Vec3) -> Option<f64> {
    match crate::dialogs::object_place(&app.session, &d.inputs, crate::dialogs::TO_OBJECT2)? {
        crate::dialogs::ObjectPlace::Point(p) => {
            Some(super::object_height(&crate::open_meshing::session_world(&app.session), ObjectEnd::To, plane, base, p))
        }
        crate::dialogs::ObjectPlace::Plane(to) => solidcraft_engine::doc::kernel::level_on_plane(plane, base, &to).ok(),
    }
}

/// Cache a picked face's exact section, not its view-dependent wall.
/// Reading all coplanar faces on every pointer sample can dwarf the preview.
pub(crate) struct DraftFace {
    source: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    body: String,
    index: usize,
    section: Option<(cad_values::Plane, Vec<cad_values::Region2>)>,
}

impl DraftFace {
    fn read(state: &Arc<solidcraft_engine::doc::ModelState>, body: &str, index: usize) -> Self {
        let section = state.body(body).and_then(|b| {
            let support = b.body.planar_face(index)?;
            let faces = solidcraft_engine::doc::kernel::planar_faces_on(&b.body, &support, b.body.tolerance().max(1e-9)).ok()?;
            let regions = faces.into_iter().find(|f| f.face == index)?.regions;
            Some((support, regions))
        });
        Self { source: Arc::downgrade(state), body: body.to_owned(), index, section }
    }
}

pub(crate) struct DraftWall {
    key: String,
    section: Option<(u64, Vec<cad_values::Region2>)>,
}

#[derive(Clone, Copy)]
struct DraftSupport {
    wall: extrude::NeutralWall,
    radii: (f64, f64),
    face_on: bool,
}

/// Match the builder's profile union. A shared seam is not a wall, and
/// selecting a hole's inner disk removes that hole from the draft limits.
/// Thin walls use the command's generated section, including open chains.
fn draft_support(app: &mut SolveApp, base: Vec3) -> Option<DraftSupport> {
    let d = app.dialog.as_ref()?;
    let items = &d.inputs.first()?.items;
    let state = crate::open_meshing::session_world(&app.session);
    let (support, mut regions) = match items.as_slice() {
        _ if matches!(d.kind, Kind::Extrude { thin: true, .. }) => {
            Slot::Taper.source(d)?;
            let (_, params) = crate::dialogs::dialog_commands(app, d).ok()?.into_iter().find(|(cmd, _)| cmd == "solid.extrude")?;
            // Distance and angle do not change the section. Avoid rebuilding
            // the offset curves on every pointer sample.
            let section = ["sketch", "profiles", "curves", "whole_curves", "thickness", "thickness2", "side"].map(|k| params.get(k));
            let key = format!("{}:{}:{section:?}", app.session.uid, app.session.revision);
            let cache = &mut app.viewport.drag_extrude.draft_wall;
            if cache.as_ref().is_none_or(|old| old.key != key) {
                *cache = Some(DraftWall { key, section: solidcraft_engine::cmd::thin_extrude_section(&app.session, &params).ok() });
            }
            let (sketch, regions) = app.viewport.drag_extrude.draft_wall.as_ref()?.section.as_ref()?;
            (super::profile_plane(app, *sketch)?, regions.iter().collect::<Vec<_>>())
        }
        [Sel::Face { body, index, .. }] => {
            let cache = &mut app.viewport.drag_extrude.draft_face;
            if cache.as_ref().is_none_or(|old| old.body != *body || old.index != *index || !std::ptr::eq(old.source.as_ptr(), Arc::as_ptr(&state))) {
                *cache = Some(DraftFace::read(&state, body, *index));
            }
            let (support, regions) = cache.as_ref()?.section.as_ref()?;
            (*support, regions.iter().collect::<Vec<_>>())
        }
        [Sel::Profile { sketch, .. }, ..] => {
            let support = super::profile_plane(app, *sketch)?;
            let sketch_state = state.sketch(*sketch)?;
            let regions = items
                .iter()
                .map(|selected| {
                    let Sel::Profile { sketch: id, index } = selected else { return None };
                    if id != sketch {
                        return None;
                    }
                    Some(&sketch_state.profiles.get(*index)?.region)
                })
                .collect::<Option<Vec<_>>>()?;
            (support, regions)
        }
        _ => return None,
    };
    let merged;
    if regions.len() > 1 {
        merged = solidcraft_engine::sketch::merge_regions(&regions.iter().copied().cloned().collect::<Vec<_>>());
        regions = merged.iter().collect();
    }
    let (right, up, back) = app.cam.basis();
    // Looking down the extrusion, every wall section can be edge-on.
    // Rank the same analytic rim from the side for the screen dial's foot.
    let (wall, face_on) = match extrude::neutral_wall(&support, base, &regions, right, back) {
        Some(wall) => (wall, false),
        None => (extrude::neutral_wall(&support, base, &regions, right, up)?, true),
    };
    let kept = match &mut app.dialog.as_mut()?.kind {
        Kind::Extrude { smart, .. } => &mut smart.taper_radii,
        Kind::Surface(crate::dialogs_surface::Surf::Extrude { .. }) => &mut app.viewport.drag_extrude.surface_radii,
        _ => return None,
    };
    let radii = super::taper_radii_kept(kept, &regions);
    (radii.0.is_finite() && radii.0 > 0. && radii.1 > 0.).then_some(DraftSupport { wall, radii, face_on })
}

/// Only independently editable sides have their own draft handle.
pub(super) fn draft_height(slot: Slot, first: f64, second: Option<f64>, linked: bool) -> Option<f64> {
    match slot {
        Slot::Taper => extrude::draft_height(first, second, linked),
        Slot::Taper2 if !linked => extrude::draft_height(second?, Some(first), false),
        _ => None,
    }
}

struct Presentation {
    index: Index,
    node: Node,
    keys: Vec<(Slot, Key)>,
    stops: Arc<Vec<Stop>>,
    primary: SpanMap,
    step: f64,
    #[cfg(test)]
    spans: Vec<(Slot, SpanMap)>,
}

fn stem(p: Pos2, a: Pos2, b: Pos2) -> bool {
    !crate::place_gizmo::drawn_at(p) && super::to_segment(p, a, b) <= super::ARROW_STEM_REACH
}

impl Presentation {
    fn new(app: &mut SolveApp, view: egui::Id, proj: Proj, instance: &InstanceEpoch, press: bool) -> Option<Self> {
        let d = app.dialog.as_ref()?;
        let (base, Some(normal)) = super::anchor(app, d)? else { return None };
        let draft = draft_support(app, base);
        let d = app.dialog.as_ref()?;
        let plane = cad_values::Plane::from_normal(base, normal)?;
        let to = super::reference_height(app, d, ObjectEnd::To, &plane, base);
        let to2 = stop_height(app, d, &plane, base);
        let (reversed, symmetric) = match &d.kind {
            Kind::Extrude { direction, all, .. } if !*all || to.is_some() || *direction < 2 => {
                (matches!(*direction, 1 | crate::dialogs::TWO_SIDES_REVERSED), *direction == 2)
            }
            Kind::Surface(crate::dialogs_surface::Surf::Extrude { direction, .. }) => (*direction == 2, *direction == 1),
            _ => return None,
        };
        let sign = if to.map_or(reversed, |v| v < 0.) { -1. } else { 1. };
        let scale = if symmetric && to.is_none() {
            d.extra
                .get("convention")
                .cloned()
                .and_then(|v| serde_json::from_value::<solidcraft_engine::doc::ExtrudeConvention>(v).ok())
                .unwrap_or(solidcraft_engine::doc::ExtrudeConvention::TotalDistance)
                .symmetric_half_distance(1.)
        } else {
            1.
        };
        let baseline = to.unwrap_or_default().abs();
        let n = normal * sign;
        let n2 = normal * solidcraft_engine::doc::second_side(sign, sign < 0., false);
        let step = super::snap_step(app.cam.half_height());
        let stops = Arc::new(if press { faces::stops(app, d, base, n) } else { Vec::new() });
        let mut spans = Vec::new();
        let mut turns = Vec::new();
        let first = if to.is_some() { Slot::ToOffset } else { Slot::Distance };
        let primary = SpanMap::new(scale, baseline)?;
        let dot = if super::base_dot_enabled(d) && crate::place_gizmo::arrow_clearance(app, d) == 0. {
            proj.to_screen(base).map(super::base_dot_area)
        } else {
            None
        };
        // Through All keeps its existing distance arrow. Only use its signed
        // reach to project and limit the taper, never as an editable Distance.
        let length = if to.is_none() && matches!(d.kind, Kind::Extrude { all: true, .. }) {
            super::through_all_span(app, d, base, Some(normal))
        } else {
            first.value(d, app).ok().and_then(|l| primary.endpoint(l))
        };
        let length2 = Slot::Distance2.value(d, app).ok();
        let both = matches!(&d.kind, Kind::Extrude { direction, .. } if crate::dialogs::two_sided(*direction));
        let linked = matches!(&d.kind, Kind::Extrude { taper2, .. } if taper2.trim().is_empty());
        let node = fields::declare_with_limits(app, d, session::revision(app), |slot| {
            let (origin, dir, offset, factor) = match slot {
                Slot::Distance => (base, n, 0., scale),
                Slot::ToOffset => (base, n, to?.abs(), 1.),
                Slot::Distance2 => (base, n2, 0., 1.),
                Slot::ToOffset2 => (base, if to2? < 0. { -normal } else { normal }, to2?.abs(), 1.),
                Slot::StartOffset => (base, normal, -slot.value(d, app).ok()?, 1.),
                Slot::Taper | Slot::Taper2 => {
                    let DraftSupport { wall, radii, face_on } = draft?;
                    // The model rejects either taper with a Through All or
                    // To Object second side. An independent first angle
                    // need not wait for an incomplete Distance 2 expression.
                    if both && Slot::Distance2.source(d).is_none() {
                        return None;
                    }
                    let second = if both && (linked || slot == Slot::Taper2) { Some(length2?) } else { length2 };
                    let height = draft_height(slot, length?, second, linked)?;
                    let (axis, l) = if slot == Slot::Taper2 || (both && linked && length?.abs() <= 1e-9) { (n2, length2?) } else { (n, length?) };
                    let [zero, turn] = if face_on {
                        // Only the presentation changes. The model still owns
                        // the signed angle, neutral rim and both end limits.
                        let (_, up, back) = app.cam.basis();
                        if slot == Slot::Taper2 { [(-up).into(), back.into()] } else { [up.into(), (-back).into()] }
                    } else {
                        wall.turn(axis, l)?
                    };
                    let (lo, hi) = super::taper_limits(radii, height);
                    turns.push((slot, zero));
                    return Some((fields::datum(wall.foot).ok()?, turn, Some((lo.to_radians(), hi.to_radians()))));
                }
            };
            let at = affine::translated_point(origin.into(), vector::scaled(dir.into(), offset));
            spans.push((slot, if slot == Slot::StartOffset { 0. } else { offset }, factor));
            Some((fields::datum(at).ok()?, dir.into(), None))
        })
        .ok()?;
        let mut index = Index::new(view, proj);
        index.add(instance, &node).ok()?;
        let key = |slot: Slot| Some(Key { instance: instance.clone(), canvas: node.id.clone(), operation: slot.operation().ok()? });
        let mut keys = Vec::new();
        #[cfg(test)]
        let mut maps = Vec::new();
        for (slot, offset, factor) in spans {
            let key = key(slot)?;
            let stops = Arc::clone(&stops);
            let map = SpanMap::new(factor, offset)?;
            #[cfg(test)]
            maps.push((slot, map));
            if index
                .span(&key, map, stem, dot.filter(|_| slot != Slot::StartOffset), move |end| {
                    if !matches!(slot, Slot::Distance | Slot::ToOffset) {
                        return None;
                    }
                    faces::nearest(&proj, base, n, end, &stops).map(|stop| stop.distance)
                })
                .is_ok()
            {
                keys.push((slot, key));
            }
        }
        for (slot, zero) in turns {
            let key = key(slot)?;
            if index.turn_zero(&key, zero).is_ok() {
                keys.push((slot, key));
            }
        }
        Some(Self {
            index,
            node,
            keys,
            stops,
            primary,
            step,
            #[cfg(test)]
            spans: maps,
        })
    }

    fn slot(&self, key: &Key) -> Option<Slot> {
        self.keys.iter().find(|(_, k)| k == key).map(|(slot, _)| *slot)
    }
}

pub(crate) struct Controls {
    view: egui::Id,
    design: u64,
    instance: InstanceEpoch,
    router: Router,
    overlay: Overlay,
    exact: Option<exact::Entry>,
    display: Presentation,
    pending: bool,
    last_arrow: Option<Key>,
    reverse: bool,
    stop: Option<Stop>,
}

impl Controls {
    fn grip(&self, slot: Slot) -> Option<Pos2> {
        if let Some(drag) = self.router.drag()
            && drag.active_key().and_then(|k| self.display.slot(k)) == Some(slot)
        {
            return drag.mark().grip();
        }
        self.display.index.marks().find(|(k, _)| self.display.slot(k) == Some(slot))?.1.grip()
    }

    fn focus(&mut self, app: &mut SolveApp, ctx: &egui::Context, slot: Slot, released: bool) {
        exact::focus(self, app, ctx, slot, released);
    }

    fn label(&self, key: &Key) -> Option<String> {
        let slot = self.display.slot(key)?;
        let NodeKind::Canvas { fallback, .. } = &self.display.node.kind else { return None };
        let NodeKind::Group { children, .. } = &fallback.kind else { return None };
        let field = children.iter().find(|f| Slot::from_field(&f.id) == Some(slot))?;
        let NodeKind::Value(v) = &field.kind else { return None };
        match v.label.as_ref()? {
            solidcraft_ui_intent::Text::User(label) => Some(label.clone()),
            _ => None,
        }
    }

    fn route(&mut self, app: &mut SolveApp, ui: &egui::Ui, surface: &egui::Response, camera: Navigation) -> Result<bool, String> {
        let sink = session::sink(app);
        let mut previous = self.router.drag().and_then(|d| d.active_key()).or_else(|| self.router.pending_key()).and_then(|k| self.display.slot(k));
        let snap = |slot| Snap::Step(if matches!(slot, Some(Slot::Taper | Slot::Taper2)) { 1f64.to_radians() } else { self.display.step });
        let input = Input { app, ui, surface, camera, sink: &sink, snap: snap(previous) };
        self.reverse = false;
        self.stop = None;
        let route = self.router.route(&self.display.index, &input, ui.ctx().cumulative_frame_nr(), |k| self.display.slot(k).is_some())?;
        let route = if matches!(route, Route::Pending) && !self.pending && self.router.pending_key().is_some() {
            session::open(app, &self.display.node)?;
            self.pending = true;
            previous = self.router.pending_key().and_then(|k| self.display.slot(k));
            self.router.finish_pending(&self.display.index, app, &session::sink(app), snap(previous), |k| self.display.slot(k).is_some())?
        } else {
            route
        };
        match route {
            Route::Pass => {
                if ui.input(|i| !i.focused || i.pointer.any_pressed() || i.pointer.any_released()) {
                    self.last_arrow = None;
                }
                return Ok(false);
            }
            Route::Pending => {}
            Route::Exact(key) => {
                self.pending = false;
                session::cancel(app);
                // The viewport reports clicks on any of its contents.
                // Reversal requires two taps on this same eligible arrow.
                let previous_arrow = self.last_arrow.take();
                if let Some(slot) = self.display.slot(&key) {
                    if matches!(slot, Slot::Distance | Slot::ToOffset) {
                        self.reverse = previous_arrow.as_ref() == Some(&key) && surface.double_clicked_by(egui::PointerButton::Primary);
                        if !self.reverse {
                            self.last_arrow = Some(key);
                        }
                    }
                    self.focus(app, ui.ctx(), slot, true);
                }
            }
            Route::Choose(choices) => {
                self.last_arrow = None;
                let press = Press { view: self.view, point: choices.point, owner: Owner::Primary, precision: choices.precision };
                let marks = choices
                    .marks
                    .into_iter()
                    .map(|k| self.label(&k).map(|name| (k, name)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("missing field label")?;
                let held = crate::tool_modifiers::Held::from_modifiers(ui.input(|i| i.modifiers));
                crate::select_other::open_handles(
                    app,
                    press,
                    held,
                    session::revision(app),
                    marks,
                    (choices.model, choices.total),
                    crate::select_other::HandleActions { available, activate },
                );
            }
            Route::Cancelled => {
                self.last_arrow = None;
                if self.pending || previous.is_some() {
                    session::cancel(app);
                }
                self.pending = false;
            }
            Route::Live(value) | Route::Commit(value) => {
                self.last_arrow = None;
                self.pending = false;
                let active =
                    previous.or_else(|| self.router.drag()?.active_key().and_then(|k| self.display.slot(k))).ok_or("lost Extrude operation")?;
                let release = self.router.drag().is_none();
                let free = crate::tool_modifiers::manipulator_free();
                if !free
                    && matches!(active, Slot::Distance | Slot::ToOffset)
                    && let solidcraft_ui_intent::manipulation::Candidate::Span(n) = value
                {
                    let end = self.display.primary.endpoint(n).ok_or("invalid endpoint")?;
                    self.stop = self.display.stops.iter().find(|s| (s.distance - end).abs() < 1e-9).cloned();
                }
                let step = (!free && self.stop.is_none() && !matches!(active, Slot::ToOffset | Slot::ToOffset2)).then_some(self.display.step);
                session::flush(app, step)?;
                if !self.router.has_next_press() {
                    self.focus(app, ui.ctx(), active, release);
                }
                crate::tool_modifiers::set_manipulator_dragging(!release);
            }
        }
        Ok(true)
    }
}

/// A painted arrow is not empty canvas. Check the last displayed frame
/// before navigation assigns Ctrl+primary to orbit instead of free drag.
pub(crate) fn hit(app: &SolveApp, view: egui::Id, point: Pos2, precision: PointerPrecision) -> bool {
    let Some(c) = app.viewport.drag_extrude.controls.as_ref() else { return false };
    let press = Press { view, point, owner: Owner::Primary, precision };
    current_view(app, c, view) && !c.display.index.hits(press, |k| c.display.slot(k).is_some()).is_empty()
}

fn current_view(app: &SolveApp, c: &Controls, view: egui::Id) -> bool {
    c.view == view
        && c.design == crate::view_windows::focused_view(app)
        && c.design == app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
        && session::instance(app).as_ref() == Some(&c.instance)
        && !app.viewport.card
        && crate::view_windows::shows_tool(app)
        && app.applying.is_none()
}

/// The popup can outlive the gesture that produced it. Its keys must
/// still hit painted controls in the same design, view and dialog epoch.
pub(crate) fn available(app: &SolveApp, press: Press, revision: u64, key: &Key) -> bool {
    let Some(c) = app.viewport.drag_extrude.controls.as_ref() else { return false };
    let Some(rect) = app.viewport.rect else { return false };
    current_view(app, c, press.view)
        && c.instance == key.instance
        && session::revision(app) == revision
        && !c.pending
        && c.router.drag().is_none()
        && !crate::shell::covered(app, press.point)
        && !crate::canvas::owns_pointer(app, &crate::viewport::projection(app, rect), press.point)
        && c.display.index.hits(press, |k| c.display.slot(k).is_some()).contains(&key)
}

pub(crate) fn activate(app: &mut SolveApp, ctx: &egui::Context, press: Press, revision: u64, key: &Key) {
    if !available(app, press, revision, key) {
        return;
    }
    let Some(mut c) = app.viewport.drag_extrude.controls.take() else { return };
    if let Some(slot) = c.display.slot(key) {
        c.focus(app, ctx, slot, true);
        ctx.request_repaint();
    }
    app.viewport.drag_extrude.controls = Some(c);
}

pub(crate) fn editing(app: &SolveApp, d: &Dialog) -> bool {
    app.viewport.drag_extrude.controls.as_ref().is_some_and(|s| s.instance.instance == d.opened && s.exact.as_ref().is_some_and(|e| e.dirty(d)))
}

/// Consume the tool's existing Cancel action only while the direct pull,
/// pending press or captured operation owns it. The next Cancel belongs
/// to the open dialog as usual.
pub(crate) fn cancel_gesture(app: &mut SolveApp) -> bool {
    if crate::drag_extrude::started(app) {
        crate::drag_extrude::end(app, false);
        app.viewport.drag_extrude.controls = None;
    } else {
        let Some(mut controls) = app.viewport.drag_extrude.controls.take() else { return false };
        if !controls.pending && controls.router.drag().is_none() && !controls.router.has_next_press() {
            controls.last_arrow = None;
            let consumed = controls.exact.take().is_some();
            app.viewport.drag_extrude.controls = Some(controls);
            return consumed;
        }
        let _ = controls.router.cancel();
        session::cancel(app);
    }
    faces::set(None);
    crate::tool_modifiers::set_manipulator_dragging(false);
    true
}

/// Painting a sibling pane is harmless. Only losing the captured view's
/// focus invalidates its gesture, even if the router never gets another sample.
pub(crate) fn cancel_unfocused(app: &mut SolveApp, focused: u64) {
    if app
        .viewport
        .drag_extrude
        .controls
        .as_ref()
        .is_some_and(|s| s.design != focused && (s.pending || s.router.drag().is_some() || s.router.has_next_press()))
    {
        cancel_gesture(app);
    }
}

/// Invoked between the host's snap wake-up and Select Other. Return true
/// only for the frames already owned by a manipulation.
pub(crate) fn route(app: &mut SolveApp, ui: &egui::Ui, surface: &egui::Response, proj: &Proj, camera: Navigation, pressed: bool) -> bool {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    let focused = crate::view_windows::focused_view(app);
    if crate::view_windows::shows_tool(app) {
        cancel_unfocused(app, focused);
    }
    if app.viewport.card || !crate::view_windows::shows_tool(app) || design != focused {
        return false;
    }
    let view = surface.id;
    let mut state = app.viewport.drag_extrude.controls.take();
    let current = session::instance(app);
    if state.as_ref().is_some_and(|s| Some(&s.instance) != current.as_ref() || s.view != view || s.design != design || app.applying.is_some())
        && let Some(mut old) = state.take()
        && (old.pending || old.router.drag().is_some())
    {
        let _ = old.router.cancel();
        session::cancel(app);
    }
    let Some(instance) = current else { return false };
    if app.applying.is_some() || crate::drag_extrude::started(app) {
        return false;
    }
    if !state.as_ref().is_some_and(|s| s.pending || s.router.drag().is_some()) {
        // Through All becomes Distance on the first motion. Keep the
        // original arrow's capture through release, even though Distance
        // now has a shared presentation.
        if ["sc_manipulator", "sc_manipulator2"].into_iter().any(|name| {
            let id = egui::Id::unique(name);
            crate::motion::primary_dragging(ui.ctx(), id) || ui.ctx().drag_stopped_id() == Some(id)
        }) {
            return false;
        }
        let Some(display) = Presentation::new(app, view, *proj, &instance, pressed || state.as_ref().is_some_and(|s| s.router.has_next_press()))
        else {
            return false;
        };
        let mut router = Router::new(view, design);
        let (overlay, exact, last_arrow) = state
            .map(|s| {
                if s.router.has_next_press() {
                    router = s.router;
                }
                (s.overlay, s.exact, s.last_arrow)
            })
            .unwrap_or_default();
        state = Some(Controls { view, design, instance, router, overlay, exact, display, pending: false, last_arrow, reverse: false, stop: None });
    }
    let Some(mut controls) = state else { return false };
    if pressed
        && surface.is_pointer_button_down_on()
        && controls.exact.as_ref().is_some_and(|e| app.dialog.as_ref().is_some_and(|d| e.dirty(d)))
        && let Some(point) = crate::viewport_manipulation::input::primary_press(ui)
    {
        let press = Press { view, point, owner: Owner::Primary, precision: crate::viewport_manipulation::input::press_precision(app, ui, point) };
        if !crate::shell::covered(app, point)
            && !crate::canvas::owns_pointer(app, proj, point)
            && !controls.display.index.hits(press, |_| true).is_empty()
        {
            if !controls.settle_exact(app) {
                app.viewport.drag_extrude.controls = Some(controls);
                return true;
            }
            // The previous expression advanced the session revision.
            let Some(display) = Presentation::new(app, view, *proj, &controls.instance, true) else { return true };
            controls.display = display;
        }
    }
    // A grip press, like a press in the panel, may transfer keyboard
    // ownership from this tool's own expression field.
    if pressed
        && surface.is_pointer_button_down_on()
        && let Some(point) = ui.input(|i| i.pointer.press_origin())
        && let Some(id) = crate::ui_kit::focused_value_field(ui.ctx())
        && (id == egui::Id::unique("sc_canvas_value")
            || id == egui::Id::unique("sc_canvas_value2")
            || app.dialog.as_ref().and_then(Dialog::value_focus) == Some(id))
    {
        let press = Press { view, point, owner: Owner::Primary, precision: crate::viewport_manipulation::input::press_precision(app, ui, point) };
        if !controls.display.index.hits(press, |_| true).is_empty() {
            ui.ctx().memory_mut(|m| m.surrender_focus(id));
        }
    }
    let result = controls.route(app, ui, surface, camera);
    if let Ok(used) = result {
        if used && !controls.pending && controls.router.drag().is_none() {
            if let Some(display) = Presentation::new(app, view, *proj, &controls.instance, false) {
                controls.display = display;
            }
            controls.stop = None;
        }
        app.viewport.drag_extrude.controls = Some(controls);
        used
    } else {
        let _ = controls.router.cancel();
        session::cancel(app);
        true
    }
}

pub(super) fn grip(app: &SolveApp, slot: Slot) -> Option<Pos2> {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    app.viewport.drag_extrude.controls.as_ref().filter(|s| s.design == design && super::TOOL_WINDOW.get())?.grip(slot)
}

pub(super) fn stop(app: &SolveApp) -> Option<Stop> {
    app.viewport.drag_extrude.controls.as_ref()?.stop.clone()
}

pub(super) fn reverse(app: &SolveApp) -> bool {
    app.viewport.drag_extrude.controls.as_ref().is_some_and(|s| s.reverse)
}

// A sibling owns no edit state. Reproject only the one-sided taper
// from this view, without registering any hit target or exact editor.
pub(crate) fn sibling_taper(app: &mut SolveApp, view: egui::Id, proj: Proj) -> Option<solidcraft_ui_kit::manipulations::Mark> {
    if !matches!(app.dialog.as_ref()?.kind, Kind::Extrude { direction: 0 | 1, .. }) {
        return None;
    }
    let instance = session::instance(app)?;
    let display = Presentation::new(app, view, proj, &instance, false)?;
    display.index.marks().find(|(k, _)| display.slot(k) == Some(Slot::Taper)).map(|(_, m)| m.clone())
}

pub(super) fn paint(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if !super::TOOL_WINDOW.get() || design != crate::view_windows::focused_view(app) {
        if !app.viewport.card
            && let Some(mark) = sibling_taper(app, ui.scope_id(), *proj)
        {
            mark.paint(&painter.with_clip_rect(proj.rect), false, None);
        }
        return;
    }
    let Some(mut controls) = app.viewport.drag_extrude.controls.take() else { return };
    if session::instance(app).as_ref() != Some(&controls.instance)
        || controls.design != app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
    {
        app.viewport.drag_extrude.controls = Some(controls);
        return;
    }
    let index = &controls.display.index;
    let hovered = ui.input(|i| i.pointer.hover_pos()).and_then(|point| {
        let press = Press { view: controls.view, point, owner: Owner::Primary, precision: PointerPrecision::Fine };
        index.hits(press, |_| true).into_iter().next()
    });
    let drag = controls.router.drag();
    index.paint(painter, crate::select_other::hovered_handle(app).or(hovered), drag);
    if let Some(stop) = &controls.stop {
        faces::outline(app, painter, proj, stop);
        faces::set(Some(stop.clone()));
    }
    for (slot, name) in [(Slot::Distance, "arrow"), (Slot::ToOffset, "arrow"), (Slot::Distance2, "arrow2"), (Slot::Taper, "taper")] {
        if let Some(p) = controls.grip(slot) {
            crate::scenario::publish_handle(name, p);
        }
    }
    let hovered = hovered.cloned();
    exact::show(app, ui, &mut controls, hovered);
    app.viewport.drag_extrude.controls = Some(controls);
}

/// Build the production projection, including the symmetric endpoint scale
/// and extent reference. Device and viewport routing have separate tests.
#[cfg(test)]
pub(crate) fn replay_canvas(app: &mut SolveApp, slot: Slot) -> (Node, SpanMap) {
    let instance = session::instance(app).unwrap();
    let proj = crate::viewport::projection(app, app.viewport.rect.unwrap());
    let display = Presentation::new(app, egui::Id::unique("extrude_replay"), proj, &instance, false).unwrap();
    // Use the same endpoint grid as the presenter even for a secondary
    // extent. Turns have no span grid and never consume the map.
    let map = match slot {
        Slot::Taper | Slot::Taper2 => SpanMap::new(1., 0.).unwrap(),
        _ => display.spans.iter().find(|(s, _)| *s == slot).unwrap().1,
    };
    (display.node, map)
}
