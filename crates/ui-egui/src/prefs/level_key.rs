//! The Keep level key (`level_key`, #29141): held during a mouse or trackpad orbit, it keeps the
//! view level. Any key, unless something else has it.
use super::*;
use crate::ui_kit;

/// The key chosen in Preferences › Navigation › Orbit style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LevelKey {
    Off,
    /// Alt/Option or Ctrl/Cmd.
    Modifier(FreeOrbitKey),
    /// Any other key: a letter, a digit, a symbol, a function key.
    Plain(egui::Key),
}

/// What already has a key, so it can't be the Keep level key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    /// The mouse or trackpad mapping: with the key held, the orbit is this instead (or needs it).
    Mouse(NavMode),
    /// The setting with this label, another "while holding" key.
    Holding(&'static str),
    /// A command's shortcut, with the key alone or with the Shift an orbit may need.
    Shortcut(&'static str),
    /// The app's own key: F2 renames, Escape cancels, Space held pans.
    App,
}

impl LevelKey {
    /// The setting's text: `none`, `alt`, `ctrl`, or a key's name (`R`, `7`, `Space`), in any case.
    pub(crate) fn parse(text: &str) -> Option<LevelKey> {
        let text = text.trim();
        if let Some(key) = FreeOrbitKey::parse(&text.to_ascii_lowercase()) {
            return Some(if key == FreeOrbitKey::Off { LevelKey::Off } else { LevelKey::Modifier(key) });
        }
        egui::Key::ALL.iter().copied().find(|key| key.name().eq_ignore_ascii_case(text)).filter(|key| can_be_held(*key)).map(LevelKey::Plain)
    }

    /// The chosen key (no key for an unknown one).
    pub(crate) fn of(app: &SolveApp) -> LevelKey {
        Self::parse(&app.preferences.level_key).unwrap_or(LevelKey::Off)
    }

    /// The setting's text for this key.
    pub(crate) fn id(self) -> String {
        match self {
            LevelKey::Off => "none".into(),
            LevelKey::Modifier(FreeOrbitKey::Ctrl) => "ctrl".into(),
            LevelKey::Modifier(_) => "alt".into(),
            LevelKey::Plain(key) => key.name().into(),
        }
    }

    /// The key as Preferences names it.
    fn label(self) -> String {
        match self {
            LevelKey::Off => tr!("nav.buttons.no_key").to_string(),
            LevelKey::Modifier(FreeOrbitKey::Ctrl) => "Ctrl/Cmd".into(),
            LevelKey::Modifier(_) => "Alt/Option".into(),
            LevelKey::Plain(key) => key.name().into(),
        }
    }

    /// The modifier this key is, or no key: what a gesture is read without (`FreeOrbitKey::released`).
    pub(crate) fn modifier(self) -> FreeOrbitKey {
        match self {
            LevelKey::Modifier(key) => key,
            LevelKey::Off | LevelKey::Plain(_) => FreeOrbitKey::Off,
        }
    }

    /// Whether the key is down now.
    pub(crate) fn held(self, app: &SolveApp, modifiers: Modifiers) -> bool {
        match self {
            LevelKey::Off => false,
            LevelKey::Modifier(key) => key.held(modifiers),
            LevelKey::Plain(own) => app.keymap.level_down == Some(own),
        }
    }

    /// Whether a key event is this key. With Shift down a digit or symbol key reports another
    /// character (1 gives !), so those are also known by their place on the keyboard; a letter
    /// keeps its name, and its place has another letter on some layouts.
    fn is_event(self, key: egui::Key, physical: Option<egui::Key>) -> bool {
        let LevelKey::Plain(own) = self else { return false };
        let name = own.name();
        let letter = name.len() == 1 && name.bytes().all(|b| b.is_ascii_uppercase());
        key == own || (!letter && physical == Some(own))
    }

    /// What has this key already under the current settings and shortcuts.
    pub(crate) fn taken(self, app: &SolveApp) -> Option<Taken> {
        self.taken_in(app, &app.preferences)
    }

    /// [`Self::taken`] under `prefs`, which may not be applied yet.
    fn taken_in(self, app: &SolveApp, prefs: &Prefs) -> Option<Taken> {
        match self {
            LevelKey::Off => None,
            LevelKey::Modifier(key) => {
                let is = |id: &str| FreeOrbitKey::parse(id) == Some(key);
                if is(&prefs.navigation.free_orbit_key) {
                    Some(Taken::Holding("nav.free_orbit_key.label"))
                } else if is(&prefs.navigation.roll_key) {
                    Some(Taken::Holding("nav.roll_key.label"))
                } else {
                    // A command can have the bare modifier as its shortcut, alone or with Shift.
                    let pressed = if key == FreeOrbitKey::Alt { egui::Key::AltLeft } else { egui::Key::ControlLeft };
                    let names = [Modifiers::NONE, Modifiers::SHIFT].map(|mods| crate::keymap::key_name(pressed, mods));
                    names
                        .iter()
                        .find_map(|name| crate::keymap::commands_ruling_out(app, name).first().copied())
                        .map(Taken::Shortcut)
                        .or_else(|| mouse_use(prefs, key).map(Taken::Mouse))
                }
            }
            // Space held is the momentary pan: a drag with it pans and can't keep the view level.
            LevelKey::Plain(egui::Key::Space) => Some(Taken::App),
            LevelKey::Plain(key) => {
                // Shift may be down too: a two-finger or middle-button orbit needs it in Fusion.
                let names = [Modifiers::NONE, Modifiers::SHIFT].map(|mods| crate::keymap::key_name(key, mods));
                if names.iter().any(|name| crate::keymap::RESERVED.contains(&name.as_str())) {
                    return Some(Taken::App);
                }
                names.iter().find_map(|name| crate::keymap::commands_ruling_out(app, name).first().copied()).map(Taken::Shortcut)
            }
        }
    }
}

/// The Keep level key as it works now: no key where something else has it.
pub(crate) fn active(app: &SolveApp) -> LevelKey {
    let key = LevelKey::of(app);
    if key.taken(app).is_some() { LevelKey::Off } else { key }
}

/// Every key but the ones dialogs and fields need (Escape, Enter, Tab), the clipboard keys,
/// the lock keys (they latch, so letting go is not seen) and the modifier keys, which have their own choices. The app's other keys are [`Taken::App`].
fn can_be_held(key: egui::Key) -> bool {
    use egui::Key;
    !matches!(
        key,
        Key::Escape
            | Key::Enter
            | Key::Tab
            | Key::Copy
            | Key::Cut
            | Key::Paste
            | Key::CapsLock
            | Key::NumLock
            | Key::ScrollLock
            | Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

/// Follow the chosen key, at the start of every frame of each window, before anything takes a key
/// event. A window that loses the focus never sees the key come up. The key that is down is kept,
/// so a key held while the setting changes to another is not taken for the new one.
pub(crate) fn track(app: &mut SolveApp, ctx: &egui::Context) {
    let key = LevelKey::of(app);
    let LevelKey::Plain(own) = key else {
        app.keymap.level_down = None;
        return;
    };
    let mut down = app.keymap.level_down == Some(own);
    ctx.input(|input| {
        for event in &input.events {
            match event {
                egui::Event::WindowFocused(false) => down = false,
                egui::Event::Key { key: pressed_key, physical_key, pressed, .. } if key.is_event(*pressed_key, *physical_key) => down = *pressed,
                _ => {}
            }
        }
    });
    app.keymap.level_down = down.then_some(own);
}

/// What the mouse mapping uses `key` for, when no orbit goes on with the key held beside it: the
/// mode the key turns an orbit into, or Orbit where the orbit itself needs the key.
fn mouse_use(prefs: &Prefs, key: FreeOrbitKey) -> Option<NavMode> {
    let mode = |button: NavButton, mods: Modifiers| match nav_choice(prefs, button) {
        Some(choice) => choice.mode.filter(|_| choice.keys.held(mods)),
        None => nav_preset(&prefs.navigation.nav).mode(button, mods),
    };
    let extra = if key == FreeOrbitKey::Alt { Modifiers::ALT } else { Modifiers::COMMAND };
    // A two-finger orbit is read without the key; with Ctrl/Cmd the same fingers zoom.
    if key == FreeOrbitKey::Alt && prefs.trackpad_pans() && prefs.trackpad_scroll().modes_differ() {
        return None;
    }
    let mut instead = None;
    for button in NavButton::ALL {
        for base in [
            Modifiers::NONE,
            Modifiers::SHIFT,
            Modifiers::COMMAND,
            Modifiers::ALT,
            Modifiers::SHIFT | Modifiers::COMMAND,
            Modifiers::SHIFT | Modifiers::ALT,
        ] {
            if key.held(base) {
                continue;
            }
            match (mode(button, base), mode(button, base | extra)) {
                (Some(NavMode::Orbit), Some(NavMode::Orbit)) => return None,
                (Some(NavMode::Orbit), Some(other)) => instead = Some(other),
                (_, Some(NavMode::Orbit)) => instead = instead.or(Some(NavMode::Orbit)),
                _ => {}
            }
        }
    }
    instead
}

/// Why `key` can't be used, naming what has it.
fn reason(app: &SolveApp, key: &str, taken: Taken) -> String {
    match taken {
        Taken::Mouse(mode) => {
            let action = match mode {
                NavMode::Orbit => tr!(app, "ui.orbit"),
                NavMode::Pan => tr!(app, "ui.pan"),
                NavMode::Zoom => tr!(app, "ui.zoom"),
            };
            tr!("nav.level_key.taken_mouse", key = key, action = action)
        }
        Taken::Holding(label) => tr!("nav.level_key.taken_holding", key = key, setting = app.tr_by_id(label)),
        Taken::Shortcut(id) => {
            let command = solidcraft_engine::find_command(id).map_or(id, |spec| app.tr_command(spec.id, spec.label));
            tr!("nav.level_key.taken_shortcut", key = key, command = command)
        }
        Taken::App => tr!("nav.level_key.unusable", key = key),
    }
}

/// A `level_key` asked for through the control channel (`ui.prefs`): refused when something else
/// has the key, as in Preferences. A settings profile sets one preference at a time, so it isn't
/// refused; a key that is taken then does nothing and Preferences says why.
pub(super) fn check_request(app: &SolveApp, new: &Prefs, p: &serde_json::Value) -> Result<(), String> {
    if p.get("level_key").is_none() || new.level_key == app.preferences.level_key {
        return Ok(());
    }
    let key = LevelKey::parse(&new.level_key).unwrap_or(LevelKey::Off);
    match key.taken_in(app, new) {
        Some(taken) => Err(reason(app, &key.label(), taken)),
        None => Ok(()),
    }
}

/// The first key pressed while the row waits for one; `Some(None)` cancels (Escape, or the window
/// lost the focus).
fn pressed(input: &egui::InputState) -> Option<Option<egui::Key>> {
    input.events.iter().find_map(|event| match event {
        egui::Event::WindowFocused(false) | egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => Some(None),
        egui::Event::Key { key, pressed: true, repeat: false, .. } => Some(Some(*key)),
        _ => None,
    })
}

/// Use the key just pressed, or keep the old one and say why.
fn choose(app: &mut SolveApp, key: egui::Key) {
    use egui::Key;
    let (name, choice) = match key {
        Key::ShiftLeft | Key::ShiftRight => ("Shift".to_string(), Err(Taken::Mouse(NavMode::Orbit))),
        Key::AltLeft | Key::AltRight => ("Alt/Option".to_string(), Ok(LevelKey::Modifier(FreeOrbitKey::Alt))),
        Key::ControlLeft | Key::ControlRight | Key::SuperLeft | Key::SuperRight => {
            ("Ctrl/Cmd".to_string(), Ok(LevelKey::Modifier(FreeOrbitKey::Ctrl)))
        }
        key if can_be_held(key) => (key.name().to_string(), Ok(LevelKey::Plain(key))),
        key => (key.name().to_string(), Err(Taken::App)),
    };
    match choice.and_then(|key| key.taken(app).map_or(Ok(key), Err)) {
        Ok(key) => app.preferences.level_key = key.id(),
        Err(taken) => app.keymap.level_error = Some(reason(app, &name, taken)),
    }
}

/// The Keep level row: click, then press a key; the cross goes back to no key. A key something
/// else has is refused under the row.
pub(super) fn row(app: &mut SolveApp, ui: &mut egui::Ui, t: &Tokens) {
    // Going back to the Preferences search to type ends the wait, as it does for a shortcut: the
    // keys are the search's then.
    if crate::keymap::recording_level(app) && ui.ctx().memory(|m| m.has_focus(crate::prefs::search_id())) {
        crate::keymap::stop_capture(app);
    }
    if crate::keymap::recording_level(app) {
        if let Some(key) = ui.input(pressed) {
            crate::keymap::stop_capture(app);
            if let Some(key) = key {
                choose(app, key);
            }
        }
        // The row owns the keys while it waits: none of them types, presses a button or closes the page.
        ui.input_mut(|i| i.events.retain(|event| !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_))));
    }
    let label = tr!(app, "nav.level_key.label");
    let width = ui_kit::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
    ui_kit::settings_form(ui, width, |ui| {
        ui_kit::settings_row_help(ui, label, tr!(app, "nav.level_key.help"), |ui| {
            let current = LevelKey::of(app);
            let waiting = crate::keymap::recording_level(app);
            let chord = if current == LevelKey::Off { String::new() } else { current.label() };
            let binding = if waiting {
                ui_kit::button(ui, tr!(app, "nav.level_key.press"), ui_kit::Button::Primary)
            } else {
                ui_kit::shortcut_binding(ui, &chord, tr!(app, "nav.buttons.no_key"), true)
            };
            crate::scenario::publish_target("prefs:level_key", binding.rect);
            if binding.clicked() {
                binding.surrender_focus();
                crate::keymap::stop_capture(app);
                if !waiting {
                    crate::keymap::record_level(app);
                }
            }
            if !waiting && current != LevelKey::Off {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(t.control_height), egui::Sense::hover());
                let clear = ui_kit::bare_icon_button_at(ui, rect, "close", app.tr_label("Remove"));
                crate::scenario::publish_target("prefs:level_key:clear", clear.rect);
                if clear.clicked() {
                    crate::keymap::stop_capture(app);
                    app.preferences.level_key = LevelKey::Off.id();
                }
            }
        });
    });
    // The refusal of the last key pressed, or why the chosen key does nothing now: another setting
    // or a shortcut took it later.
    let current = LevelKey::of(app);
    let note = app.keymap.level_error.clone().or_else(|| current.taken(app).map(|taken| reason(app, &current.label(), taken)));
    if let Some(note) = note {
        let shown = ui_kit::text(ui, &note, ui_kit::Text::Report("level_key_message", true));
        crate::scenario::publish_target("prefs:level_key:message", shown.rect);
    }
}
