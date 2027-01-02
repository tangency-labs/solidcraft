//! The orbit and roll arrows, Home button and view command shared by the custom body navigator.
use super::navigator::Chosen;
use super::*;
use crate::icons::navigation::{arrow, curved_arrow};

pub(super) const SIZE: f32 = 112.0;
// Paint and picking use the same original coordinate space, scaled as a group.
pub(super) const DESIGN_SIZE: f32 = 164.0;
/// Reduction factor for fine rotation steps on the custom Navigator when Shift is held (#26173).
const FINE_DIVISOR: f64 = 10.0;
const FINE_DEGREES: f64 = 90.0 / FINE_DIVISOR;

/// Orbit pivot for the custom Navigator: the world origin when Orbit around is Origin,
/// else the model's visible center (`view_middle`) or bounding-box center so turns don't wobble
/// around an off-center layout framing target (#26176).
pub(super) fn custom_pivot(app: &SolveApp) -> Option<Vec3> {
    if app.preferences.navigation.orbit_around == crate::prefs::OrbitAround::Origin {
        return Some(Vec3::ZERO);
    }
    if let Some(rect) = app.viewport.rect
        && let Some(p) = crate::navigation::view_middle(app, rect)
    {
        return Some(p);
    }
    let bounds = crate::viewport::view_bounds(app);
    (!bounds.is_empty() && bounds.min.is_finite() && bounds.max.is_finite()).then(|| bounds.center())
}

/// One control: `action` is its `view.navigate` name, or `home`. True while the pointer is over it.
fn control(ui: &mut egui::Ui, bounds: Rect, action: &'static str, degrees: Option<f64>, tooltip: &str, chosen: &mut Option<Chosen>) -> bool {
    crate::scenario::publish_handle(&format!("navigator:control:{action}"), bounds.center());
    let response = ui.interact(bounds, ui.scope_id().with(("navigator", action)), Sense::click()).backing_on_hover_text(tooltip);
    let hover = response.hovered();
    if response.clicked() {
        *chosen = Some(if action == "home" { Chosen::Home } else { Chosen::Turn { action, degrees } });
    }
    // The control takes the right-click from the viewport under it: ask for the gizmo's menu.
    if response.secondary_clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        *chosen = Some(Chosen::Menu(at));
    }
    hover
}

/// Preferences › Navigation: "Invert the rotation arrows" (#10254). With it on, an
/// arrow orbits the camera the way the arrow points (camera-centric)
/// instead of rotating the view toward the side the arrow sits on, so left and right, and up and
/// down, trade places. The tooltip names the action actually performed. The curved roll arrows
/// are not inverted: they name the rotation they perform, not a direction.
fn inverted_arrow(action: &str) -> Option<&'static str> {
    match action {
        "left" => Some("right"),
        "right" => Some("left"),
        "up" => Some("down"),
        "down" => Some("up"),
        _ => None,
    }
}

/// Preferences › Navigation: "Invert the curved roll arrows" (#10483). With it on, the two
/// curved arrows at the navigator's corner roll the view the other way within the screen plane: the
/// clockwise arrow rolls counterclockwise and the counterclockwise arrow rolls clockwise. The
/// arrow keeps its curl; the tooltip names the roll actually performed.
fn inverted_roll(action: &str) -> Option<&'static str> {
    match action {
        "clockwise" => Some("counterclockwise"),
        "counterclockwise" => Some("clockwise"),
        _ => None,
    }
}

