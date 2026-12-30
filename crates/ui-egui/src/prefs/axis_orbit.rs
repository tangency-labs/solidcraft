//! The X, Y and Z orbit keys (`axis_orbit_keys`, #5398): pressed during a mouse orbit drag, one of
//! them turns the model about that axis alone while it is held.
use super::*;
use crate::ui_kit;
use cad_values::Vec3;

const AXES: [(egui::Key, Vec3); 3] = [(egui::Key::X, Vec3::X), (egui::Key::Y, Vec3::Y), (egui::Key::Z, Vec3::Z)];

/// What the three keys are doing now (`Keymap::axis_keys`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Keys {
    /// The keys that hold the running drag to their axis, the one pressed last at the end.
    turning: Vec<egui::Key>,
    /// The mouse button of that drag, and the window it is in.
    drag: Option<(egui::ViewportId, egui::PointerButton)>,
    /// Every key a drag has taken that is still down, also after that drag: no shortcut or text
    /// field sees it until it comes up.
    taken: Vec<egui::Key>,
    /// X is down since it arrived as Cut. Every repeat of the key is another Cut, with nothing to
    /// tell it from a new press.
    cut_held: bool,
}

#[cfg(test)]
impl Keys {
    /// No key is held for a drag or still kept from the shortcuts.
    pub(crate) fn is_empty(&self) -> bool {
        self.turning.is_empty() && self.taken.is_empty()
    }
}

/// The axis whose key is held now: the one pressed last, when there are several.
pub(crate) fn held(app: &SolveApp) -> Option<Vec3> {
    let key = app.keymap.axis_keys.turning.last()?;
    AXES.iter().find(|(own, _)| own == key).map(|(_, axis)| *axis)
}

/// Whether a press at `at` is the model view's own, as navigation takes it: nothing lies over the
/// view there (a window, a menu, a panel, the view's own controls).
fn view_takes(app: &SolveApp, ctx: &egui::Context, at: egui::Pos2) -> bool {
    let Some(rect) = app.viewport.rect.filter(|rect| rect.contains(at)) else { return false };
    let bar = app.viewport.layout.as_ref().map(|layout| layout.navigation);
    let readout = crate::view_angles::readout_rect(ctx, rect).filter(|_| app.preferences.show_view_angles);
    ctx.layer_id_at(at).is_none_or(|layer| layer.order == egui::Order::Background)
        && !crate::shell::covered(app, at)
        && !crate::viewport::axis_rect(app, rect).contains(at)
        && ![bar, readout].into_iter().flatten().any(|control| control.contains(at))
}

/// The mouse button that orbits the view now. The drag itself starts only once the pointer has
/// moved, and a key pressed before that belongs to it already.
fn orbit_button(app: &SolveApp, ctx: &egui::Context) -> Option<egui::PointerButton> {
    let (down, began, from, mods) = ctx.input(|input| {
        let all = egui::PointerButton::ALL.iter().copied();
        let down: Vec<_> = all.filter(|button| input.pointer.button_down(*button)).collect();
        let began: Vec<_> = down.iter().copied().filter(|button| input.pointer.button_pressed(*button)).collect();
        (down, began, input.pointer.press_origin(), input.modifiers)
    });
    let view = &app.viewport;
    if view.orbit_flip.is_some() {
        // Under way since an earlier frame, so its button was down before this one.
        let mut older = down.iter().copied().filter(|button| !began.contains(button));
        let own = older.clone().find(|button| view.button_nav.is_some_and(|held| held.button == NavButton::of_pointer(*button)));
        if let Some(button) = own.or_else(|| older.next()) {
            return Some(button);
        }
    }
    let in_view = from.is_some_and(|at| view_takes(app, ctx, at));
    down.into_iter().find(|&button| match button {
        // What a left press does is decided as it lands: on empty space or a part, with which keys.
        egui::PointerButton::Primary => view.primary_nav == Some(NavMode::Orbit) || (in_view && view.nav == Some(NavMode::Orbit)),
        // The right button is the marking menu's while that is open.
        egui::PointerButton::Secondary if view.context_menu.is_some() => false,
        _ => in_view && nav_mode(app, NavButton::of_pointer(button), mods) == Some(NavMode::Orbit),
    })
}

/// Follow the three keys, at the start of every frame of each window, before anything takes a key
/// event. A key pressed during an orbit drag turns that drag alone, and stays hidden from every
/// shortcut and text field until it comes up. At any other time the keys are left alone.
pub(crate) fn track(app: &mut SolveApp, ctx: &egui::Context) {
    let mut keys = std::mem::take(&mut app.keymap.axis_keys);
    if !app.preferences.axis_orbit_keys {
        return;
    }
    let orbit = orbit_button(app, ctx);
    let window = ctx.viewport_id();
    ctx.input_mut(|input| {
        // The drag is over once its button came up, also when it is down again already.
        if keys.drag.is_some_and(|(own, button)| own == window && (!input.pointer.button_down(button) || input.pointer.button_pressed(button))) {
            keys.turning.clear();
            keys.drag = None;
        }
        // egui's own list of held keys lacks one that arrived as Cut.
        let x_was_down = input.keys_down.contains(&egui::Key::X);
        // The text a key types follows its press. On some layouts it is not the key's name.
        let mut types = false;
        input.events.retain(|event| {
            let (key, pressed, repeat) = match event {
                egui::Event::Key { key, pressed, repeat, .. } => (*key, *pressed, *repeat || (*key == egui::Key::X && keys.cut_held)),
                // Where the orbit needs Ctrl, X arrives as Cut.
                egui::Event::Cut => (egui::Key::X, true, std::mem::replace(&mut keys.cut_held, true) || x_was_down),
                egui::Event::Text(_) => return !std::mem::take(&mut types),
                egui::Event::WindowFocused(false) => {
                    keys = Keys::default();
                    return true;
                }
                _ => return true,
            };
            if key == egui::Key::X && !pressed {
                keys.cut_held = false;
            }
            if pressed {
                types = false;
            }
            if !AXES.iter().any(|(own, _)| *own == key) {
                return true;
            }
            let taken = keys.taken.contains(&key);
            if !pressed {
                keys.turning.retain(|other| *other != key);
                keys.taken.retain(|other| *other != key);
                return !taken;
            }
            if !taken {
                let Some(button) = orbit.filter(|_| !repeat) else { return true };
                keys.drag = Some((window, button));
                keys.turning.push(key);
                keys.taken.push(key);
            }
            types = true;
            false
        });
    });
    app.keymap.axis_keys = keys;
}

/// The setting's row, under the other keys of Preferences › Navigation › Orbit style.
pub(super) fn row(app: &mut SolveApp, ui: &mut egui::Ui) {
    let help = tr!(app, "nav.axis_orbit_keys.help");
    let shown = ui_kit::checkbox(ui, tr!(app, "nav.axis_orbit_keys.label"), &mut app.preferences.axis_orbit_keys).backing_on_hover_text(help);
    crate::scenario::publish_target("prefs:axis_orbit_keys", shown.rect);
}
