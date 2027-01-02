//! The view navigator for any camera: the signed axes, or the user's own body ([`crate::view_gizmo`]).
//! It gets a place and a camera, and answers with what the user chose. It turns nothing itself,
//! so each caller turns its own camera. The model space is one ([`super::axis_view`]).
use super::*;
use crate::view_compass::{Compass, Drag, Orbit, ViewAction};
use serde_json::Value;

/// A navigator for one frame.
pub(super) struct Navigator {
    pub shown: crate::view_gizmo::Shown,
    /// The view it stands in. A pointer outside it can't act on the navigator.
    pub within: Rect,
    pub place: Rect,
    pub centre: Pos2,
    pub camera: Camera,
    /// The paper and the ink of the drawing sheet it stands on ([`Compass::sheet`]). None in the model space.
    pub sheet: Option<(Color32, Color32)>,
    /// Offer Turn Around.
    pub turn_around: bool,
}

impl Navigator {
    /// It shows the user's own body, not the axes.
    pub fn is_body(&self) -> bool {
        self.shown.style == crate::prefs::NavigatorStyle::Custom && self.shown.shape.is_some()
    }
}

/// What the user chose on a navigator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Chosen {
    /// The tip of an axis, by the direction it points in.
    Tip(Vec3),
    /// A face of the user's body, by its outward normal.
    Face(Vec3),
    /// A turn by its `view.navigate` name (`degrees`: smaller than its usual step).
    Turn {
        action: &'static str,
        degrees: Option<f64>,
    },
    Home,
    /// The menu, asked for by a right-click there.
    Menu(Pos2),
}

/// Follow a drag on the navigator. Call it before [`show`], and turn the camera in between: then
/// the navigator is drawn as the frame's drag leaves it.
pub(super) fn drag(app: &SolveApp, ui: &egui::Ui, nav: &Navigator, drag: &mut Drag) -> Orbit {
    let pos = ui.input(|i| i.pointer.interact_pos());
    let may_start = ui.is_enabled() && ui.rect_contains_pointer(nav.within) && !pos.is_some_and(|p| crate::shell::covered(app, p));
    crate::view_compass::orbit(ui, drag, may_start, |p| if nav.is_body() { body_gizmo::drag_origin(nav, p) } else { nav.place.contains(p) })
}

/// Draw the navigator. The answer is what this frame's click chose.
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, nav: &Navigator, orbit: &Orbit) -> Option<Chosen> {
    crate::scenario::publish_rect("axis_view:outer", nav.place);
    if nav.is_body() { body_gizmo::show(app, ui, nav, orbit) } else { axes(app, ui, nav, orbit) }
}

fn axes(app: &SolveApp, ui: &mut egui::Ui, nav: &Navigator, orbit: &Orbit) -> Option<Chosen> {
    let dragging = ui.ctx().dragged_id().is_some() || ui.ctx().drag_stopped_id().is_some();
    let compass = Compass {
        clip: nav.within,
        centre: nav.centre,
        sheet: nav.sheet,
        scale: compass_scale(nav.place),
        axes: view_axes(&nav.camera),
        hover: (!dragging)
            .then(|| ui.input(|i| i.pointer.hover_pos()))
            .flatten()
            .filter(|p| ui.is_enabled() && ui.rect_contains_pointer(nav.within) && !crate::shell::covered(app, *p)),
        orbiting: orbit.orbiting,
        snap_hint: !app.preferences.navigation.free_orbit,
        home_label: solidcraft_ui_text::tr_label("Home view").to_owned(),
        turn_around_label: nav.turn_around.then(|| tr!(app, "ui.navigator_turn_around").to_owned()),
    };
    crate::view_compass::show(ui, &compass).map(|action| match action {
        ViewAction::Snap { direction, .. } => Chosen::Tip(Vec3::from(direction)),
        ViewAction::Home => Chosen::Home,
        ViewAction::TurnAround => Chosen::Turn { action: "turn_around", degrees: None },
    })
}

/// The `view.navigate` parameters that turn `from` as chosen. `None` for Home and the menu, which
/// are not turns from the camera as it is.
pub(super) fn request(from: &Camera, chosen: Chosen) -> Option<Value> {
    let mut params = json!({ "camera": from });
    let direction = match chosen {
        // The tip the view already looks from turns it round (#21480).
        Chosen::Tip(d) => Some(if cad_geom::vector::directions_aligned(from.back().into(), d.into(), 0.9999, false) { -d } else { d }),
        Chosen::Face(normal) => Some(normal),
        Chosen::Turn { action, degrees } => {
            params["action"] = json!(action);
            if let Some(degrees) = degrees {
                params["degrees"] = json!(degrees);
            }
            None
        }
        Chosen::Home | Chosen::Menu(_) => return None,
    };
    if let Some(d) = direction.map(|d| from.to_frame(d)) {
        params["direction"] = json!([d.x, d.y, d.z]);
    }
    Some(params)
}