fn arrow_tooltip(action: &str, fine: bool) -> &'static str {
    match (action, fine) {
        ("left", true) => "Orbit left 9°",
        ("left", false) => "Orbit left 90° (Shift: 9°)",
        ("right", true) => "Orbit right 9°",
        ("right", false) => "Orbit right 90° (Shift: 9°)",
        ("up", true) => "Orbit up 9°",
        ("up", false) => "Orbit up 90° (Shift: 9°)",
        ("down", true) => "Orbit down 9°",
        ("down", false) => "Orbit down 90° (Shift: 9°)",
        ("clockwise", true) => "Rotate view clockwise 9°",
        ("clockwise", false) => "Rotate view clockwise 90° (Shift: 9°)",
        ("counterclockwise", true) => "Rotate view counterclockwise 9°",
        ("counterclockwise", false) => "Rotate view counterclockwise 90° (Shift: 9°)",
        _ => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn corner_button(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    center: Pos2,
    scale: f32,
    active: bool,
    t: Tokens,
    target: &str,
    action: &'static str,
    tooltip: &str,
    chosen: &mut Option<Chosen>,
) {
    let bounds = Rect::from_center_size(center, vec2(26.0, 26.0) * scale);
    crate::scenario::publish_target(target, bounds);
    let hover = control(ui, bounds, action, None, tooltip, chosen);
    if active {
        icons::paint_icon(painter, bounds.shrink(4.0 * scale), action, f32::from((if hover { t.accent } else { t.navigator_face }).a()) / 255.0);
    }
}

/// The Home button at the top left of a gizmo centred at `c`, painted while it is `active`.
pub(super) fn home(ui: &mut egui::Ui, painter: &egui::Painter, c: Pos2, scale: f32, active: bool, t: Tokens, chosen: &mut Option<Chosen>) {
    // The same words as the axis view's Home: this button goes to the design's Home view when the
    // design keeps one, so it does not always show the isometric view (#25913).
    corner_button(
        ui,
        painter,
        c + vec2(-65.0, -65.0) * scale,
        scale,
        active,
        t,
        "axis_view:home",
        "home",
        solidcraft_ui_text::tr_label("Home view"),
        chosen,
    );
}

/// The Turn Around button at the bottom right of the custom navigator centred at `c`, flipping
/// 180° around screen-up to the opposite side (#26173).
#[allow(clippy::too_many_arguments)]
pub(super) fn turn_around(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    c: Pos2,
    scale: f32,
    active: bool,
    t: Tokens,
    chosen: &mut Option<Chosen>,
) {
    corner_button(
        ui,
        painter,
        c + vec2(65.0, 65.0) * scale,
        scale,
        active,
        t,
        "axis_view:turn_around",
        "turn_around",
        tr!(app, "ui.navigator_turn_around"),
        chosen,
    );
}

/// The four orbit arrows and the two roll arrows around a gizmo centred at `c`: painted while the gizmo is `active`.
#[allow(clippy::too_many_arguments)]
pub(super) fn arrows(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    c: Pos2,
    scale: f32,
    active: bool,
    t: Tokens,
    chosen: &mut Option<Chosen>,
) {
    let fine = ui.input(|i| i.modifiers.shift);
    let degrees = fine.then_some(FINE_DEGREES);
    let (distance, button_size) = (74.0, 16.0);
    for (action, offset, direction) in [
        ("left", vec2(-distance, 0.0), vec2(1.0, 0.0)),
        ("right", vec2(distance, 0.0), vec2(-1.0, 0.0)),
        ("up", vec2(0.0, -distance), vec2(0.0, 1.0)),
        ("down", vec2(0.0, distance), vec2(0.0, -1.0)),
    ] {
        let action = app.preferences.navigation.invert_navigator_arrows.then(|| inverted_arrow(action)).flatten().unwrap_or(action);
        let at = c + offset * scale;
        let hovered =
            control(ui, Rect::from_center_size(at, vec2(button_size, button_size) * scale), action, degrees, arrow_tooltip(action, fine), chosen);
        if active {
            arrow(painter, at, direction * scale, hovered, t);
        }
    }
    for (action, offset, size, clockwise) in
        [("counterclockwise", vec2(42.0, -72.0), vec2(40.0, 20.0), false), ("clockwise", vec2(72.0, -42.0), vec2(20.0, 40.0), true)]
    {
        let action = app.preferences.navigation.invert_curved_roll_arrows.then(|| inverted_roll(action)).flatten().unwrap_or(action);
        let hovered = control(ui, Rect::from_center_size(c + offset * scale, size * scale), action, degrees, arrow_tooltip(action, fine), chosen);
        if active {
            curved_arrow(painter, c + vec2(42.0, -42.0) * scale, clockwise, hovered, t, scale);
        }
    }
}
