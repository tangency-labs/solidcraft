//! Camera navigation shared by every page that shows the model through a camera: the modelling
//! viewport and the Render preview today, and any future canvas (a 2D drawing or flat pattern
//! page calls it with orbit off, so pan and zoom still follow the user's bindings).
//!
//! One entry point, [`handle`], reads a frame's pointer, wheel, trackpad and modifier input over a
//! view and moves `app.cam` the way Preferences › Navigation says: the navigation preset (Fusion,
//! SolidWorks, Blender, Touchpad…), Orbit around, zoom to the cursor, the middle double-click and
//! orbit snapping. The 3D mouse's motion goes through [`device`] too, with the page's
//! [`NavCaps`], and so does a device app's over the navigation bridge, read as a 3D mouse. The view keys and the navigators act on `app.cam` independently of the page. New
//! canvases must call `navigation::handle` rather than reading drags or the wheel themselves;
//! `hand_rolled_camera_input_is_rejected` fails when they do.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::{Pos2, Rect, pos2, vec2};
use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::points::{centroid_and_mean_radius, point_displacement, point_distance};
use solidcraft_viewport::Camera;

use crate::SolveApp;
use crate::prefs::{OrbitAround, model_point_under, pivot_under};
use crate::space_mouse::Motion;
use crate::viewport::{NavMode, axis_rect, boxes_in_view, nearest_quarter_turn, pick, projection};

#[cfg(test)]
#[path = "navigation_motion_tests.rs"]
mod motion_tests;

/// What a page's camera may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavCaps {
    /// Orbit (and continuous orbit) is allowed; off for flat 2D pages, where pan and zoom remain.
    pub orbit: bool,
    /// What is under the pointer can be picked or dragged, so presses on it don't navigate the
    /// way presses on empty space do (OpenSCAD's left drag, Ctrl+left orbit).
    pub pick: bool,
}

impl NavCaps {
    /// The modelling viewport.
    pub const MODEL: NavCaps = NavCaps { orbit: true, pick: true };
    /// The Render workspace's product preview: shared navigation and product picking.
    pub const RENDER: NavCaps = NavCaps { orbit: true, pick: true };

    /// Whether the navigation bar shows `slot` on a page with these caps.
    pub fn shows(self, slot: &crate::navigation_bar::Slot) -> bool {
        slot.available(self.orbit, self.pick)
    }
}

/// A flat dialog can be open over a drawing. Only the sheet itself remaps a middle orbit drag.
pub(crate) enum NavCanvas {
    View(NavCaps),
    DrawingSheet,
}

impl From<NavCaps> for NavCanvas {
    fn from(caps: NavCaps) -> Self {
        Self::View(caps)
    }
}

/// Supplies the scroll phases browsers omit, before the shared navigation sees input.
pub struct WebWheelGestures {
    last_scroll: Option<f64>,
    /// A bare vertical point delta of `WHEEL_STEP_MIN` or more is a wheel notch, not a swipe.
    wheel_steps: bool,
}

impl Default for WebWheelGestures {
    fn default() -> Self {
        Self { last_scroll: None, wheel_steps: true }
    }
}

impl WebWheelGestures {
    /// Bracket point-mode swipes and return the delay until their idle timeout.
    ///
    /// Browsers expose no device identity. A bare vertical delta of at least
    /// `WHEEL_STEP_MIN` points is a wheel notch (browsers report about 100 points per notch,
    /// scaled by page zoom and display scaling); smaller point deltas and horizontal input
    /// start a swipe. Once started, larger deltas and momentum belong to that swipe too.
    /// `Always zoom` also treats a bare vertical step of any size as a wheel step, so a
    /// smooth-scrolling mouse wheel zooms; Shift and the navigation modifiers still pan. The other
    /// two choices route as before (`wheel_hint` only asks whether to offer `Always zoom`).
    pub fn update(&mut self, raw: &mut egui::RawInput, now: f64, mode: crate::prefs::BrowserScrollWheel) -> Option<std::time::Duration> {
        use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, Vec2};
        const IDLE: f64 = 0.1;
        const WHEEL_STEP_MIN: f32 = 40.0;
        let phase_event = |phase| Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: MouseWheelUnit::Point,
            delta: Vec2::ZERO,
            modifiers: Modifiers::NONE,
            phase,
        };
        let valid_time = now.is_finite() && now >= 0.0;
        let events = std::mem::take(&mut raw.events);
        if self.last_scroll.is_some_and(|last| !valid_time || now < last || now - last >= IDLE) {
            raw.events.push(phase_event(TouchPhase::End));
            self.last_scroll = None;
        }
        for event in events {
            match &event {
                Event::MouseWheel { unit, delta, modifiers, .. } => {
                    let point = *unit == MouseWheelUnit::Point;
                    let valid_delta = delta.is_finite() && *delta != Vec2::ZERO;
                    let always_zoom = mode == crate::prefs::BrowserScrollWheel::AlwaysZoom && *modifiers == Modifiers::NONE;
                    let step = delta.x == 0.0 && (always_zoom || (self.wheel_steps && delta.y.abs() >= WHEEL_STEP_MIN));
                    let swipe = valid_time && point && valid_delta && !modifiers.ctrl && (self.last_scroll.is_some() || !step);
                    if swipe {
                        if self.last_scroll.is_none() {
                            raw.events.push(phase_event(TouchPhase::Start));
                        }
                        self.last_scroll = Some(now);
                    } else if self.last_scroll.take().is_some() {
                        raw.events.push(phase_event(TouchPhase::End));
                    }
                }
                // eframe converts browser pinch Ctrl+wheel to Zoom before the hook.
                Event::Zoom(_) if self.last_scroll.take().is_some() => {
                    raw.events.push(phase_event(TouchPhase::End));
                }
                _ => {}
            }
            raw.events.push(event);
        }
        self.last_scroll.and_then(|last| std::time::Duration::try_from_secs_f64((IDLE - (now - last)).clamp(0.0, IDLE)).ok())
    }

    /// Windows touchpad (winit sends pixels only for it): every point delta is a swipe, with no wheel-notch guess.
    pub fn every_point_swipes() -> Self {
        Self { wheel_steps: false, ..Self::default() }
    }
}

/// Raw wheel/trackpad input for one frame, split by source.
///
/// Mouse wheels report lines or pages; trackpads report points. Trackpad
/// scrolls arrive bracketed (`Start` … `Move` … `End`, momentum included)
/// while mouse wheels send bare `Move` events, so phases tell them apart.
pub(crate) struct RawWheel {
    /// Vertical mouse-wheel input in points (zooms).
    zoom: f32,
    /// Trackpad point input, routed like the wheel (zooms when panning is off).
    point_zoom: f32,
    /// Vertical scroll with the chosen modifier alone (always zooms).
    modifier_zoom: f32,
    /// Modifier input was consumed, including horizontal-only or zero-sum scroll.
    modifier_scroll: bool,
    /// Bracketed bare vertical scroll was routed to zoom under `Always zoom`.
    bracketed_zoom: bool,
    /// Bracketed two-finger scroll in points (pans when panning is on).
    pan: egui::Vec2,
    shift_pan: egui::Vec2,
    /// Bare horizontal input in points (thumb wheel: always pans sideways).
    mouse_pan: egui::Vec2,
}

/// Route wheel points to the vertical axis, matching egui's scroll modifiers.
pub(crate) fn route_wheel_vertical(points: egui::Vec2, modifiers: egui::Modifiers, options: egui::InputOptions) -> f32 {
    let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
    let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
    if horizontal && !vertical {
        0.0
    } else if vertical && !horizontal {
        points.x + points.y
    } else {
        points.y
    }
}

/// The inertia macOS sends once the fingers lift (#7327): its own scroll bracket, starting as the
/// fingers' bracket ends, with the modifiers held at the time. It coasts in the mode the fingers
/// had; when the modifiers change it ends, so the rest never orbits a pan or pans an orbit.
/// Fingers that touch during a coast end it and start a new swipe, so a bracket that follows a
/// coast is never one. Browsers keep the inertia inside the swipe's bracket ([`WebWheelGestures`]),
/// so there are no coasts on the web.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TrackpadCoast {
    /// Whether the current bracket's last move orbited (Shift) rather than panned.
    last_orbit: Option<bool>,
    /// The current bracket is a coast, keeping this mode (orbit or not).
    keeps: Option<bool>,
    /// The coast's mode changed: the rest of its moves are dropped.
    stopped: bool,
    /// The swipe has moved sideways or with a key held, so `Always zoom` leaves the rest of it,
    /// exactly vertical moves too, to panning or orbiting.
    pans: bool,
    /// When the last swipe of the fingers ended, whether its last move orbited, and its `pans`.
    lifted: Option<(f64, bool, bool)>,
}

impl TrackpadCoast {
    /// A coast starts at most this long (seconds) after the fingers lift; macOS sends it at once.
    const GAP: f64 = 0.1;

    fn start(&mut self, now: f64) {
        let lifted = self.lifted.take().filter(|(at, ..)| !cfg!(target_arch = "wasm32") && now >= *at && now - *at <= Self::GAP);
        *self = TrackpadCoast { keeps: lifted.map(|(_, orbit, _)| orbit), pans: lifted.is_some_and(|(.., pans)| pans), ..Default::default() };
    }

    fn end(&mut self, now: f64) {
        let lifted = if self.keeps.is_none() { self.last_orbit.map(|orbit| (now, orbit, self.pans)) } else { None };
        *self = TrackpadCoast { lifted, ..Default::default() };
    }

    /// Whether a move in this mode still counts.
    fn moves(&mut self, orbit: bool) -> bool {
        self.last_orbit = Some(orbit);
        self.stopped |= self.keeps.is_some_and(|keeps| keeps != orbit);
        !self.stopped
    }
}

/// The bracketed scroll gesture as it stood before the events of one pass (`window`, `pass`):
/// two camera views drawn in one pass, as the model view and the Endplate Connector's sketch,
/// read the same events, and each must start from the same gesture, or the second finds it
/// ended by the first and takes the swipe's last moves for a mouse's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GestureStart {
    window: egui::ViewportId,
    pass: u64,
    gesture: bool,
    bracketed: bool,
    coast: TrackpadCoast,
}

/// Put the gesture back as this pass began, or note it for the views still to come.
fn gesture_at_pass_start(app: &mut SolveApp, ctx: &egui::Context) {
    let (window, pass) = (ctx.viewport_id(), ctx.cumulative_pass_nr());
    let v = &mut app.viewport;
    match v.trackpad_start {
        Some(s) if s.window == window && s.pass == pass => {
            (v.trackpad_gesture, v.trackpad_gesture_bracketed, v.trackpad_coast) = (s.gesture, s.bracketed, s.coast);
        }
        _ => {
            let (gesture, bracketed, coast) = (v.trackpad_gesture, v.trackpad_gesture_bracketed, v.trackpad_coast);
            v.trackpad_start = Some(GestureStart { window, pass, gesture, bracketed, coast });
        }
    }
}

/// Match egui's wheel units and modifier routing, without its temporal smoothing.
///
/// `gesture` tracks an ongoing bracketed trackpad scroll (`Start` … `End`):
/// moves inside one pan, bare `Move` input is a mouse (vertical zooms,
/// horizontal pans). Only point input brackets; line/page input always zooms.
/// With `scroll` telling the two gestures apart (Shift + two fingers orbits in
/// Fusion, bare two fingers orbit in Blender), `coast` ends the inertia when
/// the modifiers change. `level_key` (#29141) is held beside the gesture's own modifier, not
/// instead of it: Shift + Alt + two fingers still orbits in Fusion when Alt keeps the view level.
pub(crate) fn immediate_wheel(
    input: &egui::InputState,
    options: egui::InputOptions,
    page_height: f32,
    gesture: &mut bool,
    bracketed: &mut bool,
    coast: &mut TrackpadCoast,
    scroll: crate::prefs::TrackpadScroll,
    zoom_modifier: Option<egui::Modifiers>,
    level_key: crate::prefs::FreeOrbitKey,
    always_zoom: bool,
) -> RawWheel {
    let mut out = RawWheel {
        zoom: 0.0,
        point_zoom: 0.0,
        modifier_zoom: 0.0,
        modifier_scroll: false,
        bracketed_zoom: false,
        pan: egui::Vec2::ZERO,
        shift_pan: egui::Vec2::ZERO,
        mouse_pan: egui::Vec2::ZERO,
    };
    for event in &input.events {
        let egui::Event::MouseWheel { unit, delta, modifiers, phase, source, .. } = event else { continue };
        let modifier_zoom = claims_scroll(*modifiers, zoom_modifier);
        // A gesture always ends, whatever keys are down by then (#16460).
        let closes = matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel);
        if !modifier_zoom && !closes && modifiers.matches_any(options.zoom_modifier) {
            continue;
        }
        out.modifier_scroll |= modifier_zoom;
        let point = matches!(unit, egui::MouseWheelUnit::Point);
        match phase {
            egui::TouchPhase::Start => {
                if point {
                    if !*gesture {
                        coast.start(input.time);
                    }
                    *gesture = true;
                }
                // The platform opened a bracket around the gesture, which lasts until its
                // End or Cancel (#2130). Only a finger's scroll opens one: a mouse wheel
                // never sends an End, so it keeps the timeout recovery below.
                *bracketed = point;
                continue;
            }
            egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                if point {
                    if *gesture {
                        coast.end(input.time);
                    }
                    *gesture = false;
                }
                // The bracket closed: the gesture is over.
                *bracketed = false;
                continue;
            }
            egui::TouchPhase::Move if !point => {
                // Lines or pages come from a wheel, which never sends an End: a finger's
                // gesture is over, and a bracket a wheel's pixel scroll opened is closed with
                // it, so the view stops counting as moving and clicks pick again (#17871).
                if *gesture {
                    coast.end(input.time);
                }
                *gesture = false;
                *bracketed = false;
            }
            egui::TouchPhase::Move => {
                if point && matches!(source, egui::MouseWheelSource::Trackpad) {
                    // A finger keeps its bracket open between the moves: the fingers rest
                    // on the pad and the platform says nothing until they lift again.
                    *bracketed = true;
                }
            }
        }
        let points = wheel_points(*unit, *delta, options, page_height);
        if !points.is_finite() {
            continue;
        }
        if modifier_zoom {
            out.modifier_zoom += points.y;
            continue;
        }
        let own = level_key.released(*modifiers);
        let shift = own.shift && !own.ctrl && !own.command && !own.alt;
        // The gesture the preset gives this scroll: orbiting or panning.
        let orbit = scroll.orbits(shift);
        if point && *gesture && !coast.moves(orbit) && scroll.modes_differ() {
            continue;
        }
        // `Always zoom` routes bare vertical point moves to zoom even when the platform brackets
        // them like a trackpad swipe, e.g. macOS smooth-scrolling wheels (#20825).
        if always_zoom && point && *gesture && !coast.pans && *modifiers == egui::Modifiers::NONE && points.x == 0.0 {
            out.zoom += route_wheel_vertical(points, *modifiers, options);
            out.bracketed_zoom = true;
            continue;
        }
        if point && *gesture {
            coast.pans = true;
            if shift {
                if points.is_finite() {
                    out.shift_pan += points.clamp(vec2(-1e4, -1e4), vec2(1e4, 1e4));
                }
            } else {
                out.pan += points;
            }
            // Legacy path only (ignored while panning is on).
            out.point_zoom += route_wheel_vertical(points, *modifiers, options);
        } else if point {
            // Bare moves are a mouse: vertical zooms, horizontal pans sideways.
            // A wheel needs the opposite sign of fingers for the same motion.
            out.zoom += route_wheel_vertical(points, *modifiers, options);
            out.mouse_pan += egui::vec2(-points.x, 0.0);
        } else {
            out.zoom += route_wheel_vertical(points, *modifiers, options);
        }
    }
    out
}

/// A wheel event's movement in points, in egui's units: lines at its line scroll speed, pages at
/// `page_height`.
fn wheel_points(unit: egui::MouseWheelUnit, delta: egui::Vec2, options: egui::InputOptions, page_height: f32) -> egui::Vec2 {
    match unit {
        egui::MouseWheelUnit::Point => delta,
        egui::MouseWheelUnit::Line => delta * options.line_scroll_speed,
        egui::MouseWheelUnit::Page => delta * page_height,
    }
}

/// Whether the chosen trackpad zoom modifier (Preferences › Navigation, #8322) claims a wheel
/// event: that key held alone. egui aliases Ctrl/Command on Windows/Linux; macOS can hold both.
pub(crate) fn claims_scroll(modifiers: egui::Modifiers, zoom_modifier: Option<egui::Modifiers>) -> bool {
    zoom_modifier.is_some_and(|chosen| modifiers.matches_exact(chosen) && !(modifiers.mac_cmd && modifiers.ctrl))
}

/// How long a twist may pause, in seconds, before it has ended and its cursor pivot is let go.
const TWIST_PAUSE: f64 = 0.25;

/// The trackpad's two-finger rotation this frame in radians, counter-clockwise positive (egui's
/// `Event::Rotate` counts clockwise). Events that carry a non-finite angle are ignored.
pub(crate) fn twist_radians(input: &egui::InputState) -> f64 {
    input
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::Rotate(r) if r.is_finite() => Some(-f64::from(*r)),
            _ => None,
        })
        .sum()
}

/// Turn the view about the world's up axis (Z, or Y in a Y-up design) by `radians`, through the
/// centre that Orbit around names: the view's centre, the world origin, or the model point under
/// the cursor, chosen when the twist begins. A counter-clockwise twist turns the model
/// counter-clockwise as seen from above, so the model follows the fingers. Pitch and roll stay
/// as they are. With "Roll about the line of sight" on (`trackpad_twist_rolls`, #22691) the view
/// rolls instead, about the line of sight through that centre: the picture turns the way the
/// fingers do, whichever way the view looks, and heading and pitch stay.
pub(crate) fn twist_turn(app: &mut SolveApp, rect: Rect, radians: f64, hover: Option<Pos2>) {
    let rolls = app.preferences.navigation.trackpad_twist_rolls;
    twist_turn_styled(app, rect, radians, hover, rolls);
}

fn twist_turn_styled(app: &mut SolveApp, rect: Rect, radians: f64, hover: Option<Pos2>, rolls: bool) {
    if !radians.is_finite() {
        return;
    }
    let selected = app.viewport.selection_preview_centre.or_else(|| selection_pivot(app));
    let pivot = match app.preferences.navigation.orbit_around {
        _ if selected.is_some() => selected,
        OrbitAround::ViewCentre => None,
        OrbitAround::Origin => Some(Vec3::ZERO),
        OrbitAround::Cursor => Some(match app.viewport.twist_pivot {
            Some(p) => p,
            None => {
                let p = pivot_under(app, &projection(app, rect), hover.unwrap_or(rect.center()));
                app.viewport.twist_pivot = Some(p);
                p
            }
        }),
    };
    let keep = pivot.map(|p| (p, app.cam.frame_coords(p)));
    if rolls {
        // `roll_by` turns the picture clockwise for a positive angle; the twist counts
        // counter-clockwise.
        app.cam.roll_by(-radians);
    } else {
        app.cam.yaw = (app.cam.yaw + radians) % std::f64::consts::TAU;
    }
    if let Some((p, coords)) = keep {
        app.cam.place(p, coords);
    }
}

/// Combined pinch-to-zoom factor for one frame (1 = no pinch input).
///
/// Some input paths deliver pinch as a zoom-modified wheel instead of `Event::Zoom`.
/// Read the raw movement that [`immediate_wheel`] leaves to the zoom modifier, without
/// replaying egui's smoothed zoom delta on later frames. Gesture boundaries carry no movement.
pub(crate) fn pinch_factor(input: &egui::InputState, options: egui::InputOptions, page_height: f32, zoom_modifier: Option<egui::Modifiers>) -> f32 {
    let mut factor = 1.0;
    for event in &input.events {
        match event {
            egui::Event::Zoom(f) => {
                if f.is_finite() && *f > 0.0 {
                    factor *= f;
                }
            }
            // A wheel the chosen zoom modifier already turns into zoom is not also a pinch.
            egui::Event::MouseWheel { unit, delta, modifiers, phase: egui::TouchPhase::Move, .. }
                if modifiers.matches_any(options.zoom_modifier) && !claims_scroll(*modifiers, zoom_modifier) =>
            {
                let points = wheel_points(*unit, *delta, options, page_height);
                let f = (options.scroll_zoom_speed * (points.x + points.y)).det_exp();
                if f.is_finite() && f > 0.0 {
                    factor *= f;
                }
            }
            _ => {}
        }
    }
    factor
}

/// The wheel and pinch of this frame for a widget that zooms and moves along one axis itself (a
/// range track), claimed so that nothing under it moves as well: the wheel's vertical points
/// (zoom), its sideways points (the content moves by them) and the pinch factor. Units and
/// modifier routing are egui's, as for the camera.
pub(crate) fn axis_wheel(ctx: &egui::Context, page_height: f32) -> (f32, f32, f32) {
    let options = ctx.options(|o| o.input_options);
    let (zoom, sideways, pinch) = ctx.input(|i| {
        let (mut zoom, mut sideways) = (0.0, 0.0);
        for event in &i.events {
            let egui::Event::MouseWheel { unit, delta, modifiers, phase, .. } = event else { continue };
            if *phase != egui::TouchPhase::Move || modifiers.matches_any(options.zoom_modifier) {
                continue;
            }
            let points = wheel_points(*unit, *delta, options, page_height);
            let up = route_wheel_vertical(points, *modifiers, options);
            zoom += up;
            sideways += if up == 0.0 { points.x + points.y } else { points.x };
        }
        // A zoom-modified wheel, skipped above, zooms the track once, as a pinch: no chosen
        // trackpad modifier turns it into anything else here.
        (zoom, sideways, pinch_factor(i, options, page_height, None))
    });
    let (zoom, sideways) = (if zoom.is_finite() { zoom } else { 0.0 }, if sideways.is_finite() { sideways } else { 0.0 });
    if zoom != 0.0 || sideways != 0.0 || pinch != 1.0 {
        claim_wheel(ctx);
    }
    (zoom, sideways, pinch)
}

/// Whether a tool has a matching vertical wheel event, without consuming camera input.
pub(crate) fn modifier_wheel_pending(ctx: &egui::Context, matches: impl Fn(egui::Modifiers) -> bool) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
        egui::Event::MouseWheel { delta, modifiers, phase: egui::TouchPhase::Move, .. }
            if delta.y.is_finite() && delta.y != 0.0 && matches(*modifiers))
        })
    })
}

/// A tool's modifier wheel in line-sized notches, consumed before camera navigation.
/// Keep unrelated wheel events and gesture boundaries available to their existing owners.
pub(crate) fn modifier_wheel(ctx: &egui::Context, page_height: f32, matches: impl Fn(egui::Modifiers) -> bool) -> f64 {
    let options = ctx.options(|o| o.input_options);
    let mut notches = 0.0_f64;
    let mut consumed = false;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::MouseWheel { unit, delta, modifiers, phase: egui::TouchPhase::Move, .. } = event else { return true };
            if !matches(*modifiers) || !delta.y.is_finite() || delta.y == 0.0 {
                return true;
            }
            let points = wheel_points(*unit, *delta, options, page_height).y;
            if !points.is_finite() {
                return true;
            }
            notches += f64::from(points) / f64::from(options.line_scroll_speed.max(1.0));
            consumed = true;
            false
        });
        if consumed {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
        }
    });
    if notches.is_finite() { notches.clamp(-10000.0, 10000.0) } else { 0.0 }
}

/// Give this frame's wheel to the widget under the pointer that uses it itself (a value field
/// stepping its number, `value_step`): no scroll area or camera under it moves as well. A
/// gesture's `Start` and `End` stay, with nothing to scroll: the camera follows the bracket
/// around a trackpad gesture, and an `End` taken here would leave the view navigating, with
/// every pick off, until the next gesture (#16460).
pub(crate) fn claim_wheel(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.smooth_scroll_delta = egui::Vec2::ZERO;
        i.events.retain_mut(|e| match e {
            egui::Event::MouseWheel { phase: egui::TouchPhase::Move, .. } => false,
            egui::Event::MouseWheel { delta, .. } => {
                *delta = egui::Vec2::ZERO;
                true
            }
            _ => true,
        });
    });
}

/// Runs `f` on the camera as the view draws it. The stored camera's angle can differ from the drawn one
/// (the perspective preference), and a zoom behaves differently in orthographic and perspective (#16601).
fn with_fov(cam: &mut Camera, fov: f64, f: impl FnOnce(&mut Camera)) {
    let stored = cam.fov;
    cam.fov = fov;
    f(cam);
    cam.fov = stored;
}

/// `Camera::zoom_at` on the app's camera at the drawn angle.
fn zoom_in_view(app: &mut SolveApp, factor: f64, anchor: Option<Vec3>) {
    let fov = app.view_fov();
    with_fov(&mut app.cam, fov, |cam| cam.zoom_at(factor, anchor));
}

/// `Camera::pan` on the app's camera at the drawn angle: the model at the view's centre moves
/// with the pointer. The stored angle (0 unless a saved view set one) would pan a perspective view
/// faster than the pointer, as the touchpad's and the 3D mouse's pans never did.
fn pan_in_view(app: &mut SolveApp, dx: f64, dy: f64, height: f64) {
    let fov = crate::viewport::drawn_camera(app).fov;
    with_fov(&mut app.cam, fov, |cam| cam.pan(dx, dy, height));
}

/// Zoom anchor: the model point under the cursor, else the target's depth.
/// Preferences › Navigation › Zoom to the cursor (off: toward the view's centre).
pub(crate) fn zoom_anchor(app: &mut SolveApp, rect: egui::Rect, hover: Option<egui::Pos2>, surface: bool) -> Option<Vec3> {
    let hover = hover.filter(|_| app.preferences.navigation.zoom_to_cursor);
    zoom_point(app, rect, hover, surface)
}

/// The cap, bridge and drag-zoom keep their old behaviour unless explicitly opted in.
fn model_zoom_anchor(app: &mut SolveApp, rect: Rect, point: Option<Pos2>, surface: bool) -> Option<Vec3> {
    let point = point.filter(|_| app.preferences.navigation.zoom_stop_at_model);
    zoom_point(app, rect, point, surface)
}

fn zoom_point(app: &mut SolveApp, rect: Rect, point: Option<Pos2>, surface: bool) -> Option<Vec3> {
    point.map(|p| {
        let proj = projection(app, rect);
        // Toward the model's surface under the cursor, else the target's depth.
        // Only the faces are asked for: the pick behind them also searches edges, vertices and
        // sketches, and its cache never holds from one notch to the next.
        if surface
            && app.viewport.selection_preview_centre.is_none()
            && let Some(q) = crate::viewport::surface_under(app, &proj, p)
        {
            return q;
        }
        let (o, d) = proj.ray(p);
        let n = app.cam.back();
        let den = d.dot(n);
        // The point on the cursor's ray at the target's depth, never behind the eye or far off: a ray
        // nearly parallel to that plane would otherwise send the anchor, and the target, far away (#16628).
        let t = (app.cam.target - o).dot(n) / den;
        if den.abs() > 1e-9 && t.is_finite() && (t >= 0.0 || proj.cam.fov <= 0.0) { o + d * t } else { app.cam.target }
    })
}

/// The navigation modes a shortcut turns on and off (Preferences › Keyboard Shortcuts, no key by
/// default): plain pointer motion over the view pans, orbits or zooms while one is on.
pub(crate) const TOGGLE_MODES: [(&str, NavMode); 3] =
    [("view.pan_mode", NavMode::Pan), ("view.orbit_mode", NavMode::Orbit), ("view.zoom_mode", NavMode::Zoom)];

/// The mode `command` turns on, if it is one of [`TOGGLE_MODES`] (in any case, as the engine
/// accepts command ids).
pub(crate) fn toggle_mode(command: &str) -> Option<NavMode> {
    TOGGLE_MODES.iter().find(|(id, _)| id.eq_ignore_ascii_case(command)).map(|(_, mode)| *mode)
}

/// A navigation mode's key: pressed with the pointer over the view it turns that mode on (and any
/// other off); pressed again, anywhere, it turns it off. Away from the view it starts nothing.
/// Returns whether the key was one of theirs.
pub(crate) fn toggle_mode_key(app: &mut SolveApp, ctx: &egui::Context, key: egui::Key, mods: egui::Modifiers, repeat: bool) -> bool {
    let name = crate::keymap::key_name(key, mods);
    let Some(&(id, mode)) = TOGGLE_MODES.iter().find(|(id, _)| crate::keymap::keys(app, id).contains(&name)) else {
        return false;
    };
    if crate::keymap::command_for(app, &name) != Some(id) {
        return false;
    }
    if repeat {
        return true;
    }
    if app.viewport.nav_toggle == Some(mode) {
        let _ = app.run(id, json!({"on": false}));
        return true;
    }
    // Over the view, or over the navigation bar at its foot, whose own drags and gestures move
    // the view too; not over the other toolbars, panels or windows.
    let at = ctx.pointer_hover_pos().filter(|p| {
        app.viewport.rect.is_some_and(|rect| rect.contains(*p))
            && (app.viewport.layout.as_ref().is_some_and(|l| l.navigation.contains(*p))
                || ctx.layer_id_at(*p).is_none_or(|layer| layer.order == egui::Order::Background))
    });
    if at.is_some() && !view_keys_blocked(app, ctx, None) {
        app.viewport.nav_toggle_at = at;
        let _ = app.run(id, json!({"on": true}));
    }
    true
}

/// Modifier-only navigation never borrows pointer movement from another widget or gesture.
/// Tool fields keep keyboard focus without blocking motion over the exposed viewport.
pub(crate) fn modifier_motion(
    app: &mut SolveApp,
    ui: &egui::Ui,
    inside: bool,
    hover: Option<Pos2>,
    mods: egui::Modifiers,
    picking: bool,
) -> Option<(NavMode, egui::Vec2)> {
    let owns = inside
        && ui.input(|i| i.focused && !i.pointer.any_down() && !i.pointer.any_released() && !i.pointer.any_pressed())
        && !(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx()))
        && !crate::dim_view::editing()
        && app.viewport.context_menu.is_none()
        && app.viewport.axis_drag.is_none()
        && app.viewport.point_drag.is_none()
        && app.viewport.text_drag.is_none()
        && app.viewport.boxsel.is_none()
        && !(picking
            && !crate::render_workspace::active(app)
            && hover.is_some_and(|p| app.viewport.rect.is_some_and(|rect| crate::canvas::owns_pointer(app, &projection(app, rect), p))))
        // Pan, Orbit and Zoom Mode go on over the navigation bar, as its own tools' drags do.
        && (app.viewport.nav_toggle.is_some()
            || !hover.is_some_and(|p| app.viewport.layout.as_ref().is_some_and(|l| l.navigation.contains(p))));
    let wanted = app.viewport.nav_toggle.or_else(|| crate::prefs::nav_preset(&app.preferences.navigation.nav).motion_mode(mods));
    let next = wanted.zip(hover.filter(|p| owns && p.is_finite()));
    let previous = app.viewport.modifier_nav;
    if previous.map(|(m, _)| m) != next.map(|(m, _)| m) {
        app.viewport.orbit_pivot = None;
        app.viewport.orbit_pivot_at = None;
        app.viewport.orbit_mark = None;
        app.viewport.orbit_from = None;
        app.viewport.orbit_free = None;
    }
    app.viewport.modifier_nav = next;
    next.map(|(mode, p)| {
        let delta = previous.filter(|(m, _)| *m == mode).map_or(egui::Vec2::ZERO, |(_, last)| p - last);
        let delta = if delta.is_finite() && delta.x.abs() <= 1e4 && delta.y.abs() <= 1e4 { delta } else { egui::Vec2::ZERO };
        (mode, delta)
    })
}

/// A tap (press and release) shorter than this is one animated step; held longer, the arrow
/// turns the view continuously.
const TAP_SECONDS: f64 = 0.15;
/// How fast a held arrow turns the view (Shift: twice as fast).
const HOLD_DEGREES_PER_SECOND: f64 = 90.0;

/// An arrow key turning the view that is still down (`ViewportState::key_hold`).
#[derive(Clone, Copy)]
pub(crate) struct KeyHold {
    key: egui::Key,
    action: &'static str,
    shift: bool,
    since: f64,
}

/// A menu, the command box, an open window or modal, or a focused widget has the keyboard, so
/// the view keys are not ours.
fn view_keys_blocked(app: &SolveApp, ctx: &egui::Context, canvas: Option<egui::Id>) -> bool {
    (app.prefs_window.shell.open && app.prefs_window.shell.section == crate::prefs::PAGE_LAYOUT)
        || crate::ui_kit::Window::holds_keyboard(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || (egui::Popup::is_any_open(ctx) || crate::ui_kit::Menu::any_open(ctx))
        || app.viewport.context_menu.is_some()
        || crate::shortcut_box::open_here(app)
        || ctx.memory(|m| m.focused().is_some_and(|focused| Some(focused) != canvas))
        || ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open")).is_some())
}

/// How much one keyboard zoom press changes the camera distance (#717).
const KEY_ZOOM_FACTOR: f64 = 1.25;

/// The zoom direction a key asks for (true: in), if it is a keyboard zoom key (#717). `+` is
/// Shift+`=` on many layouts, so Shift is accepted on all of them; the keys say what they mean,
/// so the invert-zoom preference does not apply.
fn zoom_key(key: egui::Key) -> Option<bool> {
    match key {
        egui::Key::PageUp | egui::Key::Plus | egui::Key::Equals => Some(true),
        egui::Key::PageDown | egui::Key::Minus => Some(false),
        _ => None,
    }
}

/// View keys (#1541): the arrows turn the view 15° (with Shift a quarter turn, as the navigation
/// navigator's arrows), Ctrl+arrows pan it a tenth of the view, and Ctrl+8 looks straight at the
/// selected face, plane or sketch. Alt+← →, or the keys set for Roll View Left and Right, roll the
/// view 15° about the line of sight (Alt+Shift+← → a quarter turn). PageUp/PageDown and +/− zoom (#717). Held longer than a tap,
/// an arrow keeps turning the view at a steady rate (`step_key_hold`); the operating system's key
/// repeat does nothing. Not while a menu, the command box or a focused widget has the keys; the
/// arrows a focused Browser takes never get here (`browser::takes_key`).
/// Returns whether the key was used.
pub(crate) fn view_key(app: &mut SolveApp, ctx: &egui::Context, key: egui::Key, mods: egui::Modifiers, repeat: bool) -> bool {
    use egui::Key;
    let menu_open = view_keys_blocked(app, ctx, None);
    let ctrl = mods.command || mods.ctrl;
    if menu_open {
        return false;
    }
    if let Some(rolled) = roll_key(app, key, mods, ctrl, repeat) {
        return rolled;
    }
    if mods.alt {
        return false;
    }
    let result = crate::render_workspace::result_active(app);
    if key == Key::Num8 && ctrl && !mods.shift && !result {
        crate::viewport::look_at_selection(app);
        return true;
    }
    // Keyboard zoom (#717): PageUp/PageDown and +/−, around the view's centre (no cursor anchor —
    // the keyboard does not know where the pointer is). Ctrl belongs to other shortcuts (the
    // Preferences page zooms the UI with Ctrl+Plus/Minus), so plain keys only; OS repeat does
    // nothing, like the arrows.
    if !ctrl && let Some(zoom_in) = zoom_key(key) {
        if !repeat {
            let f = if zoom_in { 1.0 / KEY_ZOOM_FACTOR } else { KEY_ZOOM_FACTOR };
            let zoom = |app: &mut SolveApp| {
                app.viewport.orbit_free = None;
                app.pan_or_zoom_view(|app| zoom_in_view(app, f, None));
            };
            if result {
                crate::render_workspace::with_result_camera(app, zoom);
            } else {
                zoom(app);
            }
        }
        return true;
    }
    let (action, dx, dy): (&'static str, f32, f32) = match key {
        Key::ArrowLeft => ("left", -1.0, 0.0),
        Key::ArrowRight => ("right", 1.0, 0.0),
        Key::ArrowUp => ("up", 0.0, -1.0),
        Key::ArrowDown => ("down", 0.0, 1.0),
        _ => return false,
    };
    if ctrl {
        // The model moves with the arrow, as it does under a pan drag.
        if let Some(rect) = app.viewport.rect {
            let rect = crate::render_workspace::camera_rect(app, rect);
            let step = rect.height() * 0.1;
            let params = json!({"motion": "pan", "delta": [dx * step, dy * step]});
            if result {
                crate::render_workspace::with_result_camera(app, |app| camera_motion(app, rect, params));
            } else {
                camera_motion(app, rect, params);
            }
        }
    } else if !repeat && !result {
        let degrees = if mods.shift { 90.0 } else { 15.0 };
        app.viewport.key_hold = Some(KeyHold { key, action, shift: mods.shift, since: app.now });
        // Turn from where a step in flight is going, so taps add up and the one animation is
        // retargeted rather than a second started.
        let from = app.cam_anim.map_or(app.cam, |a| a.end());
        let _ = app.run("view.navigate", json!({"camera": from, "action": action, "degrees": degrees}));
    }
    ctrl || !result
}

/// How far one press of Roll View Left or Right rolls the view.
pub(crate) const ROLL_STEP_DEGREES: f64 = 15.0;

/// The way a command rolls the view (true: clockwise), if it is Roll View Left or Right.
pub(crate) fn rolls_view(id: &str) -> Option<bool> {
    match id {
        "view.roll_left" => Some(false),
        "view.roll_right" => Some(true),
        _ => None,
    }
}

/// Roll the view about the line of sight, animated as the arrows' steps are.
pub(crate) fn roll(app: &mut SolveApp, clockwise: bool, degrees: f64) {
    let action = if clockwise { "clockwise" } else { "counterclockwise" };
    // From where a step in flight is going, so taps add up, with a pan or zoom made meanwhile.
    let from = app.cam_anim.map_or(app.cam, |a| a.end());
    let _ = app.run("view.navigate", json!({"camera": from, "action": action, "degrees": degrees}));
}

/// The keys that roll the view (`view_key`): those of Roll View Left and Right (#43604; Alt+← and
/// Alt+→ unless changed) by 15°, and Alt+Shift+← and → by a quarter turn. One step a press; the
/// operating system's key repeat does nothing. Not over a rendered result. Whether the key was
/// used, or `None` for any other key.
fn roll_key(app: &mut SolveApp, key: egui::Key, mods: egui::Modifiers, ctrl: bool, repeat: bool) -> Option<bool> {
    let quarter = match key {
        egui::Key::ArrowLeft if mods.alt && mods.shift && !ctrl => Some(false),
        egui::Key::ArrowRight if mods.alt && mods.shift && !ctrl => Some(true),
        _ => None,
    };
    let (clockwise, degrees) = match quarter {
        Some(clockwise) => (clockwise, 90.0),
        None => {
            let id = crate::keymap::command_for(app, &crate::keymap::key_name(key, mods))?;
            (rolls_view(id)?, ROLL_STEP_DEGREES)
        }
    };
    if crate::render_workspace::result_active(app) {
        return Some(false);
    }
    if !repeat {
        roll(app, clockwise, degrees);
    }
    Some(true)
}

/// Level View (#29141): turn a rolled view about its line of sight until up is up, gliding as
/// the other view changes do. The direction, target, zoom and projection stay.
pub(crate) fn level(app: &mut SolveApp) {
    // From where a glide in flight is going, as the arrow steps turn.
    let from = app.cam_anim.map_or(app.cam, |a| a.end());
    let _ = app.run("view.navigate", json!({"camera": from, "action": "level"}));
}

/// Each frame an arrow turning the view is held past a tap: turn at a steady rate by the frame's
/// time, with no animation of its own. Ends when the key is released or the keyboard goes
/// elsewhere.
pub(crate) fn step_key_hold(app: &mut SolveApp, ctx: &egui::Context) {
    if crate::render_workspace::result_active(app) {
        app.viewport.key_hold = None;
        return;
    }
    let Some(hold) = app.viewport.key_hold else { return };
    let (down, dt) = ctx.input(|i| (i.key_down(hold.key), f64::from(i.unstable_dt)));
    if !down || view_keys_blocked(app, ctx, None) || crate::browser::has_keyboard(app, ctx) {
        app.viewport.key_hold = None;
        return;
    }
    ctx.request_repaint();
    if app.now - hold.since < TAP_SECONDS {
        return;
    }
    let rate = if hold.shift { 2.0 * HOLD_DEGREES_PER_SECOND } else { HOLD_DEGREES_PER_SECOND };
    let degrees = rate * if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
    if degrees <= 1e-6 {
        return;
    }
    let params = json!({"camera": app.cam, "action": hold.action, "degrees": degrees});
    if let Ok(v) = app.session.execute("view.navigate", &params)
        && let Some(cam) = v.get("camera").and_then(|c| serde_json::from_value::<Camera>(c.clone()).ok())
        && cam.is_valid()
    {
        app.cancel_view_animation();
        app.viewport.orbit_free = None;
        app.cam = crate::view_angles::keep_locked(app, app.cam, cam);
    }
}

/// Continuous camera changes use the same JSON command as programmatic callers.
pub(crate) fn camera_motion(app: &mut SolveApp, rect: Rect, mut params: serde_json::Value) {
    let rect = crate::render_workspace::camera_rect(app, rect);
    let stored_fov = app.cam.fov;
    // The camera the view is drawn with. `projection(app, rect).cam` is this same camera, built
    // by the same call; the rest of the projection (the scene's box over bodies, sketches and
    // routes, and the matrices from it) was thrown away, at every frame of a drag.
    params["camera"] = json!(crate::viewport::drawn_camera(app));
    params["viewport"] = json!([rect.width().max(1.0), rect.height().max(1.0)]);
    params["free_orbit"] = json!(app.preferences.navigation.free_orbit);
    let _ = app.run("view.navigate", params);
    app.cam.fov = stored_fov;
}

/// What one frame of camera input saw and did, for the caller's hover, selection and drawing.
pub(crate) struct CameraInput {
    pub hover: Option<Pos2>,
    pub scroll: f32,
    pub mods: egui::Modifiers,
    pub middle: bool,
    pub secondary_down: bool,
    pub primary_down: bool,
    pub primary_pressed: bool,
    /// The pointer is over this view and available for canvas input.
    pub inside: bool,
    /// The axis view or navigator's rectangle.
    pub axes: Rect,
    pub pinch: f32,
    pub pan: egui::Vec2,
    /// The active left-button navigation mode, including a shortcut that owns the press.
    pub primary_nav: Option<NavMode>,
    /// The navigation this frame's pointer input drives.
    pub mode: Option<NavMode>,
}

/// Camera input for one frame over `rect`: the navigation preset's buttons and modifiers, Orbit
/// around, wheel, trackpad and pinch zoom (to the cursor), middle double-click, continuous orbit
/// and orbit snapping. Every camera page calls this, so the mouse moves the camera the same way
/// in every workspace (#1454). With `caps.pick` off nothing under the pointer is treated as
/// selectable, so a press that would start a selection navigates as on empty space; with
/// `caps.orbit` off, orbit is suppressed. A drawing sheet uses the middle orbit drag to pan.
pub(crate) fn handle(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response, canvas: impl Into<NavCanvas>) -> CameraInput {
    if app.viewport.selection_preview_centre.is_none() {
        remember_selection_pivot(app);
    }
    consume_middle_paste(app, ui, rect, resp);
    let input = handle_input(app, ui, rect, resp, canvas.into());
    hold_perspective_distance(app);
    input
}

/// Run `navigate` with `cam` as the camera it moves (a 2D page's: the drawing sheet, the
/// Endplate Connector's sketch), flat and with the design camera's animation, pending fit,
/// requested camera, free orbit and spin set aside, then give the design camera back. `cam`
/// takes what the navigation did.
pub(crate) fn with_camera(app: &mut SolveApp, cam: &mut solidcraft_viewport::Camera, navigate: impl FnOnce(&mut SolveApp)) {
    let design = std::mem::replace(&mut app.cam, *cam);
    let perspective = std::mem::replace(&mut app.ui.perspective, false);
    let up = app.ui.up_axis;
    let animation = app.cam_anim.take();
    let pending = app.pending_fit.take();
    let request = app.session.camera.take();
    let free = app.viewport.orbit_free.take();
    let spin = std::mem::replace(&mut app.viewport.spin, false);
    navigate(app);
    *cam = std::mem::replace(&mut app.cam, design);
    app.ui.perspective = perspective;
    app.ui.up_axis = up;
    app.cam_anim = animation;
    app.pending_fit = pending;
    app.session.camera = request;
    app.viewport.orbit_free = free;
    app.viewport.spin = spin;
}

/// The drag under way in a camera view drawn in the same frame as the model view (the Endplate
/// Connector's sketch), swapped in round its navigation: neither view takes up the other's drag,
/// nor ends it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ViewDrag {
    button_nav: Option<crate::viewport::ButtonNav>,
    chord_origin: Option<Pos2>,
    primary_nav: Option<NavMode>,
    modifier_nav: Option<(NavMode, Pos2)>,
    right_drag: bool,
    zoom_shortcut_drag: bool,
    form_shift_press: bool,
    orbit_from: Option<OrbitFrom>,
    orbit_flip: Option<bool>,
    orbit_roll: Option<bool>,
    orbit_circle_entered: bool,
    orbit_pivot: Option<Vec3>,
    orbit_pivot_at: Option<Pos2>,
    orbit_mark: Option<Vec3>,
    cursor_wrap: Option<egui::Vec2>,
}

impl ViewDrag {
    /// A drag of this view's is under way: its button still down, or let go this frame.
    pub(crate) fn active(&self) -> bool {
        self.button_nav.is_some() || self.primary_nav.is_some() || self.right_drag || self.zoom_shortcut_drag || self.orbit_from.is_some()
    }

    pub(crate) fn swap(&mut self, app: &mut SolveApp) {
        let v = &mut app.viewport;
        std::mem::swap(&mut self.button_nav, &mut v.button_nav);
        std::mem::swap(&mut self.chord_origin, &mut v.chord_origin);
        std::mem::swap(&mut self.primary_nav, &mut v.primary_nav);
        std::mem::swap(&mut self.modifier_nav, &mut v.modifier_nav);
        std::mem::swap(&mut self.right_drag, &mut v.right_drag);
        std::mem::swap(&mut self.zoom_shortcut_drag, &mut v.zoom_shortcut_drag);
        std::mem::swap(&mut self.form_shift_press, &mut v.form_shift_press);
        std::mem::swap(&mut self.orbit_from, &mut v.orbit_from);
        std::mem::swap(&mut self.orbit_flip, &mut v.orbit_flip);
        std::mem::swap(&mut self.orbit_roll, &mut v.orbit_roll);
        std::mem::swap(&mut self.orbit_circle_entered, &mut v.orbit_circle_entered);
        std::mem::swap(&mut self.orbit_pivot, &mut v.orbit_pivot);
        std::mem::swap(&mut self.orbit_pivot_at, &mut v.orbit_pivot_at);
        std::mem::swap(&mut self.orbit_mark, &mut v.orbit_mark);
        std::mem::swap(&mut self.cursor_wrap, &mut v.cursor_wrap);
    }
}

/// Navigation runs before tool dialogs. Keep a middle press's clipboard side effects out of
/// their focused editors, including on release after the pointer has crossed a field.
fn consume_middle_paste(app: &SolveApp, ui: &egui::Ui, rect: Rect, resp: &egui::Response) {
    let ctx = ui.ctx();
    let id = resp.id.with("middle_paste_owned");
    let modifiers = ui.input(|i| i.modifiers);
    let (mut owned, previous_modifiers) = ctx.data(|data| data.get_temp::<(bool, egui::Modifiers)>(id).unwrap_or((false, modifiers)));
    let mut suppress = owned;
    // Hit-testing needs the context too, so do it outside the input lock. Process presses in
    // order: a slow frame can contain a viewport click followed by a legitimate field click.
    let mut events = ui.input_mut(|i| std::mem::take(&mut i.events));
    let middle_transition = events.iter().any(|event| matches!(event, egui::Event::PointerButton { button: egui::PointerButton::Middle, .. }));
    // egui-winit emits Paste without a V key event; the web integration emits both. Track
    // modifiers in event order too, so releasing Ctrl/Cmd later in this frame loses no paste.
    // InputState.modifiers is already the final state of this frame. Start with the previous
    // pass's state so a later modifier change cannot alter the provenance of an earlier Paste.
    let mut command = previous_modifiers.command_only();
    let mut keyboard_paste = false;
    events.retain(|event| {
        match event {
            egui::Event::ModifiersChanged(modifiers) => command = modifiers.command_only(),
            egui::Event::Key { key, pressed: true, modifiers, .. }
                if *key == egui::Key::Paste || (*key == egui::Key::V && modifiers.command) || (*key == egui::Key::Insert && modifiers.shift) =>
            {
                keyboard_paste = true;
            }
            egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed: true, .. } => {
                owned = ui.is_enabled()
                    && rect.contains(*pos)
                    && !crate::shell::covered(app, *pos)
                    && ctx.widget_hits_at(*pos).drag.is_some_and(|widget| widget.id == resp.id);
                suppress = owned;
            }
            egui::Event::PointerButton { button: egui::PointerButton::Middle, pressed: false, .. } => {
                // Keep suppressing through release, when browsers can send an ordinary Paste.
                owned = false;
            }
            // Browser PRIMARY paste accompanies a middle press/release. A Paste on a held
            // frame alone is not evidence of middle-click paste and must reach the editor.
            egui::Event::Paste(_) => return !suppress || !middle_transition || command || keyboard_paste,
            egui::Event::MiddleClickPaste { .. } => return !suppress,
            _ => {}
        }
        true
    });
    // Leave pointer input intact for the camera; only its clipboard side effects are consumed.
    ui.input_mut(|i| i.events = events);
    let held = ui.input(|i| i.focused && i.pointer.button_down(egui::PointerButton::Middle));
    ctx.data_mut(|data| data.insert_temp(id, (owned && held, modifiers)));
}

/// The one place a perspective eye is kept off the target, whichever input moved the camera (#16628).
pub(crate) fn hold_perspective_distance(app: &mut SolveApp) {
    if app.view_fov() > 0.0 {
        let min = crate::viewport::min_zoom_distance(app);
        let mut cam = app.cam;
        cam.fov = app.view_fov();
        cam.hold_min_distance(min);
        app.cam.target = cam.target;
        app.cam.distance = cam.distance;
    }
}

/// On the web a side tap under a held middle button can arrive as two pointer moves.
/// Read the button masks directly. Synthesizing clicks at the final pointer position
/// would also click any control the drag has crossed.
fn middle_tap_in_moves(app: &SolveApp) -> bool {
    use crate::input_sources::{Phase, PointerEvent, Source};
    use crate::prefs::{NavButton, nav_chord};
    let frame = app.pointers.frame();
    if frame.lost || frame.dropped != 0 {
        return false;
    }
    let mut mouse = frame.events.iter().rev().filter(|e| e.source == Source::Mouse);
    let Some(last) = mouse.next() else { return false };
    let held = |e: &PointerEvent| e.on_canvas && e.phase == Phase::Move && e.id == last.id && e.buttons & 4 != 0;
    held(last)
        && mouse.take_while(|e| held(e)).any(|e| {
            let released = e.buttons & !last.buttons;
            (released & 1 != 0 && nav_chord(app, NavButton::Left).is_some()) || (released & 2 != 0 && nav_chord(app, NavButton::Right).is_some())
        })
}

/// A quick side click can arrive in the same frame as the middle press. egui's shared
/// press origin is then gone. Read back only as far as this middle press, so an earlier
/// click (or a previous drag) cannot put a fresh pan into zoom.
fn middle_chord_start(app: &SolveApp, input: &egui::InputState) -> (Option<Pos2>, bool) {
    use egui::PointerButton::{Middle, Primary, Secondary};
    let mut tapped = middle_tap_in_moves(app);
    for event in input.events.iter().rev() {
        let egui::Event::PointerButton { pos, button, pressed: true, .. } = event else { continue };
        match button {
            Middle => return (Some(*pos), tapped),
            Primary | Secondary => tapped |= crate::prefs::nav_chord(app, crate::prefs::NavButton::of_pointer(*button)).is_some(),
            _ => {}
        }
    }
    (None, tapped)
}

fn handle_input(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response, canvas: NavCanvas) -> CameraInput {
    let (caps, sheet) = match canvas {
        NavCanvas::View(caps) => (caps, false),
        NavCanvas::DrawingSheet => (NavCaps { orbit: false, pick: false }, true),
    };
    // A framed Render image and its gray letterbox share input ownership, but
    // camera deltas and anchors use the exact image projection's pixel scale.
    let input_rect = rect;
    let preview = app.viewport.selection_preview_centre.is_some();
    let rect = if preview { rect } else { crate::render_workspace::camera_rect(app, rect) };
    let picking = caps.pick;
    let (hover, scroll, mods, middle, secondary_raw, primary_down, primary_pressed, primary_released, delta) = ui.input(|i| {
        (
            // egui-winit ends a touch with PointerGone in the release frame.
            i.pointer.hover_pos().or_else(|| i.pointer.any_released().then(|| i.pointer.interact_pos()).flatten()),
            i.smooth_scroll_delta.y,
            i.modifiers,
            i.pointer.middle_down(),
            i.pointer.secondary_down(),
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.pointer.delta(),
        )
    });
    let hover = hover.filter(|_| !crate::frame::dock_dragging(ui.ctx()));
    // Pan, Orbit and Zoom Mode follow the pointer over the toolbars and panels around the view
    // too, as their key still turns them off there; only the view's own input stops at them.
    let toggled_hover = hover.filter(|_| app.viewport.nav_toggle.is_some());
    let hover = hover.filter(|p| preview || !crate::shell::covered(app, *p));
    let release = crate::prefs::nav_chord_release(app).filter(|_| middle);
    let (middle_press, tapped) = if release.is_some() { ui.input(|i| middle_chord_start(app, i)) } else { (None, false) };
    // A drag that starts this frame starts where its button went down: the pointer's motion before
    // it (frames skipped over a still view, #17104, bring it all in one) is not the drag's (#19477).
    // Only a start: a button pressed while another is already held keeps the running drag's motion.
    let delta = ui
        .input(|i| {
            let starts =
                i.pointer.any_pressed() && egui::PointerButton::ALL.iter().all(|b| !i.pointer.button_down(*b) || i.pointer.button_pressed(*b));
            starts.then(|| middle_press.or_else(|| i.pointer.press_origin()).zip(i.pointer.latest_pos()).map(|(from, to)| to - from)).flatten()
        })
        .filter(|d| d.is_finite())
        .unwrap_or(delta);
    let delta = unwrapped_delta(app, delta);
    // The right button belongs to the marking menu while it is open.
    let secondary_down = secondary_raw && app.viewport.context_menu.is_none();
    // The axis view handles its own clicks; the model underneath must not see them.
    let axes = if caps.orbit && !preview { axis_rect(app, input_rect) } else { Rect::NOTHING };
    // So is the View angles readout under it (#6032).
    let readout = crate::view_angles::readout_rect(ui.ctx(), input_rect).filter(|_| caps.orbit && !preview && app.preferences.show_view_angles);
    let nav_bar = app.viewport.layout.as_ref().filter(|layout| layout.viewport == input_rect).map_or(Rect::NOTHING, |layout| layout.navigation);
    let on_control = |p| axes.contains(p) || nav_bar.contains(p) || readout.is_some_and(|r| r.contains(p));
    // Floating windows and menus own input over the model, including wheel navigation. egui's
    // hit test also counts the model as under the pointer a few points past its own edge and
    // inside a window's or a list's edge (#678), so the pointer must be in the viewport too,
    // with no window or menu above it.
    let inside = ui.is_enabled() && resp.contains_pointer() && ui.rect_contains_pointer(input_rect) && hover.is_some_and(|p| !on_control(p));
    // A touch release can remove hover in the same frame.
    let inside = if ui.input(|i| i.pointer.hover_pos().is_none()) {
        ui.is_enabled() && (resp.clicked() || resp.drag_stopped()) && hover.is_some_and(|p| resp.rect.contains(p) && !on_control(p))
    } else {
        inside
    };
    // The wheel and trackpad gestures go on under a box anchored to the model (a value box such
    // as Extrude's distance, a dimension's editor): it scrolls nothing, and a pan, orbit or zoom
    // stopped as it crossed one (#10061). Its clicks stay its own. Not while the wheel steps the
    // value under the pointer (Preferences › Design, value stepping).
    let wheel_inside = inside
        || (ui.is_enabled()
            && !hover.is_some_and(|p| crate::value_step::covers_wheel_target(ui.ctx(), p))
            && !hover.is_some_and(|p| crate::dim_view::window::covers(ui.ctx(), p))
            && hover.is_some_and(|p| {
                input_rect.contains(p) && !on_control(p) && ui.ctx().layer_id_at(p).is_some_and(crate::ui_kit::container::is_canvas)
            }));
    app.viewport.mouse = hover.filter(|_| inside);
    // Arcball needs the live pointer even when the drag leaves the view: `mouse` is cleared
    // outside, and falling back to the press origin would project the wrong sphere points.
    let drag_pointer = ui.input(|i| {
        let dragging = i.pointer.button_down(egui::PointerButton::Middle)
            || i.pointer.button_down(egui::PointerButton::Secondary)
            || i.pointer.button_down(egui::PointerButton::Primary);
        dragging.then(|| i.pointer.latest_pos()).flatten()
    });
    app.viewport.nav_pointer = drag_pointer;
    // Sketch snap suppression is set once in `viewport::show` from preferences.
    let middle_double = middle_double_click(app, ui, rect, inside && !preview, hover);
    // CATIA's middle click: the point under the pointer comes to the middle of the view, which is
    // also what the next orbit turns about. A double-click (Home or Fit) keeps its own meaning.
    middle_click_recentre(app, ui, inside && !preview, rect, middle_double);
    // A release and a new press can share a frame. Only retire the old chord once its
    // release has been classified, then arm the fresh press for a click or a drag.
    if let Some(at) = middle_press {
        app.viewport.chord_latched = false;
        app.viewport.chord_press = true;
        app.viewport.chord_origin = Some(at);
        app.viewport.button_nav = None;
    } else if release.is_none() {
        app.viewport.chord_origin = None;
    }
    // The 3D mouse's motion this frame, with what this page's camera may do.
    if !app.viewport.card {
        device(app, rect, caps);
    }

    // Pencil mode assigns finger gestures to navigation even when the separate preference is off.
    // Without a pen a finger is the only pointer, so a tool or a dialog keeps it; with a pen (one
    // used since the app started, or Pencil mode) the pen does their work and fingers move the view.
    let pen = app.pen_seen || app.preferences.pencil_mode;
    let editing = app.tool.is_some() || app.dialog.is_some() || app.cable_route.is_some();
    let touch_enabled =
        (app.preferences.touchscreen_navigation || app.preferences.pencil_mode) && (pen || !editing) && app.viewport.context_menu.is_none();
    let had_touch = app.viewport.touch.owned;
    // Pencil mode's palms (a touch that landed while the pen tip was down) stay out of the
    // gesture; palms that a second finger turned into a gesture join it where they are now.
    // With a tool or a dialog open, fingers navigate only because a pen is in use: the pen's own
    // touches (the ones the platform names a pen's) stay out, or the pen would turn the view.
    let mut ignore = app.viewport.fingers.ignore_now.clone();
    if editing {
        let named = &app.pointers.frame().touch_sources;
        let pen_touch = |id: &egui::TouchId| {
            named.iter().any(|(t, s)| t == id && matches!(s, crate::input_sources::Source::Pen | crate::input_sources::Source::Eraser))
        };
        ui.input(|i| {
            ignore.extend(i.events.iter().filter_map(|e| match e {
                egui::Event::Touch { device_id, id, phase: egui::TouchPhase::Start, .. } if pen_touch(id) => Some((*device_id, *id)),
                _ => None,
            }))
        });
    }
    let sources = TouchSources { ignore: &ignore, promote: &app.viewport.fingers.promote_now, holding: crate::select_other::holding(app) };
    // Keep the pivot through lift, before the contact tracker resets its twist.
    let touch_twisting = app.preferences.touch_twist_turns && app.viewport.touch.owned && app.viewport.touch.twist.turning;
    let touch_flat = app.viewport.touch.twist_flat.unwrap_or_else(|| app.cam.aligned_standard_view(1e-4).is_some());
    let touch = app.viewport.touch.frame(ui, resp.rect, &[axes, readout.unwrap_or(Rect::NOTHING)], inside, touch_enabled, caps.orbit, sources);

    // ---- navigation ----
    let trackpad_pan = app.preferences.trackpad_pans();
    if !app.preferences.navigation.smooth_wheel_zoom {
        app.viewport.wheel_zoom_raw_until_idle = true;
    } else if !ui.input(|i| i.is_scrolling()) {
        app.viewport.wheel_zoom_raw_until_idle = false;
    }
    let options = ui.ctx().options(|o| o.input_options);
    let page_height = ui.ctx().viewport_rect().height();
    // The preset's two-finger gesture: Fusion orbits with Shift held, Blender
    // orbits without it, and the other presets pan either way (#15079). With
    // panning off the scroll zooms, so there is one gesture and no coast to end.
    let scroll_mode = if trackpad_pan { app.preferences.trackpad_scroll() } else { crate::prefs::TrackpadScroll::Pans };
    let trackpad_orbit = scroll_mode.modes_differ();
    let zoom_modifier = app.preferences.navigation.trackpad_zoom_modifier.modifiers();
    let level_key = crate::prefs::level_key::active(app);
    let always_zoom = app.preferences.browser_wheel_always_zooms();
    gesture_at_pass_start(app, ui.ctx());
    let viewport = &mut app.viewport;
    let raw = ui.input(|i| {
        immediate_wheel(
            i,
            options,
            page_height,
            &mut viewport.trackpad_gesture,
            &mut viewport.trackpad_gesture_bracketed,
            &mut viewport.trackpad_coast,
            scroll_mode,
            zoom_modifier,
            level_key.modifier(),
            always_zoom,
        )
    });
    if raw.modifier_scroll || raw.bracketed_zoom {
        // Apply modifier or bracketed Always-zoom scroll once, without egui's scroll smoothing
        // (which clears its accumulator when `End` shares the frame) or its tail (#20825).
        app.viewport.wheel_zoom_raw_until_idle = true;
    }
    if trackpad_pan && (raw.pan != egui::Vec2::ZERO || raw.shift_pan != egui::Vec2::ZERO) {
        // Swallow egui's smoothing tail while the trackpad runs (a wheel-only
        // tail ends the moment trackpad input starts; mixed input is rare).
        app.viewport.trackpad_until_idle = true;
    } else if !ui.input(|i| i.is_scrolling()) {
        app.viewport.trackpad_until_idle = false;
        // Self-healing: with no scroll activity no gesture can be mid-flight
        // (its End was lost); a stuck flag would pan future mouse input. A gesture the
        // platform bracketed is still in flight: the fingers rest on the pad between two
        // moves, and only its own End or Cancel ends it (#2130).
        if !app.viewport.trackpad_gesture_bracketed {
            app.viewport.trackpad_gesture = false;
        }
    }
    // The gesture each scroll belongs to: the preset orbits with Shift (Fusion) or
    // without it (Blender), and pans with the other modifier.
    let (pan_points, orbit_points) = match scroll_mode {
        crate::prefs::TrackpadScroll::Pans => (raw.pan + raw.shift_pan, egui::Vec2::ZERO),
        crate::prefs::TrackpadScroll::ShiftOrbits => (raw.pan, raw.shift_pan),
        crate::prefs::TrackpadScroll::BareOrbits => (raw.shift_pan, raw.pan),
    };
    let mut pan = if trackpad_pan { pan_points } else { egui::Vec2::ZERO } + raw.mouse_pan;
    pan.x *= crate::prefs::pan_sign_x(app);
    pan.y *= crate::prefs::pan_sign_y(app);
    let scroll = if app.viewport.wheel_zoom_raw_until_idle || (trackpad_pan && app.viewport.trackpad_until_idle) {
        raw.zoom + if trackpad_pan { 0.0 } else { raw.point_zoom }
    } else {
        scroll
    } + raw.modifier_zoom;
    // Pinch-to-zoom (trackpad): direct manipulation, never smoothed.
    let pinch = if touch.active { 1.0 } else { ui.input(|i| pinch_factor(i, options, page_height, zoom_modifier)) };
    let h = rect.height().max(1.0) as f64;
    if wheel_inside && pinch != 1.0 {
        app.viewport.orbit_free = None;
        // Spread zooms in: the camera distance shrinks by the pinch factor.
        let f = f64::from(pinch).det_powf(-crate::prefs::zoom_sign(app));
        let anchor = zoom_anchor(app, rect, hover, caps.orbit);
        if app.preferences.navigation.nav == crate::prefs::TOUCHPAD_NAV {
            let mut params = json!({"motion":"zoom", "factor":f.clamp(0.05,20.0)});
            if let Some(anchor) = anchor {
                params["anchor"] = json!(anchor);
            }
            camera_motion(app, rect, params);
        } else {
            app.pan_or_zoom_view(|app| zoom_in_view(app, f, anchor));
        }
    }
    if wheel_inside && scroll.is_finite() && scroll != 0.0 {
        app.viewport.orbit_free = None;
        let f = (-scroll as f64 * 0.0015 * f64::from(app.preferences.navigation.wheel_zoom_speed) * crate::prefs::zoom_sign(app)).det_exp();
        let anchor = zoom_anchor(app, rect, hover, caps.orbit);
        if app.preferences.navigation.nav == crate::prefs::TOUCHPAD_NAV {
            let mut params = json!({"motion":"zoom", "factor":f.clamp(0.05,20.0)});
            if let Some(anchor) = anchor {
                params["anchor"] = json!(anchor);
            }
            camera_motion(app, rect, params);
        } else {
            app.pan_or_zoom_view(|app| zoom_in_view(app, f, anchor));
        }
    }
    // Two-finger scroll pans the model with the fingers.
    if wheel_inside && pan.is_finite() && pan != egui::Vec2::ZERO {
        app.viewport.orbit_free = None;
        if app.preferences.navigation.nav == crate::prefs::TOUCHPAD_NAV {
            camera_motion(app, rect, json!({"motion":"pan","delta":[pan.x,pan.y]}));
        } else {
            app.pan_or_zoom_view(|app| pan_in_view(app, f64::from(pan.x), f64::from(pan.y), h));
        }
    }
    if wheel_inside && caps.orbit && trackpad_orbit && orbit_points != egui::Vec2::ZERO {
        app.cancel_view_animation();
        app.viewport.orbit_free = None;
        let sign = crate::prefs::orbit_sign(app);
        // The Keep level key works in a two-finger orbit as in a mouse drag (#29141).
        app.viewport.orbit_level = !ui.ctx().text_edit_focused() && level_key.held(app, ui.input(|i| i.modifiers));
        orbit(app, rect, sign * f64::from(orbit_points.x), sign * f64::from(orbit_points.y), hover);
        app.viewport.orbit_level = false;
    }
    // A two-finger twist on the trackpad turns the view about the world's up axis (#6286).
    // The OS does not send a rotation on every frame of a slow twist, so the twist's cursor pivot
    // is kept through short gaps and let go only once the twist has paused or a button is pressed.
    // That is checked before this frame's rotation: an idle window draws no frames in between, so
    // the first rotation of a new twist must not turn about the last twist's point.
    let (twist, now, pressed) = ui.input(|i| (twist_radians(i), i.time, i.pointer.any_pressed()));
    // Touchscreen contacts end on lift, so their pivot survives a pause.
    if pressed || !touch_twisting && app.viewport.twist_last.is_none_or(|last| now - last > TWIST_PAUSE) {
        app.viewport.twist_pivot = None;
        app.viewport.twist_last = None;
    }
    if wheel_inside && caps.orbit && app.preferences.navigation.trackpad_twist_turns && twist != 0.0 {
        app.cancel_view_animation();
        app.viewport.orbit_free = None;
        app.viewport.spin = false;
        twist_turn(app, rect, twist, hover);
        app.viewport.twist_last = Some(now);
    }
    let zoom_held = (inside || app.viewport.zoom_shortcut_drag)
        && ui.input(|input| crate::keymap::drag_zoom_held(app, input))
        && !view_keys_blocked(app, ui.ctx(), Some(resp.id))
        && !app.prefs_window.shell.open
        && !crate::dim_view::editing();
    if primary_pressed {
        app.viewport.zoom_shortcut_drag = inside && zoom_held;
    } else if !primary_down && !primary_released {
        app.viewport.zoom_shortcut_drag = false;
    }
    let zoom_drag = app.viewport.zoom_shortcut_drag;

    if primary_pressed {
        app.viewport.form_shift_press = inside
            && mods.shift
            && !mods.alt
            && !mods.ctrl
            && !mods.command
            && hover.is_some_and(|p| crate::forms_prototype::owns_pointer(app, &projection(app, rect), p));
    } else if !primary_down && !primary_released {
        app.viewport.form_shift_press = false;
    }

    // A left press with the preset's keys (Alias: Shift+Alt) navigates until the button is let
    // go (kept through the release frame, so the end of the drag doesn't select either).
    if primary_pressed && inside && !zoom_drag && !app.viewport.form_shift_press {
        let empty_space = |app: &SolveApp| {
            if hover.is_some_and(|p| crate::forms_prototype::owns_pointer(app, &projection(app, rect), p)) {
                return false;
            }
            app.viewport.context_menu.is_none()
                && hover.is_some_and(|p| {
                    // The free canvas owns navigation, including gray letterbox. Its
                    // invisible continuation of the camera ray contains no pickable scene.
                    if !picking || !rect.contains(p) {
                        return true;
                    }
                    let proj = projection(app, rect);
                    !crate::canvas::owns_pointer(app, &proj, p)
                        && pick(app, &proj, p).is_empty()
                        && (crate::render_workspace::active(app)
                            || (crate::dim_view::hit(p).is_none()
                                && !crate::feature_dims::at(p)
                                && crate::sketch_tools::glyph_at(p).is_none()
                                && crate::sketch_group_canvas::glyph_at(p).is_none()))
                })
        };
        // An open window (Extrude, Fillet, ...) keeps OpenSCAD's left-drag orbit on empty space:
        // its picks are clicks, and Shift+left drag still box-selects for it (#22918).
        // The cable tool handles drags even in empty space (between the parts at its ends).
        let no_tool = app.tool.is_none() && app.cable_route.is_none();
        let openscad_orbit = app.preferences.navigation.nav == crate::prefs::OPENSCAD_NAV && no_tool && !mods.shift && empty_space(app);
        let gesture = app.preferences.navigation.nav == crate::prefs::FREECAD_GESTURE_NAV;
        let gesture_orbit = gesture
            && !mods.shift
            && (!app.session.assembling() || empty_space(app))
            && (mods.alt || (no_tool && crate::sketch_view::active_sketch(app).is_none()))
            && !hover.is_some_and(|p| crate::joint_handles::owns_pointer(app, &projection(app, rect), p));
        let custom_left = crate::prefs::nav_choice(&app.preferences, crate::prefs::NavButton::Left).is_some();
        let preset = if (custom_left || !gesture || gesture_orbit) && (app.preferences.navigation.nav != crate::prefs::OPENSCAD_NAV || openscad_orbit)
        {
            crate::prefs::nav_mode(app, crate::prefs::NavButton::Left, mods)
        } else {
            None
        };
        // Ctrl+left drag from empty space orbits in every preset (Cmd on macOS). A Ctrl+click
        // still selects, and Ctrl on geometry still drags it without snapping.
        let ctrl_orbit = (mods.ctrl || mods.command) && !mods.shift && !mods.alt && empty_space(app);
        // A left press during a middle drag is the preset's chord (NX: zoom), not a pick (#22063).
        let chord = middle.then(|| crate::prefs::nav_chord(app, crate::prefs::NavButton::Left)).flatten();
        app.viewport.primary_nav = chord.or(preset).or(ctrl_orbit.then_some(NavMode::Orbit));
    } else if primary_pressed || zoom_drag || (!primary_down && !primary_released) {
        app.viewport.primary_nav = None;
    }
    // A Gesture left press can still be a selection click. Once egui confirms it was a click,
    // give its release back to the viewport's ordinary picking path.
    if app.preferences.navigation.nav == crate::prefs::FREECAD_GESTURE_NAV
        && primary_released
        && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary))
    {
        app.viewport.primary_nav = None;
    }
    if had_touch || touch.active {
        app.viewport.primary_nav = touch.mode;
    }
    // Hold Space for a momentary pan: the hand tool of design apps. It overrides whatever the
    // left button would otherwise do - selecting, dragging geometry, the preset's binding or the
    // navigation bar's fixed mode - and lasts only while the key is held. Space still types in a
    // text field, and while a dimension's text is being edited, so those keep the keyboard.
    let space_pan =
        (inside || primary_down) && !ui.ctx().text_edit_focused() && !crate::dim_view::editing() && ui.input(|i| i.key_down(egui::Key::Space));
    // Keep the mouse binding until a 3D Brush stroke can take the drag.
    if app.preferences.navigation.prefer_option_drag_rotation
        && app.viewport.primary_nav.is_some()
        && app.viewport.nav.is_none()
        && !space_pan
        && !middle
        && !secondary_down
        && !had_touch
        && !touch.active
        && picking
        && crate::viewport::option_only(mods)
        && app.tool.is_none()
        && app.dialog.is_none()
        && !crate::render_workspace::active(app)
        && !crate::select_other::is_open(app)
        && resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ui.input(|i| i.pointer.press_origin().filter(|_| i.focused))
        && rect.contains(p)
        && !on_control(p)
        && !crate::shell::covered(app, p)
    {
        let proj = projection(app, rect);
        let joint_handle = |p| crate::joint_handles::owns_pointer(app, &proj, p);
        if !joint_handle(p) && !(inside && hover.is_some_and(joint_handle)) && crate::brush_3d::can_rotate_at(app, &proj, p) {
            app.viewport.primary_nav = None;
        }
    }
    if zoom_held {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ZoomIn);
    } else if space_pan {
        ui.ctx().set_cursor_icon(if primary_down { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }
    // The right button also clicks (the context menu), so it navigates only once the press can no
    // longer be a click: a Magic Mouse moves the pointer a fraction of a point as it is clicked (#5517).
    // On that frame the drag catches up with the whole way from the press, so none of it is lost.
    let (right_drag, travel) = ui.input(|i| {
        let drag = secondary_down && !i.pointer.could_any_button_be_click();
        (drag, i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(from, to)| to - from))
    });
    // A side button the user mapped to a drag in Preferences works the same way: it navigates once
    // the press can no longer be a click, so a plain click on it still goes Back. So does a
    // further button (6 and up) of a mouse with many.
    let extra_drag = egui::PointerButton::ALL[3..]
        .iter()
        .map(|pointer| (*pointer, crate::prefs::NavButton::of_pointer(*pointer)))
        .find(|(pointer, nav)| {
            ui.input(|i| i.pointer.button_down(*pointer) && !i.pointer.could_any_button_be_click())
                && (crate::prefs::nav_mode(app, *nav, mods).is_some() || app.viewport.button_nav.is_some_and(|held| held.button == *nav))
        })
        .map(|(_, nav)| nav);
    let side_drag = right_drag || extra_drag.is_some();
    let delta = match travel {
        Some(travel) if side_drag && !app.viewport.right_drag && !middle && travel.is_finite() => travel,
        _ => delta,
    };
    app.viewport.right_drag = side_drag;
    let primary_nav = if zoom_drag {
        zoom_held.then_some(NavMode::Zoom)
    } else if space_pan {
        Some(NavMode::Pan)
    } else if app.viewport.form_shift_press {
        None
    } else {
        app.viewport.nav.or(app.viewport.primary_nav)
    };
    let button = if middle {
        Some(crate::prefs::NavButton::Middle)
    } else if right_drag {
        Some(crate::prefs::NavButton::Right)
    } else {
        extra_drag
    };
    // The full canvas response can report a drag whose press belonged to a panel above it.
    // A camera drag that started in free space keeps its capture when it crosses a panel.
    let press_in_view = middle_press
        .or_else(|| ui.input(|input| input.pointer.press_origin()))
        .is_some_and(|at| input_rect.contains(at) && !on_control(at) && (preview || !crate::shell::covered(app, at)));
    // A second button held during a middle drag switches it to the preset's chord while it is held
    // (NX: middle + right pans, middle + left zooms, #22063); letting go goes back to the middle
    // drag's own mode.
    let chord = if !middle {
        None
    } else if ui.input(|i| i.pointer.secondary_down()) {
        crate::prefs::nav_chord(app, crate::prefs::NavButton::Right)
    } else if primary_down {
        crate::prefs::nav_chord(app, crate::prefs::NavButton::Left)
    } else {
        None
    };
    // CATIA (#14589): once a chord's button has been held during this middle drag, letting it go
    // with the middle button still down switches the rest of the drag to the preset's release mode
    // (zoom) instead of going back to the middle drag's own mode; pressing it again turns the view
    // again. The hand never lifts the middle button. Letting the middle button go ends it.
    if release.is_none() {
        app.viewport.chord_latched = false;
    } else if chord.is_some() || tapped {
        app.viewport.chord_latched = true;
    }
    let chord = chord.or(release.filter(|_| app.viewport.chord_latched));
    let captured =
        button.is_some_and(|button| app.viewport.orbit_from.is_some() || app.viewport.button_nav.is_some_and(|held| held.button == button));
    let dragging = captured || (press_in_view && (resp.dragged() || (inside && (button.is_some() || (space_pan && primary_down)))));
    // A middle or right drag keeps the mode it started with until its button is released, as a
    // left one does (`primary_nav`): letting go of Shift partway through a Shift+middle orbit
    // doesn't turn the rest into a pan (#9557). If the press began while the window was unfocused,
    // wait until focus arrives to lock the mode so modifiers held before clicking into the window
    // still take effect (#20352). Off in Preferences, the keys held decide on every frame, as before.
    let focused = ui.input(|i| i.focused);
    let button_mode = match button {
        Some(b) if dragging && app.viewport.axis_drag.is_none() => {
            let previous = app.viewport.button_nav.filter(|held| held.button == b);
            let kept = previous.filter(|held| held.focused && app.preferences.navigation.nav_drag_keeps_mode);
            let mode = kept.map_or_else(|| crate::prefs::nav_mode(app, b, mods), |held| held.mode);
            // Only a drag that began unfocused re-resolves its mode; a focused drag (with the
            // preference off too) keeps its orbit state exactly as before.
            if previous.is_some_and(|held| !held.focused && held.mode != mode) {
                app.viewport.orbit_pivot = None;
                app.viewport.orbit_pivot_at = None;
                app.viewport.orbit_mark = None;
                app.viewport.orbit_from = None;
                app.viewport.orbit_free = None;
            }
            app.viewport.button_nav =
                Some(crate::viewport::ButtonNav { button: b, mode, focused: previous.is_some_and(|held| held.focused) || focused });
            chord.or(mode)
        }
        Some(_) => None,
        None => {
            app.viewport.button_nav = None;
            None
        }
    };
    // FreeCAD's Blender style pans when the left and right buttons are dragged together. The
    // Blender preset binds neither button to pan, so add the chord only in arcball mode.
    let left_right_pan =
        app.preferences.navigation.arcball_orbit && app.preferences.navigation.nav == "blender" && right_drag && primary_down && !middle && dragging;
    let left_right_tilt = app.preferences.navigation.nav == crate::prefs::FREECAD_GESTURE_NAV
        && crate::prefs::nav_choice(&app.preferences, crate::prefs::NavButton::Left).is_none()
        && crate::prefs::nav_choice(&app.preferences, crate::prefs::NavButton::Right).is_none()
        && right_drag
        && primary_down
        && !middle
        && dragging;
    // A sheet cannot turn. Use its otherwise idle middle orbit drag to move the page.
    // Resolve the preset, modifiers and drag lock first, leaving chords, Zoom and Nothing intact.
    let sheet_pan = sheet && middle && chord.is_none() && button_mode == Some(NavMode::Orbit);
    let button_mode = if left_right_pan || sheet_pan {
        Some(NavMode::Pan)
    } else if left_right_tilt {
        Some(NavMode::Orbit)
    } else {
        button_mode
    };
    // Without orbit (a flat page), bindings that orbit do nothing.
    let allowed = |m: NavMode| caps.orbit || m != NavMode::Orbit;
    let motion = match toggled_hover {
        Some(p) => modifier_motion(app, ui, ui.is_enabled(), Some(p), mods, picking),
        None => modifier_motion(app, ui, inside, hover, mods, picking),
    }
    .filter(|(m, _)| allowed(*m));
    let mode = motion
        .map(|(m, _)| m)
        .or_else(|| {
            if dragging && app.viewport.axis_drag.is_none() {
                match button {
                    Some(_) => button_mode,
                    // A press held still that opened Select Other stays its own: egui calls it a
                    // drag after 0.8 s, and moving to a row must not turn the view under the list.
                    None if primary_down && !crate::select_other::is_open(app) => primary_nav,
                    None => None,
                }
            } else {
                None
            }
        })
        .filter(|m| allowed(*m));
    let mode = if touch.active { touch.mode } else { mode };
    let edge_roll = match app.preferences.navigation.nav.as_str() {
        "catia" => app.preferences.navigation.catia_edge_roll,
        "freecad" => app.preferences.navigation.freecad_edge_roll,
        _ => false,
    };
    let edge_turn = edge_roll && chord == Some(NavMode::Orbit) && mode == Some(NavMode::Orbit) && !touch.active && motion.is_none();
    let delta = if edge_turn && let Some(now) = app.viewport.nav_pointer {
        ui.input(|i| edge_roll_step(i, rect, now, delta, &mut app.viewport.orbit_circle_entered))
    } else {
        app.viewport.orbit_circle_entered = false;
        delta
    };
    // A pen button set to Orbit turns the view while it's held and the pen moves (`pen_buttons`):
    // only the view the hold started on, as a mouse orbit does, and once a frame. It keeps turning
    // when the pen leaves the view, as a mouse orbit's drag does.
    let pen_from = app.pen_buttons.orbit_from();
    let pen_owns = pen_from.is_some_and(|p| {
        ui.is_enabled() && input_rect.contains(p) && !on_control(p) && ui.ctx().layer_id_at(p).is_none_or(|layer| layer == ui.layer_id())
    });
    if pen_owns && caps.orbit && !touch.active {
        let pen = app.pen_buttons.take_orbit();
        if pen != egui::Vec2::ZERO {
            app.cancel_view_animation();
            orbit(app, rect, f64::from(pen.x), f64::from(pen.y), pen_from);
        }
    }
    if touch.active {
        if caps.orbit && app.preferences.touch_twist_turns && touch.rotation != 0.0 {
            app.viewport.touch.twist_flat = Some(touch_flat);
            touch_twist_turn(app, rect, touch.rotation, touch.centre);
            app.viewport.twist_last = Some(now);
        }
        // Fingers that orbit stop a view change under way; a pan or pinch keeps it going.
        if touch.delta != egui::Vec2::ZERO && touch.mode != Some(NavMode::Pan) {
            app.cancel_view_animation();
        }
        if touch.mode == Some(NavMode::Orbit) && caps.orbit && touch.delta != egui::Vec2::ZERO {
            orbit(app, rect, f64::from(touch.delta.x), f64::from(touch.delta.y), touch.centre);
        } else if touch.mode == Some(NavMode::Pan) && touch.delta != egui::Vec2::ZERO {
            app.pan_or_zoom_view(|app| pan_in_view(app, f64::from(touch.delta.x), f64::from(touch.delta.y), h));
        }
        if touch.zoom.is_finite() && touch.zoom > 0.0 && touch.zoom != 1.0 {
            let anchor = zoom_anchor(app, rect, touch.centre, caps.orbit);
            app.pan_or_zoom_view(|app| zoom_in_view(app, f64::from(touch.zoom).det_powf(-crate::prefs::zoom_sign(app)), anchor));
        }
        if caps.orbit && app.preferences.touch_twist_turns && touch.settle_twist && touch_flat {
            touch_twist_finish(app, rect, touch.centre);
        }
    } else if let Some((mode, delta)) = motion {
        if app.viewport.nav_toggle == Some(mode) {
            ui.ctx().set_cursor_icon(match mode {
                NavMode::Pan => egui::CursorIcon::Move,
                NavMode::Orbit => egui::CursorIcon::Grab,
                NavMode::Zoom => egui::CursorIcon::ResizeVertical,
            });
        }
        if mode == NavMode::Zoom {
            // As a Zoom tool drag (up zooms in unless the preset or the invert-zoom preference
            // turns it round), on what was under the pointer when the mode began.
            if delta.y != 0.0 {
                app.viewport.orbit_free = None;
                let anchor = model_zoom_anchor(app, rect, app.viewport.nav_toggle_at.or(hover), caps.orbit);
                let sign = if crate::prefs::nav_preset(&app.preferences.navigation.nav).reverse_drag_zoom { -1.0 } else { 1.0 };
                let factor = (f64::from(delta.y) * 0.01 * sign * crate::prefs::zoom_sign(app)).det_exp();
                app.pan_or_zoom_view(|app| zoom_in_view(app, factor, anchor));
            }
        } else if delta != egui::Vec2::ZERO {
            let mut params = json!({"motion":if mode == NavMode::Pan {"pan"} else {"orbit"},"delta":[delta.x,delta.y]});
            if mode == NavMode::Orbit {
                let at = hover.unwrap_or(rect.center()) - delta;
                find_lost_view_centre(app, rect, app.viewport.orbit_pivot_at);
                let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at), at);
                (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
                app.viewport.orbit_mark = orbit_mark(app, pivot);
                if app.preferences.navigation.arcball_orbit && !app.viewport.orbit_level {
                    // Pointer-motion orbits (a navigation-bar mode or a modifier without a
                    // captured button) must use the same arcball projection as a drag; the
                    // view.navigate command below only knows the two axis-based styles.
                    app.cancel_view_animation();
                    let current = app.viewport.nav_pointer.or(hover).unwrap_or(rect.center());
                    arcball_camera_styled(app, rect, f64::from(delta.x), f64::from(delta.y), current, pivot);
                } else {
                    if let Some(pivot) = pivot {
                        params["pivot"] = json!(pivot);
                    }
                    camera_motion(app, rect, params);
                }
            } else {
                camera_motion(app, rect, params);
            }
        }
    } else if mode == Some(NavMode::Orbit) {
        let press = ui.input(|i| i.pointer.press_origin());
        app.cancel_view_animation();
        // Shift can be required to enter orbit (middle drag, Alias Shift+Alt),
        // rather than an additional request for snapping. Only an extra modifier snaps.
        let without_shift = egui::Modifiers { shift: false, ..mods };
        let snap = app.preferences.navigation.nav != crate::prefs::OPENSCAD_NAV
            && mods.shift
            && match button {
                Some(b) => crate::prefs::nav_mode(app, b, without_shift) == Some(NavMode::Orbit),
                None => app.viewport.nav.is_some(),
            };
        decide_orbit_flip(app, button, mods);
        decide_orbit_roll(app, button, mods);
        let level_held = !ui.ctx().text_edit_focused() && level_key.held(app, ui.input(|i| i.modifiers));
        decide_orbit_level(app, level_key, level_held, button, mods);
        if let Some(axis) = crate::prefs::axis_orbit::held(app) {
            let now = ui.input(|i| i.pointer.latest_pos());
            axis_orbit_drag(app, rect, press, now, delta, axis);
        } else if left_right_tilt {
            // Gesture's two-button sideways drag tilts around the view's line of sight.
            let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at), press.unwrap_or(rect.center()));
            (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
            app.viewport.orbit_mark = orbit_mark(app, pivot);
            app.viewport.orbit_from = None;
            app.viewport.orbit_free = None;
            let about = pivot.unwrap_or(app.cam.target);
            let coords = app.cam.frame_coords(about);
            app.cam.roll_by(-f64::from(delta.x) * 0.01);
            app.cam.place(about, coords);
        } else if app.viewport.orbit_roll == Some(true) || (edge_turn && app.viewport.nav_pointer.is_some() && !app.viewport.orbit_circle_entered) {
            // A dial: the cursor isn't wrapped, which would jump it across the centre.
            let now = ui.input(|i| i.pointer.latest_pos());
            roll_drag(app, rect, press, now, delta);
        } else {
            let free = mouse_free_orbit(app);
            orbit_drag_styled(app, rect, f64::from(delta.x), f64::from(delta.y), press, snap, true, free);
            wrap_cursor(app, ui, rect);
        }
    } else {
        // A drag that pans for a while (Space held) and orbits again is still one drag: with
        // "A drag keeps the navigation it started with" on, it keeps the free-orbit and roll
        // choices it began with. They are let go when the drag ends (below).
        if !(app.preferences.navigation.nav_drag_keeps_mode && dragging) {
            app.viewport.orbit_flip = None;
            app.viewport.orbit_roll = None;
        }
        app.viewport.orbit_level = false;
        if app.viewport.axis_drag.is_none() {
            app.viewport.orbit_free = None;
        }
        if delta != egui::Vec2::ZERO {
            match mode {
                Some(NavMode::Pan) => app.pan_or_zoom_view(|app| pan_in_view(app, f64::from(delta.x), f64::from(delta.y), h)),
                // Opt-in drag-zoom holds the press point (#7435). Following the moving pointer
                // would slide the zoom away from what was pressed on.
                Some(NavMode::Zoom) => {
                    let press = app.viewport.chord_origin.or_else(|| ui.input(|i| i.pointer.press_origin()));
                    let anchor = model_zoom_anchor(app, rect, press.or(hover), caps.orbit);
                    let sign = if crate::prefs::nav_preset(&app.preferences.navigation.nav).reverse_drag_zoom { -1.0 } else { 1.0 };
                    let horizontal = app.preferences.navigation.nav == "maya"
                        && app.preferences.navigation.maya_horizontal_zoom
                        && button == Some(crate::prefs::NavButton::Right)
                        && mods.alt;
                    let movement = if horizontal { -delta.x } else { delta.y };
                    let f = (f64::from(movement) * 0.01 * sign * crate::prefs::zoom_sign(app)).det_exp();
                    app.pan_or_zoom_view(|app| zoom_in_view(app, f, anchor));
                }
                _ => {}
            }
        }
    }
    if !dragging && motion.is_none() && !(trackpad_orbit && app.viewport.trackpad_gesture) {
        app.viewport.orbit_pivot = None;
        app.viewport.orbit_pivot_at = None;
        app.viewport.orbit_mark = None;
        app.viewport.orbit_from = None;
        app.viewport.orbit_flip = None;
        app.viewport.orbit_roll = None;
        app.viewport.orbit_level = false;
        app.viewport.cursor_wrap = None;
    }
    if app.viewport.spin {
        // A click on the navigation bar (its own button) is not a stop.
        let bar = app
            .viewport
            .layout
            .as_ref()
            .map(|l| l.navigation)
            .unwrap_or_else(|| Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 22.0), vec2(320.0, 30.0)));
        let (pressed, key, dt) = ui.input(|i| {
            (
                i.pointer.any_pressed() && inside && !i.pointer.press_origin().is_some_and(|p| bar.contains(p)),
                !app.viewport.card && i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })),
                i.stable_dt,
            )
        });
        if pressed || key || dragging || motion.is_some() || !caps.orbit {
            app.viewport.spin = false;
        } else {
            find_lost_view_centre(app, rect, app.viewport.spin_pivot_at);
            let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.spin_pivot, app.viewport.spin_pivot_at), rect.center());
            (app.viewport.spin_pivot, app.viewport.spin_pivot_at) = kept;
            app.viewport.orbit_mark = orbit_mark(app, pivot);
            let dx = f64::from(dt.min(0.1)) * 30.0;
            match pivot {
                Some(p) => orbit_about(app, rect, dx, 0.0, p),
                None => orbit_camera(app, dx, 0.0),
            }
            ui.ctx().request_repaint();
        }
    }
    if !app.viewport.spin {
        app.viewport.spin_pivot = None;
        app.viewport.spin_pivot_at = None;
    }
    if !app.cam.is_valid() {
        app.viewport.orbit_free = None;
        app.cam = Camera::default();
        app.fit_view();
    }
    // Even if the shortcut was released first, the mouse release belongs to the zoom gesture.
    let inside = inside && !zoom_drag;
    let primary_nav = if zoom_drag { Some(NavMode::Zoom) } else { primary_nav };
    CameraInput { hover, scroll, mods, middle, secondary_down, primary_down, primary_pressed, inside, axes, pinch, pan, primary_nav, mode }
}

/// Whether the view is moving under a pointer that stays where it is: the wheel, the
/// trackpad or the pinch.
///
/// Such a gesture owns the view, not the pointer: the face under the pointer keeps its
/// highlight for the whole gesture, the way Fusion does (#2130). The caller freezes the
/// hover instead of clearing it. A mouse drag, the spin and an animated view move the
/// pointer's own target instead, and their hover goes off as before.
pub(crate) fn view_moving(app: &SolveApp, scroll: f32, pinch: f32, pan: egui::Vec2) -> bool {
    scroll != 0.0
        || pinch != 1.0
        || pan != egui::Vec2::ZERO
        // A bracketed trackpad scroll keeps the gesture alive between its events, so the
        // highlight does not blink while the fingers rest between two moves.
        || app.viewport.trackpad_gesture
}

/// The hover stays lit while the view moves under a still pointer, and goes off when the
/// pointer's own target moves (a mouse drag, the spin, an animated view) (#2130).
///
/// This is the one place that decides it: the wheel, the trackpad and the pinch move the
/// view under a pointer that stays where it is, so the face under it keeps its highlight
/// for the whole gesture, the way Fusion does; a mouse drag moves the pointer's own
/// target, so its hover goes off as before. With `keep_hover_while_navigating` off the
/// highlight always goes off while the view moves, as it did before the freeze.
pub(crate) fn hover_is_frozen(input: &CameraInput, app: &SolveApp) -> bool {
    if !app.preferences.navigation.keep_hover_while_navigating {
        return false;
    }
    let pointer_owns = input.middle || input.secondary_down || (input.primary_nav.is_some() && input.primary_down);
    view_moving(app, input.scroll, input.pinch, input.pan) && !pointer_owns
}

/// How close to the view's edge (points) an orbit drag moves the cursor to the other side.
const WRAP_MARGIN: f32 = 4.0;

/// An orbit drag that reaches the edge of the view keeps turning: the cursor moves to the other
/// side of the view, so the drag can go on round the model as far as the user likes instead of
/// stopping where the screen ends. One move at a time; the next waits until the pointer has
/// reported the jump ([`unwrapped_delta`]). Where the cursor can't be moved (Wayland, the
/// browser) the request does nothing, the jump never arrives and the drag stops at the edge. A
/// synthetic drag (control channel, scripts) has no real cursor to move. With
/// `orbit_cursor_wrap` off in the preferences the drag stops at the edge of the screen.
pub(crate) fn wrap_cursor(app: &mut SolveApp, ui: &egui::Ui, rect: Rect) {
    if !app.preferences.navigation.orbit_cursor_wrap || app.viewport.cursor_wrap.is_some() || app.synthetic_press {
        return;
    }
    let Some(at) = ui.input(|i| i.pointer.latest_pos()) else { return };
    let Some(to) = wrapped(rect, at) else { return };
    ui.ctx().send_viewport_cmd(egui::ViewportCommand::CursorPosition(to));
    app.viewport.cursor_wrap = Some(to - at);
}

/// Where a pointer at `at`, at or past the edge of `rect`, continues on the opposite side; `None`
/// while it is well inside.
pub(crate) fn wrapped(rect: Rect, at: Pos2) -> Option<Pos2> {
    let inner = rect.shrink(WRAP_MARGIN);
    if !at.is_finite() || !inner.is_finite() || inner.width() < 2.0 * WRAP_MARGIN || inner.height() < 2.0 * WRAP_MARGIN {
        return None;
    }
    let across = |v: f32, lo: f32, hi: f32| {
        if v < lo {
            v + (hi - lo)
        } else if v > hi {
            v - (hi - lo)
        } else {
            v
        }
    };
    let to = inner.clamp(pos2(across(at.x, inner.min.x, inner.max.x), across(at.y, inner.min.y, inner.max.y)));
    (to != at).then_some(to)
}

/// The pointer's motion this frame without the jump of a cursor wrap: the frame that reports it
/// moves the camera only by what the hand did.
fn unwrapped_delta(app: &mut SolveApp, delta: egui::Vec2) -> egui::Vec2 {
    let Some(jump) = app.viewport.cursor_wrap else { return delta };
    if (delta - jump).length() < jump.length() * 0.5 {
        app.viewport.cursor_wrap = None;
        delta - jump
    } else {
        delta
    }
}

/// The 3D mouse's motion this frame (#1336), on a page `rect` whose camera may do `caps`: the cap
/// pans and zooms every page, and turns the view where the page may orbit. In a sketch, turning
/// stays off while the camera is in its initial sketch orientation, unless the user lets the 3D
/// mouse turn sketches (`space_mouse_sketch_orbit`, #2227), as the mouse can. [`handle`] calls it
/// for its page; the 3D mouse only reads the device and queues the motion
/// ([`crate::space_mouse::navigate_frame`]).
pub(crate) fn device(app: &mut SolveApp, rect: Rect, caps: NavCaps) {
    let rect = crate::render_workspace::camera_rect(app, rect);
    if app.viewport.device_motion.is_none() {
        return;
    }
    let sketch_turns = app.preferences.space_mouse_sketch_orbit;
    let sketch_view_is_initial = !sketch_turns
        && crate::sketch_view::active_sketch(app).is_some()
        && solidcraft_engine::view::open_sketch_plane(&app.session).ok().flatten().is_some_and(|plane| {
            let normal = plane.normal();
            let mut initial = app.cam.looking_from(normal);
            if normal.z.abs() > 0.999 {
                initial.yaw = if normal.z > 0.0 { (-plane.x.y).det_atan2(plane.x.x) } else { plane.x.y.det_atan2(plane.x.x) };
            }
            let (right, up, back) = app.cam.basis();
            let (initial_right, initial_up, initial_back) = initial.basis();
            right.dot(initial_right) > 0.999 && up.dot(initial_up) > 0.999 && back.dot(initial_back) > 0.999
        });
    let turn = caps.orbit && !sketch_view_is_initial;
    let height = f64::from(rect.height().max(1.0));
    // A device has no pointer, so opt-in zoom holds the model at the middle of the view (#7435).
    // Off by default: the cap (and a device app, read as one) can pass through the model, as before. The wheel and
    // pinch keep their separate "Zoom to the cursor" preference.
    let anchor = model_zoom_anchor(app, rect, Some(rect.center()), caps.orbit);
    // The point the view turns around, held still on screen and marked with the faint ball
    // (`viewport::paint_device_pivot`). With Orbit around the selection on and something selected,
    // the middle of the selection. Else Traced (`space_mouse_model_pivot`) turns around the model
    // in the middle of the view, else the middle of the bodies in view, so what the user is
    // looking at stays put (#7435). Else (Classic) Preferences' Orbit around decides, as it does
    // for a drag: the world origin, the model point under the pointer, or the view's centre, which
    // is no point and unmarked, as before (#10452). The cap keeps the point it started turning
    // around until it is back at rest (and the view shows it there).
    let cap = app.viewport.device_motion.is_some_and(|m| m.motion.rotation != [0.0; 3]);
    let pivot = if !turn {
        None
    } else if let Some(p) = app.viewport.device_pivot.filter(|_| cap) {
        Some(p)
    } else {
        let p = selection_pivot(app).or_else(|| {
            if app.preferences.space_mouse_model_pivot {
                return Some(pivot_under(app, &projection(app, rect), rect.center()));
            }
            match app.preferences.navigation.orbit_around {
                OrbitAround::ViewCentre => None,
                OrbitAround::Origin => Some(Vec3::ZERO),
                OrbitAround::Cursor => {
                    let at = app.viewport.mouse.filter(|p| rect.contains(*p)).unwrap_or(rect.center());
                    Some(pivot_under(app, &projection(app, rect), at))
                }
            }
        });
        if cap {
            app.viewport.device_pivot = p;
        }
        p
    };
    // Around the view's centre the cap turns about the camera's target, wherever zooms and pans left it.
    // A target they lost is brought back to the model as the cap leaves rest, never during a turn: a
    // part swinging across the middle of the view would catch it there and stay locked (#32316).
    if turn && cap && pivot.is_none() && !app.viewport.device_turning {
        find_lost_target(app, rect);
    }
    if cap {
        app.viewport.device_turning = true;
    }
    if let Some(queued) = app.viewport.device_motion.take() {
        let before = app.cam;
        let lock = app.preferences.space_mouse_horizon_lock;
        let (free, fov) = (device_free_orbit(&app.preferences), app.view_fov());
        let held = ["yaw", "pitch", "roll"].into_iter().any(|axis| crate::view_angles::locked_angle(app, axis));
        with_fov(&mut app.cam, fov, |cam| device_camera_held(cam, queued.motion, queued.seconds, height, turn, free, lock, held, anchor, pivot));
        app.cam = crate::view_angles::keep_locked(app, before, app.cam);
    }
}

/// Whether the 3D mouse, or a device app read as one, turns the view freely: its own orbit style, or
/// the mouse's `free_orbit` while it follows the mouse (the default).
pub(crate) fn device_free_orbit(preferences: &crate::prefs::Prefs) -> bool {
    match preferences.space_mouse_orbit_style {
        crate::prefs::SpaceMouseOrbit::SameAsMouse => preferences.navigation.free_orbit,
        crate::prefs::SpaceMouseOrbit::Free => true,
        crate::prefs::SpaceMouseOrbit::Turntable => false,
    }
}

/// The 3D mouse's cap is back at rest: the next push picks what the view turns around afresh, and may
/// bring a lost view centre back to the model ([`device`]).
pub(crate) fn device_at_rest(app: &mut SolveApp) {
    app.viewport.device_pivot = None;
    app.viewport.device_turning = false;
}

/// How far a full deflection of the 3D mouse's cap moves the view in a second ([`device_camera`]):
/// pans this share of the view's height,
pub(crate) const CAP_PAN_PER_SECOND: f64 = 0.6;
/// zooms by `e^` this,
pub(crate) const CAP_ZOOM_PER_SECOND: f64 = 1.5;
/// turns the upright orbit as a pointer drag of this many points does,
pub(crate) const CAP_ORBIT_POINTS_PER_SECOND: f64 = 250.0;
/// and turns the free orbit and the roll by this many radians.
pub(crate) const CAP_RADIANS_PER_SECOND: f64 = 2.0;

/// With the horizon lock, the share of a roll left after a second is `e^-HORIZON_LEVEL_RATE`.
const HORIZON_LEVEL_RATE: f64 = 8.0;

/// Ease `cam`'s roll toward level over `seconds` (the 3D mouse horizon lock): the short way
/// round, never past level, and exactly level once within a hair, so a view that is level stays
/// exactly level. Level is no roll, or, with `over_poles` (free orbit tilts on over the top, so
/// the view may be upside down), the nearest half turn.
fn level_horizon(cam: &mut Camera, seconds: f64, over_poles: bool) {
    use std::f64::consts::{PI, TAU};
    if !cam.roll.is_finite() {
        cam.roll = 0.0;
        return;
    }
    let level = if over_poles { (cam.roll / PI).round() * PI } else { 0.0 };
    let off = (cam.roll - level + PI).rem_euclid(TAU) - PI;
    let eased = off * (-HORIZON_LEVEL_RATE * seconds).det_exp();
    cam.roll = level + if eased.abs() < 1e-4 { 0.0 } else { eased };
}

/// `seconds` of 3D mouse `motion` on `cam`, in a view `height` points tall. A full deflection
/// pans about 0.6 of the view's height a second and turns about two radians a second, whatever
/// the frame rate. With `turn` off the view keeps its orientation. `anchor` is the model point the
/// view holds while it zooms, as the wheel's cursor point (none zooms through the model, #7435).
/// `pivot` is the point the view turns around and keeps still on screen (none: the view's centre).
/// Reverse zoom direction is a wheel setting and leaves the cap alone: the cap's own direction is
/// its per-axis invert, already in `motion` (#8993). With `horizon_lock` the view never rolls:
/// `free_orbit` then only lets the tilt go on over the poles, as the mouse's upright free orbit
/// does (see [`level_horizon`]).
pub(crate) fn device_camera(
    cam: &mut Camera,
    motion: Motion,
    seconds: f64,
    height: f64,
    turn: bool,
    free_orbit: bool,
    horizon_lock: bool,
    anchor: Option<Vec3>,
    pivot: Option<Vec3>,
) {
    device_camera_held(cam, motion, seconds, height, turn, free_orbit, horizon_lock, false, anchor, pivot);
}

/// [`device_camera`], where with `held` an angle of the view is locked in the View angles card
/// ([`crate::view_angles::keep_locked`]).
fn device_camera_held(
    cam: &mut Camera,
    motion: Motion,
    seconds: f64,
    height: f64,
    turn: bool,
    free_orbit: bool,
    horizon_lock: bool,
    held: bool,
    anchor: Option<Vec3>,
    pivot: Option<Vec3>,
) {
    if !(seconds > 0.0) || !seconds.is_finite() {
        return;
    }
    let [x, y, z] = motion.translation;
    let [rx, ry, rz] = motion.rotation;
    // Logical 3DxWare coordinates are X = left/right, Y = zoom and Z = up/down. The user's
    // profile can swap the physical forward/back and up/down axes before they reach here.
    let pan = height * CAP_PAN_PER_SECOND * seconds;
    cam.pan(x * pan, z * pan, height);
    cam.zoom_at((-y * CAP_ZOOM_PER_SECOND * seconds).det_exp(), anchor);
    if turn {
        // These are logical 3DxWare coordinates after the profile mapping: Rx is Tilt, Ry is
        // Roll and Rz is Spin. The KMJ profile swaps physical Ry/Rz for the selected navigation
        // mode, so swapping them again here would make Roll behave like Spin.
        let keep = pivot.map(|p| (p, cam.frame_coords(p)));
        if horizon_lock {
            // The horizon stays level: Tilt tilts, Roll and Spin both turn about the world's up
            // axis, and a roll the view already has is eased out. With free orbit the tilt goes
            // on over the poles (the mouse's upright free orbit); without it, it stops at them.
            let points = CAP_ORBIT_POINTS_PER_SECOND * seconds;
            let (turn, tilt) = ((ry + rz) * points, rx * points);
            if free_orbit {
                cam.orbit_unlimited(turn, tilt);
            } else {
                cam.orbit(turn, tilt);
            }
            level_horizon(cam, seconds, free_orbit);
        } else if free_orbit {
            cam.rotate_in_view(Vec3::new(-rx, -ry, rz) * (CAP_RADIANS_PER_SECOND * seconds));
        } else {
            let points = CAP_ORBIT_POINTS_PER_SECOND * seconds;
            orbit_on_screen(cam, ry * points, rx * points, held);
            cam.roll_by(rz * CAP_RADIANS_PER_SECOND * seconds);
        }
        if let Some((p, coords)) = keep {
            cam.place(p, coords);
        }
    }
}

/// A 3D mouse's turn in the upright (turntable) orbit: `dx` and `dy` are screen deltas, as for
/// [`Camera::orbit`], which turns about the unrolled view's axes. The device's Spin rolls the
/// view, so its Tilt and Turn are taken back through that roll first: rolled upside down (#10083)
/// or on its side, the cap still turns the view the way it is pushed on screen, not the way the
/// world's axes lie. Unrolled, this is [`Camera::orbit`] exactly.
///
/// Where the view stands at the stop, straight above or below, Tilt taken through a roll of a
/// quarter turn only spun the picture and never left the stop (#14597). Heading and roll turn the
/// same picture there, so a push that is mostly Tilt first carries the roll over to the heading: the
/// picture stays, Tilt leads away from the stop, and the stop itself stays. A push that is mostly Turn
/// goes through the roll, as it does elsewhere. With `held`, an angle of the view is locked, and the
/// two may not trade places.
fn orbit_on_screen(cam: &mut Camera, dx: f64, dy: f64, held: bool) {
    if !held && dy.abs() > dx.abs() {
        roll_to_heading_at_the_stop(cam);
    }
    let (sin, cos) = cam.roll.det_sin_cos();
    cam.orbit(dx * cos + dy * sin, dy * cos - dx * sin);
}

/// Where the view is at [`Camera::orbit`]'s stop, straight above or below: the same picture with its
/// roll carried over to the heading. A view more upside down than upright stays upside down.
fn roll_to_heading_at_the_stop(cam: &mut Camera) {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    if !cam.roll.is_finite() || !(cam.pitch.abs() >= FRAC_PI_2 - 1e-4) {
        return;
    }
    let off_upright = (cam.roll + PI).rem_euclid(TAU) - PI;
    let kept = if off_upright.abs() <= FRAC_PI_2 { 0.0 } else { PI.copysign(off_upright) };
    cam.yaw = (cam.yaw - (off_upright - kept) * cam.pitch.signum()) % TAU;
    cam.roll = kept;
}

/// Six principal views, twelve edge diagonals and eight isometric corner directions.
pub(crate) fn snap_directions() -> impl Iterator<Item = Vec3> {
    [-1.0, 0.0, 1.0].into_iter().flat_map(|x| {
        [-1.0, 0.0, 1.0].into_iter().flat_map(move |y| [-1.0, 0.0, 1.0].into_iter().filter_map(move |z| Vec3::new(x, y, z).normalized()))
    })
}

/// Snap to the nearest standard or diagonal direction in the user's up-axis frame.
pub(crate) fn snapped_axis_camera(cam: Camera) -> Camera {
    let b = cam.to_frame(cam.back());
    let dir = snap_directions().max_by(|a, c| a.dot(b).total_cmp(&c.dot(b))).unwrap_or(Vec3::Z);
    let mut to = cam.looking_from(cam.from_frame(dir));
    if dir.x == 0.0 && dir.y == 0.0 {
        to.yaw = nearest_quarter_turn(cam.yaw);
    }
    to
}

/// Choose the closest quarter-turn picture orientation without losing roll at a pole.
fn snapped_quarter_roll(mut target: Camera, reference: Camera) -> Camera {
    let (right, up, back) = reference.basis();
    let mut best = target;
    let mut best_score = f64::NEG_INFINITY;
    for quarter in 0..4 {
        target.roll = f64::from(quarter) * std::f64::consts::FRAC_PI_2;
        let (r, u, b) = target.basis();
        // Maximizing the rotation trace minimizes the angular distance between orientations.
        let score = r.dot(right) + u.dot(up) + b.dot(back);
        if score > best_score {
            best = target;
            best_score = score;
        }
    }
    best
}

/// Orbit by a pointer drag. With `snap` the displayed view is the nearest standard or diagonal
/// direction at once; the unsnapped orbit is kept in `orbit_free` so many small deltas still
/// cross snap boundaries. A small angular margin avoids flicker at a boundary.
pub(crate) fn orbit_drag(app: &mut SolveApp, rect: Rect, dx: f64, dy: f64, press: Option<Pos2>, snap: bool, around_cursor: bool) {
    let free = app.preferences.navigation.free_orbit;
    orbit_drag_styled(app, rect, dx, dy, press, snap, around_cursor, free);
}

/// [`orbit_drag`] in the orbit style `free` names, which a mouse drag takes from
/// [`mouse_free_orbit`].
fn orbit_drag_styled(app: &mut SolveApp, rect: Rect, dx: f64, dy: f64, press: Option<Pos2>, snap: bool, around_cursor: bool, free_style: bool) {
    if around_cursor {
        find_lost_view_centre(app, rect, app.viewport.orbit_pivot_at);
    }
    let displayed = app.cam;
    let previous_free = app.viewport.orbit_free.take();
    if let Some(free) = previous_free {
        app.cam = free;
    }
    if around_cursor {
        orbit_styled(app, rect, dx, dy, press, free_style);
    } else if app.preferences.navigation.arcball_orbit && !app.viewport.orbit_level {
        let current = app.viewport.nav_pointer.or(app.viewport.mouse).or(press).unwrap_or(rect.center());
        arcball_camera_styled(app, rect, dx, dy, current, None);
    } else {
        orbit_camera_styled(app, dx, dy, free_style);
    }
    let pivot = if let Some(centre) = app.viewport.selection_preview_centre {
        Some(centre)
    } else if around_cursor {
        match app.preferences.navigation.orbit_around {
            // A CATIA middle click's point overrides the origin, for the snap as for the turn.
            crate::prefs::OrbitAround::Origin if centred_pivot(app).is_none() && selection_pivot(app).is_none() => Some(Vec3::ZERO),
            _ => app.viewport.orbit_pivot,
        }
    } else {
        None
    };
    snap_orbit_with_pivot(app, displayed, previous_free, snap, free_style, pivot);
}

/// Orbit drag for the custom Navigator: rotates about `Origin` when configured, otherwise
/// about the model's visible center (`kept_view_middle`) so the object turns in place (#26176).
pub(crate) fn orbit_custom_gizmo(app: &mut SolveApp, rect: Rect, dx: f64, dy: f64, snap: bool) {
    let free_style = app.preferences.navigation.free_orbit;
    if app.preferences.navigation.orbit_around != OrbitAround::Origin {
        find_lost_view_middle(app, rect, app.viewport.orbit_pivot_at);
    }
    let displayed = app.cam;
    let previous_free = app.viewport.orbit_free.take();
    if let Some(free) = previous_free {
        app.cam = free;
    }
    let (pivot, kept) = match app.preferences.navigation.orbit_around {
        crate::prefs::OrbitAround::Origin => (Some(Vec3::ZERO), (Some(Vec3::ZERO), None)),
        crate::prefs::OrbitAround::ViewCentre | crate::prefs::OrbitAround::Cursor => {
            let (p, chosen_at) = kept_view_middle(app, rect, app.viewport.orbit_pivot_at.map(|s| (app.viewport.orbit_pivot, s)));
            (p, (p, chosen_at))
        }
    };
    (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
    app.viewport.orbit_mark = orbit_mark(app, pivot);
    apply_orbit_with_pivot(app, rect, dx, dy, pivot, free_style);
    snap_orbit_with_pivot(app, displayed, previous_free, snap, free_style, pivot);
}

fn snap_orbit_with_pivot(app: &mut SolveApp, displayed: Camera, previous_free: Option<Camera>, snap: bool, free_style: bool, pivot: Option<Vec3>) {
    let free = app.cam;
    app.viewport.orbit_free = Some(free);
    if !snap {
        if free_style {
            app.viewport.orbit_free = None;
        }
        return;
    }
    let mut target = snapped_axis_camera(free);
    // Keep the direction already chosen unless the orbit has clearly left it.
    if previous_free.is_some_and(|p| p != displayed) {
        let b = free.back();
        if displayed.back().dot(b) + 0.025 >= target.back().dot(b) {
            target.yaw = displayed.yaw;
            target.pitch = displayed.pitch;
        }
    }
    if free_style {
        target = snapped_quarter_roll(target, free);
    }
    app.cam = target;
    if let Some(p) = pivot {
        app.cam.place(p, displayed.frame_coords(p));
    }
}

/// A preset's middle click (#14589): the point under the pointer, or the middle of the bodies in view
/// over empty space, comes to the middle of the view, and orbits turn about it from then on
/// (`centred_pivot`). Only a click counts: a drag pans or turns, a middle press that a chord
/// button joined is a turn or zoom, and the second click of a double-click is Fit's
/// (`double`: [`middle_double_click`] took it; a left click then a middle click is no double).
fn middle_click_recentre(app: &mut SolveApp, ui: &egui::Ui, inside: bool, rect: Rect, double: bool) {
    if !crate::prefs::middle_click_centres(app) {
        app.viewport.chord_press = false;
        return;
    }
    // egui tells the click from a drag, as for the middle double-click: a press that any pointer
    // move took further than its click distance from where it went down, even one that came back,
    // or that was held too long, is a drag, and its release is no click.
    let (pressed, released, clicked, pos) = ui.input(|i| {
        (
            i.pointer.button_pressed(egui::PointerButton::Middle),
            i.pointer.button_released(egui::PointerButton::Middle),
            i.pointer.button_clicked(egui::PointerButton::Middle),
            i.pointer.latest_pos(),
        )
    });
    if pressed {
        app.viewport.chord_press = true;
    }
    // A chord button joining the press makes it a turn or a zoom, whatever the pointer did.
    if app.viewport.chord_latched {
        app.viewport.chord_press = false;
    }
    if !app.viewport.chord_press || !released {
        return;
    }
    app.viewport.chord_press = false;
    let Some(at) = pos else { return };
    if !clicked || !inside || double {
        return;
    }
    // The picked point, else the middle of the bodies in view: the same choice an orbit makes
    // when it turns about the cursor.
    let pivot = pivot_under(app, &projection(app, rect), at);
    if !pivot.is_finite() {
        return;
    }
    // `place` puts `pivot` at the given point of the camera's frame, whose origin is the middle
    // of the view: the point comes there with the distance unchanged. A pan.
    app.pan_or_zoom_view(|app| app.cam.place(pivot, Vec3::ZERO));
    set_centred_pivot(app, Some(pivot));
}

/// Whether the views' orientations are linked: their cameras turn together, so a middle
/// click's point is the one they all turn about.
fn orientation_linked(app: &SolveApp) -> bool {
    use solidcraft_views::CameraLinkMode::{Both, Orientation};
    app.docs.views.is_tiled() && matches!(app.docs.views.camera_link(), Orientation | Both)
}

/// Set, or with `None` drop, the point a middle click chose to turn about (#14589). Each
/// view keeps its own; views whose orientations are linked share one.
pub(crate) fn set_centred_pivot(app: &mut SolveApp, pivot: Option<Vec3>) {
    app.viewport.centred_pivot = pivot;
    if orientation_linked(app) {
        app.viewport.linked_centred_pivot = pivot;
    }
}

/// The point a middle click chose to turn about, if the preset centres on a middle click.
pub(crate) fn centred_pivot(app: &SolveApp) -> Option<Vec3> {
    if !crate::prefs::middle_click_centres(app) {
        return None;
    }
    if orientation_linked(app) { app.viewport.linked_centred_pivot } else { app.viewport.centred_pivot }
}

/// A middle-button double-click goes Home (or fits, or nothing: Preferences › Navigation). Only
/// clicks count: a press that moves (a pan or orbit drag) or is held is not one, and the two
/// clicks must both be the middle button's, close together in time and place. Returns whether
/// this frame's middle click was such a double-click's second.
pub(crate) fn middle_double_click(app: &mut SolveApp, ui: &egui::Ui, rect: Rect, inside: bool, hover: Option<Pos2>) -> bool {
    use egui::PointerButton::Middle;
    let (double, releases, middle, other, dragging) = ui.input(|i| {
        (
            i.pointer.button_double_clicked(Middle),
            i.events.iter().filter(|e| matches!(e, egui::Event::PointerButton { button: Middle, pressed: false, .. })).count(),
            i.pointer.button_clicked(Middle),
            egui::PointerButton::ALL.into_iter().any(|b| b != Middle && i.pointer.button_clicked(b)),
            i.pointer.is_decidedly_dragging(),
        )
    });
    // FreeCAD's Blender style re-centres the view on a quick middle click. SolidCraft's
    // double-click preference stays in charge of Home/Fit, so only the opt-in arcball mode adds it.
    // A preset whose middle click already centres (CATIA, `middle_click_recentre`) keeps its own.
    let single =
        app.preferences.navigation.arcball_orbit && !crate::prefs::middle_click_centres(app) && middle && inside && !other && !dragging && !double;
    if single {
        let at = hover.unwrap_or(rect.center());
        let point = crate::prefs::pivot_under(app, &crate::viewport::projection(app, rect), at);
        app.pan_or_zoom_view(|app| app.cam.target = point);
    }
    // egui pairs clicks of any buttons; the first click must have been the middle one too (or
    // both arrive in this frame).
    // A chord release cannot be either half of a middle double-click.
    if middle && app.viewport.chord_latched {
        app.viewport.middle_clicked = false;
        return false;
    }
    let go = double && inside && !other && (app.viewport.middle_clicked || releases >= 2);
    app.viewport.middle_clicked = if other || dragging || go { false } else { middle || app.viewport.middle_clicked };
    if !go {
        return false;
    }
    match crate::prefs::MiddleDoubleClick::of_id(&app.preferences.navigation.middle_double_click) {
        crate::prefs::MiddleDoubleClick::Home => app.animate_view("home"),
        crate::prefs::MiddleDoubleClick::Fit => app.animate_fit_all(),
        crate::prefs::MiddleDoubleClick::Off => {}
    }
    true
}

/// Orbit by pixel deltas about the configured centre: the view's centre (default, see
/// [`view_middle`]), the world origin, or the model point that was under the cursor when the drag
/// began. Every pivot is kept still on screen; a cursor drag that begins over empty space turns
/// around the centre of the visible geometry instead, so the model never swings around a far-off
/// point. The cursor pivot is chosen once, when the drag begins; the view-centre pivot too, while
/// it stays under the middle of the view (see [`kept_view_middle`]).
pub fn orbit(app: &mut SolveApp, rect: egui::Rect, dx: f64, dy: f64, press: Option<Pos2>) {
    let free = app.preferences.navigation.free_orbit;
    find_lost_view_centre(app, rect, app.viewport.orbit_pivot_at);
    orbit_styled(app, rect, dx, dy, press, free);
}

/// [`orbit`] in the orbit style `free_style` names (the trackpad and the other callers use the
/// `free_orbit` preference; a mouse drag takes it from [`mouse_free_orbit`]).
fn orbit_styled(app: &mut SolveApp, rect: egui::Rect, dx: f64, dy: f64, press: Option<Pos2>, free_style: bool) {
    let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at), press.unwrap_or(rect.center()));
    (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
    app.viewport.orbit_mark = orbit_mark(app, pivot);
    // The Keep level key held (#29141) turns the arcball into the level orbit while it is down.
    if app.preferences.navigation.arcball_orbit && !app.viewport.orbit_level {
        let current = app.viewport.nav_pointer.or(app.viewport.mouse).or(press).unwrap_or(rect.center());
        arcball_camera_styled(app, rect, dx, dy, current, pivot);
        return;
    }
    apply_orbit_with_pivot(app, rect, dx, dy, pivot, free_style);
}

fn apply_orbit_with_pivot(app: &mut SolveApp, rect: egui::Rect, dx: f64, dy: f64, pivot: Option<Vec3>, free_style: bool) {
    if free_style {
        app.viewport.orbit_from = None;
        match pivot {
            Some(p) => orbit_about_styled(app, rect, dx, dy, p, free_style),
            None => orbit_camera_styled(app, dx, dy, free_style),
        }
        return;
    }
    // The drag's whole turn so far, applied to the camera it began with: the view depends on
    // where the pointer is, not on the path it took (once the view is upright; while it stands
    // up, each step turns through the roll it has then), so fast or erratic drags (a pitch held
    // at straight up or down for a while, many tiny steps) can't drift. Anything else that moves
    // the camera meanwhile (a wheel zoom, a new pivot) starts the sum again from there.
    let from = match app.viewport.orbit_from {
        Some(f) if f.last == app.cam && f.pivot == pivot => f,
        _ => OrbitFrom { start: app.cam, dx: 0.0, dy: 0.0, pivot, last: app.cam },
    };
    if !app.preferences.navigation.upright_orbit_unrolls {
        // Off: a rolled view keeps its roll and turns about the world's up axis, as before.
        let (dx, dy) = (from.dx + dx, from.dy + dy);
        app.cam = from.start;
        match pivot {
            Some(p) => app.cam.orbit_about(dx, dy, p),
            None => app.cam.orbit(dx, dy),
        }
        app.viewport.orbit_from = Some(OrbitFrom { dx, dy, last: app.cam, ..from });
        return;
    }
    // A rolled view (facing a sketch on a tilted plane rolls it to square the sketch's axes)
    // stands upright again as the pointer moves: the upright orbit turns about the world's up
    // axis, and kept rolled (upside down, say) the model turned against the pointer and never
    // stood up again. Each step turns the way it goes on screen through the roll the view has,
    // and takes the roll a step nearer upright at a steady rate, so short strokes add up as one
    // long drag does.
    let roll = (app.cam.roll + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let (sin, cos) = roll.det_sin_cos();
    let unroll = (dx.det_hypot(dy) * std::f64::consts::PI / UNROLL_TRAVEL).min(roll.abs());
    let (dx, dy) = (from.dx + dx * cos + dy * sin, from.dy + dy * cos - dx * sin);
    app.cam = from.start;
    let keep = pivot.map(|p| (p, app.cam.frame_coords(p)));
    app.cam.orbit(dx, dy);
    app.cam.roll = roll - roll.signum() * unroll;
    if let Some((p, coords)) = keep {
        app.cam.place(p, coords);
    }
    app.viewport.orbit_from = Some(OrbitFrom { dx, dy, last: app.cam, ..from });
}

/// How far (points) the pointer goes in an upright orbit while an upside-down view stands upright.
const UNROLL_TRAVEL: f64 = 240.0;

/// Take `cam`'s roll `travel` points of pointer motion nearer a level horizon, at the upright
/// orbit's rate ([`UNROLL_TRAVEL`]): the short way round to the nearest half turn (upright, or
/// upside down past the top), never past it, and exactly level once there (#29141).
fn unroll_to_horizon(cam: &mut Camera, travel: f64) {
    use std::f64::consts::{PI, TAU};
    if !cam.roll.is_finite() {
        cam.roll = 0.0;
        return;
    }
    let level = (cam.roll / PI).round() * PI;
    let off = (cam.roll - level + PI).rem_euclid(TAU) - PI;
    let step = if travel.is_finite() { (travel.max(0.0) * PI / UNROLL_TRAVEL).min(off.abs()) } else { 0.0 };
    cam.roll = if step >= off.abs() { level } else { level + off - off.signum() * step };
}

/// The point to mark while an orbit turns about `pivot`: only when Orbit around names one the user
/// cannot see (the origin, the model point under the cursor, the middle of the selection; the
/// view's centre is what the eye already holds still) and Mark the orbit point is on (#17474).
fn orbit_mark(app: &SolveApp, pivot: Option<Vec3>) -> Option<Vec3> {
    pivot.filter(|_| {
        app.preferences.navigation.mark_orbit_point
            && (app.preferences.navigation.arcball_orbit
                || app.preferences.navigation.orbit_around != OrbitAround::ViewCentre
                || selection_orbits(app))
    })
}

/// Whether Orbit around the selection is on and something is selected, or, with Keep the orbit
/// center on, the middle of an earlier selection is kept.
fn selection_orbits(app: &SolveApp) -> bool {
    app.preferences.navigation.orbit_around_selection && (!app.session.selection.is_empty() || kept_selection_pivot(app).is_some())
}

/// The middle of the box around what is selected now, where the view shows it. None when nothing
/// is selected or the selection has no place in the view (a parameter, a hidden body).
fn live_selection_pivot(app: &SolveApp) -> Option<Vec3> {
    if app.session.selection.is_empty() {
        return None;
    }
    let c = crate::viewport::selection_bounds(app)?.center();
    (c.x.is_finite() && c.y.is_finite() && c.z.is_finite()).then_some(c)
}

/// The middle of the last selection, while Keep the orbit center is on.
fn kept_selection_pivot(app: &SolveApp) -> Option<Vec3> {
    app.preferences.navigation.orbit_keep_selection_centre.then(|| app.viewport.kept_selection_pivot.as_ref().map(|(_, p)| *p)).flatten()
}

/// Keep the middle of the selection for Keep the orbit center: worked out once each time the
/// selection changes, so clearing the selection leaves the last one's middle in place. A
/// selection with no place in the view (a parameter) leaves the point it had.
fn remember_selection_pivot(app: &mut SolveApp) {
    if !(app.preferences.navigation.orbit_around_selection && app.preferences.navigation.orbit_keep_selection_centre) {
        app.viewport.kept_selection_pivot = None;
        return;
    }
    if app.session.selection.is_empty() || app.viewport.kept_selection_pivot.as_ref().is_some_and(|(s, _)| *s == app.session.selection) {
        return;
    }
    let point = live_selection_pivot(app).or_else(|| app.viewport.kept_selection_pivot.as_ref().map(|(_, p)| *p));
    app.viewport.kept_selection_pivot = point.map(|p| (app.session.selection.clone(), p));
}

/// The point an orbit turns about while Orbit around the selection is on: the middle of the box
/// around what is selected, where the view shows it. With nothing selected, the middle of the last
/// selection while Keep the orbit center is on. None when the option is off, nothing is selected
/// (and nothing is kept), or the selection has no place in the view (a parameter, a hidden body).
pub(crate) fn selection_pivot(app: &SolveApp) -> Option<Vec3> {
    if !app.preferences.navigation.orbit_around_selection {
        return None;
    }
    if app.session.selection.is_empty() { kept_selection_pivot(app) } else { live_selection_pivot(app) }
}

/// The point an orbit turns about, by Orbit around: the view's centre ([`view_middle`]), the world origin, or the
/// model point under `at` when the turn began. `kept` is what the turn began with: its point and, for the view's
/// centre, the screen point that was chosen under; the second value returned is to be kept for its next step. One
/// function for the drag orbit and continuous orbit (which starts at the middle of the view), so both turn about
/// the same point.
fn orbit_pivot(app: &SolveApp, rect: Rect, kept: KeptPivot, at: Pos2) -> (Option<Vec3>, KeptPivot) {
    // Read-only previews have no pickable surfaces. Never use a point from the model behind them.
    if let Some(centre) = app.viewport.selection_preview_centre {
        return (Some(centre), (Some(centre), None));
    }
    // A CATIA middle click chose the point to turn about (#14589).
    if let Some(p) = centred_pivot(app) {
        return (Some(p), (Some(p), None));
    }
    // Orbit around the selection: its middle. The selection does not change while the view
    // turns, so every step finds the same point.
    if let Some(p) = selection_pivot(app) {
        return (Some(p), (Some(p), None));
    }
    match app.preferences.navigation.orbit_around {
        OrbitAround::ViewCentre => {
            let (p, chosen_at) = kept_view_middle(app, rect, kept.1.map(|s| (kept.0, s)));
            (p, (p, chosen_at))
        }
        OrbitAround::Origin => (Some(Vec3::ZERO), kept),
        OrbitAround::Cursor => {
            let p = kept.0.unwrap_or_else(|| pivot_under(app, &projection(app, rect), at));
            (Some(p), (Some(p), None))
        }
    }
}

/// What an orbit keeps from one step to the next: its pivot, and where on screen a view-centre pivot (or, while
/// that is `None`, the camera's target) was when it was chosen.
type KeptPivot = (Option<Vec3>, Option<Pos2>);

/// [`view_middle`] for an orbit under way, with the screen point it was chosen under: the choice it
/// began with (a point, or `None` for the camera's target) while that point is still where it was on
/// screen (turning about it keeps it there), else the choice for the view now, as after a pan or a
/// zoom in the same gesture. The free view's middle itself is no test: Home's framing point moves as
/// the model's outline turns, most near the top view, and choosing again there swung the model aside
/// (#16091).
fn kept_view_middle(app: &SolveApp, rect: Rect, kept: Option<(Option<Vec3>, Pos2)>) -> (Option<Vec3>, Option<Pos2>) {
    let proj = projection(app, rect);
    let screen = |p: Option<Vec3>| proj.to_screen(p.unwrap_or(app.cam.target)).filter(|s| s.is_finite());
    if let Some((p, at)) = kept
        && screen(p).is_some_and(|s| s.distance(at) < 0.5)
    {
        return (p, Some(at));
    }
    let p = view_middle(app, rect);
    (p, screen(p))
}

/// The screen point Home and Fit centre the model on, through the one function they use
/// ([`crate::viewport_layout::framing_centre`]), so the pivot is exactly where Home leaves the model; the free
/// view's middle (`Layout::middle`) when there is no model to frame. With the navigators' Fit on, Home and
/// the navigators frame their own way, while Fit keeps the plain framing ([`navigator_home_centre`]).
fn home_centre(app: &SolveApp) -> Option<Pos2> {
    let layout = app.viewport.layout.as_ref()?;
    let bounds = crate::viewport::view_bounds(app);
    navigator_home_centre(app, &bounds, layout)
        .or_else(|| crate::viewport_layout::framing_centre(app.cam, &bounds, layout))
        .or_else(|| Some(layout.middle.center()))
}

/// With the navigators' Fit on (#10091), the screen point where Home and the navigators put the middle
/// of `bounds`, while the model's middle is there now: their camera (`SolveApp::navigator_fitted_bounds`)
/// aims at the model's middle, at the view's centre unless the shared panel frame moves it. Fit still
/// frames the plain way, so after Fit, a pan or a zoom the model's middle is elsewhere and this is `None`.
fn navigator_home_centre(app: &SolveApp, bounds: &solidcraft_engine::geom::Aabb3, layout: &crate::viewport_layout::Layout) -> Option<Pos2> {
    if !app.preferences.navigation.navigator_fit {
        return None;
    }
    let at = screen_middle(app, app.navigator_fitted_bounds(app.cam, bounds)?, bounds, layout)?;
    let now = screen_middle(app, app.cam, bounds, layout)?;
    (now.distance(at) < 0.5).then_some(at)
}

/// Where `cam` shows the middle of `bounds` in the laid-out view, at the angle the view draws with.
fn screen_middle(app: &SolveApp, mut cam: Camera, bounds: &solidcraft_engine::geom::Aabb3, layout: &crate::viewport_layout::Layout) -> Option<Pos2> {
    cam.fov = app.view_fov();
    let vp = layout.viewport;
    // The depth range only clips; it moves no point across the screen.
    let (x, y, _) = cam.to_screen(bounds.center(), f64::from(vp.width()), f64::from(vp.height()), bounds.diagonal().max(1.0))?;
    let at = pos2(vp.left() + x as f32, vp.top() + y as f32);
    at.is_finite().then_some(at)
}

/// What orbit around the view's centre turns about: the middle of the model the view shows, the
/// point a pan moves and a fit frames. Right after a Home or a Fit that middle is where Home puts
/// the model, the framing point of the view: the middle of the part of the view the panels leave
/// free (`Layout::middle`), which with the Browser open lies beside the window's centre, and
/// turning about the window's centre swung the model off to one side (#14651). A zoom and a pan
/// move the model away from that point, and a pivot left there turns the view about a place the
/// model is not at, so the model swings around the view's centre instead of turning in place
/// (#17815). With no model in the view the framing point stands in for it. `None`, so that the
/// camera turns about its target, before the view is first laid out, in the Render workspace (which
/// frames its own picture), when the framing point is within half a point of the window's centre,
/// and when the camera gives no finite point.
pub(crate) fn view_middle(app: &SolveApp, rect: Rect) -> Option<Vec3> {
    if crate::render_workspace::active(app) {
        return None;
    }
    if let Some(middle) = model_middle_in_view(app, rect) {
        return Some(middle);
    }
    let middle = home_centre(app)?;
    if !middle.is_finite() || middle.distance(rect.center()) < 0.5 {
        return None;
    }
    let proj = projection(app, rect);
    let (origin, dir) = proj.ray(middle);
    let back = proj.cam.back();
    let along = dir.dot(back);
    if along.abs() < 1e-9 {
        return None;
    }
    let p = origin + dir * ((proj.cam.target - origin).dot(back) / along);
    p.is_finite().then_some(p)
}

/// The middle of the model, while the view shows it: a turn about it keeps it still on screen, so the
/// model turns in place.
fn model_middle_in_view(app: &SolveApp, rect: Rect) -> Option<Vec3> {
    let bounds = crate::viewport::view_bounds(app);
    if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
        return None;
    }
    let middle = bounds.center();
    projection(app, rect).to_screen(middle).is_some_and(|at| rect.contains(at)).then_some(middle)
}

/// A drag on the axis view turns about the camera's target unless Orbit around is the origin. A target
/// that earlier zooms and pans lost is brought back to the model as the drag's first step turns the
/// view, never later in the drag: a part swinging across the middle of the view would catch it there
/// and stay locked (#32316). A click that doesn't drag leaves it alone.
pub(crate) fn axis_orbit_begins(app: &mut SolveApp, rect: Rect) {
    if app.preferences.navigation.orbit_around != OrbitAround::Origin {
        find_lost_target(app, rect);
    }
}

/// [`find_lost_view_middle`] for an orbit by Orbit around: only around the view's centre, with no
/// chosen or selected point to turn about.
fn find_lost_view_centre(app: &mut SolveApp, rect: Rect, kept_at: Option<Pos2>) {
    if app.viewport.selection_preview_centre.is_some() {
        return;
    }
    if app.preferences.navigation.orbit_around == OrbitAround::ViewCentre && centred_pivot(app).is_none() && selection_pivot(app).is_none() {
        find_lost_view_middle(app, rect, kept_at);
    }
}

/// [`find_lost_target`] as an orbit about [`view_middle`] begins (`kept_at`, where its pivot was chosen,
/// is still `None`), only where that turns about the camera's target or a point as deep: while the
/// view shows the middle of the model, the orbit turns about that and the camera is left alone. The Render
/// preview follows the same rule, so its camera goes on moving as the modelling viewport's does.
fn find_lost_view_middle(app: &mut SolveApp, rect: Rect, kept_at: Option<Pos2>) {
    if kept_at.is_none() && model_middle_in_view(app, rect).is_none() {
        find_lost_target(app, rect);
    }
}

/// Bring a camera target that has lost the model back to it, along the line of sight, so the picture
/// stays as it is. A pan moves the target across the view and a parallel zoom leaves its depth alone, so
/// turning a far-off view with the model off to one side leaves the target far in front of the model or
/// behind it, with nothing on screen to show it. Back at the model, a small turn about the view's
/// centre then threw the model out of the view (#20257).
fn find_lost_target(app: &mut SolveApp, rect: Rect) {
    if let Some(found) = found_target(app, rect) {
        app.cam.target = found.target;
        app.cam.distance = found.distance;
    }
}

/// The drawn camera with its target back at the model, or `None` while the target is not lost. It is
/// lost when it is farther from everything in view than the view is large, so that a turn can take all
/// of it out of the view; or when the model is in the middle of the view and the target is outside the
/// box of what is in view. A target beside a model that is off to one side is where the user put it,
/// and stays.
fn found_target(app: &SolveApp, rect: Rect) -> Option<Camera> {
    let proj = projection(app, rect);
    let cam = proj.cam;
    let boxes = boxes_in_view(app, &proj);
    let nearest = boxes.iter().min_by(|a, b| a.distance_to(cam.target).total_cmp(&b.distance_to(cam.target)))?;
    let seen = boxes.iter().fold(solidcraft_engine::geom::Aabb3::EMPTY, |a, b| a.union(b));
    let aspect = f64::from(proj.rect.width()) / f64::from(proj.rect.height().max(1.0));
    let near = nearest.distance_to(cam.target) <= cam.half_height_at(nearest.center()) * (1.0 + aspect);
    // A target on the side of the box is in it: the slack is under a point on screen.
    if near && seen.inflated(cam.half_height() * 1e-3).contains(cam.target) {
        return None;
    }
    let under = model_point_under(app, &proj, proj.rect.center());
    if near && under.is_none() {
        return None;
    }
    // The point of the line of sight as deep as `p`.
    let beside = |p: Vec3| {
        let at = cam.frame_coords(p);
        let mut there = cam;
        there.place(p, Vec3::new(at.x, at.y, 0.0));
        there.target
    };
    let depth = |p: Vec3| cam.frame_coords(p).z;
    let target = match under.map(beside) {
        // The depth of the middle of what is in view, as after a Fit; the surface itself in a close
        // view, where that middle is far behind it.
        Some(surface) => {
            let middle = beside(seen.center());
            if seen.contains(middle) && (depth(middle) - depth(surface)).abs() <= cam.half_height_at(surface) { middle } else { surface }
        }
        None => beside(nearest.center()),
    };
    // In perspective the eye stays where it is, so the target has to be in front of it.
    let distance = if cam.fov > 0.0 { cam.distance - depth(target) } else { cam.distance };
    (target.is_finite() && distance.is_finite() && distance > 0.0).then_some(Camera { target, distance, ..cam })
}

/// An orbit drag so far: the camera it began with, its total turn since (the pointer's motion,
/// taken through the view's roll), the pivot and the camera that produced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitFrom {
    start: Camera,
    dx: f64,
    dy: f64,
    pivot: Option<Vec3>,
    last: Camera,
}

/// Rotate rigidly about the chosen pivot, keeping its camera-frame position unchanged.
pub(crate) fn orbit_about(app: &mut SolveApp, rect: egui::Rect, dx: f64, dy: f64, pivot: Vec3) {
    let free = app.preferences.navigation.free_orbit;
    orbit_about_styled(app, rect, dx, dy, pivot, free);
}

fn orbit_about_styled(app: &mut SolveApp, _rect: egui::Rect, dx: f64, dy: f64, pivot: Vec3, free_style: bool) {
    let coords = app.cam.frame_coords(pivot);
    orbit_camera_styled(app, dx, dy, free_style);
    app.cam.place(pivot, coords);
}

/// Single-finger motion beyond this distance starts navigation, in screen points.
pub(crate) const TOUCH_DRAG_SLOP: f32 = 6.0;

/// Touch contacts owned by one camera view, adapted from the touch part of PR #2412.
/// Contact ids include the device; a gesture cannot join fingers from different screens.
#[derive(Default)]
pub(crate) struct TouchNavigation {
    contacts: Vec<(egui::TouchDeviceId, egui::TouchId, Pos2)>,
    owned: bool,
    origin: Option<Pos2>,
    mode: Option<NavMode>,
    multiple: bool,
    twist: TouchTwist,
    twist_flat: Option<bool>,
}

#[derive(Default)]
struct TouchMotion {
    active: bool,
    mode: Option<NavMode>,
    delta: egui::Vec2,
    zoom: f32,
    rotation: f64,
    settle_twist: bool,
    centre: Option<Pos2>,
}

/// Angular slack before a two-finger gesture starts turning, in radians.
const TOUCH_TWIST_DEAD_ZONE: f64 = 5.0 * std::f64::consts::PI / 180.0;

#[derive(Default)]
struct TouchTwist {
    pending: f64,
    turning: bool,
}

impl TouchTwist {
    fn motion(&mut self, before: [Pos2; 2], after: [Pos2; 2]) -> f64 {
        let direction = |points: [Pos2; 2]| {
            let from = [f64::from(points[0].x), f64::from(points[0].y)];
            let to = [f64::from(points[1].x), f64::from(points[1].y)];
            let [x, y] = point_displacement(from, to).ok()?;
            if point_distance([0.0; 3], [x, y, 0.0]).ok()?.value < 10.0 {
                return None;
            }
            solidcraft_kernel::affine::directed_unit([x, y, 0.0])
        };
        let Some((start, end)) = direction(before).zip(direction(after)) else {
            *self = Self::default();
            return 0.0;
        };
        // Screen Y points down; the shared twist path counts counter-clockwise.
        let Ok(delta) = solidcraft_kernel::affine::signed_unit_angle([0.0, 0.0, -1.0], start, end) else {
            *self = Self::default();
            return 0.0;
        };
        if self.turning {
            return delta;
        }
        self.pending += delta;
        if self.pending.abs() <= TOUCH_TWIST_DEAD_ZONE {
            return 0.0;
        }
        self.turning = true;
        // Once deliberate rotation clears the gate, follow the full angle of the fingers.
        self.pending
    }
}

fn touch_twist_turn(app: &mut SolveApp, rect: Rect, radians: f64, centre: Option<Pos2>) {
    let flat = *app.viewport.touch.twist_flat.get_or_insert_with(|| app.cam.aligned_standard_view(1e-4).is_some());
    app.cancel_view_animation();
    app.viewport.orbit_free = None;
    app.viewport.spin = false;
    // Flat views follow the fingers in their own plane, including Front, Left and Bottom.
    if flat {
        twist_turn_styled(app, rect, radians, centre, true);
    } else {
        twist_turn(app, rect, radians, centre);
    }
}

fn touch_twist_finish(app: &mut SolveApp, rect: Rect, centre: Option<Pos2>) {
    let Some(step) = app.preferences.touch_twist_snap.radians() else { return };
    if app.cam.aligned_standard_view(1e-4).is_none() {
        return;
    }
    let correction = app.cam.roll - (app.cam.roll / step).round() * step;
    if correction.abs() < 1e-9 {
        return;
    }
    let from = app.cam;
    // Use the live twist's pivot and camera path for the final in-plane adjustment too.
    twist_turn_styled(app, rect, correction, centre, true);
    let to = app.cam;
    app.cam = from;
    app.animate_to(to);
}

fn screen_point(point: Pos2) -> [f64; 2] {
    [f64::from(point.x), f64::from(point.y)]
}

fn finite_screen_point(point: [f64; 2]) -> Option<Pos2> {
    let narrowed = pos2(point[0] as f32, point[1] as f32);
    (point.iter().all(|coordinate| coordinate.is_finite()) && narrowed.is_finite()).then_some(narrowed)
}

fn finite_screen_vector(vector: [f64; 2]) -> Option<egui::Vec2> {
    let narrowed = vec2(vector[0] as f32, vector[1] as f32);
    (vector.iter().all(|coordinate| coordinate.is_finite()) && narrowed.is_finite()).then_some(narrowed)
}

/// The contacts a view can navigate with, and whether a hold owns one pointer's motion.
#[derive(Clone, Copy, Default)]
struct TouchSources<'a> {
    /// Touches to leave out: palms.
    ignore: &'a [(egui::TouchDeviceId, egui::TouchId)],
    /// Touches left out until now that join the gesture this frame, where each is now.
    promote: &'a [(egui::TouchDeviceId, egui::TouchId, Pos2)],
    /// A hold owns one pointer. Keep tracking contacts so a second finger can still navigate.
    holding: bool,
}

impl TouchNavigation {
    /// Touchscreen navigation has the fingers now: their presses are its, not a tool's.
    pub(crate) fn owned(&self) -> bool {
        self.owned
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        excluded: &[Rect],
        can_start: bool,
        enabled: bool,
        orbit: bool,
        sources: TouchSources<'_>,
    ) -> TouchMotion {
        if !enabled || !ui.input(|i| i.focused) {
            *self = Self::default();
            return TouchMotion::default();
        }
        let before = self.contacts.clone();
        let old_mode = self.mode;
        let was_owned = self.owned;
        let visible = |p: Pos2| {
            p.is_finite()
                && rect.contains(p)
                && !excluded.iter().any(|r| r.contains(p))
                && ui.ctx().layer_id_at(p).is_none_or(|layer| layer == ui.layer_id())
        };
        // Hit-testing also reads the context, so release its input lock first.
        let promoted = sources.promote.iter().map(|(device_id, id, pos)| egui::Event::Touch {
            device_id: *device_id,
            id: *id,
            phase: egui::TouchPhase::Start,
            pos: *pos,
            force: None,
        });
        let own = ui.input(|i| i.events.clone()).into_iter().filter(|e| match e {
            egui::Event::Touch { device_id, id, .. } => !sources.ignore.contains(&(*device_id, *id)),
            _ => true,
        });
        let events: Vec<egui::Event> = promoted.chain(own).collect();
        let mut ended_last = false;
        let mut lifted_pair: Option<[egui::Pos2; 2]> = None;
        let mut replaced = false;
        for event in &events {
            let egui::Event::Touch { device_id, id, phase, pos, .. } = event else { continue };
            match phase {
                egui::TouchPhase::Start => {
                    if before.len() == 2 && !self.contacts.iter().any(|(d, t, _)| d == device_id && t == id) {
                        replaced = true;
                    }
                    if ended_last {
                        *self = Self::default();
                        ended_last = false;
                    }
                    if self.contacts.is_empty() {
                        self.owned = can_start && visible(*pos);
                        self.origin = Some(*pos);
                        self.mode = None;
                        self.multiple = false;
                    }
                    if !visible(*pos) {
                        self.owned = false;
                    }
                    if !pos.is_finite() || self.contacts.len() >= 16 {
                        self.owned = false;
                    } else if !self.contacts.iter().any(|(d, t, _)| d == device_id && t == id) {
                        self.contacts.push((*device_id, *id, *pos));
                    }
                }
                egui::TouchPhase::Move => {
                    if let Some((_, _, old)) = self.contacts.iter_mut().find(|(d, t, _)| d == device_id && t == id) {
                        if pos.is_finite() {
                            *old = *pos;
                        } else {
                            *self = Self::default();
                            return TouchMotion::default();
                        }
                    }
                }
                egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                    if *phase == egui::TouchPhase::End
                        && lifted_pair.is_none()
                        && before.len() == 2
                        && self.contacts.len() == 2
                        && before.iter().zip(&self.contacts).all(|((d, t, _), (nd, nt, _))| (d, t) == (nd, nt))
                        && let Some((_, _, at)) = self.contacts.iter_mut().find(|(d, t, _)| d == device_id && t == id)
                    {
                        if !pos.is_finite() {
                            *self = Self::default();
                            return TouchMotion::default();
                        }
                        *at = *pos;
                        if let [(.., a), (.., b)] = self.contacts.as_slice() {
                            lifted_pair = Some([*a, *b]);
                        }
                    }
                    if *phase == egui::TouchPhase::End
                        && self.contacts.len() == 1
                        && self.contacts.first().is_some_and(|(d, t, _)| d == device_id && t == id)
                    {
                        if pos.is_finite() {
                            if let Some((_, _, at)) = self.contacts.first_mut() {
                                *at = *pos;
                            }
                            if let Some(index) = before.iter().position(|(d, t, _)| d == device_id && t == id)
                                && let Some(at) = lifted_pair.as_mut().and_then(|pair| pair.get_mut(index))
                            {
                                *at = *pos;
                            }
                            ended_last = true;
                        } else {
                            *self = Self::default();
                            return TouchMotion::default();
                        }
                    } else {
                        self.contacts.retain(|(d, t, _)| d != device_id || t != id);
                        if *phase == egui::TouchPhase::Cancel {
                            self.owned = false;
                        }
                    }
                }
            }
        }
        // Keep the last valid pair sample, before lift changes the contact list.
        let lift_motion = if let (Some(pair), [(.., a), (.., b)]) = (lifted_pair, before.as_slice()) {
            if was_owned
                && self.owned
                && !replaced
                && ui.is_enabled()
                && before.iter().all(|(_, _, p)| visible(*p))
                && pair.iter().all(|p| visible(*p))
            {
                centroid_and_mean_radius(&pair.map(screen_point))
                    .ok()
                    .and_then(|summary| finite_screen_point(summary.centroid))
                    .map(|centre| (self.twist.motion([*a, *b], pair), centre))
            } else {
                None
            }
        } else {
            None
        };
        let settle_twist = lift_motion.is_some() && self.twist.turning;
        let rotation = lift_motion.map_or(0.0, |(rotation, _)| rotation);
        let centre = lift_motion.filter(|(rotation, _)| *rotation != 0.0).map(|(_, centre)| centre);
        if self.contacts.is_empty() {
            *self = Self::default();
            // Suppress a drag's release, but a stationary finger still clicks/selects.
            return TouchMotion { active: was_owned, mode: old_mode, rotation, centre, settle_twist, ..Default::default() };
        }
        let result = (|| {
            let same_device = self.contacts.first().is_some_and(|(device, _, _)| self.contacts.iter().all(|(d, _, _)| d == device));
            if !same_device {
                self.owned = false;
            }
            if !self.owned {
                return TouchMotion::default();
            }
            let current_points: Vec<_> = self.contacts.iter().map(|(_, _, point)| screen_point(*point)).collect();
            let current_summary = match centroid_and_mean_radius(&current_points) {
                Ok(summary) => summary,
                Err(_) => {
                    *self = Self::default();
                    return TouchMotion::default();
                }
            };
            let Some(current) = finite_screen_point(current_summary.centroid) else {
                *self = Self::default();
                return TouchMotion::default();
            };
            if self.contacts.len() >= 2 {
                self.multiple = true;
                self.mode = Some(NavMode::Pan);
            } else if !self.multiple
                && !sources.holding
                && let Some(origin) = self.origin
            {
                let distance =
                    point_distance([f64::from(origin.x), f64::from(origin.y), 0.0], [current_summary.centroid[0], current_summary.centroid[1], 0.0]);
                match distance {
                    Ok(distance) if distance.value > f64::from(TOUCH_DRAG_SLOP) => {
                        self.mode = Some(if orbit { NavMode::Orbit } else { NavMode::Pan });
                    }
                    Ok(_) => {}
                    Err(_) => {
                        *self = Self::default();
                        return TouchMotion::default();
                    }
                }
            }
            let mut out = TouchMotion {
                active: true,
                mode: self.mode,
                zoom: 1.0,
                rotation,
                settle_twist,
                centre: centre.or(Some(current)),
                ..Default::default()
            };
            // Fingers that start on a panel cannot take the view. An owned gesture pauses over a
            // panel or outside the view; returning never applies the distance travelled outside it.
            let stable = before.len() == self.contacts.len() && before.iter().zip(&self.contacts).all(|((d, t, _), (nd, nt, _))| (d, t) == (nd, nt));
            if !ui.is_enabled()
                || replaced
                || !stable
                || !self.contacts.iter().all(|(_, _, p)| visible(*p))
                || !before.iter().all(|(_, _, p)| visible(*p))
            {
                self.twist = TouchTwist::default();
                self.twist_flat = None;
                return out;
            }
            if self.multiple && self.contacts.len() == 1 {
                return out;
            }
            let needs_prior = out.mode.is_some() || self.contacts.len() >= 2;
            let prior_summary = if needs_prior {
                let prior_points: Vec<_> = before.iter().map(|(_, _, point)| screen_point(*point)).collect();
                match centroid_and_mean_radius(&prior_points) {
                    Ok(summary) => Some(summary),
                    Err(_) => {
                        *self = Self::default();
                        return TouchMotion::default();
                    }
                }
            } else {
                None
            };
            if out.mode.is_some() {
                let Some(prior) = prior_summary else {
                    *self = Self::default();
                    return TouchMotion::default();
                };
                match point_displacement(prior.centroid, current_summary.centroid).ok().and_then(finite_screen_vector) {
                    Some(delta) => out.delta = delta,
                    None => {
                        *self = Self::default();
                        return TouchMotion::default();
                    }
                }
            }
            if self.contacts.len() >= 2 {
                let Some(old) = prior_summary else {
                    *self = Self::default();
                    return TouchMotion::default();
                };
                let old = old.mean_distance;
                let new = current_summary.mean_distance;
                if old > 1.0 && new > 1.0 {
                    let zoom = (new / old).clamp(0.05, 20.0) as f32;
                    if !zoom.is_finite() {
                        *self = Self::default();
                        return TouchMotion::default();
                    }
                    out.zoom = zoom;
                }
            }
            if let ([(.., a), (.., b)], [(.., c), (.., d)]) = (before.as_slice(), self.contacts.as_slice()) {
                out.rotation = self.twist.motion([*a, *b], [*c, *d]);
                if !self.twist.turning {
                    self.twist_flat = None;
                }
            } else {
                self.twist = TouchTwist::default();
                self.twist_flat = None;
            }
            out
        })();
        if ended_last {
            *self = Self::default();
            if !was_owned {
                return TouchMotion { active: false, mode: old_mode, ..Default::default() };
            }
        }
        result
    }
}

/// Whether the mouse orbit drag under way turns freely: the `free_orbit` preference, turned over
/// for a drag that began with the `free_orbit_key` held (#20917). Only the mouse drag asks; the
/// trackpad, touch and 3D mouse orbits use the preference itself.
fn mouse_free_orbit(app: &SolveApp) -> bool {
    app.preferences.navigation.free_orbit != app.viewport.orbit_flip.unwrap_or(false)
}

/// Decides, as a mouse orbit drag starts, whether the `free_orbit_key` held then turns it into the
/// other orbit style; the drag keeps that until it ends (every frame instead, with
/// `nav_drag_keeps_mode` off). A key the binding itself needs for the orbit (Alt for an Alt+left
/// orbit) does nothing: the drag must still orbit with the key let go. `button` is none for the
/// left button.
fn decide_orbit_flip(app: &mut SolveApp, button: Option<crate::prefs::NavButton>, mods: egui::Modifiers) {
    if app.preferences.navigation.nav_drag_keeps_mode && app.viewport.orbit_flip.is_some() {
        return;
    }
    let spare = spare_orbit_key(app, crate::prefs::FreeOrbitKey::of(&app.preferences.navigation), button, mods);
    app.viewport.orbit_flip = Some(spare);
}

/// Whether `key` is held in `mods` and spare for this orbit drag: the drag would still orbit with it
/// let go, so the binding itself doesn't need it (Alt for an Alt+left orbit). `button` is none for the
/// left button.
fn spare_orbit_key(app: &SolveApp, key: crate::prefs::FreeOrbitKey, button: Option<crate::prefs::NavButton>, mods: egui::Modifiers) -> bool {
    key.held(mods) && {
        let rest = key.released(mods);
        match button {
            Some(b) => crate::prefs::nav_mode(app, b, mods) == Some(NavMode::Orbit) && crate::prefs::nav_mode(app, b, rest) == Some(NavMode::Orbit),
            None => {
                app.viewport.nav == Some(NavMode::Orbit) || crate::prefs::nav_mode(app, crate::prefs::NavButton::Left, rest) == Some(NavMode::Orbit)
            }
        }
    }
}

/// Walk back to the start of the current middle + side chord. A third
/// button does not start a new turn. Check every segment, even when a
/// trip through the circle ends at the starting pixel in the same frame.
fn edge_roll_step(input: &egui::InputState, rect: Rect, now: Pos2, delta: egui::Vec2, entered: &mut bool) -> egui::Vec2 {
    use egui::PointerButton::{Middle, Primary, Secondary};
    let mut left = input.pointer.button_down(Primary);
    let mut right = input.pointer.button_down(Secondary);
    let point = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    let radius = f64::from(rect.width().min(rect.height())) * 0.4;
    let crosses = |a, b| solidcraft_viewport::dial_enters_circle(point(rect.center()), point(a), point(b), radius);
    let mut end = now;
    let mut inside = false;
    for event in input.events.iter().rev() {
        let start = match *event {
            egui::Event::PointerMoved(pos) => pos,
            egui::Event::PointerButton { pos, button, pressed, .. } => {
                match button {
                    Primary => left = !pressed,
                    Secondary => right = !pressed,
                    Middle if pressed => (left, right) = (false, false),
                    _ => continue,
                }
                if !left && !right {
                    *entered = inside || crosses(pos, end);
                    return now - pos;
                }
                pos
            }
            _ => continue,
        };
        inside |= crosses(start, end);
        end = start;
    }
    *entered |= inside || crosses(now - delta, end);
    delta
}

/// Decides, as a mouse orbit drag starts, whether the `roll_key` held then makes it a roll
/// ([`roll_drag`], #22691); the drag keeps that until it ends (every frame instead, with
/// `nav_drag_keeps_mode` off). Like the free-orbit key, a key the binding needs for the orbit does
/// nothing, and so does a Roll key that is also the free-orbit key.
fn decide_orbit_roll(app: &mut SolveApp, button: Option<crate::prefs::NavButton>, mods: egui::Modifiers) {
    if app.preferences.navigation.nav_drag_keeps_mode && app.viewport.orbit_roll.is_some() {
        return;
    }
    let key = crate::prefs::FreeOrbitKey::roll_of(&app.preferences.navigation);
    let roll = key != crate::prefs::FreeOrbitKey::of(&app.preferences.navigation) && spare_orbit_key(app, key, button, mods);
    app.viewport.orbit_roll = Some(roll);
}

/// Decides, at every frame of a mouse orbit drag, whether the `level_key` is held now (#29141):
/// while it is, a free orbit keeps the horizon level ([`orbit_camera_styled`]); let go, the drag
/// is a free orbit again. Unlike the free-orbit and Roll keys this follows the key at each moment,
/// whatever `nav_drag_keeps_mode` says. A modifier the binding needs for the orbit does nothing.
fn decide_orbit_level(
    app: &mut SolveApp,
    key: crate::prefs::level_key::LevelKey,
    held: bool,
    button: Option<crate::prefs::NavButton>,
    mods: egui::Modifiers,
) {
    let modifier = key.modifier();
    app.viewport.orbit_level = held && (modifier == crate::prefs::FreeOrbitKey::Off || spare_orbit_key(app, modifier, button, mods));
}

/// Pointer travel (points) from the roll's centre inside which a roll drag turns nothing: so close,
/// a step of a few points would swing the view through a large angle.
const ROLL_DEAD_ZONE: f64 = 12.0;

/// One step of a mouse orbit drag begun with the Roll key held (#22691): the view turns about the
/// line of sight through the orbit point, as far as the pointer went around that point on screen,
/// so whatever is under the pointer goes round with it, like a dial. Nothing tumbles.
fn roll_drag(app: &mut SolveApp, rect: Rect, press: Option<Pos2>, now: Option<Pos2>, delta: egui::Vec2) {
    let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at), press.unwrap_or(rect.center()));
    (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
    app.viewport.orbit_mark = orbit_mark(app, pivot);
    app.viewport.orbit_from = None;
    app.viewport.orbit_free = None;
    let Some(now) = now else { return };
    let about = pivot.unwrap_or(app.cam.target);
    let centre = projection(app, rect).to_screen(about).filter(|c| c.is_finite()).unwrap_or(rect.center());
    let from = now - delta;
    let point = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    let turn = solidcraft_viewport::dial_turn(point(centre), point(from), point(now), ROLL_DEAD_ZONE);
    if turn != 0.0 {
        let coords = app.cam.frame_coords(about);
        app.cam.roll_by(turn);
        app.cam.place(about, coords);
    }
}

/// One step of a mouse orbit drag with X, Y or Z held (#5398): the model turns about that world
/// direction through the orbit point and nothing else ([`Camera::axis_drag_turn`]).
fn axis_orbit_drag(app: &mut SolveApp, rect: Rect, press: Option<Pos2>, now: Option<Pos2>, delta: egui::Vec2, axis: Vec3) {
    find_lost_view_centre(app, rect, app.viewport.orbit_pivot_at);
    let (pivot, kept) = orbit_pivot(app, rect, (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at), press.unwrap_or(rect.center()));
    (app.viewport.orbit_pivot, app.viewport.orbit_pivot_at) = kept;
    app.viewport.orbit_mark = orbit_mark(app, pivot);
    app.viewport.orbit_from = None;
    app.viewport.orbit_free = None;
    let Some(now) = now else { return };
    let about = pivot.unwrap_or(app.cam.target);
    let centre = projection(app, rect).to_screen(about).filter(|c| c.is_finite()).unwrap_or(rect.center());
    let point = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    let turn = app.cam.axis_drag_turn(axis, point(centre), point(now - delta), point(now), ROLL_DEAD_ZONE);
    if turn != 0.0 {
        let coords = app.cam.frame_coords(about);
        app.cam.turn_model(axis, turn);
        app.cam.place(about, coords);
    }
}

/// The sheet's centre in NDC and its sensitivity scale. `NavigationStyle::spinInternal` moves the
/// sphere to the rotation centre and multiplies sensitivity by `1 + |centre|`; Coin's sphere
/// radius is `0.8 * that`, which the sheet's NDC formula already carries.
///
/// The projection uses the camera the picture is actually drawn with: `view_fov()` differs from
/// `app.cam.fov` when the perspective switch is on, and a projection at the wrong fov puts the
/// centre and its scale at the wrong screen position.
fn arcball_centre(app: &SolveApp, rect: Rect, pivot: Option<Vec3>) -> ((f64, f64), f64) {
    let w = rect.width().max(1.0) as f64;
    let h = rect.height().max(1.0) as f64;
    let Some(p) = pivot else { return ((0.0, 0.0), 1.0) };
    let Some((x, y, _)) = crate::viewport::drawn_camera(app).to_screen(p, w, h, 0.0) else {
        return ((0.0, 0.0), 1.0);
    };
    let centre = (2.0 * x / w - 1.0, 1.0 - 2.0 * y / h);
    (centre, solidcraft_viewport::arcball::sphere_scale(centre))
}

/// A pointer position in the viewport's normalised device coordinates, the sheet's own space.
fn arcball_ndc(rect: Rect, at: Pos2) -> (f64, f64) {
    let w = rect.width().max(1.0) as f64;
    let h = rect.height().max(1.0) as f64;
    (2.0 * f64::from(at.x - rect.left()) / w - 1.0, 1.0 - 2.0 * f64::from(at.y - rect.top()) / h)
}

/// Rotate the camera by the sheet's rotation from the previous pointer position to the current
/// one. The maths is [`solidcraft_viewport::arcball`]; FreeCAD's `r.invert()` is the negative sign
/// below, which also matches SolidCraft's view-axis orbit: dragging right turns the model right.
fn arcball_camera_styled(app: &mut SolveApp, rect: Rect, dx: f64, dy: f64, current: Pos2, pivot: Option<Vec3>) {
    let (centre, scale) = arcball_centre(app, rect, pivot);
    let previous = current - vec2(dx as f32, dy as f32);
    let turn = solidcraft_viewport::arcball::rotation(arcball_ndc(rect, previous), arcball_ndc(rect, current), centre);
    let Some((axis, angle)) = turn else { return };
    let keep = pivot.map(|p| app.cam.frame_coords(p));
    let turns = -angle * f64::from(app.preferences.navigation.arcball_sensitivity) * scale;
    app.cam.rotate_in_view(axis * turns);
    if let (Some(p), Some(coords)) = (pivot, keep) {
        app.cam.place(p, coords);
    }
}

fn orbit_camera(app: &mut SolveApp, dx: f64, dy: f64) {
    let free = app.preferences.navigation.free_orbit;
    orbit_camera_styled(app, dx, dy, free);
}

fn orbit_camera_styled(app: &mut SolveApp, dx: f64, dy: f64, free_style: bool) {
    if !free_style {
        app.cam.orbit(dx, dy);
    } else if app.viewport.orbit_level {
        // Keep level while holding (#29141): the upright free orbit, sideways about the world's up
        // axis and on over the top, and a roll the view has goes as the pointer moves, at the
        // upright orbit's rate. Level is upright or, past the top, upside down: the horizon stays
        // level either way, and the drag can go on over the top.
        if app.preferences.navigation.upright_orbit_unrolls {
            app.cam.orbit_unlimited_through_roll(dx, dy);
        } else {
            app.cam.orbit_unlimited(dx, dy);
        }
        unroll_to_horizon(&mut app.cam, dx.det_hypot(dy));
    } else if app.preferences.navigation.free_orbit_upright && app.preferences.navigation.upright_orbit_unrolls {
        // The same preference as the upright orbit's: the pointer is read through the view's
        // roll, so a view rolled on its side still follows it. Free orbit keeps the roll.
        app.cam.orbit_unlimited_through_roll(dx, dy);
    } else if app.preferences.navigation.free_orbit_upright {
        app.cam.orbit_unlimited(dx, dy);
    } else {
        app.cam.rotate_in_view(Vec3::new(-dy * 0.008, -dx * 0.008, 0.0));
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    #[test]
    fn canvas_trace_modifier_wheel_normalises_notches_and_keeps_other_events() {
        use egui::vec2;
        let ctx = egui::Context::default();
        let speed = ctx.options(|o| o.input_options.line_scroll_speed);
        let event = |unit, delta, modifiers| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit,
            delta,
            modifiers,
            phase: egui::TouchPhase::Move,
        };
        let raw = egui::RawInput {
            events: vec![
                event(egui::MouseWheelUnit::Line, vec2(0.0, 1.0), egui::Modifiers::ALT),
                event(egui::MouseWheelUnit::Point, vec2(0.0, speed * 0.5), egui::Modifiers::ALT),
                event(egui::MouseWheelUnit::Line, vec2(0.0, 2.0), egui::Modifiers::NONE),
                event(egui::MouseWheelUnit::Line, vec2(1.0, 0.0), egui::Modifiers::ALT),
                egui::Event::Zoom(1.2),
            ],
            ..Default::default()
        };
        let mut out =
            ctx.run_ui(raw, |ui| {
                assert_eq!(super::modifier_wheel(ui.ctx(), 600.0, |m| m.matches_exact(egui::Modifiers::ALT)), 1.5);
                ui.input(|i| {
                    assert!(i.events.iter().any(
                        |e| matches!(e, egui::Event::MouseWheel { delta, modifiers, .. } if *modifiers == egui::Modifiers::NONE && delta.y == 2.0)
                    ));
                    assert!(i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { delta, .. } if delta.x == 1.0 && delta.y == 0.0)));
                    assert!(i.events.iter().any(|e| matches!(e, egui::Event::Zoom(f) if *f == 1.2)));
                });
            });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(super::modifier_wheel(ui.ctx(), 600.0, |_| true), 0.0, "no smoothed replay");
        });
        out.textures_delta.clear();
    }

    use solidcraft_engine::geom::prelude::*;
    use solidcraft_ui_kit::panel_scroll_offset;

    #[test]
    fn panel_wheel_consumes_only_axes_that_move_and_clamps_to_their_limits() {
        use egui::vec2;
        let ctx = crate::fonts::test_context();
        for (previous, delta, maximum, expected, remaining) in [
            (vec2(20.0, 30.0), vec2(-200.0, 200.0), vec2(100.0, 80.0), vec2(100.0, 0.0), egui::Vec2::ZERO),
            (vec2(100.0, 30.0), vec2(-10.0, 10.0), vec2(100.0, 80.0), vec2(100.0, 20.0), vec2(-10.0, 0.0)),
            (vec2(20.0, 0.0), vec2(10.0, 10.0), vec2(100.0, 80.0), vec2(10.0, 0.0), vec2(0.0, 10.0)),
            (egui::Vec2::ZERO, vec2(-10.0, -10.0), egui::Vec2::ZERO, egui::Vec2::ZERO, vec2(-10.0, -10.0)),
        ] {
            crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
                ui.input_mut(|input| input.smooth_scroll_delta = delta);
                assert_eq!(panel_scroll_offset(ui.ctx(), previous, maximum), expected);
                assert_eq!(ui.input(|input| input.smooth_scroll_delta), remaining);
            });
        }
    }

    #[test]
    fn panel_wheel_leaves_child_consumed_axes_and_raw_fallback_untouched() {
        use egui::vec2;
        let ctx = crate::fonts::test_context();
        let event = web_wheel(egui::MouseWheelUnit::Point, vec2(-12.0, -18.0), egui::Modifiers::NONE);
        crate::test_support::frame(&ctx, egui::RawInput { events: vec![event], ..Default::default() }, |ui| {
            // A child has already consumed Y; only its unclaimed X reaches the host.
            ui.input_mut(|input| input.smooth_scroll_delta = vec2(-12.0, 0.0));
            let events = ui.input(|input| input.events.clone());
            assert_eq!(panel_scroll_offset(ui.ctx(), vec2(5.0, 7.0), vec2(40.0, 40.0)), vec2(17.0, 7.0));
            assert_eq!(ui.input(|input| input.smooth_scroll_delta), egui::Vec2::ZERO);
            assert_eq!(ui.input(|input| input.events.clone()), events, "raw fallback ownership stays with the host");
        });
    }

    fn web_wheel(unit: egui::MouseWheelUnit, delta: egui::Vec2, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit, delta, modifiers, phase: egui::TouchPhase::Move }
    }

    fn web_frame(
        state: &mut super::WebWheelGestures,
        time: f64,
        events: Vec<egui::Event>,
        gesture: &mut bool,
    ) -> (super::RawWheel, Vec<egui::Event>) {
        let mut raw = egui::RawInput { time: Some(time), events, focused: true, ..Default::default() };
        let _ = state.update(&mut raw, time, crate::prefs::BrowserScrollWheel::Automatic);
        let events = raw.events.clone();
        let mut input = egui::InputState::default();
        input.events = raw.events;
        (
            super::immediate_wheel(
                &input,
                egui::InputOptions::default(),
                600.0,
                gesture,
                &mut false,
                &mut Default::default(),
                crate::prefs::TrackpadScroll::Pans,
                Some(egui::Modifiers::COMMAND),
                crate::prefs::FreeOrbitKey::Off,
                false,
            ),
            events,
        )
    }

    /// #17871: on Wayland a hi-res wheel's scroll between two notches arrives as points with a
    /// `Start` and never an `End`; the wheel's next whole notch (lines) closes that bracket.
    #[test]
    fn a_wheel_notch_closes_a_bracket_its_pixel_scroll_opened() {
        let options = egui::InputOptions::default();
        let event = |phase, unit| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase,
        };
        let mut gesture = false;
        let mut bracketed = false;
        let mut coast = super::TrackpadCoast::default();
        let mut input = egui::InputState::default();
        input.events = vec![event(egui::TouchPhase::Start, egui::MouseWheelUnit::Point), event(egui::TouchPhase::Move, egui::MouseWheelUnit::Point)];
        super::immediate_wheel(
            &input,
            options,
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            false,
        );
        assert!(gesture && bracketed, "the pixel scroll opened a bracket");
        let mut input = egui::InputState::default();
        input.events = vec![event(egui::TouchPhase::Move, egui::MouseWheelUnit::Line)];
        let raw = super::immediate_wheel(
            &input,
            options,
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            false,
        );
        assert!(!gesture && !bracketed, "the wheel's notch closes it");
        assert_ne!(raw.zoom, 0.0, "and still zooms");
    }

    /// #2130: the platform's bracket around a trackpad gesture stays open from its
    /// `Start` until its `End`, so the pause between two of its moves does not end it.
    #[test]
    fn a_trackpad_gesture_stays_bracketed_until_its_end() {
        let options = egui::InputOptions::default();
        let event = |phase, source| egui::Event::MouseWheel {
            source,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(8.0, 12.0),
            modifiers: egui::Modifiers::NONE,
            phase,
        };
        let mut gesture = false;
        let mut bracketed = false;
        let mut coast = super::TrackpadCoast::default();

        let mut input = egui::InputState::default();
        input.events = vec![event(egui::TouchPhase::Start, egui::MouseWheelSource::Trackpad)];
        super::immediate_wheel(
            &input,
            options,
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            false,
        );
        assert!(gesture && bracketed, "the gesture starts inside its bracket");

        // A move in the middle of the gesture keeps the bracket open.
        let mut input = egui::InputState::default();
        input.events = vec![event(egui::TouchPhase::Move, egui::MouseWheelSource::Trackpad)];
        super::immediate_wheel(
            &input,
            options,
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            false,
        );
        assert!(bracketed, "the bracket stays open between the moves");

        // Its End closes the gesture and the bracket.
        let mut input = egui::InputState::default();
        input.events = vec![event(egui::TouchPhase::End, egui::MouseWheelSource::Trackpad)];
        super::immediate_wheel(
            &input,
            options,
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            false,
        );
        assert!(!gesture && !bracketed, "the End closes the gesture and its bracket");
    }

    /// #16460: a gesture's `End` closes it even when a widget took the frame's wheel or Ctrl
    /// is held by then; otherwise the view stays navigating and nothing can be picked.
    #[test]
    fn a_trackpad_gesture_ends_after_a_claimed_wheel_or_with_ctrl_held() {
        let options = egui::InputOptions::default();
        let event = |phase, modifiers| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(8.0, 12.0),
            modifiers,
            phase,
        };
        for (end_mods, claimed) in [(egui::Modifiers::NONE, true), (egui::Modifiers { ctrl: true, command: true, ..Default::default() }, false)] {
            let mut gesture = false;
            let mut bracketed = false;
            let mut coast = super::TrackpadCoast::default();
            let ctx = egui::Context::default();
            let mut input = egui::InputState::default();
            input.events = vec![event(egui::TouchPhase::Start, egui::Modifiers::NONE)];
            super::immediate_wheel(
                &input,
                options,
                600.0,
                &mut gesture,
                &mut bracketed,
                &mut coast,
                crate::prefs::TrackpadScroll::ShiftOrbits,
                None,
                crate::prefs::FreeOrbitKey::Off,
                false,
            );
            assert!(gesture && bracketed);
            let raw = egui::RawInput {
                events: vec![event(egui::TouchPhase::Move, end_mods), event(egui::TouchPhase::End, end_mods)],
                ..Default::default()
            };
            let mut events = Vec::new();
            ctx.run_ui(raw, |ui| {
                if claimed {
                    super::claim_wheel(ui.ctx());
                }
                events = ui.input(|i| i.events.clone());
            })
            .textures_delta
            .clear();
            if claimed {
                assert!(
                    events
                        .iter()
                        .all(|e| matches!(e, egui::Event::MouseWheel { delta, phase: egui::TouchPhase::End, .. } if *delta == egui::Vec2::ZERO)),
                    "{events:?}"
                );
            }
            let mut input = egui::InputState::default();
            input.events = events;
            let raw = super::immediate_wheel(
                &input,
                options,
                600.0,
                &mut gesture,
                &mut bracketed,
                &mut coast,
                crate::prefs::TrackpadScroll::ShiftOrbits,
                None,
                crate::prefs::FreeOrbitKey::Off,
                false,
            );
            assert!(!gesture && !bracketed, "the End closes the gesture (claimed: {claimed})");
            assert_eq!(raw.pan, egui::Vec2::ZERO, "a claimed wheel moves nothing");
        }
    }

    #[test]
    fn modifier_zoom_routes_only_the_chosen_key_and_vertical_points() {
        use egui::{Modifiers as M, MouseWheelUnit as U, TouchPhase as P, vec2};
        let options = egui::InputOptions::default();
        for chosen in [Some(M::COMMAND), Some(M::ALT), Some(M::CTRL), None] {
            for held in [
                M::COMMAND,
                M::CTRL | M::COMMAND,
                M::MAC_CMD | M::COMMAND,
                M::CTRL,
                M::ALT,
                M::SHIFT,
                M::COMMAND | M::SHIFT,
                M::COMMAND | M::ALT,
                M::MAC_CMD | M::COMMAND | M::CTRL,
                M::ALT | M::SHIFT,
            ] {
                for unit in [U::Point, U::Line, U::Page] {
                    for bracket in [false, true] {
                        let event = |phase| egui::Event::MouseWheel {
                            source: egui::MouseWheelSource::Unknown,
                            unit,
                            delta: vec2(8.0, 12.0),
                            modifiers: held,
                            phase,
                        };
                        let mut input = egui::InputState::default();
                        input.events = if bracket { vec![event(P::Start), event(P::Move), event(P::End)] } else { vec![event(P::Move)] };
                        let raw = super::immediate_wheel(
                            &input,
                            options,
                            600.0,
                            &mut false,
                            &mut false,
                            &mut Default::default(),
                            crate::prefs::TrackpadScroll::ShiftOrbits,
                            chosen,
                            crate::prefs::FreeOrbitKey::Off,
                            false,
                        );
                        let expected = match chosen {
                            Some(m) if m == M::COMMAND => [M::COMMAND, M::CTRL | M::COMMAND, M::MAC_CMD | M::COMMAND].contains(&held),
                            Some(m) if m == M::CTRL => [M::CTRL, M::CTRL | M::COMMAND].contains(&held),
                            Some(m) if m == M::ALT => held == M::ALT,
                            _ => false,
                        };
                        let scale = match unit {
                            U::Point => 1.0,
                            U::Line => options.line_scroll_speed,
                            U::Page => 600.0,
                        };
                        assert_eq!(raw.modifier_zoom, if expected { 12.0 * scale } else { 0.0 }, "chosen={chosen:?}, held={held:?}");
                        if expected {
                            assert_eq!(raw.pan, egui::Vec2::ZERO);
                            assert_eq!(raw.mouse_pan, egui::Vec2::ZERO);
                            assert_eq!(raw.zoom, 0.0);
                            assert_eq!(raw.point_zoom, 0.0);
                            assert_eq!(raw.shift_pan, egui::Vec2::ZERO);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn web_always_zoom_makes_small_bare_steps_zoom_and_keeps_shift_panning() {
        use egui::{Modifiers, MouseWheelUnit::Point, vec2};
        for (mode, modifiers, zooms) in [
            (crate::prefs::BrowserScrollWheel::AlwaysZoom, Modifiers::NONE, true),
            (crate::prefs::BrowserScrollWheel::AlwaysZoom, Modifiers::SHIFT, false),
            (crate::prefs::BrowserScrollWheel::Automatic, Modifiers::NONE, false),
            (crate::prefs::BrowserScrollWheel::AlwaysPan, Modifiers::NONE, false),
        ] {
            let mut state = super::WebWheelGestures::default();
            let mut gesture = false;
            for index in 0..4 {
                let time = f64::from(index) * 0.016;
                let mut raw = egui::RawInput { time: Some(time), events: vec![web_wheel(Point, vec2(0.0, 3.0), modifiers)], ..Default::default() };
                state.update(&mut raw, time, mode);
                let mut input = egui::InputState::default();
                input.events = raw.events;
                let wheel = super::immediate_wheel(
                    &input,
                    egui::InputOptions::default(),
                    600.0,
                    &mut gesture,
                    &mut false,
                    &mut Default::default(),
                    crate::prefs::TrackpadScroll::Pans,
                    Some(Modifiers::COMMAND),
                    crate::prefs::FreeOrbitKey::Off,
                    mode == crate::prefs::BrowserScrollWheel::AlwaysZoom,
                );
                assert_eq!(wheel.zoom != 0.0, zooms, "{mode:?} {modifiers:?}");
                assert_eq!(gesture, !zooms, "{mode:?} {modifiers:?}");
            }
        }
    }

    #[test]
    fn windows_and_bracketed_always_zoom_route_bare_vertical_steps_to_zoom() {
        use egui::{Modifiers, MouseWheelUnit::Point, TouchPhase, vec2};
        // Windows (`every_point_swipes`) honours AlwaysZoom for bare vertical steps (#20825).
        for (mode, delta, modifiers, zooms) in [
            (crate::prefs::BrowserScrollWheel::AlwaysZoom, vec2(0.0, 3.0), Modifiers::NONE, true),
            (crate::prefs::BrowserScrollWheel::AlwaysZoom, vec2(3.0, 3.0), Modifiers::NONE, false),
            (crate::prefs::BrowserScrollWheel::AlwaysZoom, vec2(0.0, 3.0), Modifiers::SHIFT, false),
            (crate::prefs::BrowserScrollWheel::Automatic, vec2(0.0, 3.0), Modifiers::NONE, false),
            (crate::prefs::BrowserScrollWheel::AlwaysPan, vec2(0.0, 3.0), Modifiers::NONE, false),
        ] {
            let mut state = super::WebWheelGestures::every_point_swipes();
            let mut gesture = false;
            let mut raw = egui::RawInput { time: Some(0.0), events: vec![web_wheel(Point, delta, modifiers)], ..Default::default() };
            state.update(&mut raw, 0.0, mode);
            let mut input = egui::InputState::default();
            input.events = raw.events;
            let wheel = super::immediate_wheel(
                &input,
                egui::InputOptions::default(),
                600.0,
                &mut gesture,
                &mut false,
                &mut Default::default(),
                crate::prefs::TrackpadScroll::Pans,
                Some(Modifiers::COMMAND),
                crate::prefs::FreeOrbitKey::Off,
                mode == crate::prefs::BrowserScrollWheel::AlwaysZoom,
            );
            assert_eq!(wheel.zoom != 0.0, zooms, "windows {mode:?} {delta:?} {modifiers:?}");
            assert_eq!(gesture, !zooms, "windows {mode:?} {delta:?} {modifiers:?}");
        }
        // macOS bracketed point events honour AlwaysZoom for bare vertical steps (#20825).
        for (always_zoom, delta, modifiers, zooms) in [
            (true, vec2(0.0, 6.0), Modifiers::NONE, true),
            (true, vec2(4.0, 6.0), Modifiers::NONE, false),
            (true, vec2(0.0, 6.0), Modifiers::SHIFT, false),
            (false, vec2(0.0, 6.0), Modifiers::NONE, false),
        ] {
            let event = |phase| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: Point, delta, modifiers, phase };
            let mut input = egui::InputState::default();
            input.events = vec![event(TouchPhase::Start), event(TouchPhase::Move), event(TouchPhase::End)];
            let wheel = super::immediate_wheel(
                &input,
                egui::InputOptions::default(),
                600.0,
                &mut false,
                &mut false,
                &mut Default::default(),
                crate::prefs::TrackpadScroll::Pans,
                Some(Modifiers::COMMAND),
                crate::prefs::FreeOrbitKey::Off,
                always_zoom,
            );
            assert_eq!(wheel.zoom != 0.0, zooms, "bracketed {always_zoom} {delta:?} {modifiers:?}");
            assert_eq!(wheel.bracketed_zoom, zooms, "bracketed flag {always_zoom} {delta:?} {modifiers:?}");
            assert_eq!(wheel.pan == egui::Vec2::ZERO && wheel.shift_pan == egui::Vec2::ZERO, zooms, "bracketed pan");
        }
        // Releasing Shift during an orbit coast stops the coast instead of zooming (#20825).
        let mut coast = super::TrackpadCoast::default();
        let mut gesture = false;
        let mut bracketed = false;
        let shift_ev = |phase| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Trackpad,
            unit: Point,
            delta: vec2(0.0, 6.0),
            modifiers: Modifiers::SHIFT,
            phase,
        };
        let bare_ev = |phase| egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Momentum,
            unit: Point,
            delta: vec2(0.0, 6.0),
            modifiers: Modifiers::NONE,
            phase,
        };
        let mut input = egui::InputState::default();
        input.time = 0.0;
        input.events = vec![shift_ev(TouchPhase::Start), shift_ev(TouchPhase::Move), shift_ev(TouchPhase::End)];
        let _ = super::immediate_wheel(
            &input,
            egui::InputOptions::default(),
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            true,
        );
        let mut input = egui::InputState::default();
        input.time = 0.02;
        input.events = vec![bare_ev(TouchPhase::Start), bare_ev(TouchPhase::Move)];
        let stopped = super::immediate_wheel(
            &input,
            egui::InputOptions::default(),
            600.0,
            &mut gesture,
            &mut bracketed,
            &mut coast,
            crate::prefs::TrackpadScroll::ShiftOrbits,
            None,
            crate::prefs::FreeOrbitKey::Off,
            true,
        );
        assert_eq!(stopped.zoom, 0.0, "releasing Shift during orbit coast must not zoom");
        assert!(!stopped.bracketed_zoom);
        assert_eq!(stopped.pan, egui::Vec2::ZERO);
        assert_eq!(stopped.shift_pan, egui::Vec2::ZERO);
        // Consumer check: `Move` + `End` in one frame still zooms with `smooth_wheel_zoom` on (#20825).
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        crate::prefs::set(&mut app, &serde_json::json!({"smooth_wheel_zoom": true, "zoom_to_cursor": false, "browser_scroll_wheel": "always_zoom"}))
            .unwrap();
        let ctx = crate::fonts::test_context();
        let frame = |app: &mut crate::SolveApp, time, events| {
            let raw = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                let resp = ui.interact(rect, ui.scope_id().with("always-zoom-end"), egui::Sense::click_and_drag());
                super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
            })
            .textures_delta
            .clear();
        };
        frame(&mut app, 0.0, vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0))]);
        let before_zoom = app.cam.half_height();
        let before_target = app.cam.target;
        frame(&mut app, 0.016, vec![bare_ev(TouchPhase::Start), bare_ev(TouchPhase::Move), bare_ev(TouchPhase::End)]);
        assert!(app.cam.half_height() < before_zoom, "Move + End in one frame must still zoom: before={before_zoom} after={}", app.cam.half_height());
        assert_eq!(app.cam.target, before_target, "bare vertical scroll must not pan");
    }

    /// Once a swipe has moved sideways it pans until it ends, coast included, though single moves
    /// of it are exactly vertical. A new swipe chooses again (#20825).
    #[test]
    fn a_swipe_that_moved_sideways_keeps_panning_under_always_zoom() {
        use egui::{Modifiers, MouseWheelSource, MouseWheelUnit::Point, TouchPhase, Vec2, vec2};
        let wheel = |events: Vec<egui::Event>, time: f64, gesture: &mut bool, bracketed: &mut bool, coast: &mut super::TrackpadCoast| {
            let mut input = egui::InputState::default();
            input.time = time;
            input.events = events;
            super::immediate_wheel(
                &input,
                egui::InputOptions::default(),
                600.0,
                gesture,
                bracketed,
                coast,
                crate::prefs::TrackpadScroll::Pans,
                Some(Modifiers::COMMAND),
                crate::prefs::FreeOrbitKey::Off,
                true,
            )
        };
        let swipe = [vec2(3.0, 1.0), vec2(0.0, 2.0), vec2(2.0, 0.0), vec2(0.0, 3.0)];
        // The browser, then Windows: `update` brackets the swipe.
        for mut state in [super::WebWheelGestures::default(), super::WebWheelGestures::every_point_swipes()] {
            let (mut gesture, mut bracketed, mut coast) = (false, false, super::TrackpadCoast::default());
            let mut frame = |time: f64, delta: Vec2| {
                let mut raw = egui::RawInput { time: Some(time), events: vec![web_wheel(Point, delta, Modifiers::NONE)], ..Default::default() };
                state.update(&mut raw, time, crate::prefs::BrowserScrollWheel::AlwaysZoom);
                let out = wheel(raw.events, time, &mut gesture, &mut bracketed, &mut coast);
                (out.pan, out.zoom)
            };
            for (index, delta) in (0u8..).zip(swipe) {
                assert_eq!(frame(f64::from(index) * 0.016, delta), (delta, 0.0), "move {index}");
            }
            assert_eq!(frame(0.5, vec2(0.0, 3.0)), (Vec2::ZERO, 3.0), "a new vertical swipe zooms");
        }
        // macOS: the platform brackets the fingers' swipe and then its coast.
        let (mut gesture, mut bracketed, mut coast) = (false, false, super::TrackpadCoast::default());
        let mut frame = |time: f64, source: MouseWheelSource, phase: TouchPhase, delta: Vec2| {
            let event = egui::Event::MouseWheel { source, unit: Point, delta, modifiers: Modifiers::NONE, phase };
            let out = wheel(vec![event], time, &mut gesture, &mut bracketed, &mut coast);
            (out.pan, out.zoom)
        };
        frame(0.0, MouseWheelSource::Trackpad, TouchPhase::Start, Vec2::ZERO);
        for (index, delta) in (1u8..).zip(swipe) {
            let moved = frame(f64::from(index) * 0.016, MouseWheelSource::Trackpad, TouchPhase::Move, delta);
            assert_eq!(moved, (delta, 0.0), "macOS move {index}");
        }
        frame(0.08, MouseWheelSource::Trackpad, TouchPhase::End, Vec2::ZERO);
        frame(0.09, MouseWheelSource::Momentum, TouchPhase::Start, Vec2::ZERO);
        let coasting = frame(0.1, MouseWheelSource::Momentum, TouchPhase::Move, vec2(0.0, 2.0));
        assert_eq!(coasting, (vec2(0.0, 2.0), 0.0), "the coast of a pan pans");
        frame(0.12, MouseWheelSource::Momentum, TouchPhase::End, Vec2::ZERO);
        frame(1.0, MouseWheelSource::Trackpad, TouchPhase::Start, Vec2::ZERO);
        let fresh = frame(1.016, MouseWheelSource::Trackpad, TouchPhase::Move, vec2(0.0, 3.0));
        assert_eq!(fresh, (Vec2::ZERO, 3.0), "a new vertical swipe zooms");
    }

    #[test]
    fn web_swipes_pan_from_the_first_delta_and_end_after_idle() {
        use egui::{Modifiers, MouseWheelUnit::Point, TouchPhase, vec2};
        let mut state = super::WebWheelGestures::default();
        let mut gesture = false;
        for (time, delta) in [(0.0, vec2(0.0, 7.5)), (0.04, vec2(3.0, 0.0)), (0.09, vec2(0.0, 120.0))] {
            let (wheel, events) = web_frame(&mut state, time, vec![web_wheel(Point, delta, Modifiers::NONE)], &mut gesture);
            assert_eq!(wheel.pan, delta);
            assert_eq!(wheel.zoom, 0.0);
            assert!(gesture);
            let starts = events.iter().filter(|e| matches!(e, egui::Event::MouseWheel { phase: TouchPhase::Start, .. })).count();
            assert_eq!(starts, usize::from(time == 0.0));
        }
        let delay = state
            .update(&mut egui::RawInput::default(), 0.10, crate::prefs::BrowserScrollWheel::Automatic)
            .expect("schedule the idle end even without more input");
        assert!((delay.as_secs_f64() - 0.09).abs() < 1e-9);
        web_frame(&mut state, 0.18, vec![], &mut gesture);
        assert!(gesture);
        let (_, events) = web_frame(&mut state, 0.20, vec![], &mut gesture);
        assert!(!gesture);
        assert!(matches!(events.as_slice(), [egui::Event::MouseWheel { phase: TouchPhase::End, delta, .. }] if *delta == egui::Vec2::ZERO));
        let (wheel, _) = web_frame(&mut state, 0.21, vec![web_wheel(Point, vec2(0.0, -2.0), Modifiers::NONE)], &mut gesture);
        assert_eq!(wheel.pan, vec2(0.0, -2.0));
    }

    /// #15353: a Windows touchpad's point deltas have no wheel-notch guess, so the first delta,
    /// however large, opens the swipe and pans; the idle timeout closes it.
    #[test]
    fn windows_touchpad_swipes_pan_from_the_first_delta() {
        use egui::{Modifiers, MouseWheelUnit::Point, TouchPhase, vec2};
        let mut state = super::WebWheelGestures::every_point_swipes();
        let mut gesture = false;
        let (first, events) = web_frame(&mut state, 0.0, vec![web_wheel(Point, vec2(0.0, -60.0), Modifiers::NONE)], &mut gesture);
        assert!(events.iter().any(|e| matches!(e, egui::Event::MouseWheel { phase: TouchPhase::Start, .. })), "{events:?}");
        assert!(gesture);
        let (second, _) = web_frame(&mut state, 0.016, vec![web_wheel(Point, vec2(12.0, -80.0), Modifiers::NONE)], &mut gesture);
        assert_eq!(first.pan + second.pan, vec2(12.0, -140.0));
        assert_eq!(first.zoom + second.zoom, 0.0);
        let (_, events) = web_frame(&mut state, 0.2, vec![], &mut gesture);
        assert!(!gesture);
        assert!(
            matches!(events.as_slice(), [egui::Event::MouseWheel { phase: TouchPhase::End, delta, .. }] if *delta == egui::Vec2::ZERO),
            "{events:?}"
        );
    }

    /// #15353: a Windows wheel sends line deltas, which are never bracketed: no Start or End is
    /// inserted, a vertical notch zooms by one line, and a horizontal line delta does nothing.
    #[test]
    fn windows_line_wheel_is_never_bracketed() {
        use egui::{Modifiers, MouseWheelUnit::Line, vec2};
        for (delta, zoom) in [(vec2(0.0, 1.0), 40.0), (vec2(1.0, 0.0), 0.0)] {
            let mut state = super::WebWheelGestures::every_point_swipes();
            let mut gesture = false;
            let event = web_wheel(Line, delta, Modifiers::NONE);
            let (wheel, events) = web_frame(&mut state, 0.0, vec![event.clone()], &mut gesture);
            assert_eq!(events, vec![event], "delta {delta:?}");
            assert!(!gesture, "delta {delta:?}");
            assert_eq!(wheel.zoom, zoom, "delta {delta:?}");
            assert_eq!(wheel.pan, egui::Vec2::ZERO, "delta {delta:?}");
        }
    }

    /// #15353: Ctrl with a touchpad's point scroll is its pinch, never a swipe; it ends an open swipe.
    #[test]
    fn windows_touchpad_pinch_ends_an_open_swipe() {
        use egui::{Modifiers, MouseWheelUnit::Point, TouchPhase, vec2};
        let mut state = super::WebWheelGestures::every_point_swipes();
        let mut gesture = false;
        web_frame(&mut state, 0.0, vec![web_wheel(Point, vec2(0.0, -60.0), Modifiers::NONE)], &mut gesture);
        assert!(gesture);
        let pinch = web_wheel(Point, vec2(0.0, -30.0), Modifiers::CTRL);
        let (wheel, events) = web_frame(&mut state, 0.01, vec![pinch.clone()], &mut gesture);
        assert!(!gesture);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(matches!(&events[0], egui::Event::MouseWheel { phase: TouchPhase::End, delta, .. } if *delta == egui::Vec2::ZERO), "{events:?}");
        assert_eq!(events[1], pinch);
        assert_eq!(wheel.pan, egui::Vec2::ZERO);
    }

    #[test]
    fn web_wheel_steps_and_pinch_keep_zooming() {
        use egui::{Modifiers, MouseWheelUnit::*, vec2};
        for (unit, delta, mods) in [
            (Point, vec2(0.0, 120.0), Modifiers::NONE),
            (Point, vec2(0.0, -100.0), Modifiers::NONE),
            (Point, vec2(0.0, 125.0), Modifiers::NONE),
            (Point, vec2(0.0, -111.111), Modifiers::NONE),
            (Line, vec2(1.0, 3.0), Modifiers::NONE),
            (Page, vec2(0.0, 1.0), Modifiers::NONE),
            (Point, vec2(0.0, 2.5), Modifiers::CTRL),
        ] {
            let mut state = super::WebWheelGestures::default();
            let mut gesture = false;
            let event = web_wheel(unit, delta, mods);
            let (wheel, events) = web_frame(&mut state, 0.0, vec![event.clone()], &mut gesture);
            assert_eq!(events, vec![event.clone()]);
            assert_eq!(wheel.pan, egui::Vec2::ZERO);
            if !mods.ctrl {
                assert_ne!(wheel.zoom, 0.0);
            }
            web_frame(&mut state, 0.01, vec![web_wheel(Point, vec2(0.0, 2.5), Modifiers::NONE)], &mut gesture);
            assert!(gesture);
            let (wheel, _) = web_frame(&mut state, 0.02, vec![event], &mut gesture);
            // Point steps can occur during a swipe; explicit line/page wheels and Ctrl cannot.
            if unit != Point || mods.ctrl {
                assert!(!gesture);
                assert_eq!(wheel.pan, egui::Vec2::ZERO);
            }
        }
        let mut state = super::WebWheelGestures::default();
        let mut gesture = false;
        web_frame(&mut state, 0.0, vec![web_wheel(Point, vec2(0.0, 2.5), Modifiers::NONE)], &mut gesture);
        assert!(gesture);
        let (_, events) = web_frame(&mut state, 0.01, vec![egui::Event::Zoom(1.1)], &mut gesture);
        assert!(!gesture);
        assert_eq!(events.last(), Some(&egui::Event::Zoom(1.1)));
        let mut input = egui::InputState::default();
        input.events = events;
        assert!((super::pinch_factor(&input, egui::InputOptions::default(), 600.0, None) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn web_gesture_timeout_and_invalid_input_do_not_leave_a_gesture_active() {
        use egui::{Modifiers, MouseWheelUnit::Point, vec2};
        let mut state = super::WebWheelGestures::default();
        let mut gesture = false;
        web_frame(&mut state, 1.0, vec![web_wheel(Point, vec2(0.0, 3.5), Modifiers::NONE)], &mut gesture);
        let (wheel, events) = web_frame(&mut state, 1.2, vec![web_wheel(Point, vec2(0.0, 120.0), Modifiers::NONE)], &mut gesture);
        assert_eq!(wheel.zoom, 120.0);
        assert!(!gesture);
        assert_eq!(events.len(), 2);
        for time in [f64::NAN, f64::INFINITY, -1.0] {
            web_frame(&mut state, 2.0, vec![web_wheel(Point, vec2(0.0, 3.5), Modifiers::NONE)], &mut gesture);
            web_frame(&mut state, time, vec![], &mut gesture);
            assert!(!gesture);
        }
        for delta in [vec2(f32::NAN, 1.0), vec2(0.0, f32::INFINITY), vec2(0.0, 0.0)] {
            let (_, events) = web_frame(&mut state, 3.0, vec![web_wheel(Point, delta, Modifiers::NONE)], &mut gesture);
            assert_eq!(events.len(), 1);
            assert!(!gesture);
        }
    }

    /// Free orbit with the upright turn on a rolled view (#12458): upright, upside down or on its
    /// side, the near side of the model goes the way the pointer does, and the roll is kept.
    #[test]
    fn free_orbit_upright_follows_the_pointer_on_a_rolled_view() {
        use super::*;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for roll in [0.0, std::f64::consts::PI, std::f64::consts::FRAC_PI_2, -std::f64::consts::FRAC_PI_2, 0.7, -2.3] {
            for (dx, dy) in [(6.0, 0.0), (-6.0, 0.0), (0.0, 6.0), (0.0, -6.0), (4.0, 3.0)] {
                let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
                app.preferences.navigation.free_orbit = true;
                app.preferences.navigation.free_orbit_upright = true;
                app.cam = Camera { yaw: 0.4, pitch: 0.5, roll, ..Default::default() };
                let near = app.cam.target + app.cam.back() * 10.0;
                orbit(&mut app, rect, dx, dy, None);
                // Screen right is the camera's right, screen down is against its up.
                let moved = app.cam.frame_coords(near);
                let (mx, my) = (moved.x, -moved.y);
                let along = (mx * dx + my * dy) / (mx.det_hypot(my) * dx.det_hypot(dy));
                // A turn about the up axis moves the near side less than a tilt does (by the cosine of
                // the elevation), so a slanted drag is followed closely, not exactly.
                assert!(along > 0.95, "roll {roll}, drag ({dx}, {dy}): the near side went ({mx}, {my})");
                let kept = (app.cam.roll - roll + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
                assert!(kept.abs() < 1e-6, "roll {roll} became {}", app.cam.roll);
            }
        }
        // Off, free orbit's upright turn is the one before, rolled or not.
        for roll in [0.0, std::f64::consts::FRAC_PI_2, 0.7] {
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
            app.preferences.navigation.free_orbit = true;
            app.preferences.navigation.free_orbit_upright = true;
            app.preferences.navigation.upright_orbit_unrolls = false;
            app.cam = Camera { yaw: 0.4, pitch: 0.5, roll, ..Default::default() };
            let mut expected = app.cam;
            expected.orbit_unlimited(5.0, -3.0);
            orbit(&mut app, rect, 5.0, -3.0, None);
            assert_eq!((app.cam.yaw, app.cam.pitch, app.cam.roll), (expected.yaw, expected.pitch, expected.roll), "roll {roll}");
        }
    }

    /// #29141: Level View glides a rolled view upright, from where a glide in flight is going,
    /// and leaves its direction, target and zoom.
    #[test]
    fn level_view_glides_a_rolled_view_upright() {
        use super::*;
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        let cam = Camera { yaw: 0.4, pitch: 0.5, roll: 1.1, distance: 80.0, ..Default::default() };
        app.cam = cam;
        app.run("view.level", json!({})).unwrap();
        let to = app.cam_anim.map_or(app.cam, |a| a.to);
        assert_eq!((to.roll, to.yaw, to.pitch, to.distance, to.target), (0.0, cam.yaw, cam.pitch, cam.distance, cam.target));
    }

    /// The upright orbit on a rolled view (#12458): the model turns the way the pointer goes on
    /// screen, the roll eases to zero within 240 points of travel in one drag or many strokes, an
    /// unrolled view orbits as before, and a Look At sketch view that comes out upside down
    /// stands upright and can then be turned to look from above.
    #[test]
    fn upright_orbit_from_a_rolled_view_turns_with_the_pointer_and_stands_up() {
        use super::*;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        // Where a point in front of the view centre goes on screen for a short drag right (on the
        // view's axis, so the roll easing off does not move it).
        let first_step = |roll: f64| {
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
            app.cam = Camera { yaw: 0.4, pitch: 0.5, roll, ..Default::default() };
            let p = app.cam.target + app.cam.back() * 10.0;
            let before = app.cam.to_screen(p, 800.0, 600.0, 100.0);
            orbit(&mut app, rect, 4.0, 0.0, None);
            let after = app.cam.to_screen(p, 800.0, 600.0, 100.0);
            match (before, after) {
                (Some(b), Some(a)) => (a.0 - b.0, a.1 - b.1),
                _ => panic!("point left the screen"),
            }
        };
        let (upright, rolled) = (first_step(0.0), first_step(std::f64::consts::PI));
        let dot = (upright.0 * rolled.0 + upright.1 * rolled.1) / (upright.0.det_hypot(upright.1) * rolled.0.det_hypot(rolled.1));
        assert!(dot > 0.99, "a rolled view turns against the pointer: {upright:?} vs {rolled:?}");
        // One long drag, or many short strokes (each a new drag), stand it up within 240 points.
        for strokes in [false, true] {
            for roll in [std::f64::consts::PI, -2.0, 0.9] {
                let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
                app.cam = Camera { yaw: 0.4, pitch: 0.5, roll, ..Default::default() };
                for _ in 0..16 {
                    if strokes {
                        app.viewport.orbit_from = None;
                    }
                    orbit(&mut app, rect, 15.0, 0.0, None);
                }
                assert!(app.cam.roll.abs() < 1e-9, "roll {roll} stays {} (strokes {strokes})", app.cam.roll);
                assert!(app.cam.up_dir().z > 0.0);
            }
        }
        // An unrolled view orbits exactly as before.
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
        app.cam = Camera { yaw: 0.4, pitch: 0.5, ..Default::default() };
        let mut expected = app.cam;
        expected.orbit(30.0, -20.0);
        orbit(&mut app, rect, 10.0, -5.0, None);
        orbit(&mut app, rect, 20.0, -15.0, None);
        assert!(app.cam.back().dist(expected.back()) < 1e-9);
        assert_eq!(app.cam.roll, 0.0);
        // Look At a sketch on XY turned -130° about X comes out upside down (#12458): a drag up
        // and a little sideways stands it upright, and dragging down then looks from above.
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.preferences.navigation.orbit_around = OrbitAround::ViewCentre;
        let (sin, cos) = (-130f64).to_radians().det_sin_cos();
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, cos, sin));
        app.cam = crate::dialogs::square_sketch_axes(app.cam.looking_from(x.cross(y)), x, y);
        assert!(app.cam.roll.abs() > 3.0, "the sketch view is not upside down: roll {}", app.cam.roll);
        for (dx, dy, steps) in [(4.0, -16.0, 16), (2.0, 16.0, 10), (0.0, 16.0, 20)] {
            for _ in 0..steps {
                orbit(&mut app, rect, dx, dy, None);
            }
        }
        assert!(app.cam.roll.abs() < 1e-9, "the sketch view stays rolled: {}", app.cam.roll);
        assert!(app.cam.up_dir().z > 0.0 && app.cam.pitch > 0.5, "not looking from above: pitch {}", app.cam.pitch);
        // Off, the upright orbit is the one before: a rolled view keeps its roll and turns about
        // the world's up axis, about the view centre, the origin or the point under the cursor
        // alike, in orthographic and perspective.
        let cursor = Vec3::new(5.0, -1.0, 2.0);
        for fov in [0.0, 0.6] {
            for around in [OrbitAround::ViewCentre, OrbitAround::Origin, OrbitAround::Cursor] {
                let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                assert!(app.preferences.navigation.upright_orbit_unrolls, "standing a rolled view up is the default");
                app.preferences.navigation.upright_orbit_unrolls = false;
                app.preferences.navigation.orbit_around = around;
                app.viewport.orbit_pivot = Some(cursor);
                app.cam = Camera { target: Vec3::new(2.0, 3.0, 4.0), yaw: 0.4, pitch: 0.5, roll: std::f64::consts::PI, fov, ..Default::default() };
                let mut expected = app.cam;
                match around {
                    OrbitAround::ViewCentre => expected.orbit(30.0, -20.0),
                    OrbitAround::Origin => expected.orbit_about(30.0, -20.0, Vec3::ZERO),
                    OrbitAround::Cursor => expected.orbit_about(30.0, -20.0, cursor),
                }
                orbit(&mut app, rect, 10.0, -5.0, None);
                orbit(&mut app, rect, 20.0, -15.0, None);
                assert_eq!(app.cam, expected, "the old upright orbit changed ({around:?}, fov {fov})");
                assert_eq!(app.cam.roll, std::f64::consts::PI);
            }
        }
    }

    #[test]
    fn clamped_drag_stays_reversible_and_restarts_after_free_orbit() {
        use super::*;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for fov in [0.0, 0.6] {
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.preferences.navigation.orbit_around = OrbitAround::Origin;
            // Unrolled: a rolled view stands upright as the drag goes, so it does not come back rolled.
            app.cam = Camera { target: Vec3::new(2.0, 3.0, 4.0), pitch: 1.4, fov, ..Default::default() };
            let start = app.cam;
            for (dx, dy) in [(120.0, 400.0), (90.0, -200.0), (-210.0, -200.0)] {
                orbit(&mut app, rect, dx, dy, None);
            }
            assert!(app.cam.back().dist(start.back()) < 1e-9);
            assert!(app.cam.target.dist(start.target) < 1e-9);
            app.preferences.navigation.free_orbit = true;
            orbit(&mut app, rect, 0.0, 80.0, None);
            assert!((app.cam.back().dot(start.back()) - 0.64_f64.det_cos()).abs() < 1e-9);
            // Free orbit left the view rolled: the upright drag that follows turns the way the
            // pointer goes on screen, through that roll.
            let mut next = app.cam;
            let (sin, cos) = app.cam.roll.det_sin_cos();
            next.orbit_about(10.0 * cos + 20.0 * sin, 20.0 * cos - 10.0 * sin, Vec3::ZERO);
            app.preferences.navigation.free_orbit = false;
            orbit(&mut app, rect, 10.0, 20.0, None);
            assert!(app.cam.back().dist(next.back()) < 1e-9);
        }
    }

    /// #17815: a zoom and a pan move the model away from the point the view was framed on, and
    /// the turn that follows has to be about the model itself: the point the view turns about
    /// stays where it is on screen, so the model turns in place instead of swinging around the
    /// view's centre.
    #[test]
    fn the_orbit_pivot_stays_on_screen_after_a_zoom_and_a_pan() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        h.app.session.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.settle();
        h.app.animate_view("home");
        h.settle();
        let rect = h.app.viewport.rect.expect("the viewport");
        let model = crate::viewport::view_bounds(&h.app).center();
        // The wheel zooms to the cursor, away from the view's centre.
        let at = pos2(rect.left() + 500.0, rect.top() + 250.0);
        h.call("ui.scroll", json!({"x": at.x, "y": at.y, "delta": 120.0}));
        h.settle();
        // A pan slides the model further away from the view's centre.
        h.call("ui.drag", json!({"x0": rect.left() + 300.0, "y0": rect.top() + 300.0, "x1": rect.left() + 360.0, "y1": rect.top() + 340.0, "button": "middle", "steps": 6}));
        h.settle();
        let before = projection(&h.app, rect).to_screen(model).expect("the model is on screen");
        for _ in 0..10 {
            orbit(&mut h.app, rect, 6.0, 3.0, None);
        }
        let after = projection(&h.app, rect).to_screen(model).expect("the model is on screen");
        assert!(after.distance(before) < 0.5, "the model swung from {before:?} to {after:?}");
    }

    /// A middle-button drag moves the model at the view's centre with the pointer, in perspective
    /// as in a parallel view. The stored camera keeps its own angle (0) while the view is drawn at
    /// the perspective preference's; the pan took the stored one, and in perspective the model ran
    /// ahead of the pointer by 0.4 / tan(0.3), about 1.29 times.
    #[test]
    fn a_middle_drag_pan_moves_the_model_with_the_pointer_in_both_projections() {
        use super::*;
        for perspective in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
            h.settle();
            h.app.animate_view("home");
            h.settle();
            h.app.ui.auto_ortho_faces = false;
            h.app.ui.perspective = perspective;
            assert_eq!(h.app.view_fov() > 0.0, perspective);
            assert_eq!(h.app.cam.fov, 0.0, "the stored camera keeps its own angle");
            let rect = h.app.viewport.rect.expect("the viewport");
            let centre = h.app.cam.target;
            let before = projection(&h.app, rect).to_screen(centre).expect("the centre is on screen");
            h.call("ui.drag", json!({"x0": rect.left() + 300.0, "y0": rect.top() + 300.0, "x1": rect.left() + 360.0, "y1": rect.top() + 340.0, "button": "middle", "steps": 6}));
            h.settle();
            let after = projection(&h.app, rect).to_screen(centre).expect("the centre is on screen");
            let moved = after - before;
            assert!((moved - egui::vec2(60.0, 40.0)).length() < 0.5, "perspective {perspective}: moved {moved:?} for a drag of (60, 40)");
        }
    }

    fn touchpad_frame(app: &mut crate::SolveApp, ctx: &egui::Context, caps: super::NavCaps, at: egui::Pos2, mods: egui::Modifiers, time: &mut f64) {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 1400.0))),
            time: Some(*time),
            focused: true,
            events: vec![egui::Event::ModifiersChanged(mods), egui::Event::PointerMoved(at)],
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let rect = ui.max_rect();
            app.viewport.rect = Some(rect);
            let response = ui.interact(rect, ui.scope_id().with("touchpad-setting"), egui::Sense::click_and_drag());
            super::handle(app, ui, rect, &response, caps);
        });
        out.textures_delta.clear();
    }

    /// The touchpad's orbit (Alt and plain pointer motion) brings a lost target back as a mouse drag does: close to
    /// one part of a larger design, the part turns in place instead of leaving the view (#20257).
    #[test]
    fn a_touchpad_orbit_turns_a_close_part_in_place_after_a_far_off_turn() {
        use super::*;
        for free in [false, true] {
            let ctx = egui::Context::default();
            let mut s = solidcraft_engine_app::session();
            for x in [0, 2000] {
                s.execute("solid.box", &json!({"corner": [x, 0, 0], "length": 40, "width": 40, "height": 40, "operation": "new"})).unwrap();
            }
            let mut app = crate::SolveApp::new(s, crate::Services::default());
            app.preferences.navigation.nav = crate::prefs::TOUCHPAD_NAV.into();
            app.preferences.navigation.free_orbit = free;
            app.ui.perspective = false;
            assert_eq!(app.preferences.navigation.orbit_around, OrbitAround::ViewCentre, "the default");
            let part = Vec3::new(20.0, 20.0, 20.0);
            app.cam = Camera { distance: 150.0, ..Camera::default() };
            app.cam.target = part - app.cam.back() * 3000.0;
            let start = app.cam;
            let mut time = 0.0;
            touchpad_frame(&mut app, &ctx, NavCaps::MODEL, pos2(400.0, 300.0), egui::Modifiers::NONE, &mut time);
            touchpad_frame(&mut app, &ctx, NavCaps::MODEL, pos2(400.0, 300.0), egui::Modifiers::ALT, &mut time);
            let rect = app.viewport.rect.expect("the viewport");
            let before = projection(&app, rect).to_screen(part).expect("the part on screen");
            touchpad_frame(&mut app, &ctx, NavCaps::MODEL, pos2(440.0, 320.0), egui::Modifiers::ALT, &mut time);
            assert!(app.cam.back().dist(start.back()) > 0.1, "free={free}: the touchpad turned the view");
            let after = projection(&app, rect).to_screen(part).expect("the part on screen");
            assert!(after.distance(before) < 2.0, "free={free}: the part moved from {before:?} to {after:?}");
        }
    }

    #[test]
    fn touchpad_free_orbit_setting_reaches_the_shared_command() {
        use super::*;
        for caps in [NavCaps::MODEL, NavCaps::RENDER, NavCaps { orbit: false, pick: false }] {
            for up in [solidcraft_viewport::UpAxis::Y, solidcraft_viewport::UpAxis::Z] {
                for free in [false, true] {
                    let ctx = egui::Context::default();
                    let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                    app.preferences.navigation.nav = crate::prefs::TOUCHPAD_NAV.into();
                    app.preferences.navigation.free_orbit = free;
                    app.ui.up_axis = up;
                    app.cam = Camera { pitch: 1.4, roll: 0.7, up, ..Default::default() };
                    let before = app.cam;
                    let design = app.session.doc.to_json();
                    let mut time = 0.0;
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::NONE, &mut time);
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::ALT, &mut time);
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 380.0), egui::Modifiers::ALT, &mut time);
                    if !caps.orbit {
                        assert_eq!(app.cam, before);
                    } else if free {
                        let expected = before.back() * 0.64_f64.det_cos() + before.basis().1 * 0.64_f64.det_sin();
                        assert!(app.cam.back().dist(expected) < 1e-8, "{caps:?} {up:?}: {:?}", app.cam);
                    } else {
                        assert!(app.cam.pitch > before.pitch && app.cam.pitch < std::f64::consts::FRAC_PI_2);
                    }
                    assert_eq!((app.cam.target, app.cam.distance, app.cam.fov), (before.target, before.distance, before.fov));
                    assert!(app.viewport.orbit_free.is_none());
                    assert!(!ctx.input(|i| i.pointer.any_down()));
                    assert_eq!(app.session.doc.to_json(), design);
                    assert!(app.session.undo.is_empty() && !app.session.has_selection());
                }
            }
        }
    }

    #[test]
    fn touchpad_free_orbit_keeps_the_rigid_pivot_in_both_projections() {
        use super::*;
        for up in [solidcraft_viewport::UpAxis::Y, solidcraft_viewport::UpAxis::Z] {
            for fov in [0.0, 0.6] {
                for around in [OrbitAround::Origin, OrbitAround::Cursor] {
                    let ctx = egui::Context::default();
                    let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                    app.preferences.navigation.nav = crate::prefs::TOUCHPAD_NAV.into();
                    app.preferences.navigation.free_orbit = true;
                    app.preferences.navigation.orbit_around = around;
                    app.ui.perspective = fov > 0.0;
                    app.ui.up_axis = up;
                    app.cam = Camera { target: Vec3::new(2.0, 3.0, 4.0), pitch: 1.4, roll: 0.7, fov, up, ..Default::default() };
                    let caps = NavCaps::MODEL;
                    let mut time = 0.0;
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::NONE, &mut time);
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::ALT, &mut time);
                    let pivot = if around == OrbitAround::Origin { Vec3::ZERO } else { Vec3::new(10.0, 20.0, 30.0) };
                    app.viewport.orbit_pivot = Some(pivot);
                    let rect = app.viewport.rect.unwrap();
                    let coords = app.cam.frame_coords(pivot);
                    let pixel = projection(&app, rect).to_screen(pivot).unwrap();
                    touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 380.0), egui::Modifiers::ALT, &mut time);
                    assert!(app.cam.frame_coords(pivot).dist(coords) < 1e-8, "{up:?} {fov} {around:?}");
                    assert!(projection(&app, rect).to_screen(pivot).unwrap().distance(pixel) < 1e-3);
                    assert_eq!((app.cam.distance, app.cam.fov), (Camera::default().distance, fov));
                }
            }
        }
    }

    #[test]
    fn touchpad_free_orbit_completes_a_turn_and_stops_on_release() {
        use super::*;
        let ctx = egui::Context::default();
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.preferences.navigation.nav = crate::prefs::TOUCHPAD_NAV.into();
        app.preferences.navigation.free_orbit = true;
        app.cam = Camera { pitch: 1.4, roll: 0.7, ..Default::default() };
        let initial = app.cam;
        let design = app.session.doc.to_json();
        let log = app.session.log.len();
        let mut time = 0.0;
        let caps = NavCaps::MODEL;
        touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::NONE, &mut time);
        touchpad_frame(&mut app, &ctx, caps, pos2(400.0, 300.0), egui::Modifiers::ALT, &mut time);
        let mut at = pos2(400.0, 300.0);
        for step in 1..=128 {
            at.y = 300.0 + (std::f64::consts::TAU * step as f64 / (128.0 * 0.008)) as f32;
            touchpad_frame(&mut app, &ctx, caps, at, egui::Modifiers::ALT, &mut time);
        }
        assert!(app.cam.back().dist(initial.back()) < 1e-6);
        assert!(app.cam.basis().0.dist(initial.basis().0) < 1e-6);
        let stopped = app.cam;
        for _ in 0..60 {
            touchpad_frame(&mut app, &ctx, caps, at, egui::Modifiers::NONE, &mut time);
        }
        assert_eq!(app.cam, stopped);
        assert_eq!(app.session.doc.to_json(), design);
        assert_eq!(app.session.log.len(), log);
        assert!(app.session.undo.is_empty() && !app.session.has_selection());
    }

    #[test]
    fn every_standard_direction_preserves_its_nearby_quarter_orientation() {
        use super::*;
        use solidcraft_viewport::UpAxis;
        for up in [UpAxis::Z, UpAxis::Y] {
            for fov in [0.0, 0.6] {
                for direction in snap_directions() {
                    for quarter in 0..4 {
                        let base = Camera { up, fov, ..Default::default() };
                        let mut expected = snapped_axis_camera(base.looking_from(base.from_frame(direction)));
                        expected.roll = f64::from(quarter) * std::f64::consts::FRAC_PI_2;
                        let mut free = expected;
                        free.rotate_in_view(Vec3::new(0.008, -0.01, 0.0));
                        let result = snapped_quarter_roll(snapped_axis_camera(free), free);
                        let (r, u, b) = result.basis();
                        let (er, eu, eb) = expected.basis();
                        assert!(
                            r.dist(er) < 4e-6 && u.dist(eu) < 4e-6 && b.dist(eb) < 4e-6,
                            "up={up:?} direction={direction:?} quarter={quarter}: {result:?}"
                        );
                        assert_eq!(result.target, free.target);
                        assert_eq!(result.distance, free.distance);
                        assert_eq!(result.fov, free.fov);
                    }
                }
            }
        }
    }

    #[test]
    fn free_orbit_shift_snaps_direction_and_quarter_turn_roll() {
        use super::*;
        use solidcraft_viewport::UpAxis;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for up in [UpAxis::Z, UpAxis::Y] {
            for fov in [0.0, 0.6] {
                for quarter in 0..4 {
                    let roll = f64::from(quarter) * std::f64::consts::FRAC_PI_2;
                    let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                    app.preferences.navigation.free_orbit = true;
                    // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
                    app.cam =
                        Camera { target: Vec3::new(2.0, 3.0, 4.0), yaw: 0.08, pitch: 0.1, roll: roll + 0.08, distance: 47.0, fov, up, frame: None };
                    let expected = Camera { yaw: 0.0, pitch: 0.0, roll, ..app.cam };
                    orbit_drag(&mut app, rect, 0.0, 0.0, None, true, false);
                    let (right, vertical, back) = app.cam.basis();
                    let (r, u, b) = expected.basis();
                    assert!(
                        right.dist(r) < 1e-9 && vertical.dist(u) < 1e-9 && back.dist(b) < 1e-9,
                        "up={up:?}, fov={fov}, quarter={quarter}: {:?}",
                        app.cam
                    );
                    assert_eq!(app.cam.target, expected.target);
                    assert_eq!(app.cam.distance, expected.distance);
                    assert_eq!(app.cam.fov, expected.fov);
                    assert!(app.viewport.orbit_free.is_some());
                }
            }
        }
    }

    #[test]
    fn free_orbit_shift_keeps_the_pivot_and_resumes_the_unsnapped_drag() {
        use super::*;
        use solidcraft_viewport::UpAxis;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for up in [UpAxis::Z, UpAxis::Y] {
            for fov in [0.0, 0.6] {
                for around in [OrbitAround::ViewCentre, OrbitAround::Origin, OrbitAround::Cursor] {
                    let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                    let mut reference = crate::SolveApp::new(Default::default(), crate::Services::default());
                    let initial = Camera { target: Vec3::new(2.0, 3.0, 4.0), yaw: 0.2, pitch: 0.3, roll: 2.8, fov, up, ..Default::default() };
                    let pivot = match around {
                        OrbitAround::ViewCentre => None,
                        OrbitAround::Origin => Some(Vec3::ZERO),
                        OrbitAround::Cursor => Some(Vec3::new(7.0, -2.0, 3.0)),
                    };
                    for a in [&mut app, &mut reference] {
                        a.preferences.navigation.free_orbit = true;
                        a.preferences.navigation.orbit_around = around;
                        a.cam = initial;
                        a.viewport.orbit_pivot = pivot;
                    }
                    let design = app.session.doc.to_json();
                    let log = app.session.log.len();
                    for (dx, dy) in [(12.0, 5.0), (-6.0, 8.0), (3.0, -4.0)] {
                        orbit_drag(&mut reference, rect, dx, dy, None, false, true);
                        orbit_drag(&mut app, rect, dx, dy, None, true, true);
                        assert!(app.viewport.orbit_free.is_some());
                        if let Some(p) = pivot {
                            assert!(app.cam.frame_coords(p).dist(initial.frame_coords(p)) < 1e-8);
                        }
                    }
                    orbit_drag(&mut app, rect, 0.0, 0.0, None, false, true);
                    let (right, vertical, back) = app.cam.basis();
                    let (r, u, b) = reference.cam.basis();
                    assert!(right.dist(r) < 1e-9 && vertical.dist(u) < 1e-9 && back.dist(b) < 1e-9);
                    assert!(app.cam.target.dist(reference.cam.target) < 1e-8);
                    assert!(app.viewport.orbit_free.is_none());
                    assert_eq!(app.session.doc.to_json(), design);
                    assert_eq!(app.session.log.len(), log);
                    assert!(app.session.undo.is_empty());
                }
            }
        }
    }

    #[test]
    fn free_orbit_is_opt_in_for_every_preset_and_shared_by_mouse_and_device() {
        use super::*;
        use crate::space_mouse::DeviceMotion;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let initial = Camera { yaw: 0.0, pitch: 1.4, ..Default::default() };
        for preset in crate::prefs::NAV_PRESETS {
            for enabled in [false, true] {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.nav = preset.id.into();
                h.app.preferences.navigation.free_orbit = enabled;
                h.app.cam = initial;
                orbit_drag(&mut h.app, rect, 0.0, 80.0, None, !enabled, false);
                if enabled {
                    assert!((h.app.cam.back().dot(initial.back()) - 0.64_f64.det_cos()).abs() < 1e-9);
                    assert!(h.app.viewport.orbit_free.is_none());
                } else {
                    assert!(h.app.cam.pitch < std::f64::consts::FRAC_PI_2);
                    assert!(h.app.viewport.orbit_free.is_some(), "{} keeps Shift snap", preset.id);
                }
                h.app.cam = initial;
                h.app.viewport.device_motion =
                    Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [1.0, 0.0, 0.0] }, seconds: 0.32 });
                device(&mut h.app, rect, NavCaps::MODEL);
                if enabled {
                    assert!((h.app.cam.back().dot(initial.back()) - 0.64_f64.det_cos()).abs() < 1e-9);
                } else {
                    assert!(h.app.cam.pitch > initial.pitch && h.app.cam.pitch < std::f64::consts::FRAC_PI_2);
                }
            }
        }
    }

    /// Free orbit turning around the vertical axis: sideways drags keep the elevation and the
    /// world's up axis on screen (no tumbling), and up/down drags go on over the top; past it,
    /// sideways still turns about the vertical axis, the model following the cursor.
    #[test]
    fn free_orbit_upright_turns_about_the_vertical_axis_past_the_pole() {
        use super::*;
        for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.navigation.free_orbit_upright = true;
            h.app.cam = Camera { yaw: 0.2, pitch: 0.6, up, ..Default::default() };
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            let height = |c: &Camera| c.back().dot(c.up_dir());
            let before = h.app.cam;
            for _ in 0..50 {
                orbit_drag(&mut h.app, rect, 7.0, 0.0, None, false, false);
                assert!((height(&h.app.cam) - height(&before)).abs() < 1e-9, "{up:?}: {:?}", h.app.cam);
                assert!(h.app.cam.basis().0.dot(h.app.cam.up_dir()).abs() < 1e-9, "{up:?}: the horizon stays level");
            }
            assert!((h.app.cam.yaw - (before.yaw + 350.0 * 0.008)).rem_euclid(std::f64::consts::TAU) < 1e-9);
            // Up over the top: 2 rad of tilt from 0.6 rad elevation passes straight down.
            h.app.cam = Camera { yaw: 0.0, pitch: 0.6, up, ..Default::default() };
            for _ in 0..100 {
                orbit_drag(&mut h.app, rect, 0.0, 2.5, None, false, false);
            }
            let past = h.app.cam;
            assert!((height(&past) - 2.6_f64.det_sin()).abs() < 1e-9, "{up:?}: {past:?}");
            assert!(past.basis().1.dot(past.up_dir()) < 0.0, "{up:?}: upside down past the pole");
            orbit_drag(&mut h.app, rect, 10.0, 0.0, None, false, false);
            assert!((height(&h.app.cam) - height(&past)).abs() < 1e-9);
            // Upright and upside down alike, a drag to the right moves the near side right.
            let near = |c: &Camera| c.target + (c.back() - c.up_dir() * height(c)) * 10.0;
            assert!(h.app.cam.frame_coords(near(&past)).x > 0.5, "{up:?}: {:?}", h.app.cam);
            h.app.cam = before;
            orbit_drag(&mut h.app, rect, 10.0, 0.0, None, false, false);
            assert!(h.app.cam.frame_coords(near(&before)).x > 0.5, "{up:?}: {:?}", h.app.cam);
        }
        // Without the option, free orbit still turns about the screen's axes.
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.free_orbit = true;
        h.app.cam = Camera { yaw: 0.0, pitch: 0.6, ..Default::default() };
        orbit_drag(&mut h.app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), 50.0, 0.0, None, false, false);
        assert!((h.app.cam.back().z - 0.6_f64.det_sin()).abs() > 1e-3);
    }

    /// The 3D mouse horizon lock: whatever the six axes do, the view never rolls and the world's
    /// up axis stays vertical on screen, with or without free orbit.
    #[test]
    fn horizon_lock_keeps_the_horizon_level_whatever_the_six_axes_do() {
        use super::*;
        use crate::space_mouse::Motion;
        for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
            for free_orbit in [false, true] {
                let mut cam = Camera { yaw: 0.3, pitch: 0.4, up, ..Default::default() };
                for i in 0..600 {
                    let t = f64::from(i) * 0.37;
                    let motion = Motion {
                        translation: [t.det_sin(), (t * 1.3).det_cos(), (t * 0.7).det_sin()],
                        rotation: [(t * 0.9).det_sin(), (t * 1.7).det_cos(), (t * 0.5).det_sin()],
                    };
                    device_camera(&mut cam, motion, 0.016, 600.0, true, free_orbit, true, None, None);
                    assert!(cam.basis().0.dot(cam.up_dir()).abs() < 1e-9, "{up:?} free_orbit {free_orbit}: frame {i}: the horizon stays level");
                    if !free_orbit {
                        assert_eq!(cam.roll, 0.0, "{up:?}: frame {i}");
                        assert!(cam.basis().1.dot(cam.up_dir()) >= 0.0, "{up:?}: never upside down");
                    }
                }
            }
        }
    }

    /// With free orbit too, the tilt goes on over the poles (the view ends up upside down) while the
    /// horizon stays level, with no jump of the heading; a roll the view had is eased out.
    #[test]
    fn horizon_lock_with_free_orbit_tilts_over_the_pole_and_keeps_the_horizon_level() {
        use super::*;
        use crate::space_mouse::Motion;
        for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
            for start_roll in [0.0, 0.7] {
                let mut cam = Camera { yaw: 0.5, pitch: 0.3, roll: start_roll, up, ..Default::default() };
                let seconds = 0.016;
                let step = 2.0 * seconds;
                let mut upside_down = false;
                for i in 0..400 {
                    let before = cam;
                    let rotation = [1.0, if i % 2 == 0 { 0.4 } else { -0.4 }, 0.0];
                    device_camera(&mut cam, Motion { translation: [0.0; 3], rotation }, seconds, 600.0, true, true, true, None, None);
                    let moved = before.back().dot(cam.back()).clamp(-1.0, 1.0).det_acos();
                    assert!(moved <= 2.0 * step + 1e-6, "{up:?} frame {i}: the view jumped by {moved}");
                    if i > 200 {
                        assert!(cam.basis().0.dot(cam.up_dir()).abs() < 1e-6, "{up:?} frame {i}: the horizon stays level: {cam:?}");
                    }
                    upside_down |= cam.basis().1.dot(cam.up_dir()) < 0.0;
                }
                assert!(upside_down, "{up:?} start roll {start_roll}: the tilt went on over the pole");
            }
        }
    }

    /// Off (the default), the cap turns the view as it did before: Tilt and Roll orbit, Spin rolls.
    #[test]
    fn without_the_horizon_lock_the_cap_still_rolls_the_view() {
        use super::*;
        use crate::space_mouse::Motion;
        let motion = Motion { translation: [0.0; 3], rotation: [0.2, 0.3, 0.5] };
        let start = Camera { yaw: 0.3, pitch: 0.4, ..Default::default() };
        let mut cam = start;
        device_camera(&mut cam, motion, 0.1, 600.0, true, false, false, None, None);
        let mut by_hand = start;
        by_hand.orbit(0.3 * 250.0 * 0.1, 0.2 * 250.0 * 0.1);
        by_hand.roll_by(0.5 * 2.0 * 0.1);
        assert_eq!(cam, by_hand);
        assert!(cam.roll != 0.0, "Spin rolls the view");
    }

    /// Switching the lock on in a rolled view eases the roll out: it falls steadily to level, with
    /// no jump (bar the last hair, 1e-4 rad, that snaps to level), either way round.
    #[test]
    fn horizon_lock_eases_an_existing_roll_out_without_a_jump() {
        use super::*;
        use crate::space_mouse::Motion;
        for start_roll in [0.7, -0.7, 3.0, -3.0, 7.0] {
            let mut cam = Camera { yaw: 0.3, pitch: 0.2, roll: start_roll, ..Default::default() };
            let mut last = (cam.roll + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            let mut frames = 0;
            while cam.roll != 0.0 {
                device_camera(&mut cam, Motion { translation: [0.0; 3], rotation: [0.0; 3] }, 0.016, 600.0, true, false, true, None, None);
                let now = cam.roll;
                assert!(now.abs() < last.abs(), "start {start_roll}: roll {now} after {last}");
                assert!(last.abs() - now.abs() <= last.abs() * (1.0 - (-8.0_f64 * 0.016).det_exp()) + 1e-4, "start {start_roll}: no jump");
                last = now;
                frames += 1;
                assert!(frames < 600, "start {start_roll}: levelled within ten seconds");
            }
        }
    }

    /// Tilting on into a pole stops at the pole, with the view's direction moving smoothly: no
    /// flip and no jump of the heading.
    #[test]
    fn horizon_lock_tilts_into_the_pole_without_flipping() {
        use super::*;
        use crate::space_mouse::Motion;
        for tilt in [1.0, -1.0] {
            let mut cam = Camera { yaw: 0.5, pitch: 0.0, ..Default::default() };
            let seconds = 0.016;
            let step = 2.0 * seconds;
            for i in 0..400 {
                let before = cam;
                let rotation = [tilt, if i % 2 == 0 { 0.5 } else { -0.5 }, 0.0];
                device_camera(&mut cam, Motion { translation: [0.0; 3], rotation }, seconds, 600.0, true, false, true, None, None);
                assert!(cam.pitch.abs() < std::f64::consts::FRAC_PI_2, "frame {i}: {cam:?}");
                assert!(cam.basis().1.dot(cam.up_dir()) >= 0.0, "frame {i}: never upside down");
                let moved = before.back().dot(cam.back()).clamp(-1.0, 1.0).det_acos();
                assert!(moved <= 2.0 * step + 1e-9, "frame {i}: the view jumped by {moved}");
            }
            assert!(cam.pitch.abs() > std::f64::consts::FRAC_PI_2 - 1e-3, "tilt {tilt}: it reached the pole");
        }
    }

    /// Holds the 3D mouse's cap at `rotation` for `seconds`, a frame at a time, through [`super::device`].
    fn hold_cap(app: &mut crate::SolveApp, rotation: [f64; 3], seconds: f64) {
        use super::*;
        const FRAMES: u32 = 40;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for _ in 0..FRAMES {
            let motion = Motion { translation: [0.0; 3], rotation };
            app.viewport.device_motion = Some(crate::space_mouse::DeviceMotion { motion, seconds: seconds / f64::from(FRAMES) });
            device(app, rect, NavCaps::MODEL);
        }
    }

    /// An app whose 3D mouse and mouse orbit in these styles, looking through `cam`.
    fn orbit_styles(style: crate::prefs::SpaceMouseOrbit, mouse_free: bool, cam: super::Camera) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.space_mouse_orbit_style = style;
        h.app.preferences.navigation.free_orbit = mouse_free;
        h.app.cam = cam;
        h
    }

    /// Whether a mouse drag of 0.64 rad towards the near pole (1 top, -1 bottom) goes over it.
    fn mouse_goes_over(app: &mut crate::SolveApp, pole: f64) -> bool {
        use super::*;
        app.cam = Camera { yaw: 0.3, pitch: pole * 1.4, ..Default::default() };
        orbit_drag(app, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), 0.0, pole * 80.0, None, false, false);
        app.cam.basis().1.dot(app.cam.up_dir()) < 0.0
    }

    /// 3D mouse Free, mouse Turntable (#14597): Tilt goes through the top and bottom views both
    /// ways, level and rolled on its side, by as much as the cap says, and the mouse still stops there.
    #[test]
    fn the_3d_mouse_set_to_free_tilts_through_the_poles_while_the_mouse_stops_there() {
        use super::*;
        use std::f64::consts::FRAC_PI_2;
        let angle = |a: Camera, b: Camera| a.back().dot(b.back()).clamp(-1.0, 1.0).det_acos();
        for pole in [1.0, -1.0] {
            for roll in [0.0, FRAC_PI_2] {
                for tilt in [1.0, -1.0] {
                    let what = format!("pole {pole}, roll {roll}, tilt {tilt}");
                    let at_pole = Camera { yaw: 0.3, pitch: pole * FRAC_PI_2, roll, ..Default::default() };
                    let mut h = orbit_styles(crate::prefs::SpaceMouseOrbit::Free, false, at_pole);
                    hold_cap(&mut h.app, [-tilt, 0.0, 0.0], 0.16);
                    let before = h.app.cam;
                    assert!((angle(at_pole, before) - 0.32).abs() < 1e-6, "{what}: away from the pole: {before:?}");
                    hold_cap(&mut h.app, [tilt, 0.0, 0.0], 0.16);
                    assert!(angle(at_pole, h.app.cam) < 1e-6, "{what}: back at the pole: {:?}", h.app.cam);
                    hold_cap(&mut h.app, [tilt, 0.0, 0.0], 0.16);
                    let past = h.app.cam;
                    assert!((angle(at_pole, past) - 0.32).abs() < 1e-6, "{what}: on past the pole: {past:?}");
                    assert!((angle(before, past) - 0.64).abs() < 1e-6, "{what}: to the other side of it: {past:?}");
                    assert!(!mouse_goes_over(&mut h.app, pole), "{what}: the mouse stays on Turntable");
                }
            }
        }
    }

    /// 3D mouse Turntable, mouse Free: Tilt stops at the poles, and the mouse still goes over them.
    #[test]
    fn the_3d_mouse_set_to_turntable_stops_at_the_poles_while_the_mouse_goes_over() {
        use super::*;
        use std::f64::consts::FRAC_PI_2;
        for pole in [1.0, -1.0] {
            for roll in [0.0, FRAC_PI_2] {
                let start = Camera { yaw: 0.3, pitch: pole * 1.4, roll, ..Default::default() };
                let mut h = orbit_styles(crate::prefs::SpaceMouseOrbit::Turntable, true, start);
                // Tilt on a level view, Turn on one rolled a quarter: both push from one pole to the other.
                let rotation = if roll == 0.0 { [pole, 0.0, 0.0] } else { [0.0, pole, 0.0] };
                for back in [1.0, -1.0] {
                    hold_cap(&mut h.app, rotation.map(|r| r * back), 2.0);
                    let cam = h.app.cam;
                    assert!(FRAC_PI_2 - cam.pitch.abs() < 1e-3 && cam.pitch.abs() < FRAC_PI_2, "pole {pole}, roll {roll}: it stops there: {cam:?}");
                    assert_eq!((cam.yaw, cam.roll), (start.yaw, start.roll), "pole {pole}, roll {roll}: and never goes over");
                }
                assert!(mouse_goes_over(&mut h.app, pole), "the mouse stays on Free");
            }
        }
    }

    /// Same as mouse, the default, turns the view exactly as the mouse's own setting did before the
    /// 3D mouse had one.
    #[test]
    fn the_3d_mouse_same_as_mouse_turns_as_the_mouse_setting_says() {
        use super::*;
        assert_eq!(crate::prefs::Prefs::default().space_mouse_orbit_style, crate::prefs::SpaceMouseOrbit::SameAsMouse);
        for mouse_free in [false, true] {
            for lock in [false, true] {
                for (pitch, roll) in [(0.4, 0.0), (1.4, 0.7), (-1.4, std::f64::consts::FRAC_PI_2)] {
                    let start = Camera { yaw: 0.3, pitch, roll, ..Default::default() };
                    let mut h = orbit_styles(crate::prefs::SpaceMouseOrbit::SameAsMouse, mouse_free, start);
                    h.app.preferences.space_mouse_horizon_lock = lock;
                    let mut expected = start;
                    for rotation in [[1.0, 0.0, 0.0], [-0.3, 0.8, 0.2], [0.5, -0.4, 0.7]] {
                        hold_cap(&mut h.app, rotation, 0.4);
                        for _ in 0..40 {
                            device_camera(
                                &mut expected,
                                Motion { translation: [0.0; 3], rotation },
                                0.4 / 40.0,
                                600.0,
                                true,
                                mouse_free,
                                lock,
                                None,
                                None,
                            );
                        }
                        assert_eq!(h.app.cam, expected, "mouse free {mouse_free}, lock {lock}, from pitch {pitch}, roll {roll}");
                    }
                }
            }
        }
    }

    /// Lock horizon with each orbit style: a rolled view is eased level and stays level, and only a free
    /// orbit tilts on over the poles.
    #[test]
    fn horizon_lock_keeps_the_view_level_in_every_3d_mouse_orbit_style() {
        use super::*;
        use crate::prefs::SpaceMouseOrbit;
        for style in SpaceMouseOrbit::ALL {
            for mouse_free in [false, true] {
                let free = match style {
                    SpaceMouseOrbit::SameAsMouse => mouse_free,
                    SpaceMouseOrbit::Free => true,
                    SpaceMouseOrbit::Turntable => false,
                };
                let mut h = orbit_styles(style, mouse_free, Camera { yaw: 0.5, pitch: 0.3, roll: 0.7, ..Default::default() });
                h.app.preferences.space_mouse_horizon_lock = true;
                // 2.4 rad of tilt from 0.3 rad up is past the top view and short of level behind it.
                hold_cap(&mut h.app, [1.0, 0.4, 0.3], 1.2);
                let cam = h.app.cam;
                assert!(cam.basis().0.dot(cam.up_dir()).abs() < 1e-3, "{style:?}, mouse free {mouse_free}: level: {cam:?}");
                assert_eq!(cam.basis().1.dot(cam.up_dir()) < 0.0, free, "{style:?}, mouse free {mouse_free}: over the pole: {cam:?}");
            }
        }
    }

    #[test]
    fn solidworks_mouse_orbit_passes_the_pole_and_shift_snaps() {
        use serde_json::json;
        for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
            for button in ["middle", "right"] {
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                h.app.preferences.navigation.nav = "solidworks".into();
                h.app.preferences.navigation.free_orbit = true;
                h.app.ui.up_axis = up;
                h.app.cam = solidcraft_viewport::Camera { yaw: 0.0, pitch: 1.4, up, ..Default::default() };
                let before = h.app.cam;
                h.call("ui.drag", json!({"x0":800,"y0":400,"x1":800,"y1":480,"button":button,"steps":40}));
                assert!((h.app.cam.back().dot(before.back()) - 0.64_f64.det_cos()).abs() < 1e-6, "{up:?} {button}: {:?}", h.app.cam);
                assert!(h.app.viewport.orbit_free.is_none());
                h.call("ui.drag", json!({"x0":800,"y0":400,"x1":850,"y1":400,"button":"right","shift":true,"steps":20}));
                let snapped = super::snapped_axis_camera(h.app.cam);
                assert!(h.app.cam.back().dist(snapped.back()) < 4e-6);
                assert!((h.app.cam.roll / std::f64::consts::FRAC_PI_2 - (h.app.cam.roll / std::f64::consts::FRAC_PI_2).round()).abs() < 1e-9);
                assert!(h.app.viewport.orbit_free.is_none());
            }
        }
    }

    /// A mouse button drag on the model, from the viewport's middle: press, move, release.
    fn drag_with(h: &mut crate::scenario::Harness, button: egui::PointerButton, mods: egui::Modifiers) {
        use egui::{Event, vec2};
        let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
        let press = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: mods };
        h.frame_with(vec![Event::ModifiersChanged(mods), Event::PointerMoved(at)]);
        h.frame_with(vec![press(true)]);
        for i in 1..=8 {
            h.frame_with(vec![Event::PointerMoved(at + vec2(9.0, 6.0) * i as f32)]);
        }
        h.frame_with(vec![press(false)]);
        h.frame_with(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        h.frames(2);
    }

    /// One drag of 80 points straight down from a view looking almost over the pole, for the
    /// "Free orbit while holding" tests: `mods` held at the press and let go after `release_after`
    /// of its 16 steps. Returns the view before and after.
    fn orbit_over_the_pole(
        h: &mut crate::scenario::Harness,
        button: egui::PointerButton,
        mods: egui::Modifiers,
        release_after: Option<usize>,
    ) -> (solidcraft_viewport::Camera, solidcraft_viewport::Camera) {
        use egui::{Event, vec2};
        h.app.home.open = false;
        h.frames(2);
        h.app.cam = solidcraft_viewport::Camera { yaw: 0.0, pitch: 1.4, ..Default::default() };
        let before = h.app.cam;
        let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
        let press = |pressed, pos, modifiers| Event::PointerButton { pos, button, pressed, modifiers };
        h.frame_with(vec![Event::ModifiersChanged(mods), Event::PointerMoved(at)]);
        h.frame_with(vec![press(true, at, mods)]);
        let mut held = mods;
        for i in 1..=16 {
            let mut events = Vec::new();
            if release_after == Some(i - 1) {
                held = egui::Modifiers::NONE;
                events.push(Event::ModifiersChanged(held));
            }
            events.push(Event::PointerMoved(at + vec2(0.0, 5.0) * i as f32));
            h.frame_with(events);
        }
        h.frame_with(vec![press(false, at + vec2(0.0, 80.0), held)]);
        h.frame_with(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        h.frames(2);
        (before, h.app.cam)
    }

    /// Two views are the same turn when their back directions agree.
    fn same_view(a: &solidcraft_viewport::Camera, b: &solidcraft_viewport::Camera) -> bool {
        a.back().dist(b.back()) < 1e-9
    }

    #[test]
    fn free_orbit_key_defaults_to_none_and_changes_no_orbit() {
        use egui::{Modifiers, PointerButton};
        assert_eq!(crate::prefs::Prefs::default().navigation.free_orbit_key, "none");
        let mut reference = crate::scenario::Harness::new();
        let (_, plain) = orbit_over_the_pole(&mut reference, PointerButton::Secondary, Modifiers::NONE, None);
        let mut free = crate::scenario::Harness::new();
        free.app.preferences.navigation.free_orbit = true;
        let (_, free_turn) = orbit_over_the_pole(&mut free, PointerButton::Secondary, Modifiers::NONE, None);
        assert!(!same_view(&plain, &free_turn), "the turntable stops at the pole and a free orbit goes over it");
        for mods in [Modifiers::ALT, Modifiers::CTRL] {
            let mut h = crate::scenario::Harness::new();
            let (_, held) = orbit_over_the_pole(&mut h, PointerButton::Secondary, mods, None);
            assert!(same_view(&held, &plain), "{mods:?} with no key chosen stays a turntable orbit");
            assert_eq!(h.app.viewport.orbit_flip, None, "nothing is left set after the drag");
        }
        for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL, Modifiers::COMMAND] {
            assert!(!crate::prefs::FreeOrbitKey::Off.held(mods));
        }
    }

    #[test]
    fn the_free_orbit_key_makes_one_drag_free_and_the_other_way_round() {
        use egui::{
            Modifiers,
            PointerButton::{Middle, Secondary},
        };
        // Fusion orbits on the right button; Solidworks on the plain middle one (Ctrl and Shift
        // there pan and zoom, so only Alt is a spare key for it).
        for (key, mods, other, button, nav) in [
            ("alt", Modifiers::ALT, Some(Modifiers::CTRL), Secondary, "fusion"),
            ("ctrl", Modifiers::CTRL, Some(Modifiers::ALT), Secondary, "fusion"),
            ("alt", Modifiers::ALT, None, Middle, "solidworks"),
        ] {
            let run = |free: bool, key: &str, mods: Modifiers, release_after: Option<usize>| {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.nav = nav.into();
                h.app.preferences.navigation.free_orbit = free;
                h.app.preferences.navigation.free_orbit_key = key.into();
                orbit_over_the_pole(&mut h, button, mods, release_after).1
            };
            let label = format!("{key} {button:?}");
            // The two styles, as the plain drag turns them with no key chosen.
            let turntable = run(false, "none", Modifiers::NONE, None);
            let free = run(true, "none", Modifiers::NONE, None);
            assert!(!same_view(&turntable, &free), "{label}: the styles differ over the pole");
            assert!(same_view(&run(false, key, Modifiers::NONE, None), &turntable), "{label}: no key stays upright");
            if let Some(other) = other {
                assert!(same_view(&run(false, key, other, None), &turntable), "{label}: another key changes nothing");
            }
            assert!(same_view(&run(false, key, mods, None), &free), "{label}: the key makes the drag free");
            // With Free chosen, the key gives the turntable instead.
            assert!(same_view(&run(true, key, Modifiers::NONE, None), &free), "{label}: Free chosen stays free");
            assert!(same_view(&run(true, key, mods, None), &turntable), "{label}: the key turns a Free orbit into the turntable");
            // Let go partway: the drag keeps the style it began with.
            assert!(same_view(&run(false, key, mods, Some(4)), &free), "{label}: the drag keeps its mode");
        }
        // With "A drag keeps the navigation it started with" off, the keys held decide each frame.
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.free_orbit = true;
        let (_, free) = orbit_over_the_pole(&mut h, Secondary, Modifiers::NONE, None);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.free_orbit_key = "alt".into();
        h.app.preferences.navigation.nav_drag_keeps_mode = false;
        let (_, partly) = orbit_over_the_pole(&mut h, Secondary, Modifiers::ALT, Some(4));
        assert!(!same_view(&partly, &free));
    }

    /// The trackpad and every other orbit that is not a mouse drag follow the `free_orbit`
    /// preference, whatever a mouse drag left in `orbit_flip` (it is still set on the frame the
    /// flipped drag ends).
    #[test]
    fn orbits_that_are_not_a_mouse_drag_ignore_the_free_orbit_key() {
        use super::*;
        let turn = |free: bool, flip: Option<bool>| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = free;
            h.app.viewport.orbit_flip = flip;
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            h.app.cam = solidcraft_viewport::Camera { yaw: 0.0, pitch: 1.4, ..Default::default() };
            orbit(&mut h.app, rect, 0.0, 80.0, None);
            h.app.cam
        };
        for free in [false, true] {
            assert!(same_view(&turn(free, Some(true)), &turn(free, None)), "free_orbit {free}: a stale flip changed the trackpad orbit");
            assert!(same_view(&turn(free, Some(false)), &turn(free, None)));
        }
        assert!(!same_view(&turn(false, None), &turn(true, None)), "the two styles differ here");
    }

    #[test]
    fn the_free_orbit_key_does_nothing_where_the_binding_needs_that_key() {
        use crate::prefs::NavButton;
        use egui::Modifiers;
        let flip = |nav: &str, key: &str, button: Option<NavButton>, mods: Modifiers| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = nav.into();
            h.app.preferences.navigation.free_orbit_key = key.into();
            super::decide_orbit_flip(&mut h.app, button, mods);
            h.app.viewport.orbit_flip
        };
        // Alt+left orbits in the Maya mapping: Alt is what orbits, so it can't also switch.
        assert_eq!(flip("maya", "alt", None, Modifiers::ALT), Some(false));
        // Fusion's right drag orbits with no key, so either key is spare.
        assert_eq!(flip("fusion", "alt", Some(NavButton::Right), Modifiers::ALT), Some(true));
        assert_eq!(flip("fusion", "ctrl", Some(NavButton::Right), Modifiers::CTRL), Some(true));
        assert_eq!(flip("fusion", "ctrl", Some(NavButton::Right), Modifiers::NONE), Some(false));
        assert_eq!(flip("fusion", "none", Some(NavButton::Right), Modifiers::ALT), Some(false));
        // Ctrl+left orbit from empty space (every mapping) is the Ctrl key's own orbit.
        assert_eq!(flip("fusion", "ctrl", None, Modifiers::CTRL), Some(false));
        // Shift+middle is Fusion's orbit: Shift is needed, and Alt on top of it is spare.
        assert_eq!(flip("fusion", "alt", Some(NavButton::Middle), Modifiers::SHIFT), Some(false));
        assert_eq!(flip("fusion", "alt", Some(NavButton::Middle), Modifiers::SHIFT | Modifiers::ALT), Some(true));
        // Ctrl+Shift+middle is Fusion's zoom (#26242), not an orbit with Ctrl to spare.
        assert_eq!(flip("fusion", "ctrl", Some(NavButton::Middle), Modifiers::SHIFT | Modifiers::CTRL), Some(false));
        // Ctrl+middle pans in Solidworks: no orbit, so nothing to switch.
        assert_eq!(flip("solidworks", "ctrl", Some(NavButton::Middle), Modifiers::CTRL), Some(false));
        assert_eq!(flip("solidworks", "alt", Some(NavButton::Middle), Modifiers::ALT), Some(true));
    }

    #[test]
    fn a_bad_free_orbit_key_is_refused_and_a_good_one_is_kept() {
        let mut h = crate::scenario::Harness::new();
        for bad in ["shift", "meta", ""] {
            let reply = h.call("ui.prefs", serde_json::json!({"free_orbit_key": bad}));
            assert_eq!(reply["ok"], false, "{bad}: {reply}");
        }
        assert_eq!(h.app.preferences.navigation.free_orbit_key, "none");
        for good in ["alt", "ctrl", "none"] {
            let reply = h.call("ui.prefs", serde_json::json!({"free_orbit_key": good}));
            assert_eq!(reply["ok"], true, "{good}: {reply}");
            assert_eq!(h.app.preferences.navigation.free_orbit_key, good);
        }
    }

    /// A quarter circle dragged with `button` and `mods` held, from right of the origin's place on
    /// screen to below it, 120 points out, for the Roll key tests. Returns the view before and after
    /// and the origin's screen point at both.
    fn quarter_circle_round_the_origin(
        h: &mut crate::scenario::Harness,
        button: egui::PointerButton,
        mods: egui::Modifiers,
    ) -> ((solidcraft_viewport::Camera, egui::Pos2), (solidcraft_viewport::Camera, egui::Pos2)) {
        use super::{OrbitAround, Pos2, Vec3};
        use egui::{Event, vec2};
        h.app.home.open = false;
        h.app.preferences.navigation.orbit_around = OrbitAround::Origin;
        h.frames(2);
        let mut cam = solidcraft_viewport::Camera { target: Vec3::ZERO, distance: 200.0, ..Default::default() };
        cam.set_view(solidcraft_viewport::StandardView::Iso);
        h.app.cam = cam;
        let rect = h.app.viewport.rect.unwrap_or(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0)));
        let origin = |app: &crate::SolveApp| super::projection(app, rect).to_screen(Vec3::ZERO).unwrap_or(rect.center());
        let before = (h.app.cam, origin(&h.app));
        let centre = before.1;
        let on_arc = |i: usize| {
            let a = std::f32::consts::FRAC_PI_2 * i as f32 / 16.0;
            centre + vec2(a.det_cos(), a.det_sin()) * 120.0
        };
        let press = |pressed, pos, modifiers| Event::PointerButton { pos, button, pressed, modifiers };
        h.frame_with(vec![Event::ModifiersChanged(mods), Event::PointerMoved(on_arc(0))]);
        h.frame_with(vec![press(true, on_arc(0), mods)]);
        for i in 1..=16 {
            h.frame_with(vec![Event::PointerMoved(on_arc(i))]);
        }
        h.frame_with(vec![press(false, on_arc(16), mods)]);
        h.frame_with(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        h.frames(2);
        (before, (h.app.cam, origin(&h.app)))
    }

    #[test]
    fn the_roll_key_rolls_one_drag_like_a_dial_about_the_orbit_point() {
        use egui::{Modifiers, PointerButton::Secondary};
        assert_eq!(crate::prefs::Prefs::default().navigation.roll_key, "none");
        for (key, mods) in [("alt", Modifiers::ALT), ("ctrl", Modifiers::CTRL)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = "fusion".into();
            h.app.preferences.navigation.roll_key = key.into();
            let ((start, at), (end, now)) = quarter_circle_round_the_origin(&mut h, Secondary, mods);
            assert!(same_view(&start, &end), "{key}: rolling turns nothing towards or away from the eye");
            let turned = (end.roll - start.roll).rem_euclid(std::f64::consts::TAU);
            assert!((turned - std::f64::consts::FRAC_PI_2).abs() < 1e-3, "{key}: a quarter turn clockwise follows the pointer: {turned}");
            assert!(at.distance(now) < 0.5, "{key}: the orbit point stays where it was on screen: {at:?} -> {now:?}");
            assert_eq!(h.app.viewport.orbit_roll, None, "nothing is left set after the drag");
        }
        // The same drag without the key, or with no Roll key chosen, orbits as before.
        for (key, mods) in [("alt", Modifiers::NONE), ("none", Modifiers::ALT)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = "fusion".into();
            h.app.preferences.navigation.roll_key = key.into();
            let ((start, _), (end, _)) = quarter_circle_round_the_origin(&mut h, Secondary, mods);
            assert!(!same_view(&start, &end), "{key} with {mods:?}: the drag orbits");
        }
    }

    #[test]
    fn catia_edge_roll_changes_to_orbit_once_per_chord() {
        check_edge_roll("catia", "catia_edge_roll");
    }

    #[test]
    fn freecad_edge_roll_changes_to_orbit_once_per_chord() {
        check_edge_roll("freecad", "freecad_edge_roll");
    }

    fn check_edge_roll(preset: &str, key: &str) {
        use egui::{
            Event::*,
            Modifiers,
            PointerButton::{Middle, Primary, Secondary},
            vec2,
        };
        for (side, arcball) in [(Primary, false), (Secondary, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset(preset));
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.navigation.arcball_orbit = arcball;
            h.frames(3);
            let rect = h.app.viewport.rect.unwrap();
            let c = rect.center();
            let edge = c + vec2(rect.height() * 0.46, 0.0);
            let end = edge + vec2(0.0, 60.0);
            let press = |pos, button, pressed| PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
            h.frame_with(vec![PointerMoved(edge)]);
            h.frame_with(vec![press(edge, Middle, true)]);
            h.frame_with(vec![press(edge, side, true)]);
            let before = h.app.cam;
            h.frame_with(vec![PointerMoved(end)]);
            assert_ne!(h.app.cam.back(), before.back(), "off by default");
            h.frame_with(vec![press(end, side, false)]);
            h.frame_with(vec![press(end, Middle, false)]);

            let response = h.call("ui.prefs", serde_json::json!({(key):true}));
            assert_eq!(response["ok"], true);
            h.app.cam = before;
            h.frame_with(vec![PointerMoved(edge)]);
            h.frame_with(vec![press(edge, Middle, true)]);
            h.frame_with(vec![press(edge, side, true)]);
            h.frame_with(vec![PointerMoved(end)]);
            assert_eq!(h.app.cam.back(), before.back(), "outside turns only in the picture plane");
            assert_ne!(h.app.cam.roll, before.roll);
            assert_eq!(h.app.cam.distance, before.distance);

            h.frame_with(vec![PointerMoved(c)]);
            assert_ne!(h.app.cam.back(), before.back(), "crossing into the circle orbits");
            h.frame_with(vec![PointerMoved(edge)]);
            let back = h.app.cam.back();
            h.frame_with(vec![PointerMoved(end)]);
            assert_ne!(h.app.cam.back(), back, "going back out keeps orbiting");

            h.frame_with(vec![press(end, side, false)]);
            let released = h.app.cam;
            h.frame_with(vec![PointerMoved(edge)]);
            if preset == "catia" {
                assert!(h.app.cam.distance < released.distance, "side release still zooms");
            } else {
                assert_eq!(h.app.cam.distance, released.distance);
                assert_eq!(h.app.cam.back(), released.back());
                assert_ne!(h.app.cam.target, released.target, "side release resumes pan");
            }
            h.frame_with(vec![press(edge, side, true)]);
            let next = h.app.cam;
            h.frame_with(vec![PointerMoved(end)]);
            assert_eq!(h.app.cam.back(), next.back(), "pressing again starts a fresh roll");
            assert_ne!(h.app.cam.roll, next.roll);

            h.frame_with(vec![press(end, side, false)]);
            h.frame_with(vec![PointerMoved(c)]);
            h.frame_with(vec![PointerMoved(edge), press(edge, side, true)]);
            assert!(!h.app.viewport.orbit_circle_entered, "motion before the chord does not count");
            h.frame_with(vec![PointerMoved(c), PointerMoved(edge)]);
            assert!(h.app.viewport.orbit_circle_entered, "a round trip in one frame enters the circle");
            let other = if side == Primary { Secondary } else { Primary };
            h.frame_with(vec![press(edge, other, true)]);
            assert!(h.app.viewport.orbit_circle_entered, "a third button keeps the same turn");
            let back = h.app.cam.back();
            h.frame_with(vec![PointerMoved(end)]);
            assert_ne!(h.app.cam.back(), back);
        }
    }

    /// A roll drag that pans for a while with Space held is still one drag: once Space is let go
    /// it rolls again, with the Roll key long released (CodeRabbit on #22847).
    #[test]
    fn a_roll_drag_keeps_rolling_after_a_space_pan_in_the_middle() {
        use super::{NavMode, Pos2};
        use egui::{Event, Key, Modifiers, PointerButton, vec2};
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.roll_key = "alt".into();
        h.app.home.open = false;
        h.frames(2);
        h.app.viewport.nav = Some(NavMode::Orbit);
        let at = h.app.viewport.rect.map_or(Pos2::new(600.0, 400.0), |r| r.center()) + vec2(150.0, 0.0);
        let button = |pressed, pos, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        let space = |pressed| Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        h.frame_with(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at)]);
        h.frame_with(vec![button(true, at, Modifiers::ALT)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(0.0, 20.0))]);
        assert_eq!(h.app.viewport.orbit_roll, Some(true), "the drag began as a roll");
        h.frame_with(vec![Event::ModifiersChanged(Modifiers::NONE), space(true)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(0.0, 40.0))]);
        h.frame_with(vec![space(false)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(0.0, 60.0))]);
        assert_eq!(h.app.viewport.orbit_roll, Some(true), "after the pan the same drag rolls again");
        h.frame_with(vec![button(false, at + vec2(0.0, 60.0), Modifiers::NONE)]);
        h.frames(2);
        assert_eq!(h.app.viewport.orbit_roll, None, "the end of the drag lets the choice go");
    }

    #[test]
    fn the_roll_key_does_nothing_where_the_binding_needs_it_or_the_free_orbit_key_has_it() {
        use crate::prefs::NavButton;
        use egui::Modifiers;
        let roll = |nav: &str, key: &str, free_key: &str, button: Option<NavButton>, mods: Modifiers| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = nav.into();
            h.app.preferences.navigation.roll_key = key.into();
            h.app.preferences.navigation.free_orbit_key = free_key.into();
            super::decide_orbit_roll(&mut h.app, button, mods);
            h.app.viewport.orbit_roll
        };
        assert_eq!(roll("fusion", "alt", "none", Some(NavButton::Right), Modifiers::ALT), Some(true));
        assert_eq!(roll("fusion", "ctrl", "alt", Some(NavButton::Right), Modifiers::CTRL), Some(true));
        assert_eq!(roll("fusion", "alt", "none", Some(NavButton::Right), Modifiers::NONE), Some(false));
        // Alt+left is the Maya orbit itself, and Ctrl+middle pans in Solidworks.
        assert_eq!(roll("maya", "alt", "none", None, Modifiers::ALT), Some(false));
        assert_eq!(roll("solidworks", "ctrl", "none", Some(NavButton::Middle), Modifiers::CTRL), Some(false));
        // One key can't do both jobs; the free-orbit key keeps it.
        assert_eq!(roll("fusion", "alt", "alt", Some(NavButton::Right), Modifiers::ALT), Some(false));
    }

    #[test]
    fn a_bad_roll_key_is_refused_and_the_free_orbit_keys_own_is_kept_but_does_nothing() {
        let mut h = crate::scenario::Harness::new();
        for bad in ["shift", "meta", ""] {
            let reply = h.call("ui.prefs", serde_json::json!({"roll_key": bad}));
            assert_eq!(reply["ok"], false, "{bad}: {reply}");
        }
        assert_eq!(h.app.preferences.navigation.roll_key, "none");
        // Settings applied one at a time (a profile) never trip over the other key's current
        // value: the same key is kept, and the free-orbit key wins at the drag
        // (`the_roll_key_does_nothing_where_the_binding_needs_it_or_the_free_orbit_key_has_it`).
        for (key, value) in [("roll_key", "alt"), ("free_orbit_key", "alt"), ("roll_key", "ctrl"), ("roll_key", "none")] {
            let reply = h.call("ui.prefs", serde_json::json!({key: value}));
            assert_eq!(reply["ok"], true, "{key} {value}: {reply}");
        }
        assert_eq!((h.app.preferences.navigation.free_orbit_key.as_str(), h.app.preferences.navigation.roll_key.as_str()), ("alt", "none"));
    }

    /// One right-button orbit drag of 24 steps of `step` points from `start`, for the Keep level key
    /// tests: `held(i)` is the keys held at step `i`. Returns the camera after each step.
    fn orbit_steps(
        h: &mut crate::scenario::Harness,
        start: solidcraft_viewport::Camera,
        step: egui::Vec2,
        held: impl Fn(usize) -> egui::Modifiers,
    ) -> Vec<solidcraft_viewport::Camera> {
        use egui::{Event, PointerButton};
        // Fusion orbits on the right button with no key, so Alt and Ctrl are both spare.
        h.app.preferences.navigation.nav = "fusion".into();
        h.app.home.open = false;
        h.frames(2);
        h.app.cam = start;
        let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
        let press = |pressed, pos, modifiers| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers };
        h.frame_with(vec![Event::ModifiersChanged(held(0)), Event::PointerMoved(at)]);
        h.frame_with(vec![press(true, at, held(0))]);
        let mut cams = Vec::new();
        for i in 1..=24 {
            h.frame_with(vec![Event::ModifiersChanged(held(i)), Event::PointerMoved(at + step * i as f32)]);
            cams.push(h.app.cam);
        }
        h.frame_with(vec![press(false, at + step * 24.0, held(24))]);
        h.frame_with(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        h.frames(2);
        cams
    }

    /// How far the screen's right leaves the world's level plane: zero while the horizon is level.
    fn tilt_of_horizon(cam: &solidcraft_viewport::Camera) -> f64 {
        cam.basis().0.dot(cam.up_dir()).abs()
    }

    /// #29141: with Free orbit, holding the Keep level key during a drag keeps the horizon level:
    /// a roll the view had goes as the pointer moves and never comes back, sideways motion turns
    /// about the world's up axis, and up and down go on over the top. Without the key, or with no
    /// key chosen, the same drag tumbles the horizon as Free orbit does.
    #[test]
    fn the_level_key_keeps_the_horizon_level_in_a_free_orbit_drag() {
        use egui::{Modifiers, vec2};
        assert_eq!(crate::prefs::Prefs::default().level_key, "none");
        let rolled = solidcraft_viewport::Camera { yaw: 0.3, pitch: 0.4, roll: 0.5, ..Default::default() };
        let diagonal = vec2(12.0, 9.0);
        for (key, mods) in [("alt", Modifiers::ALT), ("ctrl", Modifiers::CTRL)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.level_key = key.into();
            let cams = orbit_steps(&mut h, rolled, diagonal, |_| mods);
            // The roll left, from the nearest level (upright or upside down).
            let off = |cam: &solidcraft_viewport::Camera| {
                let half = std::f64::consts::PI;
                (cam.roll - (cam.roll / half).round() * half).abs()
            };
            let mut last = off(&rolled);
            for (i, cam) in cams.iter().enumerate() {
                assert!(off(cam) <= last + 1e-9, "{key} step {i}: the roll only goes: {} after {last}", off(cam));
                last = off(cam);
            }
            assert!(tilt_of_horizon(&h.app.cam) < 1e-9, "{key}: level by the end of the drag: {:?}", h.app.cam);
            assert!(!same_view(&rolled, &h.app.cam), "{key}: the drag turned the view");
            assert!(!h.app.viewport.orbit_level, "{key}: nothing is left set after the drag");

            // From a level view, straight down past the top: the tilt goes on over the pole and the
            // horizon is level at every step.
            let level = solidcraft_viewport::Camera { yaw: 0.0, pitch: 1.4, ..Default::default() };
            let cams = orbit_steps(&mut h, level, vec2(0.0, 5.0), |_| mods);
            for (i, cam) in cams.iter().enumerate() {
                assert!(tilt_of_horizon(cam) < 1e-9, "{key} step {i}: level over the top: {cam:?}");
            }
            assert!(h.app.cam.basis().1.dot(h.app.cam.up_dir()) < 0.0, "{key}: the view went on over the top: {:?}", h.app.cam);
        }
        // With Rounded Arcball on, the held key keeps the view level too (CodeRabbit on #31614), and
        // without it the arcball tilts the horizon as before.
        for (mods, level) in [(Modifiers::ALT, true), (Modifiers::NONE, false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.navigation.arcball_orbit = true;
            h.app.preferences.level_key = "alt".into();
            orbit_steps(&mut h, rolled, diagonal, |_| mods);
            assert!(!same_view(&rolled, &h.app.cam), "arcball with {mods:?}: the drag turned the view");
            assert_eq!(tilt_of_horizon(&h.app.cam) < 1e-9, level, "arcball with {mods:?}: level only with the key: {:?}", h.app.cam);
        }
        // Without the key held, or with no key chosen, the same drag leaves the horizon tilted.
        for (key, mods) in [("alt", Modifiers::NONE), ("none", Modifiers::ALT)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.level_key = key.into();
            orbit_steps(&mut h, rolled, diagonal, |_| mods);
            assert!(tilt_of_horizon(&h.app.cam) > 1e-3, "{key} with {mods:?}: a free orbit, not level");
        }
        // The turntable orbit (Free orbit off) is not changed by the key.
        let mut plain = crate::scenario::Harness::new();
        orbit_steps(&mut plain, rolled, diagonal, |_| Modifiers::NONE);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.level_key = "alt".into();
        orbit_steps(&mut h, rolled, diagonal, |_| Modifiers::ALT);
        assert!(same_view(&plain.app.cam, &h.app.cam), "the turntable orbit is as before");
        assert!((plain.app.cam.roll - h.app.cam.roll).abs() < 1e-12, "and keeps its roll as before");
    }

    /// #29141: the Keep level key works in a trackpad orbit too. In Fusion, Shift + two fingers orbits
    /// and the key is held beside Shift; it used to turn the orbit into a pan. In Blender bare two
    /// fingers orbit. With no key chosen, Shift + Alt + two fingers pans as before.
    #[test]
    fn the_level_key_keeps_a_two_finger_orbit_level_and_does_not_pan_it() {
        use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, vec2};
        let rolled = solidcraft_viewport::Camera { yaw: 0.3, pitch: 0.4, roll: 0.5, ..Default::default() };
        let swipe = |nav: &str, key: &str, modifiers: Modifiers, letter: Option<egui::Key>| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = nav.into();
            h.app.preferences.navigation.free_orbit = true;
            h.app.preferences.level_key = key.into();
            h.app.home.open = false;
            h.frames(2);
            h.app.cam = rolled;
            let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
            let wheel =
                |phase, delta| Event::MouseWheel { source: egui::MouseWheelSource::Trackpad, unit: MouseWheelUnit::Point, delta, modifiers, phase };
            if let Some(letter) = letter {
                h.frame_with(vec![Event::Key {
                    key: if letter == egui::Key::Num1 { egui::Key::Exclamationmark } else { letter },
                    physical_key: Some(letter),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }]);
            }
            h.frame_with(vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(at), wheel(TouchPhase::Start, vec2(0.0, 0.0))]);
            for _ in 0..24 {
                h.frame_with(vec![wheel(TouchPhase::Move, vec2(12.0, 9.0))]);
            }
            h.frame_with(vec![wheel(TouchPhase::End, vec2(0.0, 0.0)), Event::ModifiersChanged(Modifiers::NONE)]);
            assert!(!h.app.viewport.orbit_level, "nothing is left set after the swipe");
            h.app.cam
        };
        let turned = |cam: &solidcraft_viewport::Camera| cam.back().dist(rolled.back()) > 1e-3;
        let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
        for (nav, mods) in [("fusion", shift_alt), ("blender", Modifiers::ALT)] {
            let cam = swipe(nav, "alt", mods, None);
            assert!(turned(&cam), "{nav}: the swipe orbits: {cam:?}");
            assert!(tilt_of_horizon(&cam) < 1e-9, "{nav}: and ends level: {cam:?}");
        }
        let cam = swipe("fusion", "K", Modifiers::SHIFT, Some(egui::Key::K));
        assert!(turned(&cam) && tilt_of_horizon(&cam) < 1e-9, "Shift + K: orbits and ends level: {cam:?}");
        // Shift + 1 reports ! on this layout; the key's place on the keyboard still says 1.
        let cam = swipe("fusion", "1", Modifiers::SHIFT, Some(egui::Key::Num1));
        assert!(turned(&cam) && tilt_of_horizon(&cam) < 1e-9, "Shift + 1: orbits and ends level: {cam:?}");
        let free = swipe("fusion", "K", Modifiers::SHIFT, None);
        assert!(turned(&free) && tilt_of_horizon(&free) > 1e-3, "K not held: a free orbit: {free:?}");
        let free = swipe("fusion", "alt", Modifiers::SHIFT, None);
        assert!(turned(&free) && tilt_of_horizon(&free) > 1e-3, "without the key it is a free orbit: {free:?}");
        for (key, mods) in [("none", shift_alt), ("alt", Modifiers::ALT)] {
            let cam = swipe("fusion", key, mods, None);
            assert!(!turned(&cam) && cam.target.dist(rolled.target) > 1e-3, "{key} with {mods:?}: pans as before: {cam:?}");
        }
    }

    /// #29141: the Keep level key works while it is held. Let go in the middle of the drag, the drag
    /// is a free orbit again, so sideways motion of a pitched view tilts the horizon once more.
    #[test]
    fn letting_go_of_the_level_key_mid_drag_goes_back_to_free_orbit() {
        use egui::{Modifiers, vec2};
        let start = solidcraft_viewport::Camera { yaw: 0.3, pitch: 0.6, ..Default::default() };
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.free_orbit = true;
        h.app.preferences.level_key = "alt".into();
        let cams = orbit_steps(&mut h, start, vec2(10.0, 0.0), |i| if i <= 12 { Modifiers::ALT } else { Modifiers::NONE });
        for (i, cam) in cams.iter().take(12).enumerate() {
            assert!(tilt_of_horizon(cam) < 1e-9, "step {i}: level while the key is held");
        }
        assert!(tilt_of_horizon(&h.app.cam) > 1e-3, "let go, a free orbit tilts the horizon: {:?}", h.app.cam);
    }

    /// #5398: X, Y or Z pressed during an orbit drag holds the turn to that axis until it is let go,
    /// in every orbit style; the key is the drag's own, so its shortcut doesn't run.
    #[test]
    fn x_y_or_z_pressed_during_an_orbit_drag_turns_about_that_axis_only() {
        use cad_values::Vec3;
        use egui::{Event, Key, Modifiers, PointerButton, vec2};
        let start = solidcraft_viewport::Camera { yaw: 0.5, pitch: 0.6, ..Default::default() };
        let on_screen = |cam: &solidcraft_viewport::Camera, v: Vec3| {
            let (r, u, b) = cam.basis();
            Vec3::new(v.dot(r), v.dot(u), v.dot(b))
        };
        let key = |key, pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
        for (on, free, arcball) in [(true, false, false), (true, true, false), (true, false, true), (false, false, false)] {
            for (letter, axis) in [(Key::X, Vec3::X), (Key::Y, Vec3::Y), (Key::Z, Vec3::Z)] {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.nav = "fusion".into();
                h.app.preferences.navigation.free_orbit = free;
                h.app.preferences.navigation.arcball_orbit = arcball;
                h.app.preferences.axis_orbit_keys = on;
                h.app.keymap.custom.insert("view.fit".into(), vec![letter.name().into()]);
                h.app.home.open = false;
                h.frames(2);
                h.app.cam = start;
                let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
                let button = |pressed, pos| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
                h.frame_with(vec![Event::PointerMoved(at)]);
                h.frame_with(vec![button(true, at)]);
                // Before the pointer has moved: the button is down, so the key is the drag's.
                h.frame_with(vec![key(letter, true)]);
                assert_eq!(h.app.keymap.axis_keys.is_empty(), !on, "{letter:?}");
                assert_eq!(h.app.cam_anim.is_some(), !on, "{letter:?}: the key's own shortcut runs only with the setting off");
                let mut pos = at;
                for _ in 0..12 {
                    pos += vec2(12.0, 9.0);
                    h.frame_with(vec![Event::PointerMoved(pos)]);
                }
                let held = h.app.cam;
                let moved = on_screen(&held, axis).dist(on_screen(&start, axis));
                if !on {
                    assert!(h.app.keymap.axis_keys.is_empty());
                    continue;
                }
                assert!(moved < 1e-9, "{letter:?} free {free} arcball {arcball}: the axis stays put: {moved}");
                assert!(held.back().dist(start.back()) > 1e-2, "{letter:?}: the view turned");
                // Let go, the same drag orbits as before.
                h.frame_with(vec![key(letter, false)]);
                for _ in 0..12 {
                    pos += vec2(-3.0, 12.0);
                    h.frame_with(vec![Event::PointerMoved(pos)]);
                }
                assert!(on_screen(&h.app.cam, axis).dist(on_screen(&held, axis)) > 1e-2, "{letter:?}: an ordinary orbit again");
                h.frame_with(vec![button(false, pos)]);
                h.frames(2);
                // With no drag under way the key is its shortcut's again.
                h.frame_with(vec![key(letter, true)]);
                assert!(h.app.keymap.axis_keys.is_empty(), "{letter:?}: not the orbit's between drags");
            }
        }
    }

    /// #5398: with two of the keys down the one pressed last counts, and going back to the first
    /// takes only letting the second go. A key already down when the drag starts isn't the drag's,
    /// and nothing stays held when the window loses the focus.
    #[test]
    fn the_axis_key_pressed_last_counts_and_older_presses_are_left_alone() {
        use cad_values::Vec3;
        use egui::{Event, Key, Modifiers, PointerButton, vec2};
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = "fusion".into();
        h.app.preferences.axis_orbit_keys = true;
        h.app.home.open = false;
        h.frames(2);
        let at = h.app.viewport.rect.map_or(egui::pos2(600.0, 400.0), |r| r.center());
        let key = |key, pressed, repeat| Event::Key { key, physical_key: Some(key), pressed, repeat, modifiers: Modifiers::NONE };
        let held = |h: &crate::scenario::Harness| crate::prefs::axis_orbit::held(&h.app);
        h.frame_with(vec![Event::PointerMoved(at), key(Key::Y, true, false)]);
        h.frame_with(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(30.0, 0.0)), key(Key::Y, true, true)]);
        assert_eq!(held(&h), None, "Y was down before the drag");
        h.frame_with(vec![key(Key::X, true, false)]);
        h.frame_with(vec![key(Key::Z, true, false)]);
        assert_eq!(held(&h), Some(Vec3::Z));
        h.frame_with(vec![key(Key::Z, false, false)]);
        assert_eq!(held(&h), Some(Vec3::X));
        h.frame_with(vec![Event::WindowFocused(false)]);
        assert_eq!(held(&h), None);
    }

    /// A window with the X, Y and Z orbit keys on, and the middle of its view (#5398).
    fn axis_key_window() -> (crate::scenario::Harness, egui::Pos2) {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = "fusion".into();
        h.app.preferences.axis_orbit_keys = true;
        h.app.home.open = false;
        h.frames(2);
        let at = h.app.viewport.rect.expect("the viewport").center();
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        (h, at)
    }
    fn axis_key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE }
    }
    fn mouse_button(button: egui::PointerButton, pressed: bool, pos: egui::Pos2, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton { pos, button, pressed, modifiers }
    }

    /// #5398: a key belongs to the one drag it was pressed in. Held on into the next drag it does nothing,
    /// neither there nor as a shortcut, and pressed as the drag's button comes up it is the shortcut's.
    #[test]
    fn an_axis_key_counts_only_for_the_drag_it_was_pressed_in() {
        use cad_values::Vec3;
        use egui::{Event, Key, Modifiers, PointerButton::Secondary, vec2};
        let (mut h, at) = axis_key_window();
        h.app.keymap.custom.insert("view.fit".into(), vec!["Z".into()]);
        let held = |h: &crate::scenario::Harness| crate::prefs::axis_orbit::held(&h.app);
        let right = |pressed, pos| mouse_button(Secondary, pressed, pos, Modifiers::NONE);
        h.frame_with(vec![right(true, at)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(30.0, 0.0))]);
        h.frame_with(vec![axis_key(Key::Z, true)]);
        assert_eq!(held(&h), Some(Vec3::Z));
        h.frame_with(vec![right(false, at + vec2(30.0, 0.0))]);
        assert_eq!(held(&h), None, "the drag is over");
        h.frame_with(vec![right(true, at)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(30.0, 0.0)), axis_key(Key::Z, true)]);
        assert_eq!(held(&h), None, "still down from the drag before");
        assert!(h.app.cam_anim.is_none(), "and no shortcut either");
        h.frame_with(vec![axis_key(Key::Z, false)]);
        h.frame_with(vec![axis_key(Key::Z, true)]);
        assert_eq!(held(&h), Some(Vec3::Z), "pressed anew");
        // The button up and down again between two frames is another drag too.
        h.frame_with(vec![right(false, at), right(true, at)]);
        assert_eq!(held(&h), None);
        h.frame_with(vec![axis_key(Key::Z, false)]);
        h.frame_with(vec![Event::PointerMoved(at + vec2(-30.0, 0.0))]);
        assert!(h.app.viewport.orbit_flip.is_some(), "an orbit is under way");
        h.frame_with(vec![right(false, at), axis_key(Key::Z, true)]);
        assert!(h.app.keymap.axis_keys.is_empty() && h.app.cam_anim.is_some(), "pressed as the drag ended: the shortcut's");
    }

    /// #5398: a press on a window over the view isn't the view's, so the key pressed then isn't either.
    #[test]
    fn an_axis_key_is_left_alone_while_a_window_over_the_view_has_the_press() {
        use egui::{Key, Modifiers, PointerButton::Secondary};
        let (mut h, _) = axis_key_window();
        h.app.prefs_window.shell.open = true;
        h.frames(4);
        let at = crate::scenario::rect_of("dialog:page_body").expect("Preferences").center();
        assert!(h.app.viewport.rect.is_some_and(|rect| rect.contains(at)), "over the view");
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frame_with(vec![mouse_button(Secondary, true, at, Modifiers::NONE)]);
        h.frame_with(vec![axis_key(Key::X, true)]);
        assert!(h.app.keymap.axis_keys.is_empty());
    }

    /// #5398: Ctrl and a left drag on empty space orbit in every preset. With Ctrl down X arrives as Cut,
    /// again for every repeat, so a held X must not count as a new press.
    #[test]
    fn x_holds_a_ctrl_left_orbit_and_a_held_x_is_not_a_new_press() {
        use cad_values::Vec3;
        use egui::{Event, Key, Modifiers, PointerButton::Primary, vec2};
        let (mut h, centre) = axis_key_window();
        // Off the origin's own planes and axes: empty space.
        h.app.set_origin_shown(false);
        let at = centre - vec2(60.0, 60.0);
        h.frame_with(vec![Event::PointerMoved(at)]);
        // Cmd on macOS, where Control and a left press is a secondary click (`control_click`).
        let mac = cfg!(target_os = "macos");
        let ctrl = Modifiers { ctrl: !mac, mac_cmd: mac, command: true, ..Modifiers::NONE };
        let held = |h: &crate::scenario::Harness| crate::prefs::axis_orbit::held(&h.app);
        h.frame_with_modifiers(vec![Event::Cut], ctrl);
        h.frame_with_modifiers(vec![mouse_button(Primary, true, at, ctrl)], ctrl);
        h.frame_with_modifiers(vec![Event::Cut], ctrl);
        assert_eq!(held(&h), None, "X was down before the drag");
        h.frame_with_modifiers(vec![axis_key(Key::X, false)], ctrl);
        h.frame_with_modifiers(vec![Event::Cut], ctrl);
        assert_eq!(held(&h), Some(Vec3::X), "a new press, before the pointer has moved");
        let before = h.app.cam;
        for step in 1..8 {
            h.frame_with_modifiers(vec![Event::PointerMoved(at + vec2(0.0, 12.0) * step as f32), Event::Cut], ctrl);
        }
        assert_eq!(held(&h), Some(Vec3::X));
        assert!(h.app.cam.back().dist(before.back()) > 1e-2, "the view turned");
        let x = |cam: &solidcraft_viewport::Camera| Vec3::new(cam.basis().0.x, cam.basis().1.x, cam.basis().2.x);
        assert!(x(&h.app.cam).dist(x(&before)) < 1e-9, "about X alone");
        h.frame_with_modifiers(vec![axis_key(Key::X, false)], ctrl);
        assert_eq!(held(&h), None);
    }

    /// #5398: what the key types goes with it, whatever letter the keyboard layout makes of it; the text
    /// of any other key stays.
    #[test]
    fn a_text_field_does_not_see_what_an_axis_key_types() {
        use egui::{Event, Key, Modifiers, PointerButton::Secondary};
        let (mut h, at) = axis_key_window();
        h.app.viewport.orbit_flip = Some(false);
        let ctx = egui::Context::default();
        let text = |t: &str| Event::Text(t.into());
        let frame = |events| egui::RawInput { events, ..Default::default() };
        ctx.begin_pass(frame(vec![Event::PointerMoved(at), mouse_button(Secondary, true, at, Modifiers::NONE)]));
        ctx.end_pass().textures_delta.clear();
        ctx.begin_pass(frame(vec![axis_key(Key::X, true), text("\u{447}"), axis_key(Key::A, true), text("\u{444}")]));
        crate::prefs::axis_orbit::track(&mut h.app, &ctx);
        let left: Vec<_> = ctx.input(|i| i.events.clone());
        ctx.end_pass().textures_delta.clear();
        assert!(matches!(left.as_slice(), [Event::Key { key: Key::A, .. }, Event::Text(t)] if t == "\u{444}"), "{left:?}");
    }

    /// #5398, #20257: held to an axis from its first step, a drag about the view's centre finds the part
    /// again when the camera's target was left far behind it, as an ordinary orbit does.
    #[test]
    fn an_axis_drag_keeps_a_close_part_in_view_after_a_far_off_turn() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        for x in [0, 2000] {
            h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 40, "width": 40, "height": 40, "operation": "new"})).unwrap();
        }
        h.app.ui.perspective = false;
        h.settle();
        let rect = h.app.viewport.rect.expect("the viewport");
        let part = Vec3::new(20.0, 20.0, 20.0);
        h.app.cam = Camera { distance: 150.0, ..Camera::default() };
        h.app.cam.target = part - h.app.cam.back() * 3000.0;
        let start = h.app.cam;
        let mut now = rect.center();
        for _ in 0..10 {
            now += egui::vec2(12.0, 4.0);
            axis_orbit_drag(&mut h.app, rect, Some(rect.center()), Some(now), egui::vec2(12.0, 4.0), Vec3::Z);
        }
        assert!(h.app.cam.back().dist(start.back()) > 1e-2, "the drag turned the view");
        let after = projection(&h.app, rect).to_screen(part).expect("the part on screen");
        assert!(rect.contains(after), "the part went to {after:?}");
    }

    #[test]
    fn the_level_key_does_nothing_where_the_binding_needs_it_or_another_key_has_it() {
        use crate::prefs::NavButton;
        use egui::Modifiers;
        let level = |nav: &str, key: &str, free_key: &str, roll_key: &str, button: Option<NavButton>, mods: Modifiers| {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.nav = nav.into();
            h.app.preferences.level_key = key.into();
            h.app.preferences.navigation.free_orbit_key = free_key.into();
            h.app.preferences.navigation.roll_key = roll_key.into();
            let key = crate::prefs::level_key::active(&h.app);
            super::decide_orbit_level(&mut h.app, key, key.modifier().held(mods), button, mods);
            h.app.viewport.orbit_level
        };
        assert!(level("fusion", "alt", "none", "none", Some(NavButton::Right), Modifiers::ALT));
        assert!(level("fusion", "ctrl", "alt", "none", Some(NavButton::Right), Modifiers::CTRL));
        assert!(!level("fusion", "alt", "none", "none", Some(NavButton::Right), Modifiers::NONE));
        // Alt+left is the Maya orbit itself, and Ctrl+middle pans in Solidworks.
        assert!(!level("maya", "alt", "none", "none", None, Modifiers::ALT));
        assert!(!level("solidworks", "ctrl", "none", "none", Some(NavButton::Middle), Modifiers::CTRL));
        // One key can't do two jobs: the free-orbit and Roll keys keep theirs.
        assert!(!level("fusion", "alt", "alt", "none", Some(NavButton::Right), Modifiers::ALT));
        assert!(!level("fusion", "alt", "none", "alt", Some(NavButton::Right), Modifiers::ALT));
    }

    #[test]
    fn a_bad_level_key_is_refused_and_a_good_one_is_kept() {
        let mut h = crate::scenario::Harness::new();
        for bad in ["shift", "meta", "", "Escape", "Enter", "CapsLock", "Ctrl+K", "é"] {
            let reply = h.call("ui.prefs", serde_json::json!({"level_key": bad}));
            assert_eq!(reply["ok"], false, "{bad}: {reply}");
        }
        assert_eq!(h.app.preferences.level_key, "none");
        for good in ["alt", "ctrl", "K", "7", "Slash", "none"] {
            let reply = h.call("ui.prefs", serde_json::json!({"level_key": good}));
            assert_eq!(reply["ok"], true, "{good}: {reply}");
            assert_eq!(h.app.preferences.level_key, good);
        }
    }

    /// #29141: a key that something else has is refused with an error naming it, and one taken
    /// after it was chosen does nothing.
    #[test]
    fn a_level_key_something_else_has_is_refused_by_name() {
        use crate::prefs::level_key::{LevelKey, active};
        let mut h = crate::scenario::Harness::new();
        let refused = |h: &mut crate::scenario::Harness, key: &str, names: &str| {
            let before = h.app.preferences.level_key.clone();
            let reply = h.call("ui.prefs", serde_json::json!({"level_key": key}));
            assert_eq!(reply["ok"], false, "{key}: {reply}");
            let error = reply["error"].as_str().unwrap_or_default();
            assert!(error.contains(names), "{key}: the error names {names}: {error}");
            assert_eq!(h.app.preferences.level_key, before, "{key}: the old key stays");
        };
        // E is Extrude; R alone or with Shift runs a command; F2 renames.
        refused(&mut h, "E", "Extrude");
        refused(&mut h, "R", "shortcut");
        refused(&mut h, "F2", "F2");
        // Space held pans, so a drag with it can't stay level (CodeRabbit on #31614).
        refused(&mut h, "Space", "SolidCraft itself uses it");
        // A command whose shortcut is the bare modifier has it too.
        crate::keymap::bind(&mut h.app, "solid.box", "Alt", false).unwrap();
        refused(&mut h, "alt", "Box");
        crate::keymap::bind(&mut h.app, "solid.box", "Shift+Ctrl", false).unwrap();
        refused(&mut h, "ctrl", "Box");
        crate::keymap::reset(&mut h.app, Some("solid.box"));
        h.app.preferences.navigation.roll_key = "alt".into();
        refused(&mut h, "alt", "Roll while holding");
        h.app.preferences.navigation.roll_key = "none".into();
        // Alt+left is the Maya orbit itself.
        h.app.preferences.navigation.nav = "maya".into();
        refused(&mut h, "alt", "mouse settings");
        h.app.preferences.navigation.nav = "fusion".into();

        assert_eq!(h.call("ui.prefs", serde_json::json!({"level_key": "K"}))["ok"], true);
        assert_eq!(active(&h.app), LevelKey::Plain(egui::Key::K));

        // K held while the setting changes to 7: 7 is not down, so nothing keeps the view level,
        // and letting go of K changes nothing (CodeRabbit on #31614).
        let key = |key, pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![key(egui::Key::K, true)]);
        assert!(active(&h.app).held(&h.app, egui::Modifiers::NONE), "K is down");
        assert_eq!(h.call("ui.prefs", serde_json::json!({"level_key": "7"}))["ok"], true);
        h.frames(1);
        assert!(!active(&h.app).held(&h.app, egui::Modifiers::NONE), "7 is not down");
        h.frame_with(vec![key(egui::Key::K, false), key(egui::Key::Num7, true)]);
        assert!(active(&h.app).held(&h.app, egui::Modifiers::NONE), "7 is down now");
        h.frame_with(vec![key(egui::Key::Num7, false)]);
        assert_eq!(h.call("ui.prefs", serde_json::json!({"level_key": "K"}))["ok"], true);
        crate::keymap::bind(&mut h.app, "solid.box", "Shift+K", false).unwrap();
        assert_eq!(active(&h.app), LevelKey::Off, "a shortcut took the key later: Shift+K now runs Box");
    }

    /// #29141: the row in Preferences takes the next key pressed, refuses one that is taken and says
    /// why, and its cross goes back to no key. The key pressed runs no command.
    #[test]
    fn the_level_key_row_records_a_key_and_refuses_a_taken_one() {
        use egui::{Event, Key, Modifiers};
        let mut h = crate::scenario::Harness::new();
        crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_NAVIGATION);
        h.frames(4);
        let press = |h: &mut crate::scenario::Harness, key: Key, modifiers: Modifiers| {
            crate::prefs::reveal_preference(h, "prefs:level_key");
            let at = crate::scenario::rect_of("prefs:level_key").unwrap().center();
            h.call("ui.click", serde_json::json!({"x": at.x, "y": at.y}));
            h.frames(2);
            assert!(crate::keymap::capturing(&h.app), "the row waits for a key");
            for pressed in [true, false] {
                h.frame_with(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
            h.frames(2);
            assert!(!crate::keymap::capturing(&h.app), "one key ends it");
        };
        press(&mut h, Key::K, Modifiers::NONE);
        assert_eq!(h.app.preferences.level_key, "K");
        assert!(crate::scenario::rect_of("prefs:level_key:message").is_none());
        press(&mut h, Key::E, Modifiers::NONE);
        assert_eq!(h.app.preferences.level_key, "K", "E is Extrude, so K stays");
        assert!(crate::scenario::rect_of("prefs:level_key:message").is_some(), "and the row says why");
        assert!(h.app.tool.is_none() && h.app.dialog.is_none(), "E started nothing");
        press(&mut h, Key::ShiftLeft, Modifiers::SHIFT);
        assert_eq!(h.app.preferences.level_key, "K", "the trackpad orbit needs Shift");
        press(&mut h, Key::AltLeft, Modifiers::ALT);
        assert_eq!(h.app.preferences.level_key, "alt");
        press(&mut h, Key::Escape, Modifiers::NONE);
        assert_eq!(h.app.preferences.level_key, "alt", "Escape keeps the key");
        assert!(h.app.prefs_window.shell.open, "and Preferences");
        let at = crate::scenario::rect_of("prefs:level_key:clear").unwrap().center();
        h.call("ui.click", serde_json::json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert_eq!(h.app.preferences.level_key, "none");

        // Going back to the search to type ends the wait: the key goes to the search only
        // (CodeRabbit on #31614).
        crate::prefs::reveal_preference(&mut h, "prefs:level_key");
        let at = crate::scenario::rect_of("prefs:level_key").unwrap().center();
        h.call("ui.click", serde_json::json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert!(crate::keymap::recording_level(&h.app));
        h.step(&serde_json::json!({"click": {"handle": "prefs:search"}})).expect("the search");
        h.frame_with(vec![
            Event::Key { key: Key::K, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
            Event::Text("k".into()),
            Event::Key { key: Key::K, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
        ]);
        h.frames(2);
        assert!(!crate::keymap::recording_level(&h.app), "the search has the keys");
        assert_eq!(h.app.preferences.level_key, "none", "K went to the search, not the row");
        assert_eq!(h.app.prefs_window.shell.filter, "k");
    }

    /// Hostile rolls and travels never leave a roll that is not a number, and never overshoot level.
    #[test]
    fn unroll_to_horizon_takes_hostile_input_and_never_overshoots() {
        use std::f64::consts::PI;
        for roll in [f64::NAN, f64::INFINITY, -f64::INFINITY, 0.0, 0.3, -0.3, PI - 0.2, -PI + 0.2, 7.0, -40.0] {
            for travel in [f64::NAN, f64::INFINITY, -5.0, 0.0, 1.0, 1e6] {
                let mut cam = solidcraft_viewport::Camera { roll, ..Default::default() };
                super::unroll_to_horizon(&mut cam, travel);
                assert!(cam.roll.is_finite(), "{roll} {travel}: {}", cam.roll);
                if roll.is_finite() {
                    let level = (roll / PI).round() * PI;
                    let (before, after) = ((roll - level).abs(), (cam.roll - level).abs());
                    assert!(after <= before + 1e-12, "{roll} {travel}: from {before} to {after}");
                }
            }
        }
    }

    #[test]
    fn side_buttons_do_nothing_until_a_drag_is_chosen_and_the_presets_are_unchanged() {
        use crate::prefs::{NAV_PRESETS, NavButton, nav_mode};
        use egui::{Modifiers, PointerButton};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        assert!(h.app.preferences.navigation.nav_button_map.is_empty(), "nothing is mapped by default");
        for preset in NAV_PRESETS {
            h.app.preferences.navigation.nav = preset.id.into();
            for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
                for button in NavButton::ALL {
                    if !crate::mouse_gesture::active(&h.app) || button != NavButton::Right {
                        assert_eq!(nav_mode(&h.app, button, mods), preset.mode(button, mods), "{}: {button:?} {mods:?}", preset.id);
                    }
                }
                assert_eq!(nav_mode(&h.app, NavButton::Extra1, mods), None, "{}: the side buttons do nothing", preset.id);
                assert_eq!(nav_mode(&h.app, NavButton::Extra2, mods), None, "{}: the side buttons do nothing", preset.id);
            }
        }
        h.app.preferences.navigation.nav = "fusion".into();
        let before = h.app.cam;
        drag_with(&mut h, PointerButton::Extra1, Modifiers::NONE);
        drag_with(&mut h, PointerButton::Extra2, Modifiers::NONE);
        assert_eq!(h.app.cam, before, "an unmapped side-button drag leaves the view alone");
    }

    #[test]
    fn a_mapped_side_button_drags_the_view_on_the_model_and_still_clicks() {
        use crate::viewport::NavMode;
        use egui::{Modifiers, PointerButton};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        h.frames(2);
        let reply = h.call("ui.prefs", serde_json::json!({"nav_button_map": {"extra1": "orbit", "extra2": "shift+pan"}}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(crate::prefs::nav_mode(&h.app, crate::prefs::NavButton::Extra1, Modifiers::NONE), Some(NavMode::Orbit));
        assert_eq!(crate::prefs::nav_mode(&h.app, crate::prefs::NavButton::Extra2, Modifiers::NONE), None, "Shift is needed");
        assert_eq!(crate::prefs::nav_mode(&h.app, crate::prefs::NavButton::Extra2, Modifiers::SHIFT), Some(NavMode::Pan));
        let before = h.app.cam;
        drag_with(&mut h, PointerButton::Extra1, Modifiers::NONE);
        assert_ne!(h.app.cam.back(), before.back(), "the side button orbits");
        assert!((h.app.cam.distance - before.distance).abs() < 1e-9, "and does not zoom");
        let orbited = h.app.cam;
        drag_with(&mut h, PointerButton::Extra2, Modifiers::NONE);
        assert_eq!(h.app.cam, orbited, "without Shift the second side button does nothing");
        drag_with(&mut h, PointerButton::Extra2, Modifiers::SHIFT);
        assert!(h.app.cam.target.dist(orbited.target) > 1e-6, "with Shift it pans");
        assert_eq!(h.app.cam.back(), orbited.back());
        // The other buttons keep the preset.
        let before = h.app.cam;
        drag_with(&mut h, PointerButton::Secondary, Modifiers::NONE);
        assert_ne!(h.app.cam.back(), before.back(), "the right button still orbits");
        // Choosing "Nothing" for a preset button turns its drag off.
        h.call("ui.prefs", serde_json::json!({"nav_button_map": {"extra1": "orbit", "right": "none"}}));
        let before = h.app.cam;
        drag_with(&mut h, PointerButton::Secondary, Modifiers::NONE);
        assert_eq!(h.app.cam, before);
        // Reset: back to the preset, the side buttons idle again.
        h.call("ui.prefs", serde_json::json!({"nav_button_map": {}}));
        drag_with(&mut h, PointerButton::Extra1, Modifiers::NONE);
        assert_eq!(h.app.cam, before);
        drag_with(&mut h, PointerButton::Secondary, Modifiers::NONE);
        assert_ne!(h.app.cam.back(), before.back());
    }

    /// A mouse with more than five buttons: button 6 and up reach the app (egui-winit passes them
    /// on as `Extra3`…`Extra13`), do nothing until mapped, and drag the view once mapped by
    /// number, while the names saved before (`extra1`, `extra2`) keep meaning the side buttons.
    #[test]
    fn a_further_mouse_button_drags_the_view_once_mapped_by_number() {
        use crate::prefs::{NavButton, nav_mode};
        use crate::viewport::NavMode;
        use egui::{Modifiers, PointerButton};
        assert_eq!(NavButton::from_id("extra1"), Some(NavButton::Extra1), "an older saved name keeps its meaning");
        assert_eq!(NavButton::from_id("extra2"), Some(NavButton::Extra2));
        for button in PointerButton::ALL {
            let nav = NavButton::of_pointer(button);
            assert_eq!(nav.pointer(), Some(button));
            assert_eq!(NavButton::from_id(nav.id()), Some(nav), "{button:?} round-trips through its saved name");
        }
        assert_eq!(NavButton::of_pointer(PointerButton::Extra3).id(), "button6");
        assert_eq!(NavButton::of_pointer(PointerButton::Extra13).id(), "button16");

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        h.frames(2);
        let before = h.app.cam;
        drag_with(&mut h, PointerButton::Extra3, Modifiers::NONE);
        assert_eq!(h.app.cam, before, "an unmapped button 6 leaves the view alone");
        assert_eq!(nav_mode(&h.app, NavButton::Numbered(6), Modifiers::NONE), None);

        let reply = h.call("ui.prefs", serde_json::json!({"nav_button_map": {"button6": "orbit", "button9": "shift+pan", "extra1": "zoom"}}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(nav_mode(&h.app, NavButton::Numbered(6), Modifiers::NONE), Some(NavMode::Orbit));
        assert_eq!(nav_mode(&h.app, NavButton::Extra1, Modifiers::NONE), Some(NavMode::Zoom), "extra1 is still the back button");
        drag_with(&mut h, PointerButton::Extra3, Modifiers::NONE);
        assert_ne!(h.app.cam.back(), before.back(), "button 6 orbits");
        let orbited = h.app.cam;
        drag_with(&mut h, PointerButton::Extra6, Modifiers::NONE);
        assert_eq!(h.app.cam, orbited, "button 9 needs Shift");
        drag_with(&mut h, PointerButton::Extra6, Modifiers::SHIFT);
        assert_ne!(h.app.cam.target, orbited.target, "with Shift button 9 pans");
        assert_eq!(h.app.cam.back(), orbited.back());
        let panned = h.app.cam;
        drag_with(&mut h, PointerButton::Extra4, Modifiers::NONE);
        assert_eq!(h.app.cam, panned, "button 7, unmapped, does nothing");
    }

    #[test]
    fn a_bad_button_mapping_is_refused() {
        let mut h = crate::scenario::Harness::new();
        for bad in [
            serde_json::json!({"extra3": "orbit"}),
            serde_json::json!({"button5": "orbit"}),
            serde_json::json!({"button17": "orbit"}),
            serde_json::json!({"extra1": "spin"}),
            serde_json::json!({"extra1": "meta+pan"}),
        ] {
            let reply = h.call("ui.prefs", serde_json::json!({"nav_button_map": bad}));
            assert_eq!(reply["ok"], false, "{reply}");
        }
        assert!(h.app.preferences.navigation.nav_button_map.is_empty());
        for choice in ["orbit", "pan", "zoom", "none", "shift+ctrl+orbit", "alt+zoom"] {
            assert_eq!(crate::prefs::NavChoice::parse(choice).map(|c| c.text()).as_deref(), Some(choice));
        }
    }

    #[test]
    fn right_drag_orbit_preset_pans_with_modified_right_or_middle_drag() {
        for (button, ctrl, cmd, pans) in
            [("right", false, false, false), ("right", true, false, true), ("right", false, true, true), ("middle", false, false, true)]
        {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("solidworks"));
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("right-drag-orbit"));
            h.app.preferences.navigation.orbit_cursor_wrap = false;
            let before = h.app.cam;
            let at = h.app.viewport.rect.expect("viewport").center();
            let button_key = if button == "right" { egui::PointerButton::Secondary } else { egui::PointerButton::Middle };
            let modifiers = egui::Modifiers { ctrl, command: ctrl || cmd, mac_cmd: cmd, ..Default::default() };
            // Use native modifier state: the control channel's drag helper only carries Ctrl.
            h.app.synthetic.push(egui::Event::PointerMoved(at));
            h.app.synthetic.push(egui::Event::PointerButton { pos: at, button: button_key, pressed: true, modifiers });
            let end = at + egui::vec2(50.0, 40.0);
            for step in 1..=20 {
                h.app.synthetic.push(egui::Event::PointerMoved(at + (end - at) * (step as f32 / 20.0)));
            }
            h.app.synthetic.push(egui::Event::PointerButton { pos: end, button: button_key, pressed: false, modifiers });
            h.frames(30);
            if pans {
                assert_eq!(h.app.cam.back(), before.back(), "{button}, Ctrl={ctrl}, Cmd={cmd}: pan preserves orientation");
                assert_ne!(h.app.cam.target, before.target, "{button}, Ctrl={ctrl}, Cmd={cmd}: pan moves the target");
            } else {
                assert_ne!(h.app.cam.back(), before.back(), "a plain right drag orbits after switching from SolidWorks");
            }
            assert_eq!(h.app.cam.distance, before.distance);
            assert!(h.app.viewport.context_menu.is_none(), "a navigation drag does not open the context menu");
            assert!(h.app.session.undo.is_empty() && h.app.session.selection.is_empty());
        }
    }

    #[test]
    fn right_drag_orbits_off_leaves_the_camera_to_the_middle_button() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("solidworks"));
        let before = h.app.cam;
        for shift in [false, true] {
            h.call("ui.drag", json!({"x0":800,"y0":400,"x1":850,"y1":440,"button":"right","shift":shift,"steps":20}));
            assert_eq!(h.app.cam.back(), before.back(), "shift {shift}: a right drag leaves the camera alone (#6492)");
        }
        h.call("ui.drag", json!({"x0":800,"y0":400,"x1":850,"y1":440,"button":"middle","steps":20}));
        assert_ne!(h.app.cam.back(), before.back(), "the middle button still orbits");
    }

    #[test]
    fn solidworks_device_and_mouse_keep_turning_with_the_same_screen_axes() {
        use super::*;
        use crate::space_mouse::DeviceMotion;
        for caps in [NavCaps::MODEL, NavCaps::RENDER] {
            for rotation in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.nav = "solidworks".into();
                h.app.preferences.navigation.free_orbit = true;
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
                let initial = Camera { yaw: 0.0, pitch: 0.0, roll: 0.7, ..Default::default() };
                h.app.cam = initial;
                let mut mouse = initial;
                let seconds = std::f64::consts::TAU / 512.0;
                for _ in 0..256 {
                    let before = h.app.cam;
                    h.app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation }, seconds });
                    device(&mut h.app, rect, caps);
                    assert!((before.back().dot(h.app.cam.back()) - (seconds * 2.0).det_cos()).abs() < 1e-9);
                    let device_cam = h.app.cam;
                    h.app.cam = mouse;
                    // Compare continuous rotation; Shift snapping is exercised separately.
                    orbit_drag(&mut h.app, rect, rotation[1] * seconds * 250.0, rotation[0] * seconds * 250.0, None, false, false);
                    mouse = h.app.cam;
                    assert!(mouse.back().dist(device_cam.back()) < 1e-9 && mouse.basis().0.dist(device_cam.basis().0) < 1e-9);
                    h.app.cam = device_cam;
                }
                assert!(h.app.cam.back().dist(initial.back()) < 1e-8 && h.app.cam.basis().0.dist(initial.basis().0) < 1e-8);
            }
        }
        // Other presets keep the existing upright camera behavior.
        let mut cam = Camera { yaw: 0.0, pitch: 1.5, ..Default::default() };
        device_camera(&mut cam, Motion { translation: [0.0; 3], rotation: [1.0, 0.0, 0.0] }, 0.1, 600.0, true, false, false, None, None);
        assert!(cam.pitch < std::f64::consts::FRAC_PI_2 && cam.pitch > 1.5);
    }

    /// The upright 3D mouse orbit follows the view, not the world (#10083): with the view rolled
    /// upside down or on its side, Tilt and Turn move the model on screen as they do upright,
    /// for the cap and so for a device app over the bridge, which is read as one.
    #[test]
    fn the_3d_mouse_turns_a_rolled_or_upside_down_view_the_way_it_is_pushed() {
        use super::*;
        use std::f64::consts::{FRAC_PI_2, PI};
        // Where the eye moves on screen (along the view's right and up) for one small turn.
        let on_screen = |cam: Camera, turn: &dyn Fn(&mut Camera)| {
            let mut after = cam;
            turn(&mut after);
            let (right, up, _) = cam.basis();
            let moved = after.back() - cam.back();
            let (x, y) = (moved.dot(right), moved.dot(up));
            let length = x.det_hypot(y);
            assert!(length > 1e-6, "{cam:?}: the view turns");
            (x / length, y / length)
        };
        for (pitch, roll) in [(1.28, PI), (0.0, PI), (0.0, FRAC_PI_2), (0.0, -FRAC_PI_2), (0.3, 2.5)] {
            let upright = Camera { yaw: -0.13, pitch, roll: 0.0, ..Default::default() };
            let rolled = Camera { roll, ..upright };
            for rotation in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.6, -0.8, 0.0]] {
                let cap = |cam: &mut Camera| {
                    device_camera(cam, Motion { translation: [0.0; 3], rotation }, 1e-4, 600.0, true, false, false, None, None);
                };
                let (want, got) = (on_screen(upright, &cap), on_screen(rolled, &cap));
                let tolerance = if pitch == 0.0 || roll == PI { 1e-3 } else { 0.1 };
                assert!(
                    (want.0 - got.0).det_hypot(want.1 - got.1) < tolerance,
                    "pitch {pitch}, roll {roll}, {rotation:?}: {want:?} upright, {got:?} rolled"
                );
            }
        }
    }

    /// One push of the cap by `rotation` (Tilt, Turn, Spin) for a tenth of a second: 0.2 rad.
    fn cap_push(cam: &mut super::Camera, rotation: [f64; 3]) {
        super::device_camera(cam, super::Motion { translation: [0.0; 3], rotation }, 0.1, 600.0, true, false, false, None, None);
    }

    /// Straight above or below, the cap tilts a rolled view away from the stop, about the screen's
    /// level axis and as far as it is pushed (#14597). Rolled by a quarter turn, it only spun the picture.
    #[test]
    fn the_3d_mouse_tilts_a_rolled_view_away_from_straight_above_and_below() {
        use super::*;
        use std::f64::consts::{FRAC_PI_2, PI};
        for up in [solidcraft_viewport::UpAxis::Z, solidcraft_viewport::UpAxis::Y] {
            // The Top view's own pitch, and where Tilt stops.
            for (pitch, short) in [(FRAC_PI_2, 1e-9), (FRAC_PI_2 - 1e-4, 3e-4)] {
                for (pitch, roll) in [pitch, -pitch].into_iter().flat_map(|p| [FRAC_PI_2, -FRAC_PI_2, 0.4, -1.2, 2.5, PI].map(|r| (p, r))) {
                    let start = Camera { yaw: 0.7, pitch, roll, up, ..Default::default() };
                    let (right, screen_up, back) = start.basis();
                    // Upright, the way from the top is up on the screen; upside down, the other way.
                    let away = -pitch.signum() * if roll.abs() <= FRAC_PI_2 { 1.0 } else { -1.0 };
                    let what = format!("{up:?} pitch {pitch} roll {roll}");
                    let mut cam = start;
                    cap_push(&mut cam, [away, 0.0, 0.0]);
                    let want = back * 0.2_f64.det_cos() + screen_up * (away * 0.2_f64.det_sin());
                    assert!(cam.back().dist(want) < short, "{what}: tilted to {:?}, want {want:?}", cam.back());
                    assert!(cam.basis().0.dist(right) < short, "{what}: the picture doesn't spin");
                }
            }
        }
    }

    /// On its side straight above or below, Turn tips the view the way the cap is pushed, as it did, and
    /// a level view only spins.
    #[test]
    fn the_3d_mouse_turns_a_view_straight_above_through_its_roll() {
        use super::*;
        use std::f64::consts::FRAC_PI_2;
        for (pitch, roll) in [FRAC_PI_2, -FRAC_PI_2].into_iter().flat_map(|p| [0.0, FRAC_PI_2, -FRAC_PI_2, 0.4].map(|r| (p, r))) {
            for turn in [1.0, -1.0] {
                let start = Camera { yaw: 0.7, pitch, roll, ..Default::default() };
                let (mut cam, mut want) = (start, start);
                // With a little Tilt in it, as a hand gives it.
                cap_push(&mut cam, [0.05, turn, 0.0]);
                let (sin, cos) = roll.det_sin_cos();
                want.orbit(25.0 * (turn * cos + 0.05 * sin), 25.0 * (0.05 * cos - turn * sin));
                assert!(cam.basis().0.dist(want.basis().0) < 1e-9 && cam.back().dist(want.back()) < 1e-9, "{cam:?}, want {want:?}");
                assert_eq!(cam.roll, roll);
            }
        }
    }

    /// The stop at the top and bottom view stays, for a level and for a rolled view, however long the
    /// cap is pushed: the view never passes the pole, and at the stop a push doesn't move the picture.
    #[test]
    fn the_3d_mouse_stops_at_the_top_and_bottom_view() {
        use super::*;
        use std::f64::consts::FRAC_PI_2;
        for roll in [0.0, 0.05, -0.4, 1.0, -1.4, 2.5] {
            for tilt in [1.0, -1.0] {
                let start = Camera { yaw: 0.7, pitch: 0.3, roll, ..Default::default() };
                let mut cam = start;
                for _ in 0..80 {
                    cap_push(&mut cam, [tilt, 0.0, 0.0]);
                    assert!(cam.pitch.abs() < FRAC_PI_2, "roll {roll} tilt {tilt}: {cam:?}");
                }
                assert_eq!(cam.pitch.abs(), FRAC_PI_2 - 1e-4, "roll {roll} tilt {tilt}: {cam:?}");
                let stopped = cam;
                cap_push(&mut cam, [tilt, 0.0, 0.0]);
                assert_eq!(cam, stopped, "roll {roll} tilt {tilt}: held at the stop");
            }
        }
    }

    /// Away from the stop a rolled view turns as it did, and keeps its roll.
    #[test]
    fn the_3d_mouse_keeps_the_roll_of_a_view_away_from_the_stop() {
        use super::*;
        for (pitch, roll) in [(0.3, 0.4), (1.5, std::f64::consts::FRAC_PI_2), (-1.2, 2.5)] {
            let start = Camera { yaw: 0.7, pitch, roll, ..Default::default() };
            let (mut cam, mut want) = (start, start);
            cap_push(&mut cam, [0.1, 0.2, 0.0]);
            // 0.2 rad for a whole push, at 0.008 rad a point: 25 points.
            let (sin, cos) = roll.det_sin_cos();
            want.orbit(25.0 * (0.2 * cos + 0.1 * sin), 25.0 * (0.1 * cos - 0.2 * sin));
            assert!(cam.basis().0.dist(want.basis().0) < 1e-9 && cam.back().dist(want.back()) < 1e-9, "{cam:?}, want {want:?}");
            assert_eq!(cam.roll, roll);
        }
    }

    /// With the roll locked in the View angles card, a push at a pole doesn't make the picture jump:
    /// no frame turns it by more than the push.
    #[test]
    fn the_3d_mouse_at_a_pole_with_the_roll_locked_does_not_jump() {
        use super::*;
        use std::f64::consts::FRAC_PI_2;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for (pitch, roll) in [(FRAC_PI_2, FRAC_PI_2), (-FRAC_PI_2, FRAC_PI_2), (1.5, 2.5)] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.free_orbit = false;
            h.app.ui.view_angles_lock_roll = true;
            h.app.cam = Camera { yaw: 0.7, pitch, roll, ..Default::default() };
            for _ in 0..10 {
                let before = h.app.cam;
                let motion = Motion { translation: [0.0; 3], rotation: [1.0, 0.0, 0.0] };
                h.app.viewport.device_motion = Some(crate::space_mouse::DeviceMotion { motion, seconds: 0.05 });
                device(&mut h.app, rect, NavCaps::MODEL);
                let ((r0, u0, _), (r1, u1, _)) = (before.basis(), h.app.cam.basis());
                let least = 0.11_f64.det_cos();
                assert!(r0.dot(r1) > least && u0.dot(u1) > least, "pitch {pitch} roll {roll}: {before:?} to {:?}", h.app.cam);
            }
        }
    }

    #[test]
    fn solidworks_free_orbit_keeps_the_configured_pivot_on_screen() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = "solidworks".into();
        h.app.preferences.navigation.free_orbit = true;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for fov in [0.0, 0.6] {
            h.app.ui.perspective = fov > 0.0;
            for pivot in [Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0), Vec3::new(10.0, -20.0, -30.0)] {
                h.app.cam = Camera { target: Vec3::new(2.0, 3.0, 4.0), yaw: 0.0, pitch: 1.5, roll: 0.7, fov, ..Default::default() };
                let before = projection(&h.app, rect).to_screen(pivot).unwrap();
                orbit_about(&mut h.app, rect, 30.0, 50.0, pivot);
                let after = projection(&h.app, rect).to_screen(pivot).unwrap();
                assert!(before.distance(after) < 1e-3, "{fov} {pivot:?}: {before:?} -> {after:?}");
            }
        }
    }

    /// Every page with a camera navigates through [`super::handle`] (#1454). A page that reads
    /// the wheel or moves the view camera itself would drift from the user's navigation settings,
    /// so outside this module the camera may only be moved through it, the view commands or the
    /// navigators. The 3D mouse in both apps hands its motion to [`super::device`].
    #[test]
    fn hand_rolled_camera_input_is_rejected() {
        const PATTERNS: [&str; 8] = [
            "smooth_scroll_delta",
            "raw_scroll_delta",
            "zoom_delta()",
            "cam.orbit(",
            "cam.pan(",
            "cam.zoom_at(",
            "cam.roll_by(",
            "cam.rotate_in_view(",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let dirs = [root.join("src"), root.join("../../apps/solidcraft/src"), root.join("../../apps/solidcraft-web/src")];
        // The kit's wheel.rs scrolls strips (a horizontal wheel over a hovered scroll area), not cameras.
        let allowed = ["navigation.rs", "wheel.rs"];
        let mut offenders = Vec::new();
        let mut scanned = 0;
        let mut stack: Vec<std::path::PathBuf> = dirs.iter().filter(|d| d.is_dir()).cloned().collect();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("_tests.rs") || allowed.contains(&name.as_str()) {
                    continue;
                }
                scanned += 1;
                // A Windows checkout's CRLF lines, read as written, so the split below finds the tests.
                let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                // In-file unit tests set cameras up directly; only the code above them counts.
                let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
                for (n, line) in code.lines().enumerate() {
                    if !line.trim_start().starts_with("//") && PATTERNS.iter().any(|p| line.contains(p)) {
                        offenders.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(scanned > 50, "the source tree was scanned ({scanned} files)");
        assert!(offenders.is_empty(), "camera input outside navigation::handle; call it instead:\n{}", offenders.join("\n"));
    }

    /// The right and middle buttons are the camera's and the context menu's: a handle in the
    /// view moves only by the primary button (owner, 12-04: "right clicking on a handle should
    /// NOT EVER move it"). egui gives a drag to the widget under the press whichever button made
    /// it, so every handle in these files that senses drags is made by `motion::handle`, which
    /// takes the other buttons' drags out; the view's own canvas starts a drag only by the
    /// primary button.
    #[test]
    fn view_handles_drag_only_by_the_primary_button() {
        const HANDLE_FILES: [&str; 18] = [
            "body_gizmo.rs",
            "brush_3d.rs",
            "canvas.rs",
            "dim_view.rs",
            "drag_extrude.rs",
            "gizmo.rs",
            "insert_handles.rs",
            "joint_drag.rs",
            "joint_handles.rs",
            "loft_handles.rs",
            "occurrence_drag.rs",
            "place_gizmo.rs",
            "place_gizmo/frame_anchor.rs",
            "plane_resize.rs",
            "sketch3d.rs",
            "sketch_text_handles.rs",
            "sketch_transform_ui.rs",
            "viewport.rs",
        ];
        const DRAG_SENSES: [&str; 4] = ["Sense::drag()", "Sense::DRAG", "Sense::click_and_drag()", "Sense::CLICK_AND_DRAG"];
        // A press blocker that moves nothing (the frame anchor's own area), the view's canvas,
        // whose right and middle drags are the camera's, and a sense chosen for a handle made
        // further down.
        const ALLOWED: [&str; 3] = ["sc_frame_anchor_owned", "ui.scope_id().with(\"viewport\")", "let sense = "];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        for file in HANDLE_FILES {
            let path = src.join(file);
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}")).replace("\r\n", "\n");
            let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
            let lines: Vec<&str> = code.lines().collect();
            for (n, line) in lines.iter().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                // The statement the sense is in: its line and the few before it.
                let statement = lines[n.saturating_sub(4)..=n].join("\n");
                let unfiltered = DRAG_SENSES.iter().any(|s| line.contains(s))
                    && !statement.contains("motion::handle(")
                    && !ALLOWED.iter().any(|a| statement.contains(a));
                let canvas_start = line.contains("resp.drag_started()") || line.contains("resp.dragged()");
                if unfiltered || canvas_start {
                    offenders.push(format!("{file}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "a handle that any button drags; make it with motion::handle, or start the canvas's drag with drag_started_by(Primary):\n{}",
            offenders.join("\n")
        );
    }

    /// Reverse zoom must affect mouse drags as well as the wheel (#10354).
    #[test]
    fn drag_zoom_respects_reverse_on_every_canvas() {
        use crate::prefs::NAV_PRESETS;
        use egui::{Event, Modifiers, PointerButton, pos2, vec2};
        use serde_json::json;

        let mut bindings = Vec::new();
        for preset in NAV_PRESETS {
            for binding in preset.bindings.iter().filter(|binding| binding.mode == super::NavMode::Zoom) {
                let button = binding.button.pointer().expect("a preset binds a button egui reports");
                let keys = binding.keys;
                let mods = Modifiers { shift: keys.shift, ctrl: keys.ctrl, command: keys.ctrl, alt: keys.alt, ..Default::default() };
                bindings.push((preset.id, button, mods, false));
            }
        }
        // The navigation bar's Zoom tool also uses the shared drag handler.
        for preset in ["fusion", "creo"] {
            bindings.push((preset, PointerButton::Primary, Modifiers::NONE, true));
        }
        for (preset, button, mods, tool) in bindings {
            for caps in [super::NavCaps::MODEL, super::NavCaps { orbit: false, pick: false }] {
                for perspective in [false, true] {
                    for reverse in [false, true] {
                        for dy in [-80.0, 80.0] {
                            let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
                            crate::prefs::set(&mut app, &json!({"nav":preset, "zoom_reverse":reverse, "zoom_stop_at_model":false})).unwrap();
                            app.ui.perspective = perspective;
                            app.cam.fov = if perspective { 45.0_f64.to_radians() } else { 0.0 };
                            if tool {
                                app.run("view.tool", json!({"tool":"zoom"})).unwrap();
                            }
                            let before = app.cam;
                            let ctx = crate::fonts::test_context();
                            let mut frame = |mut events: Vec<Event>| {
                                events.insert(0, Event::ModifiersChanged(mods));
                                let raw = egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                                    focused: true,
                                    events,
                                    ..Default::default()
                                };
                                let mut out = ctx.run_ui(raw, |ui| {
                                    let rect = ui.max_rect();
                                    let resp = ui.interact(rect, ui.scope_id().with("drag-zoom"), egui::Sense::click_and_drag());
                                    super::handle(&mut app, ui, rect, &resp, caps);
                                });
                                out.textures_delta.clear();
                            };
                            let from = pos2(200.0, 300.0);
                            let horizontal = preset == "maya" && !tool;
                            let to = from + if horizontal { vec2(dy, 0.0) } else { vec2(0.0, dy) };
                            frame(vec![Event::PointerMoved(from)]);
                            frame(vec![Event::PointerButton { pos: from, button, pressed: true, modifiers: mods }]);
                            frame(vec![Event::PointerMoved(to)]);
                            frame(vec![Event::PointerButton { pos: to, button, pressed: false, modifiers: mods }]);
                            frame(Vec::new());
                            assert!(app.cam.is_valid());
                            assert_ne!(app.cam.distance, before.distance, "the drag must zoom");
                            // Creo zooms in on a downward drag by default; the preference reverses that too.
                            let default_zooms_out = if preset == "creo" || horizontal { dy < 0.0 } else { dy > 0.0 };
                            assert_eq!(
                                app.cam.distance > before.distance,
                                default_zooms_out != reverse,
                                "{preset} {button:?}, tool={tool}, {caps:?}, perspective={perspective}, reverse={reverse}, dy={dy}"
                            );
                            assert_eq!(app.cam.target, before.target, "drag zoom keeps the view centre");
                            assert_eq!((app.cam.yaw, app.cam.pitch, app.cam.roll, app.cam.fov), (before.yaw, before.pitch, before.roll, before.fov));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wheel_zoom_speed_scales_each_step_on_every_canvas() {
        use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, pos2, vec2};
        use serde_json::json;

        for caps in [super::NavCaps::MODEL, super::NavCaps::RENDER, super::NavCaps { orbit: false, pick: false }] {
            for speed in [None, Some(0.25), Some(1.0), Some(4.0)] {
                for reverse in [false, true] {
                    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
                    crate::prefs::set(&mut app, &json!({"smooth_wheel_zoom":false, "zoom_to_cursor":false, "zoom_reverse":reverse})).unwrap();
                    if let Some(speed) = speed {
                        crate::prefs::set(&mut app, &json!({"wheel_zoom_speed":speed})).unwrap();
                    }
                    let ctx = crate::fonts::test_context();
                    let mut frame = |events| {
                        let raw = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                            focused: true,
                            events,
                            ..Default::default()
                        };
                        let mut out = ctx.run_ui(raw, |ui| {
                            let rect = ui.max_rect();
                            let resp = ui.interact(rect, ui.scope_id().with("wheel-speed"), egui::Sense::click_and_drag());
                            super::handle(&mut app, ui, rect, &resp, caps);
                        });
                        out.textures_delta.clear();
                    };
                    frame(vec![Event::PointerMoved(pos2(200.0, 300.0))]);
                    frame(vec![Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: MouseWheelUnit::Point,
                        delta: vec2(0.0, 40.0),
                        modifiers: Modifiers::NONE,
                        phase: TouchPhase::Move,
                    }]);
                    let expected = (-40.0_f64 * 0.0015 * speed.unwrap_or(1.0) * if reverse { -1.0 } else { 1.0 }).det_exp();
                    let default_distance = super::Camera::default().distance;
                    assert!((app.cam.distance / default_distance - expected).abs() < 1e-6, "{caps:?}, {speed:?}, reverse={reverse}");
                }
            }
        }
    }

    #[test]
    fn wheel_zoom_speed_persists_defaults_and_rejects_invalid_values() {
        use serde_json::json;
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let old = crate::prefs::lenient(&json!({"zoom_reverse":true}));
        assert_eq!(serde_json::to_value(old).unwrap()["wheel_zoom_speed"], 1.0);
        crate::prefs::control(&mut app, &json!({"open":"Navigation", "wheel_zoom_speed":2.5, "button":"apply"})).unwrap();
        let saved = serde_json::to_value(&app.preferences).unwrap();
        assert_eq!(serde_json::to_value(crate::prefs::lenient(&saved)).unwrap()["wheel_zoom_speed"], 2.5);
        for invalid in [0.0, 0.24, 4.01, 1e30] {
            assert!(crate::prefs::set(&mut app, &json!({"wheel_zoom_speed":invalid})).is_err());
            let loaded = crate::prefs::lenient(&json!({"wheel_zoom_speed":invalid, "zoom_reverse":true}));
            assert_eq!(serde_json::to_value(&loaded).unwrap()["wheel_zoom_speed"], 1.0);
            assert!(loaded.navigation.zoom_reverse);
        }
        crate::prefs::control(&mut app, &json!({"button":"defaults"})).unwrap();
        assert_eq!(serde_json::to_value(&app.preferences).unwrap()["wheel_zoom_speed"], 1.0);
        crate::prefs::control(&mut app, &json!({"button":"cancel"})).unwrap();
        assert_eq!(serde_json::to_value(&app.preferences).unwrap()["wheel_zoom_speed"], 2.5);
    }

    #[test]
    fn wheel_zoom_speed_does_not_change_3d_mouse_zoom() {
        use crate::space_mouse::{DeviceMotion, Motion};
        let mut distances = Vec::new();
        for speed in [0.25, 1.0, 4.0] {
            let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            crate::prefs::set(&mut app, &serde_json::json!({"wheel_zoom_speed":speed})).unwrap();
            let before = app.cam.distance;
            app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0, 1.0, 0.0], rotation: [0.0; 3] }, seconds: 0.05 });
            super::device(&mut app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)), super::NavCaps::MODEL);
            assert!(app.cam.distance < before);
            distances.push(app.cam.distance);
        }
        assert!(distances.windows(2).all(|pair| pair[0] == pair[1]));
    }

    /// Continuous orbit turns about what Orbit around names (#1044): around the cursor, the model
    /// point in the middle of the view stays still on screen for the whole spin, even when the
    /// view's centre has been left far behind the model; around the view's centre, the model the
    /// view shows, which keeps its place on screen while the view's centre follows it (#17815).
    #[test]
    fn continuous_orbit_turns_about_the_orbit_around_point() {
        use crate::prefs::OrbitAround;
        for fov in [0.0, 0.6] {
            for around in [OrbitAround::Cursor, OrbitAround::Origin, OrbitAround::ViewCentre] {
                let mut s = solidcraft_engine_app::session();
                s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
                let mut app = crate::SolveApp::new(s, crate::Services::default());
                app.preferences.navigation.orbit_around = around;
                app.cam.fov = fov;
                let ctx = crate::fonts::test_context();
                let mut time = 0.0;
                let mut frame = |app: &mut crate::SolveApp| {
                    time += 1.0 / 60.0;
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                        time: Some(time),
                        focused: true,
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        let rect = ui.max_rect();
                        app.viewport.rect = Some(rect);
                        let resp = ui.interact(rect, ui.scope_id().with("spin"), egui::Sense::click_and_drag());
                        super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
                    });
                    out.textures_delta.clear();
                };
                frame(&mut app);
                app.fit_view();
                // Earlier cursor orbits leave the view's centre far behind the model, which still
                // shows in the middle of the view.
                let back = app.cam.basis().2;
                app.cam.target -= back * 300.0;
                app.cam.distance += 300.0;
                let rect = app.viewport.rect.unwrap();
                let held = match around {
                    OrbitAround::Cursor => crate::prefs::pivot_under(&app, &super::projection(&app, rect), rect.center()),
                    OrbitAround::Origin => super::Vec3::ZERO,
                    // The view turns about the model the view shows (#17815).
                    OrbitAround::ViewCentre => super::view_middle(&app, rect).unwrap_or(app.cam.target),
                };
                let start = super::projection(&app, rect).to_screen(held).unwrap();
                let (yaw, target) = (app.cam.yaw, app.cam.target);
                app.viewport.spin = true;
                for i in 0..90 {
                    frame(&mut app);
                    assert!(app.viewport.spin, "{around:?}: nothing stopped the spin");
                    let now = super::projection(&app, rect).to_screen(held).unwrap();
                    assert!(now.distance(start) < 0.5, "fov {fov} {around:?}, frame {i}: the held point moved {start:?} -> {now:?}");
                }
                assert!((app.cam.yaw - yaw).abs() > 0.1, "{around:?}: the view turned");
                match around {
                    OrbitAround::Cursor => {
                        assert_eq!(app.viewport.spin_pivot, Some(held), "the point is chosen once");
                        let middle = crate::prefs::pivot_under(&app, &super::projection(&app, rect), rect.center());
                        assert!(middle.dist(held) < 30.0, "fov {fov}: the model is still in the middle: {middle:?} vs {held:?}");
                    }
                    OrbitAround::ViewCentre => {
                        // The pivot is chosen once and the view's centre follows the model it turns
                        // about: the target is the centre of the projection, and the model keeps
                        // its place on screen (#17815).
                        assert_eq!(app.viewport.spin_pivot, Some(held), "the point is chosen once");
                        assert!(app.cam.target.dist(target) > 1e-6, "the view's centre follows the model");
                    }
                    OrbitAround::Origin => assert!(app.viewport.spin_pivot.is_none()),
                }
                app.viewport.spin = false;
                frame(&mut app);
                assert!(app.viewport.spin_pivot.is_none(), "a stopped spin forgets its point");
            }
        }
    }

    /// A flat page (orbit off) pans and zooms with the same bindings and never turns the view.
    #[test]
    fn flat_pages_pan_and_zoom_with_the_same_bindings_but_never_orbit() {
        use egui::{Event, Modifiers, PointerButton, pos2, vec2};
        let flat = super::NavCaps { orbit: false, pick: false };
        for preset in crate::prefs::NAV_PRESETS.iter().map(|p| p.id) {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
            let mut app = crate::SolveApp::new(s, crate::Services::default());
            app.preferences.navigation.nav = preset.into();
            // A flat dialog can receive camera input while a drawing tab is active.
            app.ui.tab = "DRAWING LAYOUT".into();
            app.viewport.spin = true;
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            let mut frame = |app: &mut crate::SolveApp, mods: Modifiers, events: Vec<Event>| {
                time += 1.0 / 60.0;
                let events = std::iter::once(Event::ModifiersChanged(mods)).chain(events).collect();
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    let rect = ui.max_rect();
                    app.viewport.rect = Some(rect);
                    let resp = ui.interact(rect, ui.scope_id().with("flat"), egui::Sense::click_and_drag());
                    super::handle(app, ui, rect, &resp, flat);
                });
                out.textures_delta.clear();
            };
            frame(&mut app, Modifiers::NONE, vec![]);
            assert!(!app.viewport.spin, "{preset}: continuous orbit stops on a flat page");
            let mut panned = false;
            let at = pos2(200.0, 300.0);
            for button in [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary] {
                for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
                    let before = app.cam;
                    frame(&mut app, mods, vec![Event::PointerMoved(at)]);
                    frame(&mut app, mods, vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }]);
                    for k in 1..5 {
                        frame(&mut app, mods, vec![Event::PointerMoved(at + vec2(12.0, 7.0) * k as f32)]);
                    }
                    frame(&mut app, mods, vec![Event::PointerButton { pos: at + vec2(48.0, 28.0), button, pressed: false, modifiers: mods }]);
                    frame(&mut app, Modifiers::NONE, vec![]);
                    assert_eq!((app.cam.yaw, app.cam.pitch), (before.yaw, before.pitch), "{preset}: {button:?} with {mods:?} turned a flat page");
                    if preset == "solidworks" && button == PointerButton::Middle && mods == Modifiers::NONE {
                        assert_eq!(app.cam.target, before.target, "a flat dialog does not inherit the sheet's middle pan");
                    }
                    panned |= app.cam.target != before.target;
                }
            }
            assert!(panned, "{preset}: some binding pans");
            frame(&mut app, Modifiers::NONE, vec![Event::PointerMoved(at)]);
            for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
                let before = app.cam;
                for phase in [egui::TouchPhase::Start, egui::TouchPhase::Move, egui::TouchPhase::End] {
                    frame(
                        &mut app,
                        modifiers,
                        vec![Event::MouseWheel {
                            source: egui::MouseWheelSource::Unknown,
                            unit: egui::MouseWheelUnit::Point,
                            delta: vec2(20.0, -10.0),
                            modifiers,
                            phase,
                        }],
                    );
                }
                assert_eq!(app.cam.back(), before.back(), "{preset}: trackpad turned a flat page");
                if preset == "fusion" && modifiers.shift {
                    assert_eq!(app.cam, before, "orbit gestures must do nothing on a flat page");
                }
            }
            let before = app.cam;
            let wheel = Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 3.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            };
            frame(&mut app, Modifiers::NONE, vec![Event::PointerMoved(at), wheel]);
            for _ in 0..20 {
                frame(&mut app, Modifiers::NONE, vec![]);
            }
            assert_ne!(app.cam.distance, before.distance, "{preset}: the wheel zooms");
        }
    }

    /// A zoom-modified wheel must reach the camera even though the ordinary wheel path skips it.
    #[test]
    fn native_ctrl_wheel_pinch_zooms_the_view() {
        use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, pos2, vec2};
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        let at = pos2(200.0, 300.0);
        let mut frame = |app: &mut crate::SolveApp, events: Vec<Event>| {
            time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let resp = ui.interact(rect, ui.scope_id().with("native-pinch"), egui::Sense::click_and_drag());
                super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
            });
            out.textures_delta.clear();
        };
        frame(&mut app, vec![Event::PointerMoved(at)]);
        let before = app.cam;
        frame(
            &mut app,
            vec![
                Event::ModifiersChanged(Modifiers::CTRL),
                Event::PointerMoved(at),
                Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, 50.0),
                    modifiers: Modifiers::CTRL,
                    phase: TouchPhase::Move,
                },
            ],
        );
        assert!(app.cam.distance < before.distance, "a positive Ctrl+wheel pinch zooms in: {} -> {}", before.distance, app.cam.distance);
        // Pinch uses egui's zoom speed; the unmodified wheel still uses the wheel path.
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        let mut plain = crate::SolveApp::new(s, crate::Services::default());
        frame(&mut plain, vec![Event::PointerMoved(at)]);
        let plain_before = plain.cam;
        frame(
            &mut plain,
            vec![
                Event::PointerMoved(at),
                Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, 50.0),
                    modifiers: Modifiers::NONE,
                    phase: TouchPhase::Move,
                },
            ],
        );
        let pinched = before.distance / app.cam.distance;
        let expected = (0.005f64 * 50.0).det_exp();
        assert!((pinched / expected - 1.0).abs() < 0.02, "the pinch factor is exp(scroll_zoom_speed * delta) = {expected:.3}x, got {pinched:.3}x");
        let wheeled = plain_before.distance / plain.cam.distance;
        assert!(wheeled > 1.0, "the bare wheel still zooms in on its own path: {wheeled:.3}x");
    }

    #[test]
    fn ctrl_wheel_replay_zooms_once_in_the_viewport() {
        use serde_json::json;
        for preset in ["fusion", "touchpad"] {
            for smooth in [false, true] {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.nav = preset.into();
                h.app.preferences.navigation.smooth_wheel_zoom = smooth;
                h.app.preferences.navigation.zoom_to_cursor = false;
                h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
                h.step(&json!({"call":"ui.camera", "params":{"target":[20,15,10],"distance":100}})).unwrap();
                let at = h.app.viewport.rect.unwrap().center();
                let before = h.app.cam;
                if preset == "fusion" && !smooth {
                    h.step(&json!({"shot":"initial"})).unwrap();
                }
                h.step(&json!({"call":"ui.scroll", "params":{"x":at.x,"y":at.y,"delta":80,"ctrl":true}})).unwrap();
                if preset == "fusion" && !smooth {
                    h.step(&json!({"shot":"pinch-result"})).unwrap();
                }
                let after = h.app.cam;
                let expected = before.distance * (-0.4f64).det_exp();
                assert!(
                    (after.distance - expected).abs() < 1e-5,
                    "{preset}, smooth={smooth}: {} -> {}, expected {expected}",
                    before.distance,
                    after.distance
                );
                assert_eq!(after.target, before.target, "a centred pinch must not pan");
                assert_eq!(after.back(), before.back(), "a pinch must not orbit");
                h.frames(90);
                assert_eq!(h.app.cam, after, "a pinch must not replay egui's smoothing tail");
                h.step(&json!({"call":"ui.scroll", "params":{"x":at.x,"y":at.y,"delta":-80,"ctrl":true}})).unwrap();
                assert!((h.app.cam.distance - before.distance).abs() < 1e-5, "the opposite pinch restores the scale");
                let restored = h.app.cam;
                h.step(&json!({"call":"ui.scroll", "params":{"x":-20,"y":-20,"delta":80,"ctrl":true}})).unwrap();
                assert_eq!(h.app.cam, restored, "a pinch outside the viewport must not zoom it");
            }
        }
    }

    #[test]
    fn pinch_factor_ignores_wheel_phase_markers() {
        for phase in [egui::TouchPhase::Start, egui::TouchPhase::End, egui::TouchPhase::Cancel] {
            let mut input = egui::InputState::default();
            input.events = vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 40.0),
                modifiers: egui::Modifiers::CTRL,
                phase,
            }];
            assert_eq!(super::pinch_factor(&input, egui::InputOptions::default(), 600.0, None), 1.0, "{phase:?} is a gesture boundary, not movement");
        }
    }

    #[test]
    fn space_pan_wins_over_shift_drag_on_a_form() {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", serde_json::json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        app.preferences.forms_exact_face_picking = true;
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let modifiers = egui::Modifiers::SHIFT;
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            focused: true,
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton { pos: rect.center(), button: egui::PointerButton::Primary, pressed: true, modifiers },
                egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers },
            ],
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            assert!(ui.input(|i| i.key_down(egui::Key::Space) && i.pointer.primary_down() && i.modifiers.shift));
            let rect = ui.max_rect();
            app.viewport.rect = Some(rect);
            assert!(crate::forms_prototype::owns_pointer(&app, &super::projection(&app, rect), rect.center()));
            let response = ui.interact(rect, ui.scope_id().with("forms_space_pan"), egui::Sense::click_and_drag());
            let input = super::handle(&mut app, ui, rect, &response, super::NavCaps::MODEL);
            assert_eq!(input.primary_nav, Some(super::NavMode::Pan));
        });
        out.textures_delta.clear();
    }

    #[test]
    fn openscad_orbit_keeps_ownership_when_shift_moves_over_a_form() {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", serde_json::json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        app.preferences.navigation.nav = crate::prefs::OPENSCAD_NAV.into();
        app.cam.distance *= 3.0;
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let empty = egui::pos2(85.0, 70.0);
        let mut frame = |events, expect_form, expected_nav| {
            let raw = egui::RawInput { screen_rect: Some(rect), focused: true, events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let response = ui.interact(rect, ui.scope_id().with("forms_orbit"), egui::Sense::click_and_drag());
                if let Some(expect_form) = expect_form {
                    let point = ui.input(|i| i.pointer.hover_pos()).unwrap();
                    assert_eq!(crate::forms_prototype::owns_pointer(&app, &super::projection(&app, rect), point), expect_form);
                }
                let input = super::handle(&mut app, ui, rect, &response, super::NavCaps::MODEL);
                assert_eq!(input.primary_nav, expected_nav);
            });
            out.textures_delta.clear();
        };
        frame(vec![egui::Event::PointerMoved(empty)], None, None);
        frame(
            vec![egui::Event::PointerButton { pos: empty, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
            Some(false),
            Some(super::NavMode::Orbit),
        );
        frame(
            vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT), egui::Event::PointerMoved(rect.center())],
            Some(true),
            Some(super::NavMode::Orbit),
        );
    }

    /// The pinch factor reads native Ctrl+wheel pinches in every wheel unit, scaled the way egui
    /// scales them, and leaves wheels without the zoom modifier to [`immediate_wheel`].
    #[test]
    fn pinch_factor_reads_native_ctrl_wheel_in_every_unit() {
        use egui::{Event, Modifiers, MouseWheelUnit, TouchPhase, vec2};
        let options = egui::InputOptions::default();
        let factor = |events: Vec<Event>| {
            let mut input = egui::InputState::default();
            input.events = events;
            super::pinch_factor(&input, options, 600.0, None)
        };
        let wheel =
            |unit, delta, modifiers| Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit, delta, modifiers, phase: TouchPhase::Move };
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let point = factor(vec![wheel(MouseWheelUnit::Point, vec2(0.0, 40.0), Modifiers::CTRL)]);
        assert!(close(point, (options.scroll_zoom_speed * 40.0).det_exp()), "point pinch {point}");
        let line = factor(vec![wheel(MouseWheelUnit::Line, vec2(0.0, 1.0), Modifiers::CTRL)]);
        assert!(close(line, (options.scroll_zoom_speed * options.line_scroll_speed).det_exp()), "line pinch {line}");
        let page = factor(vec![wheel(MouseWheelUnit::Page, vec2(0.0, 0.5), Modifiers::CTRL)]);
        assert!(close(page, (options.scroll_zoom_speed * 300.0).det_exp()), "page pinch {page}");
        assert_eq!(factor(vec![wheel(MouseWheelUnit::Point, vec2(0.0, 40.0), Modifiers::NONE)]), 1.0, "a bare wheel belongs to the scroll path");
        assert_eq!(factor(vec![Event::Zoom(1.25)]), 1.25);
        let both = factor(vec![Event::Zoom(1.25), wheel(MouseWheelUnit::Point, vec2(0.0, 40.0), Modifiers::CTRL)]);
        assert!(close(both, 1.25 * (options.scroll_zoom_speed * 40.0).det_exp()), "zoom events and pinch wheel combine {both}");
    }

    /// The 3D mouse pans and zooms a flat page with the cap and never turns it, as the mouse
    /// does there; pages that orbit turn with it (#1336).
    #[test]
    fn the_3d_mouse_pans_and_zooms_a_flat_page_but_never_turns_it() {
        use crate::space_mouse::{DeviceMotion, Motion};
        let every_axis = DeviceMotion { motion: Motion { translation: [1.0, 1.0, 1.0], rotation: [1.0, 1.0, 1.0] }, seconds: 0.05 };
        let flat = super::NavCaps { orbit: false, pick: false };
        for (caps, turns) in [(flat, false), (super::NavCaps::MODEL, true), (super::NavCaps::RENDER, true)] {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
            let mut app = crate::SolveApp::new(s, crate::Services::default());
            let ctx = crate::fonts::test_context();
            let before = app.cam;
            app.viewport.device_motion = Some(every_axis);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                time: Some(0.0),
                focused: true,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let resp = ui.interact(rect, ui.scope_id().with("page"), egui::Sense::click_and_drag());
                super::handle(&mut app, ui, rect, &resp, caps);
            });
            out.textures_delta.clear();
            assert!(app.viewport.device_motion.is_none(), "{caps:?}: the page takes the motion");
            assert_ne!(app.cam.target, before.target, "{caps:?}: the cap pans");
            assert!(app.cam.distance < before.distance, "{caps:?}: the cap zooms");
            let turned = (app.cam.yaw, app.cam.pitch, app.cam.roll) != (before.yaw, before.pitch, before.roll);
            assert_eq!(turned, turns, "{caps:?}: the cap turns the view only where the page orbits");
        }
    }

    /// Past an edge of the view the pointer continues from the opposite edge; well inside, it
    /// stays where it is.
    #[test]
    fn the_cursor_wraps_to_the_opposite_edge() {
        use egui::{Rect, pos2, vec2};
        let view = Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 600.0));
        assert_eq!(super::wrapped(view, pos2(500.0, 300.0)), None);
        assert_eq!(super::wrapped(view, pos2(104.0, 54.0)), None, "on the margin itself");
        assert_eq!(super::wrapped(view, pos2(900.0, 300.0)), Some(pos2(108.0, 300.0)), "right to left");
        assert_eq!(super::wrapped(view, pos2(100.0, 300.0)), Some(pos2(892.0, 300.0)), "left to right");
        assert_eq!(super::wrapped(view, pos2(500.0, 650.0)), Some(pos2(500.0, 58.0)), "bottom to top");
        assert_eq!(super::wrapped(view, pos2(500.0, 40.0)), Some(pos2(500.0, 632.0)), "top to bottom, from outside");
        assert_eq!(super::wrapped(view, pos2(901.0, 651.0)), Some(pos2(109.0, 59.0)), "a corner wraps both ways");
        assert_eq!(super::wrapped(view, pos2(5000.0, 300.0)), Some(pos2(896.0, 300.0)), "far outside lands inside");
        assert_eq!(super::wrapped(view, pos2(f32::NAN, 300.0)), None);
        assert_eq!(super::wrapped(Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0)), pos2(20.0, 5.0)), None, "too small a view");
    }

    /// #22063: with the NX preset, a middle drag orbits, and holding the right button too pans
    /// while the left one zooms, as in NX. Letting the second button go goes back to orbiting, and
    /// the left press of the zoom is navigation, not a pick. Another preset's middle drag keeps its
    /// own mode whatever else is held.
    #[test]
    fn nx_middle_drag_pans_with_the_right_button_and_zooms_with_the_left() {
        use egui::{Event, Modifiers, PointerButton, pos2, vec2};
        let session = || {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
            s
        };
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |app: &mut crate::SolveApp, events: Vec<Event>| {
            time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let resp = ui.interact(rect, ui.scope_id().with("model"), egui::Sense::click_and_drag());
                super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
            });
            out.textures_delta.clear();
        };
        let button = |button, pressed, at| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        // Drags six times by `by` and gives the camera before and after.
        fn drag(
            frame: &mut impl FnMut(&mut crate::SolveApp, Vec<Event>),
            app: &mut crate::SolveApp,
            at: &mut egui::Pos2,
            by: egui::Vec2,
        ) -> (solidcraft_viewport::Camera, solidcraft_viewport::Camera) {
            let before = app.cam;
            for _ in 0..6 {
                *at += by;
                frame(app, vec![Event::PointerMoved(*at)]);
            }
            (before, app.cam)
        }
        let mut app = crate::SolveApp::new(session(), crate::Services::default());
        app.preferences.navigation.choose_preset(crate::prefs::nav_preset("nx"));
        let mut at = pos2(300.0, 300.0);
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!((a.yaw - b.yaw).abs() > 1e-4, "a middle drag orbits");
        // Middle + right: a pan, the view's direction kept.
        frame(&mut app, vec![button(PointerButton::Secondary, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 8.0));
        assert_eq!((a.yaw, a.pitch, a.distance), (b.yaw, b.pitch, b.distance), "middle + right does not orbit or zoom");
        assert!((a.target - b.target).len2() > 1e-12, "middle + right pans");
        frame(&mut app, vec![button(PointerButton::Secondary, false, at)]);
        // Middle + left: a zoom, and no pick.
        frame(&mut app, vec![button(PointerButton::Primary, true, at)]);
        assert_eq!(app.viewport.primary_nav, Some(crate::viewport::NavMode::Zoom), "the left press navigates, it does not select");
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(0.0, 10.0));
        assert_eq!((a.yaw, a.pitch), (b.yaw, b.pitch), "middle + left does not orbit");
        assert!(a != b, "middle + left zooms");
        frame(&mut app, vec![button(PointerButton::Primary, false, at)]);
        // The second button let go: the middle drag orbits again.
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!((a.yaw - b.yaw).abs() > 1e-4, "back to orbiting");
        frame(&mut app, vec![button(PointerButton::Middle, false, at)]);
        assert!(crate::prefs::nav_chord(&app, crate::prefs::NavButton::Right).is_some());

        // Fusion has no chords: its middle drag pans whatever else is held.
        let mut app = crate::SolveApp::new(session(), crate::Services::default());
        app.preferences.navigation.choose_preset(crate::prefs::nav_preset("fusion"));
        assert_eq!(crate::prefs::nav_chord(&app, crate::prefs::NavButton::Left), None);
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        frame(&mut app, vec![button(PointerButton::Primary, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(0.0, 10.0));
        assert_eq!((a.yaw, a.pitch, a.distance), (b.yaw, b.pitch, b.distance), "Fusion's middle drag stays a pan");
        assert!((a.target - b.target).len2() > 1e-12);
    }

    #[test]
    fn catia_a_side_tap_can_share_the_first_frame_with_the_middle_press() {
        use egui::{
            Event, Modifiers,
            PointerButton::{Middle, Primary, Secondary},
            vec2,
        };
        for side in [Primary, Secondary] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
            h.app.preferences.navigation.zoom_stop_at_model = true;
            h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
            h.settle();
            let [x, y] = h.at(&serde_json::json!({"world": [20, 15, 20]})).unwrap();
            let at = egui::pos2(x as f32, y as f32);
            let rect = h.app.viewport.rect.unwrap();
            let proj = super::projection(&h.app, rect);
            let point = crate::viewport::surface_under(&mut h.app, &proj, at).unwrap();
            let button = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
            h.frame_with(vec![Event::PointerMoved(at)]);
            let before = h.app.cam;
            h.frame_with(vec![button(at, Middle, true), button(at, side, true), button(at, side, false)]);
            assert!(h.app.session.selection.is_empty(), "{side:?}: the tap over the box picks nothing");
            let up = at - vec2(0.0, 40.0);
            h.frame_with(vec![Event::PointerMoved(up)]);
            let zoomed = h.app.cam;
            assert!(zoomed.distance < before.distance, "{side:?}: the tap zooms without a prior pan");
            assert_eq!(zoomed.back(), before.back());
            let screen = super::projection(&h.app, rect).to_screen(point).unwrap();
            assert!(screen.distance(at) < 0.1, "zoom holds the middle press at {at:?}, got {screen:?}");
            assert!(h.app.viewport.context_menu.is_none());
            assert!(h.app.session.selection.is_empty());

            // The release and a new middle press can also arrive together.
            h.frame_with(vec![button(up, Middle, false), button(up, Middle, true)]);
            assert_eq!(h.app.cam.target, zoomed.target, "the previous chord does not centre");
            assert!(h.app.viewport.centred_pivot.is_none());
            h.frame_with(vec![Event::PointerMoved(at)]);
            assert_eq!(h.app.cam.distance, zoomed.distance);
            assert_ne!(h.app.cam.target, zoomed.target, "the fresh drag pans");
        }
    }

    #[test]
    fn catia_a_tap_reported_only_in_pointer_moves_zooms_without_a_click() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        use egui::{Event, Modifiers, PointerButton, vec2};
        for (buttons, lost) in [(5, false), (6, false), (6, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
            h.frames(3);
            let at = h.app.viewport.rect.unwrap().center();
            h.frame_with(vec![Event::PointerMoved(at)]);
            h.frame_with(vec![Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE }]);
            let before = h.app.cam;
            let mut input = PointerFrame { lost, ..Default::default() };
            for mask in [buttons, 4] {
                let mut event = PointerEvent::new(Source::Mouse, 1, Phase::Move, at, 0.0);
                event.buttons = mask;
                input.push(event);
            }
            h.frame_with_input(vec![Event::PointerMoved(at)], input);
            assert!(!h.ctx.input(|i| i.pointer.any_click()));
            h.frame_with(vec![Event::PointerMoved(at - vec2(0.0, 40.0))]);
            assert_eq!(h.app.cam.distance < before.distance, !lost, "buttons={buttons}, lost={lost}");
        }
    }

    #[test]
    fn catia_a_two_button_turn_in_one_frame_starts_at_the_middle_press() {
        use egui::{Event, Modifiers, PointerButton, vec2};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        h.frames(3);
        let at = h.app.viewport.rect.unwrap().center();
        let end = at + vec2(30.0, 0.0);
        h.frame_with(vec![Event::PointerMoved(at)]);
        let before = h.app.cam;
        h.frame_with(vec![
            Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerMoved(end),
            Event::PointerButton { pos: end, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
        ]);
        assert_ne!(h.app.cam.back(), before.back(), "the second press must not discard the movement");
    }

    #[test]
    fn catia_a_middle_click_can_start_in_the_chord_release_frame() {
        use egui::{
            Event, Modifiers,
            PointerButton::{Middle, Secondary},
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        h.frames(3);
        let at = h.app.viewport.rect.unwrap().center();
        let press = |button, pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        h.frame_with(vec![Event::PointerMoved(at)]);
        h.frame_with(vec![press(Middle, true), press(Secondary, true), press(Secondary, false)]);
        h.frame_with(vec![press(Middle, false), press(Middle, true)]);
        assert!(h.app.viewport.centred_pivot.is_none(), "a stationary chord does not centre");
        h.frame_with(vec![press(Middle, false)]);
        assert!(h.app.viewport.centred_pivot.is_some(), "the fresh middle click centres");
    }

    /// #14589: with the CATIA preset, a middle drag pans, holding left or right too turns the view,
    /// and letting that button go with the middle one still down zooms (up zooms in) until it is
    /// pressed again. Letting the middle button go ends it: the next middle drag pans. A middle
    /// click brings the point under the pointer to the middle of the view, and the next turn keeps
    /// that point still on screen.
    #[test]
    fn catia_middle_drag_pans_turns_with_a_second_button_and_zooms_once_it_is_let_go() {
        use egui::{Event, Modifiers, PointerButton, pos2, vec2};
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        app.preferences.navigation.look_at_anim = false;
        let ctx = egui::Context::default();
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let mut time = 0.0;
        let mut frame = |app: &mut crate::SolveApp, events: Vec<Event>| {
            time += 1.0 / 60.0;
            let raw = egui::RawInput { screen_rect: Some(view), time: Some(time), focused: true, events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let resp = ui.interact(rect, ui.scope_id().with("model"), egui::Sense::click_and_drag());
                super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
            });
            out.textures_delta.clear();
        };
        let button = |button, pressed, at| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        fn drag(
            frame: &mut impl FnMut(&mut crate::SolveApp, Vec<Event>),
            app: &mut crate::SolveApp,
            at: &mut egui::Pos2,
            by: egui::Vec2,
        ) -> (solidcraft_viewport::Camera, solidcraft_viewport::Camera) {
            let before = app.cam;
            for _ in 0..6 {
                *at += by;
                frame(app, vec![Event::PointerMoved(*at)]);
            }
            (before, app.cam)
        }
        let turned = |a: &solidcraft_viewport::Camera, b: &solidcraft_viewport::Camera| (a.yaw - b.yaw).abs() > 1e-4;
        let mut at = pos2(300.0, 300.0);
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!(!turned(&a, &b) && a.distance == b.distance && (a.target - b.target).len2() > 1e-12, "a middle drag pans");
        // Middle + right held: a turn.
        frame(&mut app, vec![button(PointerButton::Secondary, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!(turned(&a, &b), "middle + right turns the view");
        // The right button let go, the middle one still down: a zoom, in when dragged up.
        frame(&mut app, vec![button(PointerButton::Secondary, false, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(0.0, -10.0));
        assert!(!turned(&a, &b) && b.distance < a.distance, "letting the right button go zooms, dragging up zooms in: {a:?} {b:?}");
        // Pressing a second button again turns again (the left one too), and letting it go zooms.
        frame(&mut app, vec![button(PointerButton::Primary, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!(turned(&a, &b), "middle + left turns the view");
        frame(&mut app, vec![button(PointerButton::Primary, false, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(0.0, 10.0));
        assert!(!turned(&a, &b) && b.distance > a.distance, "letting the left button go zooms, dragging down zooms out");
        // A side tap pressed and let go within one frame is never seen held: it still changes gear to zoom.
        frame(&mut app, vec![button(PointerButton::Middle, false, at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!(!turned(&a, &b) && a.distance == b.distance, "a fresh middle drag pans");
        frame(&mut app, vec![button(PointerButton::Secondary, true, at), button(PointerButton::Secondary, false, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(0.0, -10.0));
        assert!(!turned(&a, &b) && b.distance < a.distance, "a one-frame side tap switches the drag to zoom: {a:?} {b:?}");
        // The middle button let go: the next middle drag pans again.
        frame(&mut app, vec![button(PointerButton::Middle, false, at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        assert!(!turned(&a, &b) && a.distance == b.distance && (a.target - b.target).len2() > 1e-12, "a fresh middle drag pans");
        frame(&mut app, vec![button(PointerButton::Middle, false, at)]);
        assert_eq!(app.viewport.centred_pivot, None, "a middle drag is not a click");
        // A drag that comes back to where it started is still a drag, not a click.
        let start = at;
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        drag(&mut frame, &mut app, &mut at, vec2(12.0, 0.0));
        drag(&mut frame, &mut app, &mut at, vec2(-12.0, 0.0));
        assert_eq!(at, start);
        frame(&mut app, vec![button(PointerButton::Middle, false, at)]);
        assert_eq!(app.viewport.centred_pivot, None, "a middle drag back to its start is not a click");
        // A press whose pointer jumps away on the frame it is let go is not a click either.
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        at += vec2(80.0, 40.0);
        frame(&mut app, vec![Event::PointerMoved(at), button(PointerButton::Middle, false, at)]);
        assert_eq!(app.viewport.centred_pivot, None, "a press that jumped away on its release is not a click");

        // A middle click off the middle of a fresh view: that point comes to the middle of the
        // view...
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        app.preferences.navigation.look_at_anim = false;
        let click = pos2(430.0, 320.0);
        frame(&mut app, vec![Event::PointerMoved(click)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, click)]);
        frame(&mut app, vec![button(PointerButton::Middle, false, click)]);
        let pivot = app.viewport.centred_pivot.expect("a middle click centres the view on a point");
        let middle = super::projection(&app, view).to_screen(pivot).expect("the centred point is in view");
        assert!(middle.distance(view.center()) < 1.0, "the clicked point is now in the middle of the view: {middle:?}");
        // ...and a turn (middle + right) keeps it there, instead of turning about the box's middle.
        let mut at = pos2(200.0, 200.0);
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, at)]);
        frame(&mut app, vec![button(PointerButton::Secondary, true, at)]);
        let (a, b) = drag(&mut frame, &mut app, &mut at, vec2(20.0, 8.0));
        assert!(turned(&a, &b));
        let still = super::projection(&app, view).to_screen(pivot).expect("the centred point is in view");
        assert!(still.distance(middle) < 1.0, "the turn keeps the centred point still: {middle:?} -> {still:?}");
        frame(&mut app, vec![button(PointerButton::Secondary, false, at), button(PointerButton::Middle, false, at)]);
        assert_eq!(app.viewport.centred_pivot, Some(pivot), "a chord press is not a click: the centre stays");
        // A view change lets the centre go.
        app.animate_fit_all();
        assert_eq!(app.viewport.centred_pivot, None, "Fit lets go of the centre");
        // A left click just before a middle click makes no double-click of the two: the middle
        // click still centres...
        for _ in 0..40 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, vec![button(PointerButton::Primary, true, click)]);
        frame(&mut app, vec![button(PointerButton::Primary, false, click)]);
        frame(&mut app, vec![button(PointerButton::Middle, true, click)]);
        frame(&mut app, vec![button(PointerButton::Middle, false, click)]);
        assert!(app.viewport.centred_pivot.is_some(), "a left click then a middle click centres");
        // ...and the immediate Fit lets the centre go too, not only the animated one.
        app.fit_view();
        assert_eq!(app.viewport.centred_pivot, None, "an immediate Fit lets go of the centre");
    }

    /// CATIA (#14589): a side button pressed under the held middle one is the turn's or the zoom's,
    /// so its release neither picks nor opens the context menu, even when the middle button comes
    /// up first. NX keeps its own handling of a left click under the middle button.
    #[test]
    fn catia_chord_buttons_click_nothing_whichever_button_comes_up_first() {
        use egui::{Event, Modifiers, PointerButton::*};
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.settle();
        let [x, y] = h.at(&json!({"world": [20, 15, 20]})).unwrap();
        let at = egui::pos2(x as f32, y as f32);
        let press = |h: &mut crate::scenario::Harness, button, pressed| {
            h.app.synthetic.push(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
            h.frames(2);
        };
        h.app.synthetic.push(Event::PointerMoved(at));
        h.frames(40);
        // Both orders of letting go: the side button first, then the middle one first.
        for preset in ["catia", "nx"] {
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset(preset));
            for middle_first in [false, true] {
                h.app.session.selection.clear();
                press(&mut h, Middle, true);
                press(&mut h, Primary, true);
                let order = if middle_first { [Middle, Primary] } else { [Primary, Middle] };
                for button in order {
                    press(&mut h, button, false);
                }
                h.frames(40);
                let picked = !h.app.session.selection.is_empty();
                if preset == "catia" {
                    assert!(!picked, "CATIA, middle let go first {middle_first}: the left button of a chord picks nothing");
                } else {
                    // NX's chords don't change gear: its clicks go through main's own handling.
                    assert!(!h.app.viewport.left_chord_press, "NX, middle let go first {middle_first}: CATIA's rule stays out");
                }
            }
        }
        h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        for middle_first in [false, true] {
            h.app.viewport.context_menu = None;
            press(&mut h, Middle, true);
            press(&mut h, Secondary, true);
            let order = if middle_first { [Middle, Secondary] } else { [Secondary, Middle] };
            for button in order {
                press(&mut h, button, false);
            }
            h.frames(40);
            assert!(h.app.viewport.context_menu.is_none(), "CATIA, middle let go first {middle_first}: a chord's right button opens no menu");
        }
        // Plain clicks still pick and open the menu.
        h.app.session.selection.clear();
        press(&mut h, Primary, true);
        press(&mut h, Primary, false);
        h.frames(40);
        assert!(!h.app.session.selection.is_empty(), "a plain left click picks the face");
        press(&mut h, Secondary, true);
        press(&mut h, Secondary, false);
        assert!(h.app.viewport.context_menu.is_some(), "a plain right click opens the menu");
    }

    /// CATIA (#14589): each view keeps its own middle-click centre, unless the views' orientations
    /// are linked: then they turn together, about the one point.
    #[test]
    fn catia_centre_is_each_views_own_unless_their_turns_are_linked() {
        use crate::navigation::{centred_pivot, set_centred_pivot};
        use solidcraft_kernel::api::Vec3;
        use solidcraft_views::CameraLinkMode;
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.navigation.choose_preset(crate::prefs::nav_preset("catia"));
        app.preferences.navigation.look_at_anim = false;
        app.run("tab.view.layout", serde_json::json!({"layout":"side_by_side"})).unwrap();
        let shown = app.docs.views.active().id;
        let other = app.docs.views.ids().find(|id| *id != shown).expect("two views side by side");
        let p = Vec3::new(10.0, 0.0, 0.0);
        set_centred_pivot(&mut app, Some(p));
        assert_eq!(centred_pivot(&app), Some(p));
        crate::documents::with_view_look(&mut app, other, |app| {
            assert_eq!(centred_pivot(app), None, "an unlinked view keeps its own centre");
        });
        assert_eq!(centred_pivot(&app), Some(p), "the shown view's centre comes back with it");
        for link in [CameraLinkMode::Orientation, CameraLinkMode::Both] {
            app.docs.views.set_camera_link(link);
            let q = Vec3::new(0.0, 5.0, 0.0);
            crate::documents::with_view_look(&mut app, other, |app| set_centred_pivot(app, Some(q)));
            assert_eq!(centred_pivot(&app), Some(q), "{link:?}: linked views share the centre");
            crate::documents::with_view_look(&mut app, other, |app| app.fit_view());
            assert_eq!(centred_pivot(&app), None, "{link:?}: a Fit in one linked view lets it go for all");
        }
        app.docs.views.set_camera_link(CameraLinkMode::Zoom);
        let r = Vec3::new(0.0, 0.0, 7.0);
        crate::documents::with_view_look(&mut app, other, |app| set_centred_pivot(app, Some(r)));
        assert_eq!(centred_pivot(&app), Some(p), "views that share only their zoom keep their own centres");
    }

    /// An orbit drag that reaches the edge of the view keeps turning round the model: the cursor
    /// moves to the other side, and the frame that reports the jump turns the view only by the
    /// hand's motion. Events from before the move don't ask for a second one. With
    /// `orbit_cursor_wrap` off the cursor is never moved.
    #[test]
    fn an_orbit_drag_at_the_edge_moves_the_cursor_across_and_keeps_turning() {
        use crate::prefs::NavButton;
        use egui::{Event, Modifiers, PointerButton, ViewportCommand, pos2, vec2};
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":40,"width":30,"height":20})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        let (button, mods) = [(PointerButton::Secondary, NavButton::Right), (PointerButton::Middle, NavButton::Middle)]
            .into_iter()
            .flat_map(|b| [Modifiers::NONE, Modifiers::SHIFT].map(move |m| (b, m)))
            .find(|((_, b), m)| crate::prefs::nav_mode(&app, *b, *m) == Some(crate::viewport::NavMode::Orbit))
            .map(|((p, _), m)| (p, m))
            .expect("the default preset orbits with the right or middle button");
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |app: &mut crate::SolveApp, events: Vec<Event>| {
            time += 1.0 / 60.0;
            let events = std::iter::once(Event::ModifiersChanged(mods)).chain(events).collect();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let rect = ui.max_rect();
                app.viewport.rect = Some(rect);
                let resp = ui.interact(rect, ui.scope_id().with("model"), egui::Sense::click_and_drag());
                super::handle(app, ui, rect, &resp, super::NavCaps::MODEL);
            });
            out.textures_delta.clear();
            let commands = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
            commands.into_iter().filter_map(|c| if let ViewportCommand::CursorPosition(p) = c { Some(p) } else { None }).collect::<Vec<_>>()
        };
        let turn = |a: f64, b: f64| (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        let at = pos2(600.0, 300.0);
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }]);
        let mut x = at.x;
        let mut step = 0.0;
        while x < 780.0 {
            x += 20.0;
            let before = app.cam.yaw;
            assert!(frame(&mut app, vec![Event::PointerMoved(pos2(x, 300.0))]).is_empty(), "no move inside the view ({x})");
            step = turn(before, app.cam.yaw);
        }
        assert!(step.abs() > 1e-4, "the drag turns the view");
        // Past the right edge: the cursor goes to the left edge.
        let before = app.cam.yaw;
        assert_eq!(frame(&mut app, vec![Event::PointerMoved(pos2(800.0, 300.0))]), vec![pos2(8.0, 300.0)]);
        assert!((turn(before, app.cam.yaw) - step).abs() < step.abs() * 0.01, "and the view turns on as usual");
        // A move the window had queued before the cursor moved: no second request.
        assert!(frame(&mut app, vec![Event::PointerMoved(pos2(806.0, 300.0))]).is_empty());
        // The pointer reports the jump plus 20 points more of the hand's motion.
        let before = app.cam.yaw;
        assert!(frame(&mut app, vec![Event::PointerMoved(pos2(34.0, 300.0))]).is_empty());
        let after = turn(before, app.cam.yaw);
        assert!((after - step).abs() < step.abs() * 0.01, "the jump doesn't turn the view: {after} vs {step}");
        assert_eq!(app.viewport.cursor_wrap, None);
        let before = app.cam.yaw;
        frame(&mut app, vec![Event::PointerMoved(pos2(54.0, 300.0))]);
        assert!((turn(before, app.cam.yaw) - step).abs() < step.abs() * 0.01, "and keeps turning the same way");
        frame(&mut app, vec![Event::PointerButton { pos: pos2(54.0, 300.0), button, pressed: false, modifiers: mods }]);
        frame(&mut app, vec![]);
        assert_eq!(app.viewport.cursor_wrap, None);
        // With the preference off, the same drag reaches the edge and the cursor stays there.
        app.preferences.navigation.orbit_cursor_wrap = false;
        frame(&mut app, vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }]);
        for x in [620.0, 700.0, 780.0, 800.0, 806.0] {
            assert!(frame(&mut app, vec![Event::PointerMoved(pos2(x, 300.0))]).is_empty(), "no cursor move with wrapping off ({x})");
        }
        assert_eq!(app.viewport.cursor_wrap, None);
    }

    #[test]
    fn maya_alt_drag_on_a_free_part_orbits_with_stroke_rotation_enabled() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let part = h.app.run("component.create", json!({"name": "Free", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.call("ui.prefs", json!({"nav": "maya", "prefer_option_drag_rotation": true}));
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.camera", json!({"target": [0, 0, 0], "distance": 200}));
        h.settle();

        let [x, y] = h.at(&json!({"world": [28, 5, 10]})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(x as f32, y as f32));
        assert!(hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::Face { .. })));
        let camera = h.app.cam.back();
        let placement = h.app.session.occurrence_placement(&[part]).unwrap().world;
        let undo = h.app.session.undo.len();
        h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x + 40.0, "y1": y + 40.0, "alt": true, "steps": 12}));

        assert_ne!(h.app.cam.back(), camera);
        assert_eq!(h.app.session.occurrence_placement(&[part]).unwrap().world, placement);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn maya_right_drag_zooms_horizontally_without_turning_or_editing() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"nav":"maya"}));
        h.settle();
        let before = h.app.cam;
        let at = h.app.viewport.rect.expect("viewport").center();
        let drag = |h: &mut crate::scenario::Harness, dx: f32, dy: f32| {
            h.call("ui.drag", json!({"x0":at.x,"y0":at.y,"x1":at.x+dx,"y1":at.y+dy,"button":"right","alt":true,"steps":20}));
        };
        drag(&mut h, 60.0, 0.0);
        assert!(h.app.cam.distance < before.distance, "Alt+right drag to the right zooms in");
        drag(&mut h, -60.0, 0.0);
        assert!((h.app.cam.distance - before.distance).abs() < 1e-6, "left reverses the zoom");
        drag(&mut h, 0.0, 60.0);
        assert!((h.app.cam.distance - before.distance).abs() < 1e-6, "vertical movement does not zoom");
        assert_eq!(h.app.cam.target, before.target);
        assert_eq!(h.app.cam.back(), before.back());
        assert!(h.app.tool.is_none() && h.app.dialog.is_none());
        assert!(h.app.session.undo.is_empty() && !h.app.session.has_selection());
    }

    #[test]
    fn maya_zoom_axis_keeps_other_presets_and_the_zoom_tool_vertical() {
        use crate::prefs::NAV_PRESETS;
        use crate::viewport::NavMode;
        use serde_json::json;
        for preset in NAV_PRESETS {
            for binding in preset.bindings.iter().filter(|binding| binding.mode == NavMode::Zoom) {
                for horizontal in [false, true] {
                    let mut h = crate::scenario::Harness::new();
                    h.call("ui.prefs", json!({"nav":preset.id,"maya_horizontal_zoom":horizontal}));
                    let at = h.app.viewport.rect.expect("viewport").center();
                    let before = h.app.cam;
                    let button = binding.button.id();
                    let drag = |h: &mut crate::scenario::Harness, dx: f32, dy: f32| {
                        let out = h.call(
                            "ui.drag",
                            json!({"x0":at.x,"y0":at.y,"x1":at.x+dx,"y1":at.y+dy,
                            "button":button,"alt":binding.keys.alt,"ctrl":binding.keys.ctrl,"shift":binding.keys.shift,"steps":20}),
                        );
                        assert_eq!(out["ok"], true, "{out}");
                    };
                    let uses_x = preset.id == "maya" && horizontal;
                    drag(&mut h, 40.0, 0.0);
                    if uses_x {
                        assert!(h.app.cam.distance < before.distance);
                    } else {
                        assert_eq!(h.app.cam.distance, before.distance, "{} ignores horizontal zoom", preset.id);
                    }
                    h.app.cam = before;
                    drag(&mut h, 0.0, 40.0);
                    if uses_x {
                        assert_eq!(h.app.cam.distance, before.distance, "Maya ignores vertical zoom");
                    } else {
                        assert_eq!(h.app.cam.distance < before.distance, preset.reverse_drag_zoom, "{} keeps its vertical direction", preset.id);
                    }
                    assert_eq!(h.app.cam.target, before.target);
                    assert_eq!(h.app.cam.back(), before.back());
                    assert!(h.app.session.undo.is_empty());
                }
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"nav":"maya"}));
        h.app.run("view.tool", json!({"tool":"zoom"})).unwrap();
        h.settle();
        let at = h.app.viewport.rect.expect("viewport").center();
        let before = h.app.cam;
        h.call("ui.drag", json!({"x0":at.x,"y0":at.y,"x1":at.x+40.0,"y1":at.y,"steps":20}));
        assert_eq!(h.app.cam.distance, before.distance, "the fixed Zoom tool ignores horizontal motion");
        h.call("ui.drag", json!({"x0":at.x,"y0":at.y,"x1":at.x,"y1":at.y+40.0,"steps":20}));
        assert!(h.app.cam.distance > before.distance, "the fixed Zoom tool keeps vertical zoom");
    }

    /// Surface anchoring for the cap (a device app's motion included) and drag-zoom is opt-in (#7435), independent of
    /// the wheel preference. Off keeps the old target fixed and lets the eye enter the model.
    #[test]
    fn the_3d_mouse_bridge_and_drag_zoom_hold_the_view_at_the_model() {
        use super::*;
        use crate::space_mouse::{DeviceMotion, Motion};
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        // The eye stops at the model only in perspective: an orthographic zoom keeps the depth, so its eye
        // never approaches the model (#16601). The held point stays under the press in both.
        let outside = |cam: &Camera| {
            let e = cam.eye();
            e.x.abs() > 20.0 - 1e-6 || e.y.abs() > 20.0 - 1e-6 || e.z.abs() > 20.0 - 1e-6
        };
        for (stop_at_model, to_cursor) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
            h.app.preferences.navigation.zoom_to_cursor = to_cursor;
            h.app.preferences.navigation.zoom_stop_at_model = stop_at_model;
            h.settle();
            // The iso view looks straight at the box, as the report's sample does.
            h.app.cam = Camera::default();
            for _ in 0..60 {
                h.app.viewport.device_motion =
                    Some(DeviceMotion { motion: Motion { translation: [0.0, 1.0, 0.0], rotation: [0.0; 3] }, seconds: 0.1 });
                device(&mut h.app, rect, NavCaps::MODEL);
            }
            assert_eq!(
                outside(&h.app.cam),
                stop_at_model && h.app.perspective_view(),
                "stop={stop_at_model} cursor={to_cursor}: eye {:?}",
                h.app.cam.eye()
            );
            if !stop_at_model {
                assert_eq!(h.app.cam.target, Camera::default().target, "legacy zoom keeps the target fixed");
            }
            if to_cursor {
                h.step(&json!({"shot": if stop_at_model { "model-zoom-enabled" } else { "model-zoom-default" }})).unwrap();
            }
        }
        // Drag-zoom: the "Zoom" navigation tool holds the model point where the drag started, so
        // that point stays under the press while the pointer moves away from it.
        for (stop_at_model, to_cursor) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
            h.app.preferences.navigation.zoom_to_cursor = to_cursor;
            h.app.preferences.navigation.zoom_stop_at_model = stop_at_model;
            h.app.run("view.tool", json!({"tool": "zoom"})).unwrap();
            h.settle();
            h.app.cam = Camera::default();
            let rect = h.app.viewport.rect.expect("the viewport");
            let at = projection(&h.app, rect).to_screen(Vec3::new(10.0, 0.0, 10.0)).expect("the box on screen");
            let held = model_zoom_anchor(&mut h.app, rect, Some(at), true);
            assert_eq!(held.is_some(), stop_at_model);
            assert_eq!(zoom_anchor(&mut h.app, rect, Some(at), true).is_some(), to_cursor, "wheel anchoring stays independent");
            for _ in 0..12 {
                h.call("ui.drag", json!({"x0": at.x, "y0": at.y, "x1": at.x, "y1": at.y - 160.0, "steps": 40}));
            }
            assert_eq!(
                outside(&h.app.cam),
                stop_at_model && h.app.perspective_view(),
                "drag stop={stop_at_model} cursor={to_cursor}: eye {:?}",
                h.app.cam.eye()
            );
            if !stop_at_model {
                assert_eq!(h.app.cam.target, Camera::default().target, "legacy drag-zoom keeps the target fixed");
            }
            if let Some(held) = held {
                let now = projection(&h.app, rect).to_screen(held).expect("the held point on screen");
                assert!((now - at).length() < 1.0, "the pressed point moved from {at:?} to {now:?}");
            }
        }
    }

    /// The 3D mouse turns the view around the model in the middle of the view, so that point stays
    /// put on screen, when Traced orbit is enabled. With Classic (the default), it
    /// turns around the view's centre and the point swings away.
    #[test]
    fn the_3d_mouse_turns_around_the_model_in_the_middle_of_the_view() {
        use super::*;
        use crate::space_mouse::{DeviceMotion, Motion};
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for free in [false, true] {
            for model_pivot in [false, true] {
                let mut h = crate::scenario::Harness::new();
                h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
                h.app.preferences.space_mouse_model_pivot = model_pivot;
                h.app.preferences.navigation.free_orbit = free;
                h.settle();
                // Looking at the box from far away, so the view's centre is well behind the face.
                h.app.cam = Camera { distance: 400.0, ..Camera::default() };
                let held = crate::prefs::pivot_under(&h.app, &projection(&h.app, rect), rect.center());
                for _ in 0..10 {
                    h.app.viewport.device_motion =
                        Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
                    device(&mut h.app, rect, NavCaps::MODEL);
                }
                let now = projection(&h.app, rect).to_screen(held).expect("the held point on screen");
                let still = (now - rect.center()).length() < 1.0;
                assert_eq!(still, model_pivot, "free={free} model_pivot={model_pivot}: the middle point moved to {now:?}");
                // Panning while it turns brings other parts of the model to the middle; the turn
                // keeps the point it started with until the cap is back at rest.
                for _ in 0..10 {
                    h.app.viewport.device_motion =
                        Some(DeviceMotion { motion: Motion { translation: [0.5, 0.0, 0.0], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
                    device(&mut h.app, rect, NavCaps::MODEL);
                }
                assert_eq!(h.app.viewport.device_pivot, model_pivot.then_some(held), "free={free}: the turn kept its point");
            }
        }
    }

    /// Orbit around the selection: with a body selected, a mouse orbit drag, a trackpad twist and
    /// the 3D mouse keep the middle of that body still on screen. Off, or with nothing selected,
    /// the view turns about the Orbit around point (here the view's centre) and the body swings.
    #[test]
    fn orbit_around_the_selection_holds_the_selected_body_still() {
        use super::*;
        use crate::space_mouse::{DeviceMotion, Motion};
        use solidcraft_engine::Sel;
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        for (on, select) in [(false, true), (true, false), (true, true)] {
            let held = |h: &crate::scenario::Harness| {
                let rect = h.app.viewport.rect.expect("the viewport");
                projection(&h.app, rect).to_screen(Vec3::new(70.0, 10.0, 10.0)).expect("the selected box on screen")
            };
            let setup = || {
                let mut h = crate::scenario::Harness::new();
                h.app.preferences.navigation.orbit_around = crate::prefs::OrbitAround::ViewCentre;
                h.app.preferences.navigation.orbit_around_selection = on;
                h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
                h.app.run("solid.box", json!({"corner": [60, 0, 0], "length": 20, "width": 20, "height": 20, "operation": "new"})).unwrap();
                h.app.fit_view();
                h.frames(2);
                let name = h.app.session.model.state().bodies.last().map(|b| b.name.clone()).expect("the second box");
                if select {
                    h.app.session.selection = vec![Sel::Body { name }];
                }
                h
            };
            let holds = on && select;
            // A Shift+middle drag that starts over empty space, away from the selected box.
            let mut h = setup();
            let before = held(&h);
            let at = h.app.viewport.rect.expect("the viewport").center() + vec2(0.0, -150.0);
            let start = h.app.cam;
            let send = |h: &mut crate::scenario::Harness, e: egui::Event| {
                h.app.synthetic.push(e);
                h.frame();
            };
            send(&mut h, egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            send(&mut h, egui::Event::PointerMoved(at));
            send(&mut h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed: true, modifiers: shift });
            for i in 1..=20 {
                send(&mut h, egui::Event::PointerMoved(at + vec2(i as f32 * 6.0, i as f32 * 3.0)));
            }
            assert!((h.app.cam.yaw - start.yaw).abs() > 0.05, "on={on} select={select}: the drag turned the view");
            assert_eq!(held(&h).distance(before) < 1.0, holds, "on={on} select={select}: mouse orbit moved the box {before:?} -> {:?}", held(&h));
            send(&mut h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed: false, modifiers: shift });
            // A trackpad twist.
            let mut h = setup();
            let rect = h.app.viewport.rect.expect("the viewport");
            let before = held(&h);
            twist_turn(&mut h.app, rect, 0.4, Some(rect.center()));
            assert_eq!(held(&h).distance(before) < 1.0, holds, "on={on} select={select}: the twist moved the box");
            // The 3D mouse cap, with the classic (view centre) turn.
            let mut h = setup();
            let before = held(&h);
            for _ in 0..10 {
                h.app.viewport.device_motion =
                    Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
                device(&mut h.app, rect, NavCaps::MODEL);
            }
            assert_eq!(held(&h).distance(before) < 1.0, holds, "on={on} select={select}: the 3D mouse moved the box");
        }
    }

    /// Keep the orbit center: after the selection is cleared, a twist still turns about the middle
    /// of the last selection, and selecting another body moves the point there. Off, clearing the
    /// selection gives the Orbit around point back (here the view's centre) and the body swings.
    #[test]
    fn keep_the_orbit_center_turns_about_the_last_selection_until_another_is_selected() {
        use super::*;
        use solidcraft_engine::Sel;
        for keep in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.navigation.orbit_around = crate::prefs::OrbitAround::ViewCentre;
            h.app.preferences.navigation.orbit_around_selection = true;
            h.app.preferences.navigation.orbit_keep_selection_centre = keep;
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
            h.app.run("solid.box", json!({"corner": [60, 0, 0], "length": 20, "width": 20, "height": 20, "operation": "new"})).unwrap();
            h.app.fit_view();
            h.frames(2);
            let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
            let rect = h.app.viewport.rect.expect("the viewport");
            for (name, middle) in [(names[1].clone(), Vec3::new(70.0, 10.0, 10.0)), (names[0].clone(), Vec3::new(10.0, 10.0, 10.0))] {
                h.app.session.selection = vec![Sel::Body { name }];
                h.frames(2);
                h.app.session.selection.clear();
                h.frames(2);
                let at = |h: &crate::scenario::Harness| projection(&h.app, rect).to_screen(middle).expect("the box on screen");
                let before = at(&h);
                twist_turn(&mut h.app, rect, 0.4, Some(rect.center()));
                assert_eq!(at(&h).distance(before) < 1.0, keep, "keep={keep}: the twist after clearing the selection moved {middle:?}");
            }
        }
    }

    /// With Orbit Classic, the cap turns the view around what Preferences' Orbit around names, as a
    /// drag does: the world origin, or the model point under the pointer when the turn began. That
    /// point stays on screen and is marked; the view's centre, the default, stays unmarked (#10452).
    #[test]
    fn the_3d_mouse_turns_around_the_orbit_around_point() {
        use super::*;
        use crate::prefs::OrbitAround;
        use crate::space_mouse::{DeviceMotion, Motion};
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        for free in [false, true] {
            for around in [OrbitAround::Origin, OrbitAround::Cursor] {
                let mut h = crate::scenario::Harness::new();
                h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
                h.app.preferences.navigation.orbit_around = around;
                h.app.preferences.navigation.free_orbit = free;
                h.settle();
                // The view's centre is off the origin and off the pointer, so a turn around either
                // would swing the other away.
                h.app.cam = Camera { target: Vec3::new(5.0, -7.0, 3.0), distance: 400.0, yaw: 0.4, pitch: 0.3, ..Camera::default() };
                let corner = Vec3::new(-20.0, -20.0, 20.0);
                let at = projection(&h.app, rect).to_screen(corner).expect("the corner on screen");
                h.app.viewport.mouse = Some(at);
                let held = if around == OrbitAround::Origin { Vec3::ZERO } else { crate::prefs::pivot_under(&h.app, &projection(&h.app, rect), at) };
                assert_ne!(held, h.app.cam.target, "the point is off the view's centre");
                let was = projection(&h.app, rect).to_screen(held).expect("the held point on screen");
                for _ in 0..10 {
                    h.app.viewport.device_motion =
                        Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
                    device(&mut h.app, rect, NavCaps::MODEL);
                }
                let now = projection(&h.app, rect).to_screen(held).expect("the held point on screen");
                assert!((now - was).length() < 0.5, "{around:?} free={free}: the held point moved from {was:?} to {now:?}");
                assert_eq!(h.app.viewport.device_pivot, Some(held), "{around:?} free={free}: the held point is marked");
                // Panning while it turns brings other parts of the view under it; the turn keeps
                // the point it began with.
                for _ in 0..10 {
                    h.app.viewport.device_motion =
                        Some(DeviceMotion { motion: Motion { translation: [0.5, 0.0, 0.0], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
                    device(&mut h.app, rect, NavCaps::MODEL);
                }
                assert_eq!(h.app.viewport.device_pivot, Some(held), "{around:?} free={free}: the turn kept its point");
            }
        }
        // The view's centre is what Classic turned around before: unmarked, and the view turns.
        let mut h = crate::scenario::Harness::new();
        h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
        h.settle();
        h.app.cam = Camera { target: Vec3::new(5.0, -7.0, 3.0), distance: 400.0, yaw: 0.4, pitch: 0.3, ..Camera::default() };
        let before = h.app.cam;
        for _ in 0..10 {
            h.app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
            device(&mut h.app, rect, NavCaps::MODEL);
        }
        assert_ne!(h.app.cam, before, "the cap still turns the view");
        assert_eq!(h.app.viewport.device_pivot, None, "the view's centre is unmarked");
    }

    /// Turn the 3D mouse's cap for half a second, with Orbit Classic, and let it go back to rest.
    fn turn_cap(h: &mut crate::scenario::Harness, rect: egui::Rect) {
        use crate::space_mouse::{DeviceMotion, Motion};
        for _ in 0..10 {
            h.app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.5, 0.5, 0.0] }, seconds: 0.05 });
            super::device(&mut h.app, rect, super::NavCaps::MODEL);
        }
        super::device_at_rest(&mut h.app);
    }

    /// A far-off view turned with the part off to one side leaves the camera's target beside the part
    /// in depth, where no pan or zoom brings it back. With the part in the middle of the view again and
    /// the view close, the 3D mouse turns the part in place instead of throwing it out of the view
    /// (#20257). These are the issue's steps.
    #[test]
    fn the_3d_mouse_turns_the_part_in_place_after_a_far_off_turn() {
        use super::*;
        use crate::space_mouse::{DeviceMotion, Motion};
        for perspective in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
            h.app.ui.perspective = perspective;
            h.settle();
            let rect = h.app.viewport.rect.expect("the viewport");
            // Far off, with the part a third of the view to the side of the middle: the side whose turn
            // brings the part nearer than the target, so that a perspective view can come close to it.
            let far = Camera { distance: 8000.0, ..Camera::default() };
            let to = [1.0, -1.0].into_iter().find_map(|side| {
                h.app.cam = far;
                h.app.cam.target = far.basis().0 * (far.half_height() * 0.66 * side);
                let off = h.app.cam.target;
                turn_cap(&mut h, rect);
                assert_eq!(h.app.cam.target, off, "perspective={perspective}: with the part off to one side the view turns about its middle");
                let to = h.app.cam.frame_coords(Vec3::ZERO);
                (to.z > 0.0).then_some(to)
            });
            let to = to.expect("one side comes nearer");
            assert!(to.z > 300.0, "perspective={perspective}: the turn left the target {} behind the part", to.z);
            // The part comes back to the middle of the view, and the view close to it.
            let (right, up, _) = h.app.cam.basis();
            h.app.cam.target += right * to.x + up * to.y;
            h.app.cam.distance = if perspective { to.z + 150.0 } else { 150.0 };
            let before = projection(&h.app, rect).to_screen(Vec3::ZERO).expect("the part on screen");
            assert!(before.distance(rect.center()) < 1.0, "perspective={perspective}: the part is in the middle of the view");
            // A cap that only zooms leaves the target alone.
            let lost = h.app.cam.target;
            h.app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0, 0.1, 0.0], rotation: [0.0; 3] }, seconds: 0.001 });
            device(&mut h.app, rect, NavCaps::MODEL);
            assert_eq!(h.app.cam.target, lost, "perspective={perspective}");
            let start = h.app.cam.back();
            turn_cap(&mut h, rect);
            assert!(h.app.cam.back().dist(start) > 0.2, "perspective={perspective}: the cap turned the view");
            let after = projection(&h.app, rect).to_screen(Vec3::ZERO).expect("the part is still on screen");
            assert!(after.distance(before) < 2.0, "perspective={perspective}: the part moved from {before:?} to {after:?}");
            assert_eq!(h.app.viewport.device_pivot, None, "perspective={perspective}: the view's centre stays unmarked");
        }
    }

    /// One turn of the cap keeps the point it began with. The view's centre is in empty space beside the
    /// part, where a pan put it, and the part swings round it across the middle of the view. There the
    /// target counts as lost, but the turn is already going: the part goes on round instead of snapping
    /// to the middle and spinning in place for the rest of the turn (#32316). Let go and turned again,
    /// the lost target is put right as the new turn begins (#20257).
    #[test]
    fn one_turn_of_the_cap_keeps_its_centre_as_the_part_crosses_the_middle() {
        use super::*;
        use crate::space_mouse::{DeviceMotion, Motion};
        for free in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
            h.app.ui.perspective = false;
            h.app.preferences.navigation.free_orbit = free;
            h.app.preferences.space_mouse_horizon_lock = false;
            h.settle();
            assert_eq!(h.app.preferences.navigation.orbit_around, OrbitAround::ViewCentre, "the default");
            let rect = h.app.viewport.rect.expect("the viewport");
            // Level, so a turn about the up axis sweeps the part straight across the middle of the view.
            let level = Camera { distance: 150.0, pitch: 0.0, roll: 0.0, ..Camera::default() };
            let (right, _, _) = level.basis();
            h.app.cam = Camera { target: right * 60.0, ..level };
            let part = Vec3::ZERO;
            assert!(
                projection(&h.app, rect).to_screen(part).expect("the part on screen").x < rect.center().x - 20.0,
                "free={free}: the part starts off to the left"
            );
            assert_eq!(found_target(&h.app, rect), None, "free={free}: beside the part the target is where the user put it");
            // About 200 degrees in one turn: the part goes behind or in front of the target, then out to the right.
            let mut crossed = false;
            let mut centre = None;
            for _ in 0..70 {
                h.app.viewport.device_motion =
                    Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.0, 0.5, 0.0] }, seconds: 0.05 });
                device(&mut h.app, rect, NavCaps::MODEL);
                let target = *centre.get_or_insert(h.app.cam.target);
                assert_eq!(h.app.cam.target, target, "free={free}: the turn changed its centre part way through");
                crossed |= found_target(&h.app, rect).is_some();
            }
            assert!(crossed, "free={free}: the part crossed the middle of the view, where the target counts as lost");
            let after = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            assert!(
                after.x > rect.center().x + rect.height() * 0.25,
                "free={free}: the part went on round, to {after:?}, not stopping at the middle"
            );
            // At rest, with the part in the middle and the target behind it, a new turn starts about the part.
            device_at_rest(&mut h.app);
            h.app.cam.target = part - h.app.cam.back() * 80.0;
            assert!(found_target(&h.app, rect).is_some(), "free={free}: the part in the middle, the target off it");
            let before = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            turn_cap(&mut h, rect);
            let now = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            assert!(now.distance(before) < 2.0, "free={free}: a new turn turns the part in place, it moved from {before:?} to {now:?}");
        }
    }

    /// A drag on the axis view keeps its centre for the whole drag, in both orbit styles: the part swings
    /// on across the middle of the view instead of snapping there (#32316). A lost target is put right as
    /// the drag begins.
    #[test]
    fn an_axis_view_drag_keeps_its_centre_for_the_whole_drag() {
        use super::*;
        for free in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
            h.app.ui.perspective = false;
            h.app.preferences.navigation.free_orbit = free;
            h.app.preferences.navigation.arcball_orbit = false;
            h.settle();
            let rect = h.app.viewport.rect.expect("the viewport");
            let level = Camera { distance: 150.0, pitch: 0.0, roll: 0.0, ..Camera::default() };
            let (right, _, _) = level.basis();
            let beside = right * 60.0;
            h.app.cam = Camera { target: beside, ..level };
            let part = Vec3::ZERO;
            axis_orbit_begins(&mut h.app, rect);
            assert_eq!(h.app.cam.target, beside, "free={free}: beside the part the target is where the user put it");
            let mut crossed = false;
            for _ in 0..70 {
                orbit_drag(&mut h.app, rect, 6.25, 0.0, None, false, false);
                assert_eq!(h.app.cam.target, beside, "free={free}: the drag changed its centre part way through");
                crossed |= found_target(&h.app, rect).is_some();
            }
            assert!(crossed, "free={free}: the part crossed the middle of the view, where the target counts as lost");
            // A new drag with the part in the middle and the target behind it: the target comes to the part.
            h.app.cam.target = part - h.app.cam.back() * 80.0;
            let before = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            axis_orbit_begins(&mut h.app, rect);
            assert!(h.app.cam.target.dist(part) < 20.0, "free={free}: target {:?}", h.app.cam.target);
            let now = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            assert!(now.distance(before) < 0.1, "free={free}: putting it right moved the part from {before:?} to {now:?}");
        }
    }

    /// Finding a lost target moves nothing on screen: the same picture before and after, in parallel and
    /// perspective views, and a second look finds nothing more to do.
    #[test]
    fn finding_a_lost_target_leaves_the_picture_as_it_is() {
        use super::*;
        for perspective in [false, true] {
            for shift in if perspective { [-3000.0_f64, -400.0, -60.0] } else { [-3000.0, -400.0, 60.0] } {
                let mut h = crate::scenario::Harness::new();
                h.app.session.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, -10]})).unwrap();
                h.app.ui.perspective = perspective;
                h.settle();
                let rect = h.app.viewport.rect.expect("the viewport");
                // The target slides along the line of sight, behind the part or in front of it.
                let back = h.app.cam.back();
                h.app.cam.target = back * shift;
                h.app.cam.distance = if perspective { 150.0 + shift.abs() } else { 150.0 };
                let corners = [Vec3::new(20.0, 15.0, 10.0), Vec3::new(-20.0, 15.0, -10.0), Vec3::new(20.0, -15.0, -10.0)];
                let at = |h: &crate::scenario::Harness| corners.map(|c| projection(&h.app, rect).to_screen(c).expect("on screen"));
                let before = at(&h);
                find_lost_target(&mut h.app, rect);
                assert!(h.app.cam.target.dist(Vec3::ZERO) < 20.0, "perspective={perspective} shift={shift}: target {:?}", h.app.cam.target);
                for (a, b) in before.iter().zip(at(&h)) {
                    assert!(a.distance(b) < 0.1, "perspective={perspective} shift={shift}: {a:?} moved to {b:?}");
                }
                let found = h.app.cam;
                find_lost_target(&mut h.app, rect);
                assert_eq!(h.app.cam, found, "perspective={perspective} shift={shift}: nothing more to find");
            }
        }
    }

    /// Ordinary mouse orbits are as they were before #20257: the camera is left alone, to the bit, while the
    /// view shows the middle of the model (however deep the target), while the target is at the model, and
    /// with the model off to one side of a far-off view.
    #[test]
    fn an_ordinary_view_centre_orbit_leaves_the_camera_target_alone() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        for x in [0, 200] {
            h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 40, "width": 40, "height": 40, "operation": "new"})).unwrap();
        }
        h.app.ui.perspective = false;
        h.app.animate_view("home");
        h.settle();
        let rect = h.app.viewport.rect.expect("the viewport");
        let home = h.app.cam;
        let (right, _, back) = home.basis();
        let middle = crate::viewport::view_bounds(&h.app).center();
        let close = Camera { distance: 60.0, ..home };
        for (name, cam) in [
            ("home", home),
            ("the middle in view, the target far behind", Camera { target: middle - back * 5000.0, ..home }),
            ("close to one box", Camera { target: Vec3::new(20.0, 20.0, 20.0), ..close }),
            ("close to one box's face", Camera { target: Vec3::new(20.0, 0.0, 20.0), ..close }),
            ("far off, the model to one side", Camera { target: middle + right * 3000.0, distance: 9000.0, ..home }),
            ("nothing in view", Camera { target: middle + right * 90000.0, ..home }),
        ] {
            h.app.cam = cam;
            find_lost_view_centre(&mut h.app, rect, None);
            assert_eq!(h.app.cam, cam, "{name}");
        }
        // Between two boxes that are both out of view there is nothing to go back to.
        let between = Camera { target: middle - back * 5000.0, distance: 20.0, ..home };
        h.app.cam = between;
        find_lost_target(&mut h.app, rect);
        assert_eq!(h.app.cam, between, "between two boxes out of view");
        // Other points to turn about never look at the target.
        h.app.cam = Camera { target: Vec3::new(20.0, 20.0, 20.0) - back * 5000.0, ..close };
        for around in [OrbitAround::Origin, OrbitAround::Cursor] {
            h.app.preferences.navigation.orbit_around = around;
            let cam = h.app.cam;
            find_lost_view_centre(&mut h.app, rect, None);
            assert_eq!(h.app.cam, cam, "{around:?}");
        }
    }

    /// The same loss without a 3D mouse: close to one part of a larger design, with the design's middle out
    /// of view and the target far behind, a drag about the view's centre keeps the part in view (#20257).
    #[test]
    fn a_view_centre_drag_keeps_a_close_part_in_view_after_a_far_off_turn() {
        use super::*;
        for snap in [false, true] {
            let mut h = crate::scenario::Harness::new();
            for x in [0, 2000] {
                h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 40, "width": 40, "height": 40, "operation": "new"})).unwrap();
            }
            h.app.ui.perspective = false;
            h.settle();
            assert_eq!(h.app.preferences.navigation.orbit_around, OrbitAround::ViewCentre, "the default");
            let rect = h.app.viewport.rect.expect("the viewport");
            let part = Vec3::new(20.0, 20.0, 20.0);
            h.app.cam = Camera { distance: 150.0, ..Camera::default() };
            h.app.cam.target = part - h.app.cam.back() * 3000.0;
            let before = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            assert!(before.distance(rect.center()) < 1.0);
            let start = h.app.cam;
            for _ in 0..10 {
                orbit_drag(&mut h.app, rect, 12.0, 4.0, None, snap, true);
            }
            assert_ne!(h.app.cam.back(), start.back(), "snap={snap}: the drag turned the view");
            let after = projection(&h.app, rect).to_screen(part).expect("the part on screen");
            // The pivot is the middle of the free view, a little to the side of the window's: the part may go
            // round it, but stays in view. Turned about the lost target it went thousands of points.
            assert!(rect.contains(after), "snap={snap}: the part moved from {before:?} to {after:?}");
        }
    }

    /// While a sketch is edited the cap pans and zooms without turning a square-on view; after the
    /// view is tilted away from the sketch, the cap can turn it again.
    #[test]
    fn the_3d_mouse_turns_a_sketch_only_after_the_view_is_tilted() {
        use crate::space_mouse::{DeviceMotion, Motion};
        use solidcraft_viewport::Camera;
        let mut s = solidcraft_engine_app::session();
        s.execute("sketch.create", &serde_json::json!({"plane": "XY"})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        assert!(app.session.active_sketch.is_some());
        app.cam = Camera { yaw: 0.0, pitch: std::f64::consts::FRAC_PI_2, ..Camera::default() };
        let before = app.cam;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [1.0; 3], rotation: [1.0; 3] }, seconds: 0.05 });
        let page = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_eq!((app.cam.yaw, app.cam.pitch, app.cam.roll), (before.yaw, before.pitch, before.roll));
        assert_ne!(app.cam.target, before.target);
        assert!(app.cam.distance < before.distance);

        app.cam.roll = 0.1;
        let tilted = app.cam;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.0, 0.0, 0.1] }, seconds: 0.05 });
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_ne!((app.cam.yaw, app.cam.pitch, app.cam.roll), (tilted.yaw, tilted.pitch, tilted.roll));

        app.cam.pitch = 1.2;
        let tilted = app.cam;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.0, 0.1, 0.0] }, seconds: 0.05 });
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_ne!((app.cam.yaw, app.cam.pitch, app.cam.roll), (tilted.yaw, tilted.pitch, tilted.roll));

        // Nothing queued, nothing moves.
        let still = app.cam;
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_eq!(app.cam, still);
    }

    /// With "3D mouse turns sketches" on (#2227), the cap turns a sketch seen square
    /// on, as the mouse does; pages that may not orbit still only pan.
    #[test]
    fn the_3d_mouse_turns_a_square_on_sketch_when_the_preference_allows_it() {
        use crate::space_mouse::{DeviceMotion, Motion};
        use solidcraft_viewport::Camera;
        let mut s = solidcraft_engine_app::session();
        s.execute("sketch.create", &serde_json::json!({"plane": "XY"})).unwrap();
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        assert!(!app.preferences.space_mouse_sketch_orbit, "off by default");
        app.preferences.space_mouse_sketch_orbit = true;
        let square_on = Camera { yaw: 0.0, pitch: std::f64::consts::FRAC_PI_2, ..Camera::default() };
        let page = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let turn = |c: &Camera| (c.yaw, c.pitch, c.roll);

        app.cam = square_on;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.3, 0.3, 0.0] }, seconds: 0.05 });
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_ne!(turn(&app.cam), turn(&square_on), "the cap turns the square-on sketch");

        // A page that may not orbit keeps its orientation whatever the preference.
        app.cam = square_on;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.3, 0.3, 0.3] }, seconds: 0.05 });
        super::device(&mut app, page, super::NavCaps { orbit: false, ..super::NavCaps::MODEL });
        assert_eq!(turn(&app.cam), turn(&square_on));

        // Off again: the square-on sketch keeps its orientation, as before.
        app.preferences.space_mouse_sketch_orbit = false;
        app.cam = square_on;
        app.viewport.device_motion = Some(DeviceMotion { motion: Motion { translation: [0.0; 3], rotation: [0.3, 0.3, 0.3] }, seconds: 0.05 });
        super::device(&mut app, page, super::NavCaps::MODEL);
        assert_eq!(turn(&app.cam), turn(&square_on));
    }

    fn finger(id: u64, phase: egui::TouchPhase, x: f32, y: f32) -> egui::Event {
        egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: egui::pos2(x, y), force: None }
    }

    fn pointer(x: f32, y: f32, pressed: Option<bool>) -> Vec<egui::Event> {
        let pos = egui::pos2(x, y);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        events
    }

    fn touchscreen_frame(app: &mut crate::SolveApp, ctx: &egui::Context, events: Vec<egui::Event>, time: &mut f64, orbit: bool) {
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        touchscreen_frame_in_rect(app, ctx, events, time, orbit, rect);
    }

    fn touchscreen_frame_in_rect(
        app: &mut crate::SolveApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        time: &mut f64,
        orbit: bool,
        input_rect: egui::Rect,
    ) -> bool {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            time: Some(*time),
            focused: true,
            events,
            ..Default::default()
        };
        let mut inside = false;
        let mut out = ctx.run_ui(raw, |ui| {
            app.viewport.rect = Some(input_rect);
            let response = ui.interact(input_rect, ui.scope_id().with("touchscreen-test"), egui::Sense::click_and_drag());
            inside = super::handle(app, ui, input_rect, &response, super::NavCaps { orbit, pick: true }).inside;
        });
        out.textures_delta.clear();
        inside
    }

    fn touch_motion_frame(
        touch: &mut super::TouchNavigation,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        time: &mut f64,
        rect: egui::Rect,
    ) -> super::TouchMotion {
        touch_motion_frame_with(touch, ctx, events, time, rect, super::TouchSources::default())
    }

    fn touch_motion_frame_with(
        touch: &mut super::TouchNavigation,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        time: &mut f64,
        rect: egui::Rect,
        sources: super::TouchSources<'_>,
    ) -> super::TouchMotion {
        *time += 1.0 / 60.0;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            time: Some(*time),
            focused: true,
            events,
            ..Default::default()
        };
        let mut motion = super::TouchMotion::default();
        let mut out = ctx.run_ui(raw, |ui| {
            motion = touch.frame(ui, rect, &[], true, true, false, sources);
        });
        out.textures_delta.clear();
        motion
    }

    #[test]
    fn touchscreen_twist_is_opt_in_and_does_not_need_trackpad_twist() {
        use egui::TouchPhase::{Move, Start};
        for enabled in [false, true] {
            let ctx = crate::fonts::test_context();
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.preferences.touchscreen_navigation = true;
            app.preferences.touch_twist_turns = enabled;
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
            let before = app.cam;
            let mut events = pointer(300.0, 300.0, Some(true));
            events.extend([finger(1, Start, 300.0, 300.0), finger(2, Start, 500.0, 300.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert!(app.viewport.touch.owned(), "the contacts belong to the view");
            let mut events = pointer(400.0, 400.0, None);
            events.extend([finger(1, Move, 400.0, 400.0), finger(2, Move, 400.0, 200.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            if enabled {
                assert!((app.cam.yaw - before.yaw - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
            } else {
                assert_eq!(app.cam, before);
            }
        }
    }

    #[test]
    fn touchscreen_twist_has_slack_and_keeps_pinch_and_pan() {
        use egui::TouchPhase::{Move, Start};
        let ctx = crate::fonts::test_context();
        let mut touch = super::TouchNavigation::default();
        let mut time = 0.0;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)], &mut time, rect);
        let pinch = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, 190.0, 309.0), finger(2, Move, 430.0, 311.0)], &mut time, rect);
        assert_eq!(pinch.rotation, 0.0);
        assert!(pinch.zoom > 1.0);
        assert_eq!(pinch.delta, egui::vec2(10.0, 10.0));
        let turn = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, 320.0, 470.0), finger(2, Move, 320.0, 170.0)], &mut time, rect);
        assert!(turn.rotation > 1.4 && turn.rotation < 1.6);
        assert!(turn.zoom > 1.2);
        assert_eq!(turn.delta, egui::vec2(10.0, 10.0));
        let lift = touch_motion_frame(&mut touch, &ctx, vec![finger(2, egui::TouchPhase::End, 320.0, 170.0)], &mut time, rect);
        assert_eq!(lift.rotation, 0.0);
        assert!(!touch.twist.turning);
    }

    #[test]
    fn touchscreen_twist_wraps_angles_and_ignores_coincident_contacts() {
        let mut twist = super::TouchTwist { pending: 0.0, turning: true };
        let p = egui::pos2;
        let delta = twist.motion([p(300.0, 300.0), p(200.0, 301.0)], [p(300.0, 300.0), p(200.0, 299.0)]);
        assert!((delta + 0.02).abs() < 0.001);
        assert_eq!(twist.motion([p(300.0, 300.0); 2], [p(300.0, 300.0), p(200.0, 300.0)]), 0.0);
        assert!(!twist.turning);
    }

    #[test]
    fn touchscreen_twist_snap_steps_and_off_apply_only_to_flat_views() {
        use crate::prefs::TouchTwistSnap;
        use solidcraft_viewport::StandardView;
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        for (choice, degrees) in [(TouchTwistSnap::Fifteen, 15.0_f64), (TouchTwistSnap::FortyFive, 45.0), (TouchTwistSnap::Ninety, 90.0)] {
            app.preferences.touch_twist_snap = choice;
            app.cam.set_view(StandardView::Front);
            app.viewport.touch.twist_flat = None;
            let step = degrees.to_radians();
            super::touch_twist_turn(&mut app, rect, step * 0.6, None);
            assert!((app.cam.roll + step * 0.6).abs() < 1e-9, "live for {choice:?}");
            super::touch_twist_finish(&mut app, rect, None);
            assert!((app.settled_cam().roll + step).abs() < 1e-9, "settled for {choice:?}");
            app.cancel_view_animation();
            app.cam = Default::default();
            app.viewport.touch.twist_flat = None;
            let before = app.cam;
            super::touch_twist_turn(&mut app, rect, 0.23, None);
            assert!((app.cam.yaw - before.yaw - 0.23).abs() < 1e-9, "3D stays free for {choice:?}");
            super::touch_twist_finish(&mut app, rect, None);
            assert!(app.cam_anim.is_none());
        }
        app.preferences.touch_twist_snap = TouchTwistSnap::Off;
        app.cam.set_view(StandardView::Front);
        app.viewport.touch.twist_flat = None;
        super::touch_twist_turn(&mut app, rect, 0.23, None);
        super::touch_twist_finish(&mut app, rect, None);
        assert!((app.cam.roll + 0.23).abs() < 1e-9);
        assert!(app.cam_anim.is_none());
    }

    #[test]
    fn touchscreen_twist_follows_fingers_and_settles_when_a_finger_lifts() {
        use crate::prefs::TouchTwistSnap;
        use egui::TouchPhase::{Cancel, End, Move, Start};
        for (snap, degrees, settled, lift) in [
            (TouchTwistSnap::Ninety, 35.0_f64, 0.0_f64, End),
            (TouchTwistSnap::Ninety, 50.0, 90.0, End),
            (TouchTwistSnap::Fifteen, 20.0, 15.0, End),
            (TouchTwistSnap::FortyFive, 35.0, 45.0, End),
            (TouchTwistSnap::Off, 35.0, 35.0, End),
            (TouchTwistSnap::Ninety, 35.0, 35.0, Cancel),
        ] {
            let ctx = crate::fonts::test_context();
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.cam.set_view(solidcraft_viewport::StandardView::Front);
            app.preferences.touchscreen_navigation = true;
            app.preferences.touch_twist_turns = true;
            app.preferences.touch_twist_snap = snap;
            app.preferences.navigation.look_at_anim = true;
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(350.0, 300.0, None), &mut time, true);
            let mut events = pointer(350.0, 300.0, Some(true));
            events.extend([finger(1, Start, 250.0, 300.0), finger(2, Start, 450.0, 300.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            let a = (350.0 - 100.0 * cos as f32, 300.0 + 100.0 * sin as f32);
            let b = (350.0 + 100.0 * cos as f32, 300.0 - 100.0 * sin as f32);
            touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, true);
            assert!((app.cam.roll + degrees.to_radians()).abs() < 1e-6, "live: {snap:?}/{degrees}");
            assert!(app.cam_anim.is_none());
            touchscreen_frame(&mut app, &ctx, vec![finger(2, lift, b.0, b.1)], &mut time, true);
            assert!((app.settled_cam().roll + settled.to_radians()).abs() < 1e-6, "lift: {snap:?}/{degrees}");
            assert_eq!(app.cam_anim.is_some(), snap != TouchTwistSnap::Off && lift == End);
        }
    }

    #[test]
    fn touchscreen_twist_obeys_the_canvas_rotation_capability() {
        use egui::TouchPhase::{End, Move, Start};
        let ctx = crate::fonts::test_context();
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.cam.set_view(solidcraft_viewport::StandardView::Front);
        app.preferences.touchscreen_navigation = true;
        app.preferences.touch_twist_turns = true;
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.extend([finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        let (sin, cos) = 50.0_f64.to_radians().det_sin_cos();
        let a = (320.0 - 120.0 * cos as f32, 300.0 + 120.0 * sin as f32);
        let b = (320.0 + 120.0 * cos as f32, 300.0 - 120.0 * sin as f32);
        touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, false);
        assert!(
            (app.cam.yaw - before.yaw).abs() < 1e-9 && (app.cam.pitch - before.pitch).abs() < 1e-9 && (app.cam.roll - before.roll).abs() < 1e-9,
            "a canvas without orbit keeps its orientation during touch twist"
        );
        assert!(app.cam.target.dist(before.target) > 1e-6, "two fingers still pan a canvas without orbit");
        assert!(app.cam.distance < before.distance, "two fingers still pinch a canvas without orbit");
        touchscreen_frame(&mut app, &ctx, vec![finger(2, End, b.0, b.1)], &mut time, false);
        assert!((app.settled_cam().roll - before.roll).abs() < 1e-9, "a canvas without orbit does not settle a touch twist");
    }

    #[test]
    fn touchscreen_twist_does_not_settle_replacement_contacts_in_one_frame() {
        use egui::TouchPhase::{End, Move, Start};
        for replacement in [3, 1] {
            let ctx = crate::fonts::test_context();
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.cam.set_view(solidcraft_viewport::StandardView::Front);
            app.preferences.touchscreen_navigation = true;
            app.preferences.touch_twist_turns = true;
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
            let mut events = pointer(300.0, 300.0, Some(true));
            events.extend([finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let (sin, cos) = 35.0_f64.to_radians().det_sin_cos();
            let a = (300.0 - 100.0 * cos as f32, 300.0 + 100.0 * sin as f32);
            let b = (300.0 + 100.0 * cos as f32, 300.0 - 100.0 * sin as f32);
            touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, true);
            let live = app.cam;
            assert!((live.roll + 35.0_f64.to_radians()).abs() < 1e-6);
            touchscreen_frame(
                &mut app,
                &ctx,
                vec![finger(1, End, a.0, a.1), finger(replacement, Start, 300.0, 350.0), finger(2, End, b.0, b.1)],
                &mut time,
                true,
            );
            assert!((app.settled_cam().roll - live.roll).abs() < 1e-9, "a replacement contact cannot settle the ended pair");
        }
    }

    #[test]
    fn touchscreen_twist_applies_pair_motion_before_a_same_frame_lift() {
        use egui::TouchPhase::{End, Move, Start};
        for prior_motion in [true, false] {
            for both in [false, true] {
                let ctx = crate::fonts::test_context();
                let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                app.cam.set_view(solidcraft_viewport::StandardView::Front);
                app.preferences.touchscreen_navigation = true;
                app.preferences.touch_twist_turns = true;
                let mut time = 0.0;
                touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
                let mut events = pointer(300.0, 300.0, Some(true));
                events.extend([finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)]);
                touchscreen_frame(&mut app, &ctx, events, &mut time, true);
                let pair = |degrees: f64| {
                    let (sin, cos) = degrees.to_radians().det_sin_cos();
                    ((300.0 - 100.0 * cos as f32, 300.0 + 100.0 * sin as f32), (300.0 + 100.0 * cos as f32, 300.0 - 100.0 * sin as f32))
                };
                if prior_motion {
                    let (a, b) = pair(35.0);
                    touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, true);
                    assert!((app.cam.roll + 35.0_f64.to_radians()).abs() < 1e-6);
                }
                let (a, b) = pair(50.0);
                let mut events = vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1), finger(2, End, b.0, b.1)];
                if both {
                    events.push(finger(1, End, a.0, a.1));
                }
                touchscreen_frame(&mut app, &ctx, events, &mut time, true);
                assert!(
                    (app.settled_cam().roll + std::f64::consts::FRAC_PI_2).abs() < 1e-6,
                    "movement before a same-frame lift reaches the selected snap: prior {prior_motion}, both {both}"
                );
            }
        }
    }

    #[test]
    fn touchscreen_twist_uses_both_terminal_positions_for_a_same_frame_lift() {
        use crate::prefs::TouchTwistSnap;
        use egui::TouchPhase::{End, Start};
        for snap in [TouchTwistSnap::Off, TouchTwistSnap::Ninety] {
            for degrees in [0.0_f64, 50.0] {
                for reverse in [false, true] {
                    let ctx = crate::fonts::test_context();
                    let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
                    app.cam.set_view(solidcraft_viewport::StandardView::Front);
                    app.preferences.touchscreen_navigation = true;
                    app.preferences.touch_twist_turns = true;
                    app.preferences.touch_twist_snap = snap;
                    let mut time = 0.0;
                    touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
                    let mut events = pointer(300.0, 300.0, Some(true));
                    events.extend([finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)]);
                    touchscreen_frame(&mut app, &ctx, events, &mut time, true);
                    let (sin, cos) = degrees.to_radians().det_sin_cos();
                    let a = (300.0 - 100.0 * cos as f32, 400.0 + 100.0 * sin as f32);
                    let b = (300.0 + 100.0 * cos as f32, 400.0 - 100.0 * sin as f32);
                    let mut ends = vec![finger(1, End, a.0, a.1), finger(2, End, b.0, b.1)];
                    if reverse {
                        ends.reverse();
                    }
                    touchscreen_frame(&mut app, &ctx, ends, &mut time, true);
                    let expected = if snap == TouchTwistSnap::Ninety && degrees != 0.0 { 90.0_f64 } else { degrees };
                    assert!(
                        (app.settled_cam().roll + expected.to_radians()).abs() < 1e-6,
                        "both terminal positions define the lift twist: snap {snap:?}, degrees {degrees}, reverse {reverse}"
                    );
                }
            }
        }
    }

    #[test]
    fn touchscreen_twist_keeps_3d_rotation_when_lift_follows_motion_in_one_frame() {
        use egui::TouchPhase::{End, Move, Start};
        let ctx = crate::fonts::test_context();
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.cam.set_view(solidcraft_viewport::StandardView::Front);
        let axis = app.cam;
        app.cam.yaw -= 35.0_f64.to_radians();
        app.preferences.touchscreen_navigation = true;
        app.preferences.touch_twist_turns = true;
        app.preferences.navigation.trackpad_twist_rolls = false;
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
        let mut events = pointer(300.0, 300.0, Some(true));
        events.extend([finger(1, Start, 200.0, 300.0), finger(2, Start, 400.0, 300.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let pair = |degrees: f64| {
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            ((300.0 - 100.0 * cos as f32, 300.0 + 100.0 * sin as f32), (300.0 + 100.0 * cos as f32, 300.0 - 100.0 * sin as f32))
        };
        let (a, b) = pair(35.0);
        touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, true);
        assert!((app.cam.yaw - axis.yaw).abs() < 1e-6, "the 3D gesture passes through an axis view");
        let (a, b) = pair(50.0);
        touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1), finger(2, End, b.0, b.1)], &mut time, true);
        assert!((app.cam.yaw - axis.yaw - 15.0_f64.to_radians()).abs() < 1e-6, "a 3D twist stays a yaw through its last movement");
        assert!((app.cam.roll - axis.roll).abs() < 1e-9, "crossing an axis view does not turn a 3D twist into a flat roll");
        assert!(app.cam_anim.is_none(), "a 3D twist does not settle");
    }

    #[test]
    fn touchscreen_twist_keeps_its_cursor_pivot_after_a_pause_before_lift() {
        use crate::prefs::{OrbitAround, TouchTwistSnap};
        use egui::TouchPhase::{End, Move, Start};
        for both in [false, true] {
            let ctx = crate::fonts::test_context();
            let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
            app.run("solid.box", serde_json::json!({"length": 1000, "width": 20, "height": 1000, "corner": [-500, -10, -500]})).unwrap();
            app.cam_anim = None;
            app.cam.set_view(solidcraft_viewport::StandardView::Front);
            app.cam.target = super::Vec3::ZERO;
            app.cam.distance = 200.0;
            app.preferences.touchscreen_navigation = true;
            app.preferences.touch_twist_turns = true;
            app.preferences.touch_twist_snap = TouchTwistSnap::Ninety;
            app.preferences.navigation.orbit_around = OrbitAround::Cursor;
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 250.0, None), &mut time, true);
            let mut events = pointer(300.0, 250.0, Some(true));
            events.extend([finger(1, Start, 200.0, 250.0), finger(2, Start, 400.0, 250.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let (sin, cos) = 50.0_f64.to_radians().det_sin_cos();
            let a = (300.0 - 100.0 * cos as f32, 250.0 + 100.0 * sin as f32);
            let b = (300.0 + 100.0 * cos as f32, 250.0 - 100.0 * sin as f32);
            touchscreen_frame(&mut app, &ctx, vec![finger(1, Move, a.0, a.1), finger(2, Move, b.0, b.1)], &mut time, true);
            let pivot = app.viewport.twist_pivot.expect("the live twist picked its cursor pivot");
            let coords = app.cam.frame_coords(pivot);
            time += super::TWIST_PAUSE * 2.0;
            touchscreen_frame(&mut app, &ctx, Vec::new(), &mut time, true);
            let mut events = vec![finger(2, End, b.0, b.1)];
            if both {
                events.push(finger(1, End, a.0, a.1));
            }
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert!((app.settled_cam().roll + std::f64::consts::FRAC_PI_2).abs() < 1e-6);
            assert!(app.settled_cam().frame_coords(pivot).dist(coords) < 1e-8, "a paused touch twist keeps its live pivot through settling");
        }
    }

    #[test]
    fn touchscreen_twist_settles_each_axis_view_and_keeps_oblique_turns_continuous() {
        use solidcraft_viewport::StandardView;
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        for view in [StandardView::Top, StandardView::Bottom, StandardView::Front, StandardView::Back, StandardView::Left, StandardView::Right] {
            app.cam.set_view(view);
            app.viewport.touch.twist_flat = None;
            let before = app.cam;
            super::touch_twist_turn(&mut app, rect, 0.9, None);
            assert_ne!(app.cam, before);
            super::touch_twist_finish(&mut app, rect, None);
            let mut expected = before;
            expected.roll_by(-std::f64::consts::FRAC_PI_2);
            assert_eq!(app.settled_cam(), expected);
            app.cancel_view_animation();
        }
        app.cam = Default::default();
        app.viewport.touch.twist_flat = None;
        let before = app.cam;
        super::touch_twist_turn(&mut app, rect, 0.2, None);
        assert!((app.cam.yaw - before.yaw - 0.2).abs() < 1e-9);
    }

    fn assert_unstable_motion(motion: &super::TouchMotion, mode: Option<super::NavMode>, centre: egui::Pos2) {
        assert!(motion.active);
        assert_eq!(motion.mode, mode);
        assert_eq!(motion.centre, Some(centre));
        assert_eq!(motion.delta, egui::Vec2::ZERO);
        assert_eq!(motion.zoom, 1.0);
        assert_eq!(motion.rotation, 0.0);
    }

    /// A palm (Pencil mode: one touch that landed while the pen tip was down) moves nothing:
    /// its touches are left out of the gesture.
    #[test]
    fn touchscreen_palm_moves_nothing() {
        use egui::TouchPhase::{Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let mut time = 0.0;
        let mut touch = super::TouchNavigation::default();
        let palm = [(egui::TouchDeviceId(1), egui::TouchId(1))];
        let sources = super::TouchSources { ignore: &palm, promote: &[], ..Default::default() };
        touch_motion_frame_with(&mut touch, &ctx, vec![finger(1, Start, 300.0, 300.0)], &mut time, rect, sources);
        for step in 1..6 {
            let x = 300.0 + 20.0 * step as f32;
            let motion = touch_motion_frame_with(&mut touch, &ctx, vec![finger(1, Move, x, 300.0)], &mut time, rect, sources);
            assert!(!motion.active && motion.delta == egui::Vec2::ZERO, "{step}");
        }
        assert!(touch.contacts.is_empty());
    }

    /// A second finger landing beside a palm makes both a gesture: the palm joins where it is
    /// now, and the two pan and pinch-zoom the view as any two fingers do.
    #[test]
    fn touchscreen_palm_joined_by_a_finger_pans_and_zooms() {
        use egui::TouchPhase::{Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let mut time = 0.0;
        let mut touch = super::TouchNavigation::default();
        let palm = [(egui::TouchDeviceId(1), egui::TouchId(1))];
        touch_motion_frame_with(
            &mut touch,
            &ctx,
            vec![finger(1, Start, 300.0, 300.0)],
            &mut time,
            rect,
            super::TouchSources { ignore: &palm, promote: &[], ..Default::default() },
        );
        let promote = [(egui::TouchDeviceId(1), egui::TouchId(1), egui::pos2(300.0, 300.0))];
        touch_motion_frame_with(
            &mut touch,
            &ctx,
            vec![finger(2, Start, 400.0, 300.0)],
            &mut time,
            rect,
            super::TouchSources { ignore: &[], promote: &promote, ..Default::default() },
        );
        assert_eq!(touch.contacts.len(), 2);
        let motion = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, 280.0, 310.0), finger(2, Move, 440.0, 310.0)], &mut time, rect);
        assert!(motion.active);
        assert_eq!(motion.mode, Some(super::NavMode::Pan));
        assert_eq!(motion.delta, egui::vec2(10.0, 10.0));
        assert!(motion.zoom > 1.0, "{}", motion.zoom);
    }

    #[test]
    fn touchscreen_new_contact_after_end_in_same_frame_starts_new_gesture() {
        use egui::TouchPhase::{End, Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let mut time = 0.0;
        let mut touch = super::TouchNavigation::default();
        touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, 300.0, 300.0)], &mut time, rect);
        let transition = touch_motion_frame(&mut touch, &ctx, vec![finger(1, End, 300.0, 300.0), finger(2, Start, 350.0, 300.0)], &mut time, rect);
        assert!(transition.active);
        assert_eq!(transition.delta, egui::Vec2::ZERO);
        assert_eq!(touch.contacts.len(), 1);
        let motion = touch_motion_frame(&mut touch, &ctx, vec![finger(2, Move, 370.0, 310.0)], &mut time, rect);
        assert!(motion.active);
        assert_eq!(motion.mode, Some(super::NavMode::Pan));
        assert_eq!(motion.delta, egui::vec2(20.0, 10.0));
    }

    #[test]
    fn touchscreen_move_and_end_in_one_frame_delivers_final_motion() {
        use egui::TouchPhase::{End, Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let mut time = 0.0;
        let mut touch = super::TouchNavigation::default();
        touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, 300.0, 300.0)], &mut time, rect);
        let motion = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, 320.0, 310.0), finger(1, End, 320.0, 310.0)], &mut time, rect);
        assert!(motion.active);
        assert_eq!(motion.mode, Some(super::NavMode::Pan));
        assert_eq!(motion.delta, egui::vec2(20.0, 10.0));
        assert!(touch.contacts.is_empty());
        assert!(!touch.owned);
        touch_motion_frame(&mut touch, &ctx, vec![finger(2, Start, 300.0, 300.0)], &mut time, rect);
        let tap = touch_motion_frame(&mut touch, &ctx, vec![finger(2, End, 300.0, 300.0)], &mut time, rect);
        assert_eq!(tap.mode, None);
        assert_eq!(tap.delta, egui::Vec2::ZERO);
    }

    #[test]
    fn touchscreen_pinch_uses_displayed_projection_for_anchor() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        app.preferences.navigation.zoom_to_cursor = true;
        app.ui.perspective = true;
        app.cam.fov = 0.0;
        assert!(app.view_fov() > 0.0);
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let centre = egui::pos2(450.0, 300.0);
        let mut events = pointer(400.0, 300.0, Some(true));
        events.extend([finger(1, Start, 400.0, 300.0), finger(2, Start, 500.0, 300.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let anchor = super::zoom_anchor(&mut app, rect, Some(centre), true).unwrap();
        let before = super::projection(&app, rect).to_screen(anchor).unwrap();
        let events = vec![finger(1, Move, 375.0, 300.0), finger(2, Move, 525.0, 300.0)];
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let after = super::projection(&app, rect).to_screen(anchor).unwrap();
        assert!((after - before).length() < 0.05, "anchor moved from {before:?} to {after:?}");
        assert_eq!(app.cam.fov, 0.0, "stored projection is preserved");
    }

    #[test]
    fn touchscreen_release_uses_full_input_bounds_for_framed_camera() {
        use egui::TouchPhase::{End, Move, Start};
        let input_rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        for (release_x, expected_inside) in [(150.0, true), (750.0, false)] {
            let mut app = crate::SolveApp::new(Default::default(), Default::default());
            app.preferences.touchscreen_navigation = true;
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            let bounds = input_rect;
            touchscreen_frame_in_rect(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false, bounds);
            let mut events = pointer(300.0, 300.0, Some(true));
            events.push(finger(1, Start, 300.0, 300.0));
            touchscreen_frame_in_rect(&mut app, &ctx, events, &mut time, false, bounds);
            let mut events = pointer(340.0, 320.0, None);
            events.push(finger(1, Move, 340.0, 320.0));
            touchscreen_frame_in_rect(&mut app, &ctx, events, &mut time, false, bounds);
            let mut events = pointer(release_x, 320.0, Some(false));
            events.extend([finger(1, End, release_x, 320.0), egui::Event::PointerGone]);
            let inside = touchscreen_frame_in_rect(&mut app, &ctx, events, &mut time, false, bounds);
            assert_eq!(inside, expected_inside, "release uses the input surface, not the framed camera image");
            assert!(app.viewport.touch.contacts.is_empty());
        }
    }

    #[test]
    fn touchscreen_second_finger_can_pan_in_letterbox_but_not_outside_input() {
        use egui::TouchPhase::{Move, Start};
        let input_rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        for (second_x, expected_owned) in [(150.0, true), (50.0, false)] {
            let mut app = crate::SolveApp::new(Default::default(), Default::default());
            app.preferences.touchscreen_navigation = true;
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            let bounds = input_rect;
            touchscreen_frame_in_rect(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false, bounds);
            let mut events = pointer(300.0, 300.0, Some(true));
            events.push(finger(1, Start, 300.0, 300.0));
            touchscreen_frame_in_rect(&mut app, &ctx, events, &mut time, false, bounds);
            touchscreen_frame_in_rect(&mut app, &ctx, vec![finger(2, Start, second_x, 300.0)], &mut time, false, bounds);
            assert_eq!(app.viewport.touch.owned, expected_owned);
            let before = app.cam;
            let mut events = pointer(320.0, 310.0, None);
            events.extend([finger(1, Move, 320.0, 310.0), finger(2, Move, second_x + 20.0, 310.0)]);
            touchscreen_frame_in_rect(&mut app, &ctx, events, &mut time, false, bounds);
            assert_eq!(app.cam.target != before.target, expected_owned, "letterbox remains a camera navigation surface");
            assert_eq!((app.cam.yaw, app.cam.pitch, app.cam.distance), (before.yaw, before.pitch, before.distance));
        }
    }

    #[test]
    fn touchscreen_one_finger_orbits_and_preference_off_preserves_mouse_drag() {
        use egui::TouchPhase::{End, Move, Start};
        for enabled in [true, false] {
            let mut app = crate::SolveApp::new(Default::default(), Default::default());
            app.preferences.touchscreen_navigation = enabled;
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
            let before = app.cam;
            let mut events = pointer(300.0, 300.0, Some(true));
            events.push(finger(1, Start, 300.0, 300.0));
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let mut events = pointer(360.0, 320.0, None);
            events.push(finger(1, Move, 360.0, 320.0));
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert_eq!(app.cam != before, enabled, "preference controls touch navigation");
            let end = app.cam;
            let mut events = pointer(360.0, 320.0, Some(false));
            events.extend([finger(1, End, 360.0, 320.0), egui::Event::PointerGone]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert_eq!(app.cam, end, "release does not add another move");
            assert!(app.viewport.touch.contacts.is_empty());
        }
    }

    #[test]
    fn touchscreen_six_point_threshold_uses_the_kernel_distance() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.push(finger(1, Start, 300.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        let mut events = pointer(306.0, 300.0, None);
        events.push(finger(1, Move, 306.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        assert_eq!(app.cam, before, "six points does not cross the strict threshold");
        let mut events = pointer(307.0, 300.0, None);
        events.push(finger(1, Move, 307.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        assert_ne!(app.cam.target, before.target, "more than six points starts panning");
    }

    #[test]
    fn touchscreen_three_contact_pinch_uses_mean_radius_for_nonuniform_motion() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        app.preferences.navigation.zoom_to_cursor = false;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.extend([finger(1, Start, 300.0, 300.0), finger(2, Start, 306.0, 300.0), finger(3, Start, 300.0, 306.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        assert_eq!(app.cam, before, "the contact-start frame is unstable and only establishes state");

        let mut events = pointer(300.0, 300.0, None);
        events.extend([finger(1, Move, 300.0, 300.0), finger(2, Move, 306.0, 300.0), finger(3, Move, 300.0, 312.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);

        let mean_radius_ratio = (5.0_f64.sqrt() + 2.0 * 2.0_f64.sqrt() + 17.0_f64.sqrt()) / (2.0_f64.sqrt() + 2.0 * 5.0_f64.sqrt());
        let narrowed_zoom = mean_radius_ratio as f32;
        let expected_distance = before.distance / f64::from(narrowed_zoom);
        assert!(
            (app.cam.distance - expected_distance).abs() <= 2.0 * f64::EPSILON * expected_distance.abs().max(1.0),
            "mean-radius ratio {mean_radius_ratio}, narrowed once to {narrowed_zoom}: {} vs {expected_distance}",
            app.cam.distance,
        );
        assert_ne!(app.cam.target, before.target, "centroid displacement also pans");
        assert_ne!(mean_radius_ratio, 2.5_f64.sqrt(), "RMS gives a different zoom ratio");
    }

    #[test]
    fn touchscreen_geometry_narrowing_rejects_non_finite_f32_results() {
        assert_eq!(super::finite_screen_point([3.0, 4.0]), Some(egui::pos2(3.0, 4.0)));
        assert_eq!(super::finite_screen_vector([3.0, 4.0]), Some(egui::vec2(3.0, 4.0)));
        assert!(super::finite_screen_point([f64::MAX, 0.0]).is_none());
        assert!(super::finite_screen_vector([0.0, f64::MAX]).is_none());
    }

    #[test]
    fn touchscreen_unstable_start_add_and_lift_preserve_partial_motion() {
        use egui::TouchPhase::{End, Start};
        let mut touch = super::TouchNavigation::default();
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));

        let start = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, 300.0, 300.0)], &mut time, rect);
        assert_unstable_motion(&start, None, egui::pos2(300.0, 300.0));

        let add = touch_motion_frame(&mut touch, &ctx, vec![finger(2, Start, 306.0, 300.0)], &mut time, rect);
        assert_unstable_motion(&add, Some(super::NavMode::Pan), egui::pos2(303.0, 300.0));

        let lift = touch_motion_frame(&mut touch, &ctx, vec![finger(2, End, 306.0, 300.0)], &mut time, rect);
        assert_unstable_motion(&lift, Some(super::NavMode::Pan), egui::pos2(300.0, 300.0));
    }

    #[test]
    fn touchscreen_stable_nonuniform_motion_reports_exact_centroid_delta() {
        use egui::TouchPhase::{Move, Start};
        let mut touch = super::TouchNavigation::default();
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let start = touch_motion_frame(
            &mut touch,
            &ctx,
            vec![finger(1, Start, 300.0, 300.0), finger(2, Start, 306.0, 300.0), finger(3, Start, 300.0, 306.0)],
            &mut time,
            rect,
        );
        assert_unstable_motion(&start, Some(super::NavMode::Pan), egui::pos2(302.0, 302.0));
        let motion = touch_motion_frame(
            &mut touch,
            &ctx,
            vec![finger(1, Move, 300.0, 300.0), finger(2, Move, 306.0, 300.0), finger(3, Move, 300.0, 312.0)],
            &mut time,
            rect,
        );
        assert_eq!(motion.delta, egui::vec2(0.0, 2.0));
        assert_eq!(motion.centre, Some(egui::pos2(302.0, 304.0)));
        let expected = (5.0_f64.sqrt() + 2.0 * 2.0_f64.sqrt() + 17.0_f64.sqrt()) / (2.0_f64.sqrt() + 2.0 * 5.0_f64.sqrt());
        assert_eq!(motion.zoom, expected as f32);
    }

    #[test]
    fn touchscreen_non_finite_event_and_f32_narrowing_cancel_owned_gesture() {
        use egui::TouchPhase::{Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(700.0, 500.0));
        let mut time = 0.0;
        let mut touch = super::TouchNavigation::default();
        let start = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, 300.0, 300.0)], &mut time, rect);
        assert!(start.active);
        let invalid = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, f32::NAN, 300.0)], &mut time, rect);
        assert!(!invalid.active);
        assert!(touch.contacts.is_empty());
        assert!(!touch.owned);
        let resumed = touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, 320.0, 300.0)], &mut time, rect);
        assert!(!resumed.active, "a malformed contact cannot resume without a new Start");
        assert!(touch.contacts.is_empty());
        assert!(!touch.owned);

        let limit = f32::MAX;
        let huge_rect = egui::Rect::from_min_max(egui::pos2(-limit, -limit), egui::pos2(limit, limit));
        let mut touch = super::TouchNavigation::default();
        let start = touch_motion_frame(&mut touch, &ctx, vec![finger(2, Start, -limit, 0.0)], &mut time, huge_rect);
        assert!(start.active);
        let overflow = touch_motion_frame(&mut touch, &ctx, vec![finger(2, Move, limit, 0.0)], &mut time, huge_rect);
        assert!(!overflow.active, "an f64 displacement that overflows f32 cancels safely");
        assert!(touch.contacts.is_empty());
        assert!(!touch.owned);
    }

    #[test]
    fn touchscreen_pinch_zoom_stays_within_documented_clamps() {
        use egui::TouchPhase::{Move, Start};
        let ctx = crate::fonts::test_context();
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(20_000.0, 10_000.0));
        for (old_first, old_second, new_first, new_second, expected) in [(100.0, 200.0, 100.0, 10_200.0, 20.0), (100.0, 200.0, 100.0, 104.0, 0.05)] {
            let mut time = 0.0;
            let mut touch = super::TouchNavigation::default();
            touch_motion_frame(&mut touch, &ctx, vec![finger(1, Start, old_first, 200.0), finger(2, Start, old_second, 200.0)], &mut time, rect);
            let motion =
                touch_motion_frame(&mut touch, &ctx, vec![finger(1, Move, new_first, 200.0), finger(2, Move, new_second, 200.0)], &mut time, rect);
            assert_eq!(motion.zoom, expected);
        }
    }

    #[test]
    fn touchscreen_mean_radius_matches_legacy_f32_with_rounding_tolerance() {
        let points = [egui::pos2(300.0, 300.0), egui::pos2(306.0, 300.0), egui::pos2(300.0, 306.0)];
        let legacy_centre = points.iter().fold(egui::Vec2::ZERO, |sum, point| sum + point.to_vec2()) / points.len() as f32;
        let legacy_mean = points.iter().map(|point| point.distance(legacy_centre.to_pos2())).sum::<f32>() / points.len() as f32;
        let kernel_points: Vec<_> = points.iter().map(|point| super::screen_point(*point)).collect();
        let kernel_mean = solidcraft_kernel::points::centroid_and_mean_radius(&kernel_points).unwrap().mean_distance;
        assert!(
            (f64::from(legacy_mean) - kernel_mean).abs() <= f64::from(f32::EPSILON) * kernel_mean.max(1.0),
            "legacy f32 {legacy_mean} vs f64 query {kernel_mean}"
        );
    }

    #[test]
    fn touchscreen_two_fingers_pan_and_pinch_without_orbit_or_double_zoom() {
        use egui::TouchPhase::{End, Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        app.preferences.navigation.zoom_to_cursor = false;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.extend([finger(1, Start, 300.0, 300.0), finger(2, Start, 400.0, 300.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let mut events = pointer(320.0, 310.0, None);
        events.extend([finger(1, Move, 320.0, 310.0), finger(2, Move, 420.0, 310.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_ne!(app.cam.target, before.target);
        assert_eq!((app.cam.yaw, app.cam.pitch, app.cam.distance), (before.yaw, before.pitch, before.distance));
        let panned = app.cam;
        let mut events = pointer(270.0, 310.0, None);
        events.extend([finger(1, Move, 270.0, 310.0), finger(2, Move, 470.0, 310.0), egui::Event::Zoom(2.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert!((app.cam.distance - panned.distance / 2.0).abs() < 1e-6, "one pinch, not two: {:?}", app.cam);
        let pinched = app.cam;
        touchscreen_frame(&mut app, &ctx, vec![finger(2, End, 470.0, 310.0)], &mut time, true);
        let mut events = pointer(320.0, 350.0, None);
        events.push(finger(1, Move, 320.0, 350.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.cam, pinched, "remaining finger cannot become an accidental orbit");
    }

    #[test]
    fn touchscreen_pinch_respects_reverse_zoom() {
        use egui::TouchPhase::{Move, Start};
        for reverse in [false, true] {
            let mut app = crate::SolveApp::new(Default::default(), Default::default());
            app.preferences.touchscreen_navigation = true;
            app.preferences.navigation.zoom_to_cursor = false;
            app.preferences.navigation.zoom_reverse = reverse;
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
            let before = app.cam;
            let mut events = pointer(300.0, 300.0, Some(true));
            events.extend([finger(1, Start, 300.0, 300.0), finger(2, Start, 400.0, 300.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let mut events = pointer(300.0, 300.0, None);
            events.extend([finger(1, Move, 250.0, 300.0), finger(2, Move, 450.0, 300.0), egui::Event::Zoom(2.0)]);
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            let expected = if reverse { before.distance * 2.0 } else { before.distance / 2.0 };
            assert!((app.cam.distance - expected).abs() < 1e-6, "reverse={reverse}: {} vs {expected}", app.cam.distance);
        }
    }

    #[test]
    fn touchscreen_outside_gesture_does_not_capture_on_entering_the_view() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(50.0, 300.0, None), &mut time, true);
        let before = app.cam;
        let mut events = pointer(50.0, 300.0, Some(true));
        events.push(finger(1, Start, 50.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let mut events = pointer(350.0, 300.0, None);
        events.push(finger(1, Move, 350.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.cam, before);
    }

    #[test]
    fn touchscreen_cancel_clears_contacts_and_flat_views_pan() {
        use egui::TouchPhase::{Cancel, Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, false);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.push(finger(1, Start, 300.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        let mut events = pointer(350.0, 330.0, None);
        events.push(finger(1, Move, 350.0, 330.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        assert_ne!(app.cam.target, before.target);
        assert_eq!((app.cam.yaw, app.cam.pitch), (before.yaw, before.pitch));
        let mut events = pointer(350.0, 330.0, Some(false));
        events.extend([finger(1, Cancel, 350.0, 330.0), egui::Event::PointerGone]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, false);
        assert!(app.viewport.touch.contacts.is_empty());
        assert!(!app.viewport.touch.owned);
    }

    #[test]
    fn touchscreen_preference_defaults_off_and_survives_roundtrip() {
        use serde_json::json;
        let prefs: crate::prefs::Prefs = serde_json::from_value(json!({})).unwrap();
        assert!(!prefs.touchscreen_navigation);
        assert!(!prefs.pencil_mode);
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        crate::prefs::control(&mut app, &json!({"open":"Pen & Touch", "touchscreen_navigation":true})).unwrap();
        crate::prefs::control(&mut app, &json!({"button":"apply"})).unwrap();
        let mut other = crate::SolveApp::new(Default::default(), Default::default());
        other.load_prefs(&app.prefs());
        assert!(other.preferences.touchscreen_navigation);
        crate::prefs::control(&mut app, &json!({"open":"Pen & Touch", "button":"defaults"})).unwrap();
        assert!(!app.preferences.touchscreen_navigation);
        crate::prefs::control(&mut app, &json!({"button":"cancel"})).unwrap();
        assert!(app.preferences.touchscreen_navigation);
    }

    /// The first pen turns touchscreen navigation on, on the web and on the desktop, until the user
    /// sets it. Another tab's settings loaded into this one are not the user's choice.
    #[test]
    fn touchscreen_navigation_turns_on_with_the_first_pen_until_the_user_sets_it() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        use serde_json::json;
        let at = egui::pos2(300.0, 300.0);
        let pen = |phase| {
            let mut input = PointerFrame::default();
            input.push(PointerEvent::new(Source::Pen, 2, phase, at, 1.0));
            input
        };
        let mut h = crate::scenario::Harness::new();
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], PointerFrame::default());
        let mouse = PointerEvent::new(Source::Mouse, 1, Phase::Move, at, 1.0);
        let mut input = PointerFrame::default();
        input.push(mouse);
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], input);
        h.frame_with_input(Vec::new(), pen(Phase::Leave));
        assert!(!h.app.preferences.touchscreen_navigation, "no pen yet");
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen(Phase::Move));
        assert!(h.app.preferences.touchscreen_navigation, "a pen hovering");
        assert!(!h.app.preferences.touchscreen_navigation_set_by_user);

        let other_tab = crate::SolveApp::new(Default::default(), Default::default()).prefs();
        h.app.load_prefs(&other_tab);
        h.frame_with_input(Vec::new(), PointerFrame::default());
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen(Phase::Move));
        assert!(h.app.preferences.touchscreen_navigation, "another tab's settings aren't a choice");
        assert!(!h.app.preferences.touchscreen_navigation_set_by_user);

        crate::prefs::control(&mut h.app, &json!({"open":"Navigation", "touchscreen_navigation":false})).unwrap();
        crate::prefs::control(&mut h.app, &json!({"button":"apply"})).unwrap();
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen(Phase::Down));
        assert!(!h.app.preferences.touchscreen_navigation, "turned off by the user, it stays off");
        assert!(h.app.preferences.touchscreen_navigation_set_by_user);
        let mut next_launch = crate::SolveApp::new(Default::default(), Default::default());
        next_launch.load_prefs(&h.app.prefs());
        next_launch.raw_input_hook_with_input(&egui::Context::default(), &mut egui::RawInput::default(), pen(Phase::Down));
        assert!(!next_launch.preferences.touchscreen_navigation, "and in the next launch, on the desktop too");

        let mut desktop = crate::SolveApp::new(Default::default(), Default::default());
        desktop.raw_input_hook_with_input(&egui::Context::default(), &mut egui::RawInput::default(), pen(Phase::Enter));
        assert!(desktop.preferences.touchscreen_navigation, "a pen on the desktop");
    }

    /// The pen's check keeps its baseline across a settings load and a Preferences Cancel, so a
    /// user's change right after a load counts as theirs, and a pen's change never does.
    #[test]
    fn touchscreen_navigation_baseline_survives_loads_and_cancel() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        use serde_json::json;
        let at = egui::pos2(300.0, 300.0);
        let pen = || {
            let mut input = PointerFrame::default();
            input.push(PointerEvent::new(Source::Pen, 2, Phase::Move, at, 1.0));
            input
        };
        // Loaded on, then turned off before any frame: the user's choice, which the pen keeps.
        let mut on = crate::SolveApp::new(Default::default(), Default::default());
        on.preferences.touchscreen_navigation = true;
        let mut h = crate::scenario::Harness::new();
        h.app.load_prefs(&on.prefs());
        h.app.preferences.touchscreen_navigation = false;
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen());
        assert!(h.app.preferences.touchscreen_navigation_set_by_user, "turned off right after a load");
        assert!(!h.app.preferences.touchscreen_navigation, "and it stays off");

        // Preferences open with it off; a pen turns it on; Cancel keeps the pen's on, as no choice.
        let mut h = crate::scenario::Harness::new();
        h.frame_with_input(Vec::new(), PointerFrame::default());
        crate::prefs::control(&mut h.app, &json!({"open":"Navigation"})).unwrap();
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen());
        assert!(h.app.preferences.touchscreen_navigation, "the pen with the dialog open");
        crate::prefs::control(&mut h.app, &json!({"button":"cancel"})).unwrap();
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen());
        assert!(h.app.preferences.touchscreen_navigation, "Cancel undoes the user's edits, not the pen's");
        assert!(!h.app.preferences.touchscreen_navigation_set_by_user, "the pen's change isn't the user's choice");
    }

    #[test]
    fn touchscreen_cable_editor_keeps_its_pointer_but_allows_fingers_with_a_pen() {
        use egui::TouchPhase::{Move, Start};
        for (pen_seen, pen_touch, navigates) in [(false, false, false), (true, false, true), (true, true, false)] {
            let mut app = crate::SolveApp::new(Default::default(), Default::default());
            app.preferences.touchscreen_navigation = true;
            app.pen_seen = pen_seen;
            app.cable_route = Some(Default::default());
            let ctx = crate::fonts::test_context();
            let mut time = 0.0;
            touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
            if pen_touch {
                let mut named = crate::input_sources::PointerFrame::default();
                named.note_touch_source(egui::TouchId(1), crate::input_sources::Source::Pen);
                let _ = app.pointers.begin_frame(named, &[]);
            }
            let before = app.cam;
            let mut events = pointer(300.0, 300.0, Some(true));
            events.push(finger(1, Start, 300.0, 300.0));
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert_eq!(app.viewport.touch.owned, navigates, "{pen_seen} {pen_touch}");
            let mut events = pointer(360.0, 320.0, None);
            events.push(finger(1, Move, 360.0, 320.0));
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
            assert_eq!(app.cam != before, navigates, "{pen_seen} {pen_touch}");
        }
    }

    #[test]
    fn touchscreen_tool_cancels_an_existing_gesture() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
        let mut events = pointer(300.0, 300.0, Some(true));
        events.push(finger(1, Start, 300.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert!(app.viewport.touch.owned);
        let mut events = pointer(330.0, 310.0, None);
        events.push(finger(1, Move, 330.0, 310.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.viewport.primary_nav, Some(super::NavMode::Orbit));
        app.tool = crate::tools::Tool::for_command("sketch.line");
        assert!(app.tool.is_some());
        let before = app.cam;
        let mut events = pointer(350.0, 330.0, None);
        events.push(finger(1, Move, 350.0, 330.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.cam, before);
        assert!(app.viewport.touch.contacts.is_empty());
        app.tool = None;
        let mut events = pointer(380.0, 350.0, None);
        events.push(finger(1, Move, 380.0, 350.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.cam, before, "a cancelled gesture cannot resume without a new press");
        let mut events = pointer(380.0, 350.0, Some(false));
        events.extend([finger(1, egui::TouchPhase::End, 380.0, 350.0), egui::Event::PointerGone]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        // With a pen, the pen does the tool's work: a finger moves the view during the tool.
        app.pen_seen = true;
        app.tool = crate::tools::Tool::for_command("sketch.line");
        let mut events = pointer(380.0, 350.0, Some(true));
        events.push(finger(2, Start, 380.0, 350.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let mut events = pointer(420.0, 370.0, None);
        events.push(finger(2, Move, 420.0, 370.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_ne!(app.cam, before, "a finger orbits during a tool once a pen has been used");
        let mut events = pointer(420.0, 370.0, Some(false));
        events.extend([finger(2, egui::TouchPhase::End, 420.0, 370.0), egui::Event::PointerGone]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        // The pen's own touch (a Pencil's in Safari, named by the platform) never turns the view.
        let mut named = crate::input_sources::PointerFrame::default();
        named.note_touch_source(egui::TouchId(3), crate::input_sources::Source::Pen);
        let _ = app.pointers.begin_frame(named, &[]);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.push(finger(3, Start, 300.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        for step in 1..=4 {
            let (x, y) = (300.0 + 20.0 * step as f32, 300.0 + 10.0 * step as f32);
            let mut events = pointer(x, y, None);
            events.push(finger(3, Move, x, y));
            touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        }
        assert_eq!(app.cam, before, "the pen's own touch leaves the view alone during a tool");
    }

    #[test]
    fn touchscreen_second_finger_on_axes_cannot_join_the_camera_gesture() {
        use egui::TouchPhase::{Move, Start};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.touchscreen_navigation = true;
        let ctx = crate::fonts::test_context();
        let mut time = 0.0;
        touchscreen_frame(&mut app, &ctx, pointer(300.0, 300.0, None), &mut time, true);
        let before = app.cam;
        let mut events = pointer(300.0, 300.0, Some(true));
        events.push(finger(1, Start, 300.0, 300.0));
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        let axes = super::axis_rect(&app, app.viewport.rect.unwrap()).center();
        touchscreen_frame(&mut app, &ctx, vec![finger(2, Start, axes.x, axes.y)], &mut time, true);
        assert!(!app.viewport.touch.owned);
        let mut events = pointer(350.0, 330.0, None);
        events.extend([finger(1, Move, 350.0, 330.0), finger(2, Move, 450.0, 330.0)]);
        touchscreen_frame(&mut app, &ctx, events, &mut time, true);
        assert_eq!(app.cam, before);
    }

    /// A touchscreen that measures no force, in a browser that reports NaN for it (Chrome on Linux
    /// does). A finger drag there, frame by frame as the web app hands it on (eframe's press for the
    /// finger's `pointerdown` first; then the earlier press let go far away, the touch's own press
    /// and its start), still moves the view: the touch keeps its place without the force.
    #[test]
    fn touchscreen_finger_without_force_moves_the_view() {
        use egui::TouchPhase::{End, Move, Start};
        let nan = |phase, at: egui::Pos2| egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(0),
            phase,
            pos: at,
            force: Some(f32::NAN),
        };
        let button =
            |at, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.touchscreen_navigation = true;
        h.app.run("solid.box", serde_json::json!({"length":80,"width":50,"height":20})).unwrap();
        h.app.fit_view();
        h.frames(2);
        let at = h.app.viewport.rect.unwrap().center();
        let away = at + egui::vec2(1000.0, 1000.0);
        let before = h.app.cam;
        h.frame_with(vec![button(at, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(away), button(away, false), egui::Event::PointerMoved(at), button(at, true), nan(Start, at)]);
        assert!(h.app.viewport.touch.owned, "touchscreen navigation took the finger");
        for step in 1..=5 {
            let to = at + egui::vec2(20.0 * step as f32, 8.0 * step as f32);
            h.frame_with(vec![egui::Event::PointerMoved(to), nan(Move, to)]);
        }
        assert_ne!(h.app.cam, before, "the finger moved the view");
        let end = at + egui::vec2(100.0, 40.0);
        h.frame_with(vec![button(end, false), egui::Event::PointerGone, nan(End, end)]);
    }

    #[test]
    fn touchscreen_tap_selects_and_drag_navigates_through_the_real_viewport() {
        use egui::TouchPhase::{End, Move, Start};
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.touchscreen_navigation = true;
        h.app.run("solid.box", json!({"length":80,"width":50,"height":20})).unwrap();
        h.app.fit_view();
        h.frames(2);
        let at = h.app.viewport.rect.unwrap().center();
        h.frame_with(pointer(at.x, at.y, None));
        let before = h.app.cam;
        let mut events = pointer(at.x, at.y, Some(true));
        events.push(finger(1, Start, at.x, at.y));
        h.frame_with(events);
        let mut events = pointer(at.x, at.y, Some(false));
        events.extend([finger(1, End, at.x, at.y), egui::Event::PointerGone]);
        h.frame_with(events);
        assert!(h.app.session.has_selection(), "a stationary touch selects even when its pointer disappears");
        assert_eq!(h.app.cam, before);
        h.app.session.selection.clear();
        h.frames(2);
        h.step(&json!({"shot":"touch-before"})).unwrap();
        h.frame_with(pointer(at.x, at.y, None));
        let mut events = pointer(at.x, at.y, Some(true));
        events.push(finger(1, Start, at.x, at.y));
        h.frame_with(events);
        let to = at + egui::vec2(100.0, 50.0);
        let mut events = pointer(to.x, to.y, None);
        events.push(finger(1, Move, to.x, to.y));
        h.frame_with(events);
        assert_ne!(h.app.cam, before);
        let mut events = pointer(to.x, to.y, Some(false));
        events.extend([finger(1, End, to.x, to.y), egui::Event::PointerGone]);
        h.frame_with(events);
        assert!(!h.app.session.has_selection(), "orbiting must not select on release");
        h.step(&json!({"shot":"touch-orbit"})).unwrap();
        let orbited = h.app.cam;
        h.frame_with(pointer(at.x, at.y, None));
        let mut events = pointer(at.x, at.y, Some(true));
        events.extend([finger(1, Start, at.x, at.y), finger(2, Start, at.x + 100.0, at.y)]);
        h.frame_with(events);
        let mut events = pointer(at.x + 40.0, at.y + 30.0, None);
        events.extend([finger(1, Move, at.x + 40.0, at.y + 30.0), finger(2, Move, at.x + 140.0, at.y + 30.0)]);
        h.frame_with(events);
        assert_ne!(h.app.cam.target, orbited.target);
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (orbited.yaw, orbited.pitch));
        h.step(&json!({"shot":"touch-pan"})).unwrap();
        let panned = h.app.cam;
        let mut events = pointer(at.x + 10.0, at.y + 30.0, None);
        events.extend([finger(1, Move, at.x + 10.0, at.y + 30.0), finger(2, Move, at.x + 170.0, at.y + 30.0)]);
        h.frame_with(events);
        assert!(h.app.cam.distance < panned.distance);
        h.step(&json!({"shot":"touch-pinch"})).unwrap();
    }
}

#[cfg(test)]
mod view_key_tests {
    use crate::scenario::Harness;
    use serde_json::json;
    use solidcraft_engine::geom::prelude::*;

    fn turned(h: &mut Harness, key: serde_json::Value) -> (f64, f64) {
        let before = h.app.cam;
        h.step(&key).unwrap();
        h.frames(2);
        (h.app.cam.yaw - before.yaw, h.app.cam.pitch - before.pitch)
    }

    /// #1541: the arrows turn the view 15°, Shift+arrows a quarter turn, Ctrl+arrows pan, and none
    /// of them is a shortcut a command can take.
    #[test]
    fn arrow_keys_turn_and_pan_the_view() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.frames(3);
        let close = |a: f64, b: f64| (a.abs() - b.to_radians()).abs() < 1e-6;
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(close(yaw, 15.0) && close(pitch, 0.0), "Left turns 15°: {yaw} {pitch}");
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowUp"}));
        assert!(close(yaw, 0.0) && close(pitch, 15.0), "Up turns 15° over: {yaw} {pitch}");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowRight", "shift": true}));
        assert!(close(yaw, 90.0), "Shift+Right is a quarter turn: {yaw}");
        let (before, angles) = (h.app.cam.target, (h.app.cam.yaw, h.app.cam.pitch));
        h.step(&json!({"key": "ArrowRight", "cmd": true})).unwrap();
        h.frames(2);
        assert_ne!(h.app.cam.target, before, "Ctrl+Right pans");
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), angles, "and does not turn");
        for k in [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp, egui::Key::ArrowDown] {
            for mods in [egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::COMMAND] {
                let name = crate::keymap::key_name(k, mods);
                assert!(crate::keymap::RESERVED.contains(&name.as_str()), "{name} must be reserved");
            }
        }
        assert!(crate::keymap::RESERVED.contains(&crate::keymap::key_name(egui::Key::Num8, egui::Modifiers::COMMAND).as_str()));
    }

    /// #17931: with the Browser holding the keyboard (its last click was on a row) the plain arrows
    /// do not turn the view, so the tree can take them; a click in the view hands them back, and
    /// the `browser_arrow_keys` preference turns this off.
    #[test]
    fn arrows_leave_the_view_alone_while_the_browser_has_focus() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "base": [30, 0, 0]})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.frames(3);
        assert!(h.app.preferences.navigation.browser_arrow_keys, "on by default");
        assert!(!h.app.tree.content.browser_focused(), "nothing is focused yet");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "the view turns before the Browser has focus: {yaw}");
        h.step(&json!({"click": {"handle": "row:Body1"}})).unwrap();
        h.frames(2);
        assert!(h.app.tree.content.browser_focused(), "a click on a row gives the Browser the keyboard");
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9 && pitch.abs() < 1e-9, "the view does not turn: {yaw} {pitch}");
        for _ in 0..2 {
            h.step(&json!({"key": "ArrowDown"})).unwrap();
            h.frames(2);
        }
        let selected = format!("{:?}", h.app.session.selection);
        assert!(selected.contains("Body2"), "Down moves the selection through the rows: {selected}");
        let (_, pitch) = turned(&mut h, json!({"key": "ArrowUp"}));
        assert!(pitch.abs() < 1e-9, "nor does Up: {pitch}");
        h.app.preferences.navigation.browser_arrow_keys = false;
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "with the preference off the arrows turn the view again: {yaw}");
        h.app.preferences.navigation.browser_arrow_keys = true;
        h.step(&json!({"click": {"world": [5, 5, 10]}})).unwrap();
        h.frames(2);
        assert!(!h.app.tree.content.browser_focused(), "a click in the view takes the keyboard back");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "and the arrows turn the view: {yaw}");
    }

    /// Three boxes from the front, with the keyboard on the first one's Browser row.
    fn browser_on_the_first_of_three_boxes() -> Harness {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        for x in [0, 30, 60] {
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "base": [x, 0, 0]})).unwrap();
        }
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click": {"handle": "row:Body1"}})).unwrap();
        h.frames(2);
        assert!(crate::browser::has_keyboard(&h.app, &h.ctx), "a click on a row gives the Browser the keyboard");
        h
    }

    /// Shift+Down in the Browser takes the next row into the selection and leaves the view alone; it
    /// used to turn the view a quarter turn as well. The same with Ctrl (pan) and Alt (roll).
    #[test]
    fn the_browser_keeps_the_arrows_with_shift_ctrl_or_alt_held() {
        let mut h = browser_on_the_first_of_three_boxes();
        let before = h.app.cam;
        for (bodies, last) in [(2, "Body2"), (3, "Body3")] {
            h.step(&json!({"key": "ArrowDown", "shift": true})).unwrap();
            h.frames(2);
            assert_eq!(h.app.cam, before, "Shift+Down does not turn the view");
            let selected = format!("{:?}", h.app.session.selection);
            assert!(h.app.session.selection.len() == bodies && selected.contains(last), "Shift+Down extends the selection: {selected}");
        }
        for key in ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"] {
            for held in [json!({"shift": true}), json!({"cmd": true, "ctrl": true}), json!({"alt": true}), json!({"alt": true, "shift": true})] {
                let mut step = held.clone();
                step["key"] = json!(key);
                h.step(&step).unwrap();
                h.frames(2);
                assert_eq!(h.app.cam, before, "{key} with {held} leaves the view alone");
            }
        }
        assert!(h.app.viewport.key_hold.is_none());

        // The preference off, or a click in the view, gives the view every one of them back.
        h.app.preferences.navigation.browser_arrow_keys = false;
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft", "shift": true}));
        assert!(yaw.abs() > 1.0, "with the preference off Shift+Left turns the view: {yaw}");
        h.app.preferences.navigation.browser_arrow_keys = true;
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft", "shift": true}));
        assert!(yaw.abs() < 1e-9, "on again, the Browser still has the keyboard: {yaw}");
        let rect = h.app.viewport.rect.expect("the view is laid out");
        h.step(&json!({"click": [rect.right() - 60.0, rect.center().y]})).unwrap();
        h.frames(2);
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft", "shift": true}));
        assert!(yaw.abs() > 1.0, "after a click in the view Shift+Left turns it: {yaw}");
        let target = h.app.cam.target;
        h.step(&json!({"key": "ArrowRight", "cmd": true})).unwrap();
        h.frames(2);
        assert_ne!(h.app.cam.target, target, "and Ctrl+Right pans it");
    }

    /// An arrow held down in the view stops turning it when a click gives the Browser the keyboard:
    /// the key's repeats step through the rows from then on.
    #[test]
    fn a_held_arrow_stops_turning_the_view_when_the_browser_takes_the_keyboard() {
        let mut h = front_view();
        h.app.synthetic.push(arrow(true, false));
        h.frames(40);
        assert!(h.app.viewport.key_hold.is_some(), "the arrow turns the view while held");
        h.step(&json!({"click": {"handle": "row:Body1"}})).unwrap();
        h.frames(2);
        assert!(h.app.viewport.key_hold.is_none(), "the Browser has the keyboard now");
        let before = h.app.cam;
        h.frames(20);
        assert_eq!(h.app.cam, before, "and the view stays still with the key still down");
    }

    /// A hidden Browser does not keep the arrows from the view, and does not take them back when it
    /// is shown again after a click in the view.
    #[test]
    fn a_hidden_browser_leaves_the_arrows_to_the_view() {
        let mut h = browser_on_the_first_of_three_boxes();
        h.app.ui.show_browser = false;
        h.settle();
        assert!(!crate::browser::has_keyboard(&h.app, &h.ctx), "a hidden Browser has no keyboard");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "the arrows turn the view: {yaw}");
        let rect = h.app.viewport.rect.expect("the view is laid out");
        h.step(&json!({"click": [rect.right() - 60.0, rect.center().y]})).unwrap();
        h.frames(2);
        h.app.ui.show_browser = true;
        h.settle();
        assert!(crate::scenario::handle_at("row:Body1").is_some(), "the Browser is back");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "the click in the view was the last one: {yaw}");
    }

    /// What opens over the Browser by a key, with no click that would take the keyboard from its
    /// rows, has the keys alone: command search, a row's menu and Preferences. They used to step
    /// through the rows as well. Closed again, the Browser still has the keyboard.
    #[test]
    fn the_browser_leaves_the_keys_to_a_search_a_menu_or_a_window_over_it() {
        let mut h = browser_on_the_first_of_three_boxes();
        let picked = h.app.session.selection.clone();
        let before = h.app.cam;
        let press = |h: &mut Harness, what: &str| {
            for key in ["ArrowDown", "ArrowUp", "ArrowDown"] {
                h.step(&json!({"key": key})).unwrap();
                h.frames(2);
                assert_eq!(h.app.session.selection, picked, "{key} in {what} does not move through the Browser");
                assert_eq!(h.app.cam, before, "{key} in {what} does not turn the view");
            }
        };
        h.call("ui.palette", json!({"text": "box"}));
        h.frames(3);
        press(&mut h, "command search");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(!h.app.ui.palette_open);

        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        press(&mut h, "Preferences");
        h.app.prefs_window.shell.open = false;
        h.settle();

        h.step(&json!({"click": {"handle": "row:Body1"}, "button": "right"})).unwrap();
        h.frames(2);
        assert!(h.app.viewport.context_menu.is_some(), "the row's menu is open");
        press(&mut h, "the row's menu");
        crate::context_menu::close(&mut h.app);
        h.settle();

        h.step(&json!({"key": "ArrowDown"})).unwrap();
        h.frames(2);
        assert!(format!("{:?}", h.app.session.selection).contains("Body2"), "the Browser has the keys again: {:?}", h.app.session.selection);
        assert_eq!(h.app.cam, before);
    }

    /// Enter bound to a command: on a Browser item it only opens the item, and on a folder, which it
    /// does not open, or with the view holding the keyboard, it runs the command.
    #[test]
    fn enter_on_a_browser_row_does_not_also_run_the_command_bound_to_it() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        crate::keymap::bind(&mut h.app, "solid.box", "Enter", false).unwrap();
        h.frames(3);
        h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        assert!(h.app.session.active_sketch.is_some(), "Enter opens the sketch");
        let last = |h: &Harness| h.app.last_command.as_ref().map(|c| c.0.clone());
        assert_ne!(last(&h).as_deref(), Some("solid.box"), "and does not start Box");
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(3);

        h.step(&json!({"click": {"browser": "Sketches"}})).unwrap();
        h.frames(2);
        assert!(crate::browser::has_keyboard(&h.app, &h.ctx), "on the Sketches folder");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        assert_eq!(last(&h).as_deref(), Some("solid.box"), "a folder leaves Enter to its command");
        assert!(h.app.session.active_sketch.is_none());
    }

    /// Enter in the same frame as an arrow is about the row the arrow leads to, for the Browser and
    /// for the command bound to Enter alike: onto an item it only opens it, onto a folder it only runs
    /// the command. Before, one direction did both and the other did nothing.
    #[test]
    fn enter_with_an_arrow_in_one_frame_is_about_the_row_moved_to() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        crate::keymap::bind(&mut h.app, "solid.box", "Enter", false).unwrap();
        h.frames(3);
        let last = |h: &Harness| h.app.last_command.as_ref().map(|c| c.0.clone());
        let together = |h: &mut Harness, arrow: egui::Key| {
            let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            h.app.synthetic.extend([key(arrow, true), key(egui::Key::Enter, true), key(arrow, false), key(egui::Key::Enter, false)]);
            h.frames(5);
        };
        h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "ArrowUp"})).unwrap();
        h.frames(2);
        assert!(crate::browser::has_keyboard(&h.app, &h.ctx) && !crate::browser::takes_key(&h.app, &h.ctx, egui::Key::Enter), "on the folder");
        together(&mut h, egui::Key::ArrowDown);
        assert!(h.app.session.active_sketch.is_some(), "Down and Enter open the sketch");
        assert_ne!(last(&h).as_deref(), Some("solid.box"), "and do not start Box");

        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(3);
        h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
        h.frames(2);
        assert!(crate::browser::takes_key(&h.app, &h.ctx, egui::Key::Enter), "on the sketch");
        together(&mut h, egui::Key::ArrowUp);
        assert_eq!(last(&h).as_deref(), Some("solid.box"), "Up onto the folder leaves Enter to its command");
        assert!(h.app.session.active_sketch.is_none(), "and does not open the sketch");
    }

    /// The first arrow after a command closes the Browser is the view's, with no frame drawn between.
    #[test]
    fn the_first_arrow_after_the_browser_is_closed_turns_the_view() {
        let mut h = browser_on_the_first_of_three_boxes();
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9, "the Browser has the arrows: {yaw}");
        h.app.run("view.browser", json!({"visible": false})).unwrap();
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "closed, the arrow turns the view: {yaw}");
    }

    /// #33290: an open window keeps the view keys even with nothing in it focused (Preferences on
    /// General); a click in the view gives them back, and so does closing the window.
    #[test]
    fn an_open_window_keeps_the_view_keys_until_a_click_in_the_view() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.frames(3);
        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        assert!(h.app.prefs_window.shell.open);
        assert!(h.ctx.memory(|m| m.focused().is_none()), "nothing in Preferences has focus");
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9 && pitch.abs() < 1e-9, "the view behind Preferences does not turn: {yaw} {pitch}");
        let distance = h.app.cam.distance;
        h.step(&json!({"key": "PageUp"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.cam.distance, distance, "nor zoom");

        let rect = h.app.viewport.rect.expect("the view is laid out");
        let at = egui::pos2(rect.left() + 40.0, rect.center().y);
        assert_eq!(h.ctx.layer_id_at(at).map(|layer| layer.order), Some(egui::Order::Background), "the click lands on the view, not the window");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert!(h.app.prefs_window.shell.open, "Preferences stays open");
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "a click in the view gives it the arrows back: {yaw}");

        h.app.prefs_window.shell.open = false;
        h.frames(3);
        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9, "Preferences opened again has the keys: {yaw}");
        h.app.prefs_window.shell.open = false;
        h.frames(3);
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "closing it gives the view its keys back: {yaw}");
    }

    /// #33290: a quick tap (press and release in one frame) hands the keys over like a slow
    /// click; a window that appears on its own (Stand this part up?) leaves them to the view; a
    /// modal keeps them even with nothing in it focused.
    #[test]
    fn taps_offers_and_modals_decide_who_has_the_view_keys() {
        fn tap(at: egui::Pos2) -> Vec<egui::Event> {
            let button =
                |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            vec![egui::Event::PointerMoved(at), button(true), button(false)]
        }
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.frames(3);

        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        let rect = h.app.viewport.rect.expect("the view is laid out");
        h.frame_with(tap(egui::pos2(rect.left() + 40.0, rect.center().y)));
        h.frames(2);
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() > 0.1, "a quick tap in the view gives it the arrows back: {yaw}");
        let window = crate::scenario::rect_of("dialog:window").expect("Preferences is drawn");
        h.frame_with(tap(egui::pos2(window.center().x, window.top() + 8.0)));
        h.frames(2);
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9 && pitch.abs() < 1e-9, "a quick tap on Preferences takes them again: {yaw} {pitch}");
        h.app.prefs_window.shell.open = false;
        h.frames(3);

        h.app.stand_up = Some(vec!["Box".into()]);
        h.frames(3);
        let (yaw, _) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(h.app.stand_up.is_some(), "the offer is still up");
        assert!(yaw.abs() > 0.1, "the stand-up offer leaves the arrows to the view: {yaw}");
        h.app.stand_up = None;
        h.frames(3);

        let ctx = h.ctx.clone();
        assert!(crate::view_setups_ui::handle(&mut h.app, &ctx, "layout.manage"));
        h.frames(3);
        assert!(h.ctx.memory(|m| m.top_modal_layer().is_some()), "Manage views is a modal");
        assert!(h.ctx.memory(|m| m.focused().is_none()), "nothing in it has focus");
        let (yaw, pitch) = turned(&mut h, json!({"key": "ArrowLeft"}));
        assert!(yaw.abs() < 1e-9 && pitch.abs() < 1e-9, "the view behind a modal does not turn: {yaw} {pitch}");
    }

    /// #16601: in an orthographic view, zooming to the cursor and orbiting around it never move the target along
    /// the view direction, and a pick still finds the model when the target has been placed far along it.
    #[test]
    fn orthographic_navigation_keeps_the_depth_and_picks_still_hit() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
        h.settle();
        h.app.cam = Camera::default();
        let rect = h.app.viewport.rect.expect("the viewport");
        let back = h.app.cam.back();
        let depth0 = h.app.cam.target.dot(back);
        let anchors = [Vec3::new(20.0, 20.0, 20.0), Vec3::new(-20.0, -20.0, -20.0), Vec3::new(20.0, -20.0, 0.0)];
        for i in 0..400 {
            let a = anchors[i % anchors.len()];
            h.app.cam.zoom_at(if i % 2 == 0 { 0.8 } else { 1.0 / 0.8 }, Some(a));
            h.app.cam.orbit_about(3.0, -1.0, a);
            let back = h.app.cam.back();
            assert!(h.app.cam.target.dot(back).abs() < 1e3, "step {i}: the target drifted to {:?}", h.app.cam.target);
        }
        // A pure zoom keeps the target's depth exactly.
        h.app.cam = Camera::default();
        for i in 0..50 {
            h.app.cam.zoom_at(0.9, Some(anchors[i % anchors.len()]));
        }
        assert!((h.app.cam.target.dot(back) - depth0).abs() < 1e-6);
        // The target (and so the camera plane) deep inside or in front of the model still picks it.
        for shift in [0.0, 100.0, 5000.0, -5000.0, 2e8, -2e8] {
            h.app.cam = Camera::default();
            h.app.cam.target -= h.app.cam.back() * shift;
            let proj = projection(&h.app, rect);
            assert!(proj.cam.fov <= 0.0, "shift {shift}: the pick must use the orthographic ray");
            let hits = crate::viewport::pick_cached(&mut h.app, &proj, rect.center());
            assert!(hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::Face { .. })), "shift {shift}: no pick");
        }
    }

    /// #16628: in perspective, zooming in never collapses the eye onto the target, and the target stays
    /// near the model, for a run of wheel steps at the centre and for a seeded mix of orbit, scroll and pinch.
    #[test]
    fn perspective_zoom_in_keeps_a_minimum_distance_and_the_model_in_view() {
        use super::*;
        let mut h = crate::scenario::Harness::new();
        h.app.session.execute("solid.box", &json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20]})).unwrap();
        h.app.ui.perspective = true;
        h.app.preferences.navigation.zoom_to_cursor = true;
        h.app.preferences.navigation.zoom_stop_at_model = false;
        h.settle();
        let rect = h.app.viewport.rect.expect("the viewport");
        let min = crate::viewport::min_zoom_distance(&h.app);
        let inside = |app: &SolveApp| app.cam.target.dist(Vec3::ZERO) < 60.0 + 3.0 * app.cam.distance.max(0.0);
        let centre = rect.center();
        h.app.cam = Camera::default();
        for i in 0..35 {
            h.call("ui.scroll", json!({"x": centre.x, "y": centre.y, "delta": 120.0}));
            h.settle();
            let (d, t) = (h.app.cam.distance, h.app.cam.target);
            assert!(d >= min - 1e-9, "step {i}: distance {d} under the bound {min}");
            assert!(t.dist(Vec3::ZERO) < 60.0, "step {i}: the target drifted to {t:?}");
        }
        assert!(h.app.cam.distance < 100.0, "the wheel zoomed in: {}", h.app.cam.distance);
        // A seeded mix of orbit, scroll and pinch keeps both.
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        h.app.cam = Camera::default();
        for i in 0..200 {
            let at = pos2(rect.left() + 40.0 + next() as f32 * (rect.width() - 80.0), rect.top() + 40.0 + next() as f32 * (rect.height() - 80.0));
            match (next() * 3.0) as u32 {
                0 => {
                    h.call("ui.drag", json!({"x0": at.x, "y0": at.y, "x1": at.x + 60.0 * (next() as f32 - 0.5), "y1": at.y + 60.0 * (next() as f32 - 0.5), "steps": 4, "button": "middle"}));
                }
                1 => {
                    h.call("ui.scroll", json!({"x": at.x, "y": at.y, "delta": 120.0 * (1.0 + 3.0 * next())}));
                }
                _ => {
                    let f = 1.0 + 0.5 * next();
                    h.app.cam.zoom_at(1.0 / f, Some(h.app.cam.target));
                    hold_perspective_distance(&mut h.app);
                }
            }
            h.settle();
            let (d, t) = (h.app.cam.distance, h.app.cam.target);
            assert!(d >= min - 1e-9, "step {i}: distance {d} under the bound {min}");
            assert!(t.is_finite() && inside(&h.app), "step {i}: the target drifted to {t:?}");
            let proj = projection(&h.app, rect);
            let on_screen = proj.to_screen(Vec3::ZERO);
            assert!(on_screen.is_some() || d < 1.0 || h.app.cam.target.dist(Vec3::ZERO) < 40.0, "step {i}: the model left the frustum");
        }
    }

    /// Alt+← → roll the view 15° about the line of sight, a quarter turn with Shift; the quarter
    /// turns' keys are reserved like the arrows.
    #[test]
    fn alt_arrows_roll_the_view() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let turned = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU).to_degrees();
        let start = h.app.cam.roll;
        let look = h.app.cam.back();
        h.step(&json!({"key": "ArrowRight", "alt": true})).unwrap();
        h.frames(2);
        assert!((turned(start, h.app.cam.roll) - 15.0).abs() < 1e-6, "Alt+→ rolls 15° clockwise: {}", h.app.cam.roll);
        assert!(h.app.cam.back().dist(look) < 1e-9, "the line of sight stays");
        let rolled = h.app.cam.roll;
        h.step(&json!({"key": "ArrowLeft", "alt": true, "shift": true})).unwrap();
        h.frames(2);
        assert!((turned(rolled, h.app.cam.roll) - 270.0).abs() < 1e-6, "Alt+Shift+← a quarter turn back: {}", h.app.cam.roll);
        for key in ["Alt+Shift+Left", "Alt+Shift+Right"] {
            assert!(crate::keymap::reserved_for("solid.fillet", key), "{key} is the window's");
        }
    }

    /// #43604: Roll View Left and Right take any key in Keyboard Shortcuts, one more or another or
    /// none. A press rolls once, held or not, a tool under way stays, and Alt+Shift+arrows keep
    /// their quarter turns.
    #[test]
    fn the_roll_commands_keys_can_be_added_replaced_and_cleared() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        assert_eq!(crate::keymap::keys(&h.app, "view.roll_left"), ["Alt+Left"]);
        assert_eq!(crate::keymap::keys(&h.app, "view.roll_right"), ["Alt+Right"]);
        // How far a key press turns the view, in degrees clockwise.
        let rolls = |h: &mut Harness, key: serde_json::Value| {
            let before = h.app.cam.roll;
            h.step(&key).unwrap();
            h.frames(2);
            let turned = (h.app.cam.roll - before).to_degrees().rem_euclid(360.0);
            (if turned > 180.0 { turned - 360.0 } else { turned }).round()
        };
        let (left, right) = (json!({"key": "ArrowLeft", "alt": true}), json!({"key": "ArrowRight", "alt": true}));
        assert_eq!((rolls(&mut h, left.clone()), rolls(&mut h, right.clone())), (-15.0, 15.0));

        // One more key: both roll.
        crate::keymap::bind_at(&mut h.app, "view.roll_left", Some(1), "F9", true).unwrap();
        assert_eq!((rolls(&mut h, json!({"key": "F9"})), rolls(&mut h, left.clone())), (-15.0, -15.0));
        // Held, the key rolls no further, and the tool under way stays.
        h.app.start("solid.fillet");
        let ctx = h.ctx.clone();
        let held = h.app.cam.roll;
        assert!(crate::navigation::view_key(&mut h.app, &ctx, egui::Key::F9, egui::Modifiers::NONE, true));
        assert_eq!(h.app.cam.roll, held);
        assert!(h.app.dialog.is_some());
        crate::dialogs::cancel(&mut h.app);

        // Another key instead: Alt+→ is free again, for any command.
        crate::keymap::bind(&mut h.app, "view.roll_right", "Alt+F10", true).unwrap();
        assert_eq!((rolls(&mut h, json!({"key": "F10", "alt": true})), rolls(&mut h, right.clone())), (15.0, 0.0));
        crate::keymap::bind(&mut h.app, "view.home", "Alt+Right", false).unwrap();
        // None: nothing rolls but the quarter turns.
        crate::keymap::bind(&mut h.app, "view.roll_left", "", false).unwrap();
        assert_eq!((rolls(&mut h, left), rolls(&mut h, json!({"key": "F9"}))), (0.0, 0.0));
        assert_eq!(rolls(&mut h, json!({"key": "ArrowLeft", "alt": true, "shift": true})), -90.0);
        // The command search and the tools' interface run the commands too.
        let before = h.app.cam.roll;
        h.app.run("view.roll_right", json!({})).unwrap();
        h.frames(2);
        assert!(((h.app.cam.roll - before).to_degrees().rem_euclid(360.0) - 15.0).abs() < 1e-6);

        // Started from the command search, they leave the sketch tool under way too.
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.start("sketch.line");
        assert!(h.app.tool.is_some());
        let before = h.app.cam_anim.map_or(h.app.cam, |a| a.end()).roll;
        h.app.start("view.roll_left");
        let after = h.app.cam_anim.map_or(h.app.cam, |a| a.end()).roll;
        assert!(((before - after).to_degrees().rem_euclid(360.0) - 15.0).abs() < 1e-6);
        assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"), "the Line tool is still there");
        h.app.start("view.level");
        assert_eq!(h.app.cam_anim.map_or(h.app.cam, |a| a.end()).roll, 0.0);
        assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"), "Level View leaves it too");
    }

    /// #43604: a roll during a glide goes on from where the glide ends, with the zoom made
    /// meanwhile.
    #[test]
    fn a_roll_keeps_a_zoom_made_while_the_view_glides() {
        let mut app = crate::SolveApp::new(Default::default(), crate::Services::default());
        app.run("view.roll_right", json!({})).unwrap();
        let shown = app.cam;
        let zoomed = solidcraft_viewport::Camera { distance: shown.distance / 2.0, ..shown };
        let glide = app.cam_anim.as_mut().expect("the roll glides");
        assert!(glide.carry(&shown, &zoomed));
        let going = glide.end();
        assert!((going.distance - shown.distance / 2.0).abs() < 1e-9 * shown.distance, "{going:?}");
        app.run("view.roll_right", json!({})).unwrap();
        let then = app.cam_anim.map_or(app.cam, |a| a.end());
        assert_eq!((then.distance, then.target), (going.distance, going.target));
        assert!(((then.roll - going.roll).to_degrees().rem_euclid(360.0) - 15.0).abs() < 1e-6);
    }

    /// #717: PageUp/PageDown and +/− zoom the view; the keys are reserved like the arrows, OS
    /// repeat does nothing, and a focused text field keeps them for typing.
    #[test]
    fn zoom_keys_zoom_the_view() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let near = |a: f64, b: f64| ((a / b) - 1.0).abs() < 1e-9;
        let before = h.app.cam.distance;
        h.step(&json!({"key": "PageUp"})).unwrap();
        h.frames(2);
        assert!(near(h.app.cam.distance, before / 1.25), "PageUp zooms in: {}", h.app.cam.distance);
        h.step(&json!({"key": "PageDown"})).unwrap();
        h.frames(2);
        assert!(near(h.app.cam.distance, before), "PageDown zooms back out: {}", h.app.cam.distance);
        h.step(&json!({"key": "Plus"})).unwrap();
        h.frames(2);
        assert!(near(h.app.cam.distance, before / 1.25), "Plus zooms in");
        h.step(&json!({"key": "Equals"})).unwrap();
        h.frames(2);
        assert!(near(h.app.cam.distance, before / 1.25 / 1.25), "Equals zooms in too");
        h.step(&json!({"key": "Minus"})).unwrap();
        h.frames(2);
        assert!(near(h.app.cam.distance, before / 1.25), "Minus zooms out");
        for name in ["PageUp", "PageDown", "Plus", "Shift+Plus", "Minus", "Equals"] {
            assert!(crate::keymap::RESERVED.contains(&name), "{name} must be reserved");
        }
        // OS key repeat does nothing, and a focused widget keeps the keys for typing (#717).
        let ctx = egui::Context::default();
        let d = h.app.cam.distance;
        assert!(crate::navigation::view_key(&mut h.app, &ctx, egui::Key::PageUp, egui::Modifiers::NONE, true));
        assert_eq!(h.app.cam.distance, d, "key repeat does nothing");
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("field")));
        assert!(!crate::navigation::view_key(&mut h.app, &ctx, egui::Key::PageUp, egui::Modifiers::NONE, false));
        assert_eq!(h.app.cam.distance, d, "a focused widget keeps the key");
    }

    fn arrow(pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key { key: egui::Key::ArrowLeft, physical_key: None, pressed, repeat, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn unfocused_layout_preferences_owns_view_keys_while_general_preserves_camera_preview() {
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.navigation.look_at_anim = false;
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(egui::RawInput { events: vec![arrow(true, false)], focused: true, ..Default::default() }, |ui| {
            assert!(ui.memory(|memory| memory.focused().is_none()));
            assert!(!(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx())));
            app.prefs_window.shell.open = true;
            app.prefs_window.shell.section = crate::prefs::PAGE_LAYOUT;
            let before = app.cam;
            let log = app.session.log.len();
            assert!(!super::view_key(&mut app, ui.ctx(), egui::Key::ArrowLeft, egui::Modifiers::NONE, false));
            assert_eq!(app.cam, before, "Layout keeps the arrow even before a selector has focus");
            assert_eq!(app.session.log.len(), log);
            assert!(app.viewport.key_hold.is_none());

            app.prefs_window.shell.section = crate::prefs::PAGE_GENERAL;
            assert!(super::view_key(&mut app, ui.ctx(), egui::Key::ArrowLeft, egui::Modifiers::NONE, false));
            assert!(app.viewport.key_hold.is_some(), "General retains unfocused arrow camera preview");
            app.now += super::TAP_SECONDS + 1.0;
            app.prefs_window.shell.section = crate::prefs::PAGE_LAYOUT;
            let before = app.cam;
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowLeft)));
            super::step_key_hold(&mut app, ui.ctx());
            assert!(app.viewport.key_hold.is_none(), "opening Layout releases a previous held view key");
            assert_eq!(app.cam, before);
        });
        output.textures_delta.clear();
    }

    /// A press and release in one frame, without the harness settling the view after it.
    fn tap(h: &mut Harness) {
        h.app.synthetic.push(arrow(true, false));
        h.app.synthetic.push(arrow(false, false));
        h.frame();
    }

    /// The signed turn from `a` to `b`, past the wrap.
    fn turn(a: f64, b: f64) -> f64 {
        (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
    }

    fn front_view() -> Harness {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = true;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
        h.settle();
        h
    }

    /// Holding an arrow turns the view steadily, by frame time, whatever the key repeat does:
    /// one animation at most, never a second one fighting the first.
    #[test]
    fn a_held_arrow_turns_the_view_steadily_and_ignores_key_repeat() {
        let hold = |repeats: bool| {
            let mut h = front_view();
            let mut last = h.app.cam.yaw;
            h.app.synthetic.push(arrow(true, false));
            h.frame();
            let log = h.app.session.log.len();
            let mut deltas = Vec::new();
            for frame in 0..60 {
                if repeats && frame % 3 == 2 {
                    h.app.synthetic.push(arrow(true, true));
                }
                h.frame();
                deltas.push(turn(last, h.app.cam.yaw));
                last = h.app.cam.yaw;
            }
            assert!(h.app.cam_anim.is_none(), "the held turn runs on key state, not on a tween");
            assert_eq!(h.app.session.log.len(), log, "turn frames do not flood the command log");
            assert!(deltas.iter().all(|d| *d > 0.0), "the view never stops or reverses while held: {deltas:?}");
            let steady = &deltas[20..];
            let per_frame = 90f64.to_radians() / 60.0;
            assert!(steady.iter().all(|d| (d - per_frame).abs() < 1e-3), "{steady:?}");
            let held = h.app.cam.yaw;
            h.app.synthetic.push(arrow(false, false));
            h.frames(5);
            assert_eq!(h.app.cam.yaw, held, "releasing stops the turn at once");
            h.app.cam.yaw
        };
        assert!((hold(false) - hold(true)).abs() < 1e-9, "OS key repeat changes nothing");
    }

    /// A tap is still one animated step of 15°, with one animation.
    #[test]
    fn a_tap_is_one_animated_step() {
        let mut h = front_view();
        let before = h.app.cam.yaw;
        tap(&mut h);
        h.frames(2);
        assert!(h.app.cam_anim.is_some(), "the step animates");
        h.settle();
        assert!(h.app.cam_anim.is_none());
        assert!((turn(before, h.app.cam.yaw).abs() - 15f64.to_radians()).abs() < 1e-6);
    }

    /// A tap while a step is in flight retargets that animation: the turns add up and only one
    /// animation exists, starting where the camera is.
    #[test]
    fn a_tap_during_a_step_retargets_the_one_animation() {
        let mut h = front_view();
        let before = h.app.cam.yaw;
        tap(&mut h);
        h.frames(5);
        let mid = h.app.cam;
        tap(&mut h);
        h.frames(1);
        let anim = h.app.cam_anim.expect("one animation");
        assert!((turn(before, anim.to.yaw).abs() - 30f64.to_radians()).abs() < 1e-6, "retargeted past the first step");
        assert!(turn(mid.yaw, anim.from.yaw).abs() < 15f64.to_radians(), "continues from the camera as it is");
        h.settle();
        assert!((turn(before, h.app.cam.yaw).abs() - 30f64.to_radians()).abs() < 1e-6);
    }

    /// Ctrl+1…7 run Front … Isometric View by default, turning the view as the navigator's faces
    /// do; the keys are ordinary shortcuts, so one can be moved to another command and back.
    #[test]
    fn ctrl_digits_turn_to_the_standard_views_and_can_be_rebound() {
        use solidcraft_viewport::StandardView;
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let looks_from = |h: &mut Harness, digit: &str, view: StandardView| {
            // Start from somewhere else, so the key has to move the view.
            h.step(&json!({"key": "ArrowLeft"})).unwrap();
            h.frames(2);
            h.step(&json!({"key": digit, "cmd": true})).unwrap();
            h.frames(2);
            let mut want = h.app.cam;
            want.set_view(view);
            (h.app.cam.back() - want.back()).len() < 1e-6
        };
        for (digit, view) in [
            ("1", StandardView::Front),
            ("2", StandardView::Back),
            ("3", StandardView::Left),
            ("4", StandardView::Right),
            ("5", StandardView::Top),
            ("6", StandardView::Bottom),
            ("7", StandardView::Iso),
        ] {
            assert!(looks_from(&mut h, digit, view), "Ctrl+{digit} turns to {view:?}: {:?}", h.app.cam.back());
        }
        // Top moves to Ctrl+T; Ctrl+5 then does nothing, Ctrl+T turns to the top.
        crate::keymap::bind(&mut h.app, "view.top", "Ctrl+J", false).unwrap();
        assert!(!looks_from(&mut h, "5", StandardView::Top), "Ctrl+5 no longer turns to the top");
        assert!(looks_from(&mut h, "J", StandardView::Top), "Ctrl+J does");
    }

    /// #1886: Ctrl+8 looks straight at the sketch; pressed again while the view faces it, it
    /// looks from the other side, and a third press turns it back. Opening a sketch never flips.
    #[test]
    fn ctrl_8_again_looks_from_the_other_side() {
        let mut h = Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(2);
        let back_z = |h: &Harness| h.app.cam.back().z;
        for want in [1.0, -1.0, 1.0] {
            h.step(&json!({"key": "8", "cmd": true})).unwrap();
            h.frames(2);
            assert!((back_z(&h) - want).abs() < 1e-3, "looking from z {want}: back {:?}", h.app.cam.back());
        }
        // Programmatic look-at (as on opening a sketch) keeps the sketch's own side.
        crate::dialogs::look_at_sketch(&mut h.app);
        h.frames(2);
        crate::dialogs::look_at_sketch(&mut h.app);
        h.frames(2);
        assert!((back_z(&h) - 1.0).abs() < 1e-3, "{:?}", h.app.cam.back());
    }

    /// Pointer moves over a still view draw no frame (#17104), so the frame a button goes down in
    /// brings all the motion since the last one. Pressing never moves the view, in any preset,
    /// with any keys, for a pan, an orbit or a zoom: held still the view stays where it was, and a
    /// small move after the press moves it exactly as it does when every move drew a frame.
    #[test]
    fn a_press_after_unseen_pointer_motion_never_moves_the_view() {
        use super::*;
        use egui::{Event, Modifiers, PointerButton, vec2};
        let keys = [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT];
        let close = |a: &Camera, b: &Camera| {
            a.target.dist(b.target) < 1e-9
                && (a.yaw - b.yaw).abs() < 1e-9
                && (a.pitch - b.pitch).abs() < 1e-9
                && (a.roll - b.roll).abs() < 1e-9
                && (a.distance - b.distance).abs() < 1e-9
        };
        for preset in crate::prefs::NAV_PRESETS {
            for button in [PointerButton::Middle, PointerButton::Secondary] {
                for modifiers in keys {
                    let run = |unseen: bool| {
                        let mut h = crate::scenario::Harness::new();
                        h.app.home.open = false;
                        h.app.preferences.navigation.choose_preset(preset);
                        h.call("ui.view", serde_json::json!({"view":"iso"}));
                        h.frames(2);
                        let rect = h.app.viewport.rect.unwrap();
                        let from = rect.center() - vec2(200.0, 100.0);
                        let at = rect.center() + vec2(150.0, 80.0);
                        h.frame_with(vec![Event::PointerMoved(from)]);
                        if unseen {
                            // The pointer travels over empty space with no frame drawn.
                            for k in 1..=10 {
                                let p = from + (at - from) * (k as f32 / 10.0);
                                crate::viewport::follow_pointer_without_frame(&mut h.app, &h.ctx, p);
                            }
                        } else {
                            for k in 1..=10 {
                                h.frame_with(vec![Event::PointerMoved(from + (at - from) * (k as f32 / 10.0))]);
                            }
                        }
                        let start = h.app.cam;
                        let event = |pressed, pos| Event::PointerButton { pos, button, pressed, modifiers };
                        let mut press = vec![Event::PointerMoved(at)];
                        press.push(event(true, at));
                        h.frame_with_modifiers(press, modifiers);
                        for _ in 0..3 {
                            h.frame_with_modifiers(vec![], modifiers);
                        }
                        let held = h.app.cam;
                        h.frame_with_modifiers(vec![Event::PointerMoved(at + vec2(4.0, 3.0))], modifiers);
                        let moved = h.app.cam;
                        h.frame_with_modifiers(vec![event(false, at + vec2(4.0, 3.0))], modifiers);
                        (start, held, moved)
                    };
                    let (start, held, moved) = run(true);
                    let what = format!("{} {button:?} {modifiers:?}", preset.id);
                    assert!(close(&start, &held), "{what}: the press moved the view from {start:?} to {held:?}");
                    let (seen_start, _, seen_moved) = run(false);
                    assert!(close(&start, &seen_start), "{what}: the two runs start apart");
                    assert!(close(&moved, &seen_moved), "{what}: a 4 by 3 move after the press went to {moved:?}, not {seen_moved:?}");
                }
            }
        }
    }

    /// Look At a sketch under a design's frame, from straight down the design's top: seen from the
    /// sketch's own normal (X × Z, along -Y here), its +X points to the screen's right.
    #[test]
    fn a_sketch_look_at_under_a_frame_keeps_its_x_to_the_right() {
        use cad_values::Vec3;
        use solidcraft_viewport::{Camera, ViewFrame};
        let f = ViewFrame::new(Vec3::Z, -Vec3::Y).unwrap();
        let cam = Camera { frame: Some(f), ..Default::default() }.looking_from(-Vec3::Y);
        let framed = crate::dialogs::square_sketch_axes(cam, Vec3::X, Vec3::Z);
        let (right, _, back) = framed.basis();
        assert!(back.dist(-Vec3::Y) < 1e-4, "the sketch's normal is the view: back {back:?}");
        assert!(right.dot(Vec3::X) > 0.999, "the sketch's +X points to the screen's right: right {right:?}");
    }

    /// Holding Ctrl (or Shift) before middle-dragging into an unfocused SolidCraft window in
    /// SolidWorks navigation must pan (or zoom) immediately rather than orbiting (#20352), both
    /// when modifiers arrive while hovering unfocused and when focus + modifiers arrive one frame
    /// after the press. Once focused, `nav_drag_keeps_mode` still locks the mode (#9557).
    #[test]
    fn solidworks_unfocused_window_modifier_middle_drag_pans_and_zooms() {
        use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
        let run_frame = |h: &mut crate::scenario::Harness, time: &mut f64, events: Vec<Event>, focused: bool| {
            *time = time.max(h.ctx.input(|i| i.time)) + 1.0 / 60.0;
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))),
                time: Some(*time),
                focused,
                events,
                ..Default::default()
            };
            crate::window_chrome::release_stale_input(&h.ctx, &mut raw);
            h.app.raw_input_hook(&mut raw);
            let app = &mut h.app;
            let mut out = h.ctx.run_ui(raw, |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        let setup = || {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("solidworks"));
            h.app.preferences.navigation.nav_drag_keeps_mode = true;
            h.call("ui.view", serde_json::json!({"view": "front"}));
            h.frames(2);
            let time = h.ctx.input(|i| i.time);
            let at = h.app.viewport.rect.unwrap().center();
            (h, time, at)
        };
        let ctrl = Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), ..Default::default() };

        // Case 1: Ctrl reported while hovering unfocused, then middle-press gains focus without a
        // duplicate ModifiersChanged event.
        {
            let (mut h, mut time, at) = setup();
            let start = h.app.cam;
            run_frame(&mut h, &mut time, vec![Event::WindowFocused(false)], false);
            run_frame(&mut h, &mut time, vec![Event::ModifiersChanged(ctrl), Event::PointerMoved(at)], false);
            run_frame(
                &mut h,
                &mut time,
                vec![Event::WindowFocused(true), Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: ctrl }],
                true,
            );
            for i in 1..=6 {
                run_frame(&mut h, &mut time, vec![Event::PointerMoved(at + vec2(10.0 * i as f32, 6.0 * i as f32))], true);
            }
            let mid = h.app.cam;
            assert!((mid.yaw - start.yaw).abs() < 1e-9 && (mid.pitch - start.pitch).abs() < 1e-9, "case 1 must pan, not orbit: {mid:?}");
            assert!(mid.target.dist(start.target) > 1e-3, "case 1 must move the camera target");
            // Releasing Ctrl partway through still keeps panning once focused (#9557).
            run_frame(&mut h, &mut time, vec![Event::ModifiersChanged(Modifiers::NONE)], true);
            for i in 7..=12 {
                run_frame(&mut h, &mut time, vec![Event::PointerMoved(at + vec2(10.0 * i as f32, 6.0 * i as f32))], true);
            }
            let end = h.app.cam;
            assert!((end.yaw - start.yaw).abs() < 1e-9 && (end.pitch - start.pitch).abs() < 1e-9, "case 1 keeps pan after Ctrl release: {end:?}");
            assert!(end.target.dist(mid.target) > 1e-3, "case 1 continues panning");
            run_frame(
                &mut h,
                &mut time,
                vec![Event::PointerButton { pos: at + vec2(120.0, 72.0), button: PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE }],
                true,
            );
        }

        // Case 2: Middle-press arrives while unfocused (stale NONE modifiers), then focus + Ctrl
        // arrive on the following frame as the drag moves.
        {
            let (mut h, mut time, at) = setup();
            let start = h.app.cam;
            run_frame(&mut h, &mut time, vec![Event::WindowFocused(false)], false);
            run_frame(
                &mut h,
                &mut time,
                vec![
                    Event::PointerMoved(at),
                    Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE },
                ],
                false,
            );
            run_frame(
                &mut h,
                &mut time,
                vec![Event::WindowFocused(true), Event::ModifiersChanged(ctrl), Event::PointerMoved(at + vec2(12.0, 8.0))],
                true,
            );
            for i in 2..=6 {
                run_frame(&mut h, &mut time, vec![Event::PointerMoved(at + vec2(12.0 * i as f32, 8.0 * i as f32))], true);
            }
            let end = h.app.cam;
            assert!((end.yaw - start.yaw).abs() < 1e-9 && (end.pitch - start.pitch).abs() < 1e-9, "case 2 must pan, not orbit: {end:?}");
            assert!(end.target.dist(start.target) > 1e-3, "case 2 must pan the camera");
            run_frame(
                &mut h,
                &mut time,
                vec![Event::PointerButton { pos: at + vec2(72.0, 48.0), button: PointerButton::Middle, pressed: false, modifiers: ctrl }],
                true,
            );
        }

        // Case 3: Shift+middle zoom into an unfocused window (press-before-focus).
        {
            let (mut h, mut time, at) = setup();
            let start = h.app.cam;
            run_frame(&mut h, &mut time, vec![Event::WindowFocused(false)], false);
            run_frame(
                &mut h,
                &mut time,
                vec![
                    Event::PointerMoved(at),
                    Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE },
                ],
                false,
            );
            run_frame(
                &mut h,
                &mut time,
                vec![Event::WindowFocused(true), Event::ModifiersChanged(Modifiers::SHIFT), Event::PointerMoved(at + vec2(0.0, 40.0))],
                true,
            );
            let end = h.app.cam;
            assert!((end.yaw - start.yaw).abs() < 1e-9 && (end.pitch - start.pitch).abs() < 1e-9, "case 3 must zoom, not orbit: {end:?}");
            assert!((end.distance - start.distance).abs() > 1e-3, "case 3 must change camera distance");
        }

        // Case 4: Regression guard — a plain middle orbit begun while focused stays orbit even if
        // Ctrl is pressed partway through (#9557).
        {
            let (mut h, mut time, at) = setup();
            let start = h.app.cam;
            run_frame(&mut h, &mut time, vec![Event::ModifiersChanged(Modifiers::NONE), Event::PointerMoved(at)], true);
            run_frame(
                &mut h,
                &mut time,
                vec![Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE }],
                true,
            );
            for i in 1..=4 {
                run_frame(&mut h, &mut time, vec![Event::PointerMoved(at + vec2(10.0 * i as f32, 0.0))], true);
            }
            let mid = h.app.cam;
            assert!((mid.yaw - start.yaw).abs() > 1e-3, "focused plain middle drag orbits");
            run_frame(&mut h, &mut time, vec![Event::ModifiersChanged(ctrl)], true);
            for i in 5..=8 {
                run_frame(&mut h, &mut time, vec![Event::PointerMoved(at + vec2(10.0 * i as f32, 0.0))], true);
            }
            let end = h.app.cam;
            assert!((end.yaw - mid.yaw).abs() > 1e-3, "focused orbit keeps orbiting after Ctrl is pressed");
        }
    }
}
