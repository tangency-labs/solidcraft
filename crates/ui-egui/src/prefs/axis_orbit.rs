//! The X, Y and Z orbit keys (`axis_orbit_keys`, #5398): pressed during a mouse orbit drag, one of
//! them turns the model about that axis alone while it is held.
use super::*;
use crate::ui_kit;
use cad_values::Vec3;

const AXES: [(egui::Key, Vec3); 3] = [(egui::Key::X, Vec3::X), (egui::Key::Y, Vec3::Y), (egui::Key::Z, Vec3::Z)];

/// The axis whose key is held now: the one pressed last, when there are several.
pub(crate) fn held(app: &SolveApp) -> Option<Vec3> {
    let key = app.keymap.axis_down.last()?;
    AXES.iter().find(|(own, _)| own == key).map(|(_, axis)| *axis)
}

/// Whether a mouse button that orbits is down in the view. The drag itself starts only once the
/// pointer has moved, and a key pressed before that belongs to it already.
fn orbiting(app: &SolveApp, input: &egui::InputState) -> bool {
    if app.viewport.orbit_flip.is_some() {
        return true;
    }
    let in_view = input.pointer.press_origin().zip(app.viewport.rect).is_some_and(|(at, rect)| rect.contains(at));
    in_view
        && egui::PointerButton::ALL.iter().any(|&button| {
            input.pointer.button_down(button)
                && (button == egui::PointerButton::Primary && app.viewport.nav == Some(NavMode::Orbit)
                    || nav_mode(app, NavButton::of_pointer(button), input.modifiers) == Some(NavMode::Orbit))
        })
}

/// Follow the three keys, at the start of every frame of each window, before anything takes a key
/// event. A key pressed during an orbit drag is the drag's until it comes up: no shortcut or text
/// field sees it. At any other time the keys are left alone.
pub(crate) fn track(app: &mut SolveApp, ctx: &egui::Context) {
    let mut down = std::mem::take(&mut app.keymap.axis_down);
    if !app.preferences.axis_orbit_keys {
        return;
    }
    let orbiting = ctx.input(|input| orbiting(app, input));
    if !orbiting && down.is_empty() {
        return;
    }
    ctx.input_mut(|input| {
        let mut typed: Vec<egui::Key> = Vec::new();
        input.events.retain(|event| {
            let (key, pressed, repeat) = match event {
                egui::Event::Key { key, pressed, repeat, .. } => (*key, *pressed, *repeat),
                // Where the orbit needs Ctrl, X arrives as Cut.
                egui::Event::Cut if orbiting => (egui::Key::X, true, false),
                egui::Event::Text(text) => return !typed.iter().any(|key| key.name().eq_ignore_ascii_case(text)),
                egui::Event::WindowFocused(false) => {
                    down.clear();
                    return true;
                }
                _ => return true,
            };
            if !AXES.iter().any(|(own, _)| *own == key) {
                return true;
            }
            let was_down = down.contains(&key);
            if !pressed {
                down.retain(|other| *other != key);
                return !was_down;
            }
            if !was_down && (!orbiting || repeat) {
                return true;
            }
            if !was_down {
                down.push(key);
            }
            typed.push(key);
            false
        });
    });
    app.keymap.axis_down = down;
}

/// The setting's row, under the other keys of Preferences › Navigation › Orbit style.
pub(super) fn row(app: &mut SolveApp, ui: &mut egui::Ui) {
    let help = tr!(app, "nav.axis_orbit_keys.help");
    let shown = ui_kit::checkbox(ui, tr!(app, "nav.axis_orbit_keys.label"), &mut app.preferences.axis_orbit_keys).backing_on_hover_text(help);
    crate::scenario::publish_target("prefs:axis_orbit_keys", shown.rect);
}
