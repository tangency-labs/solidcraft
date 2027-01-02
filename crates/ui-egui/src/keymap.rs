//! Keyboard shortcuts: every command's default key comes from its `CommandSpec`; the user can
//! rebind or clear any of them, or give one several keys (Preferences › Keyboard Shortcuts). A new key that another command
//! already uses is reported and only taken over on request; keys the app itself handles (Esc,
//! Delete, Ctrl+Z…) can't be bound. Changes are kept between runs.
//!
//! A shortcut is one chord (`E`, `Ctrl+Shift+T`) or two pressed one after the other (`N C`,
//! `Ctrl+K Ctrl+D`; #12190). A key alone runs its command at once and never waits, so where it is
//! a command's shortcut it can't also begin one of two keys ([`overlap`]).

use crate::ui_kit::BackingTooltipExt as _;
use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_engine::{CommandSpec, command_specs};

use crate::SolveApp;
use crate::ui_kit;

pub(crate) const DRAG_ZOOM: &str = crate::navigation_slots::ZOOM_TOOL;
/// The command behind the navigation bar's Look At button and its key.
const LOOK_AT: &str = "view.normal_to";

/// Keys the application handles before any command shortcut.
pub const RESERVED: &[&str] = &[
    "Escape",
    "F2",
    "F6",
    "Delete",
    "Backspace",
    "Ctrl+Z",
    "Ctrl+Y",
    "Ctrl+Shift+Z",
    "Ctrl+S",
    "Ctrl+Shift+S",
    "Ctrl+N",
    "Ctrl+O",
    "Ctrl+W",
    "Ctrl+Comma",
    "Ctrl+C",
    "Ctrl+X",
    "Ctrl+V",
    "Ctrl+Shift+V",
    // View keys (`navigation::view_key`).
    "Left",
    "Right",
    "Up",
    "Down",
    "Shift+Left",
    "Shift+Right",
    "Shift+Up",
    "Shift+Down",
    "Ctrl+Left",
    "Ctrl+Right",
    "Ctrl+Up",
    "Ctrl+Down",
    "Alt+Shift+Left",
    "Alt+Shift+Right",
    "Ctrl+8",
    // Keyboard zoom (`navigation::view_key`, #717).
    "PageUp",
    "PageDown",
    "Plus",
    "Shift+Plus",
    "Minus",
    "Equals",
];

/// The most keys one command keeps; more from a settings file are dropped.
const MAX_KEYS: usize = 8;

#[derive(Default)]
pub struct Keymap {
    /// Command id → its keys, the first one shown in menus and tooltips (none: no key). Only the
    /// changed ones.
    pub custom: BTreeMap<String, Vec<String>>,
    /// Asks for the Keyboard Shortcuts page of Preferences (File and Help menus).
    pub open: bool,
    filter: String,
    /// The command waiting for a key press.
    capturing: Option<String>,
    /// Which of its keys the press replaces; one past the last adds a key.
    slot: usize,
    recorder: Recorder,
    /// A key that another command uses: (command, key, its slot, the other commands).
    conflict: Option<(String, String, usize, Vec<String>)>,
    message: Option<String>,
    /// The Keep level row of Preferences › Navigation waits for a key (#29141).
    recording_level: bool,
    /// The Keep level key that is down, when it is not a modifier (`level_key::track`).
    pub(crate) level_down: Option<egui::Key>,
    /// The X, Y and Z keys pressed during an orbit drag (`axis_orbit::track`).
    pub(crate) axis_keys: crate::prefs::axis_orbit::Keys,
    /// Why that row refused the last key pressed.
    pub(crate) level_error: Option<String>,
    /// The first key of a two-key shortcut, pressed and waiting for the second.
    first_key: Option<FirstKey>,
}

/// How long the first key of a two-key shortcut waits for the second.
const SECOND_KEY_SECONDS: f64 = 5.0;

struct FirstKey {
    key: String,
    /// When it was pressed, on the frame clock.
    at: f64,
}

/// A chord is one ordinary key plus modifier state, as in the platform key-event model.
/// The one-second settling period is an editor affordance, not a shortcut activation delay.
const RECORD_SETTLE_SECONDS: f64 = 1.0;

#[derive(Default)]
struct Recorder {
    /// The first chord, once the second key of a two-key shortcut is pressed.
    first: Option<String>,
    key: Option<egui::Key>,
    modifiers: egui::Modifiers,
    changed_at: f64,
    /// The modifiers the chord had when its key was let go. Another key pressed after that is the
    /// second one, and a modifier added since then belongs to it.
    released: Option<egui::Modifiers>,
}

enum Recording {
    Waiting,
    Cancelled,
    MultipleKeys,
    Complete(String),
}

impl Recorder {
    fn add_modifiers(&mut self, modifiers: egui::Modifiers, now: f64) {
        if self.key.is_none() {
            // Before the ordinary key, preview only what is currently held. A modifier
            // pressed and released while choosing a chord must not become part of it.
            self.modifiers = modifiers;
        } else {
            let combined = self.modifiers | modifiers;
            if combined != self.modifiers {
                self.modifiers = combined;
                self.changed_at = now;
            }
        }
    }

    /// The shortcut recorded so far, once it has an ordinary key.
    fn name(&self) -> Option<String> {
        let key = key_name(self.key?, self.modifiers);
        Some(match &self.first {
            Some(first) => format!("{first} {key}"),
            None => key,
        })
    }

    fn preview(&self) -> Option<String> {
        match self.name() {
            Some(name) => Some(format!("{}…", crate::ui_kit::chord_label(&name))),
            None if !self.modifiers.is_none() => Some(format!("{}…", crate::ui_kit::chord_label(&modifier_prefix(self.modifiers, None)))),
            None => None,
        }
    }

    fn hint(&self, input: &egui::InputState) -> &'static str {
        if self.key.is_none() {
            if self.modifiers.is_none() { "ui.shortcut_capture_press" } else { "ui.shortcut_capture_add_key" }
        } else if !input.keys_down.is_empty() || !input.modifiers.is_none() {
            "ui.shortcut_capture_release"
        } else if self.first.is_none() {
            "ui.shortcut_capture_second"
        } else {
            "ui.shortcut_capture_settling"
        }
    }

    fn update(&mut self, input: &egui::InputState) -> Recording {
        self.update_on(input, cfg!(target_os = "windows"))
    }

    /// `windows`: a held AltGr is Ctrl+Alt ([`with_altgr`]).
    fn update_on(&mut self, input: &egui::InputState, windows: bool) -> Recording {
        // Cancel on an actual focus loss. The control channel can legitimately open the
        // recorder while the window is already in the background.
        if input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false))) {
            return Recording::Cancelled;
        }
        let mut altgr = altgr_at_start(input);
        for event in &input.events {
            if let egui::Event::Key { key: egui::Key::AltRight, pressed, .. } = event {
                altgr = *pressed;
            }
            let chord = |modifiers: &egui::Modifiers| with_altgr(*modifiers, altgr, windows);
            match event {
                egui::Event::ModifiersChanged(modifiers) => self.add_modifiers(chord(modifiers), input.time),
                // egui also emits physical left/right modifier key events. They carry
                // modifier state but must never occupy the chord's ordinary-key slot.
                egui::Event::Key {
                    key:
                        egui::Key::ShiftLeft
                        | egui::Key::ShiftRight
                        | egui::Key::ControlLeft
                        | egui::Key::ControlRight
                        | egui::Key::AltLeft
                        | egui::Key::AltRight
                        | egui::Key::SuperLeft
                        | egui::Key::SuperRight,
                    modifiers,
                    ..
                } => self.add_modifiers(chord(modifiers), input.time),
                egui::Event::Key { key, pressed, repeat, modifiers, .. } => {
                    let modifiers = &chord(modifiers);
                    if *pressed && *key == egui::Key::Escape {
                        return Recording::Cancelled;
                    }
                    if *pressed && !repeat {
                        if let Some(previous) = self.key {
                            match self.released.take() {
                                // The key before was let go: this is the second of two.
                                Some(held) if self.first.is_none() => {
                                    self.first = Some(key_name(previous, held));
                                    self.key = None;
                                }
                                None if previous == *key => {}
                                _ => return Recording::MultipleKeys,
                            }
                        }
                        if self.key.is_none() {
                            self.key = Some(*key);
                            self.modifiers = *modifiers;
                            self.changed_at = input.time;
                        }
                    }
                    self.add_modifiers(*modifiers, input.time);
                    if !pressed && self.key == Some(*key) {
                        self.released.get_or_insert(self.modifiers);
                    }
                }
                _ => {}
            }
        }
        self.add_modifiers(with_altgr(input.modifiers, altgr, windows), input.time);
        if let Some(name) = self.name()
            && input.keys_down.is_empty()
            && input.modifiers.is_none()
            && input.time - self.changed_at >= RECORD_SETTLE_SECONDS
        {
            return Recording::Complete(name);
        }
        Recording::Waiting
    }
}

impl Keymap {
    /// One key is saved as a string, as before a command could have several, so older versions
    /// still read it.
    pub fn prefs(&self) -> Value {
        Value::Object(self.custom.iter().map(|(id, keys)| (id.clone(), keys_value(keys))).collect())
    }
    pub fn load(&mut self, v: &Value) {
        self.custom =
            v.as_object().map(|o| o.iter().take(2000).filter_map(|(k, v)| Some((k.clone(), saved_keys(k, v)?))).collect()).unwrap_or_default();
    }
}

/// A command's keys as they are saved: `""` (none), one key, or a list of them.
pub(crate) fn keys_value(keys: &[String]) -> Value {
    match keys {
        [] => json!(""),
        [key] => json!(key),
        _ => json!(keys),
    }
}

/// A command's saved keys: `""` (none), one key, or a list of them.
pub(crate) fn saved_keys(id: &str, v: &Value) -> Option<Vec<String>> {
    let raw: Vec<&str> = match v {
        Value::String(key) => vec![key.as_str()],
        Value::Array(keys) => keys.iter().filter_map(Value::as_str).filter(|k| !k.is_empty()).take(MAX_KEYS).collect(),
        _ => return None,
    };
    if raw.iter().any(|key| key.len() > 256) {
        log::warn!("saved shortcut name exceeds 256 bytes; binding ignored");
        return None;
    }
    let mut keys = Vec::<String>::new();
    for key in raw.into_iter().filter(|key| !key.is_empty()) {
        let Some(key) = canonical_key(key).filter(|key| !reserved_for(id, key)) else {
            log::warn!("invalid or reserved saved shortcut ignored");
            continue;
        };
        if !keys.iter().any(|kept| overlap(kept, &key)) {
            keys.push(key);
        }
    }
    Some(keys)
}

/// Panel bindings own arrows only while shared chrome has actual keyboard focus.
/// Every other application-reserved key remains protected for every command.
pub(crate) fn reserved_for(id: &str, key: &str) -> bool {
    if let Some((first, second)) = key.split_once(' ') {
        return one_chord_only(id) || reserved_for(id, first) || reserved_for(id, second);
    }
    // Undo and Redo own the undo keys: they are ordinary bindings that can be moved or removed.
    (RESERVED.contains(&key) || interface_zoom_key(key))
        && !(matches!(id, "edit.undo" | "edit.redo") && matches!(key, "Ctrl+Z" | "Ctrl+Y" | "Ctrl+Shift+Z"))
        && !(solidcraft_engine::panels::ContextualPanelAction::from_command_id(id).is_some()
            && key.rsplit('+').next().is_some_and(|name| matches!(name, "Left" | "Right" | "Up" | "Down")))
}

/// The first key of a two-key shortcut (`N` of `N C`); none for a shortcut of one.
fn first_of(key: &str) -> Option<&str> {
    key.split_once(' ').map(|(first, _)| first)
}

/// Whether two shortcuts can't both work: they are the same, or one is the key the other begins
/// with. That key runs its command at once, so nothing would be left to wait for.
pub(crate) fn overlap(a: &str, b: &str) -> bool {
    a == b || first_of(a) == Some(b) || first_of(b) == Some(a)
}

/// A command whose key is read while it is held (Drag to Zoom, Hold Snap), or by the panel that has the
/// keyboard: a shortcut of two keys never reaches it.
fn one_chord_only(id: &str) -> bool {
    id == DRAG_ZOOM || id == crate::snap_cycle::HOLD || solidcraft_engine::panels::ContextualPanelAction::from_command_id(id).is_some()
}

/// The interface zoom's keys (`prefs_appearance::zoom_shortcuts`): Ctrl with 0, Minus, Plus or
/// Equals. It takes them before any shortcut, whatever Shift or Alt is held with them, as egui
/// matches its shortcuts.
fn interface_zoom_key(key: &str) -> bool {
    key.starts_with("Ctrl+") && key.rsplit('+').next().is_some_and(|name| matches!(name, "0" | "Minus" | "Plus" | "Equals"))
}

/// Effective registered chords for the host's deferred, focus-checked input path.
pub(crate) fn panel_shortcuts(app: &SolveApp) -> Vec<(solidcraft_engine::panels::ContextualPanelAction, egui::KeyboardShortcut)> {
    use solidcraft_engine::panels::ContextualPanelAction;
    ContextualPanelAction::ALL
        .into_iter()
        .flat_map(|action| {
            keys(app, action.command_id()).into_iter().take(MAX_KEYS).filter_map(move |key| {
                let mut shortcut = chord(&key)?;
                // Ctrl is the existing primary-modifier alias; explicit Ctrl+Cmd
                // continues to require both physical modifiers.
                if shortcut.modifiers.command && !shortcut.modifiers.mac_cmd {
                    shortcut.modifiers.ctrl = false;
                }
                Some((action, shortcut))
            })
        })
        .collect()
}

/// Read the same chord that recording a key produces, independent of case and modifier order.
/// The last token is the key; the preceding tokens are modifiers. Keep the historical primary
/// Ctrl/Cmd alias, explicit Control+Command chords and old physical modifier-key names. Two chords
/// with a space between them are a two-key shortcut; a modifier alone is neither of its keys.
pub(crate) fn canonical_key(text: &str) -> Option<String> {
    let name = |shortcut: egui::KeyboardShortcut| key_name(shortcut.logical_key, shortcut.modifiers);
    if let Some(shortcut) = chord(text) {
        return Some(name(shortcut));
    }
    let mut parts = text.split_whitespace().map(|part| chord(part).filter(|shortcut| !is_modifier(shortcut.logical_key)));
    let (first, second) = (parts.next()??, parts.next()??);
    parts.next().is_none().then(|| format!("{} {}", name(first), name(second)))
}

fn chord(text: &str) -> Option<egui::KeyboardShortcut> {
    if text.len() > 256 {
        return None;
    }
    let text = text.trim();
    if text.is_empty() || (text.starts_with('+') && text != "+") {
        return None;
    }
    let (prefix, name) = if text == "+" {
        ("", "+")
    } else if let Some(prefix) = text.strip_suffix("++") {
        (prefix, "+")
    } else {
        text.rsplit_once('+').unwrap_or(("", text))
    };
    let mut mods = egui::Modifiers::NONE;
    if !prefix.is_empty() {
        for part in prefix.split('+') {
            match part.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods.ctrl = true,
                "cmd" | "command" => mods.mac_cmd = true,
                "alt" | "option" => mods.alt = true,
                "shift" => mods.shift = true,
                _ => return None,
            }
        }
    }
    mods.command = mods.ctrl || mods.mac_cmd;
    let name = name.trim();
    let key = match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" if !mods.ctrl && !mods.mac_cmd => egui::Key::ControlLeft,
        "cmd" | "command" if !mods.ctrl && !mods.mac_cmd => egui::Key::SuperLeft,
        "alt" | "option" if !mods.alt => egui::Key::AltLeft,
        "shift" if !mods.shift => egui::Key::ShiftLeft,
        "esc" => egui::Key::Escape,
        "return" => egui::Key::Enter,
        _ => egui::Key::ALL.iter().copied().find(|key| key.name().eq_ignore_ascii_case(name)).or_else(|| egui::Key::from_name(name))?,
    };
    Some(egui::KeyboardShortcut::new(mods, key))
}

/// A key press as a shortcut name: `E`, `Shift+E`, `Ctrl+Alt+K`, `F5`, `Delete`.
///
/// A modifier key is the shortcut itself, and its two sides are the same shortcut (the app's
/// modifiers collapse them), so a bound Shift key is named `Shift`, not `Shift+ShiftLeft`
/// (#4582).
pub fn key_name(key: egui::Key, mods: egui::Modifiers) -> String {
    let modifier = Modifier::of(key);
    let mut s = modifier_prefix(mods, modifier);
    s.push_str(modifier.map_or_else(|| key.name(), |m| m.name()));
    s
}

/// Whether `key` is the one a shortcut calls `name`: either side of a modifier key, `Shift` say.
pub(crate) fn is_key(key: egui::Key, name: &str) -> bool {
    Modifier::of(key).map_or_else(|| egui::Key::from_name(name) == Some(key), |m| m.name() == name)
}

/// Whether `name`, as a shortcut names it, is a key [`key_held`] can follow.
pub(crate) fn known_key(name: &str) -> bool {
    egui::Key::from_name(name).is_some() || egui::Key::ALL.iter().any(|key| is_key(*key, name))
}

/// Whether the key a shortcut calls `name` is down.
pub(crate) fn key_held(input: &egui::InputState, name: &str) -> bool {
    input.keys_down.iter().any(|key| is_key(*key, name))
}

/// The modifiers in a shortcut name, before the key. `modifier` is the modifier the pressed key
/// is, when it is one: a modifier key is the shortcut itself, so it is not named twice (#4582).
fn modifier_prefix(mods: egui::Modifiers, modifier: Option<Modifier>) -> String {
    let mut s = String::new();
    if (mods.command || mods.ctrl) && modifier != Some(Modifier::Ctrl) {
        s.push_str("Ctrl+");
    }
    // Keep the historical Ctrl/Cmd alias for existing bindings, but don't discard a
    // physical Control pressed together with macOS Command.
    if mods.mac_cmd && mods.ctrl && modifier != Some(Modifier::Ctrl) {
        s.push_str("Cmd+");
    }
    if mods.alt && modifier != Some(Modifier::Alt) {
        s.push_str("Alt+");
    }
    if mods.shift && modifier != Some(Modifier::Shift) {
        s.push_str("Shift+");
    }
    s
}

/// A key event as a shortcut sees it ([`chord_keys`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ChordKey {
    pub key: egui::Key,
    pub pressed: bool,
    pub repeat: bool,
    /// The modifiers egui reported with the key, as `consume_key` matches them.
    pub raw: egui::Modifiers,
    /// The shortcut's modifiers: `raw`, with a held AltGr as Ctrl+Alt ([`with_altgr`]).
    pub modifiers: egui::Modifiers,
}

/// A shortcut's modifiers with AltGr held: Ctrl+Alt on Windows, which means the same by AltGr
/// (#23867). For a layout with an AltGr key, winit reports neither Ctrl nor Alt while the right Alt
/// key is down, so that AltGr+Q types `@`; only the key itself, `AltRight`, says it is held. Text
/// input keeps those modifiers: only shortcuts see Ctrl+Alt. A right Alt that reports Alt (a
/// layout without AltGr) changes nothing, nor does any other platform.
pub(crate) fn with_altgr(mods: egui::Modifiers, altgr: bool, windows: bool) -> egui::Modifiers {
    if windows && altgr && !mods.alt && !mods.ctrl && !mods.mac_cmd { egui::Modifiers { alt: true, ctrl: true, command: true, ..mods } } else { mods }
}

/// Whether the right Alt key is down before the frame's first event.
fn altgr_at_start(input: &egui::InputState) -> bool {
    input
        .events
        .iter()
        .find_map(|e| match e {
            egui::Event::Key { key: egui::Key::AltRight, pressed, .. } => Some(!pressed),
            _ => None,
        })
        .unwrap_or_else(|| input.keys_down.contains(&egui::Key::AltRight))
}

/// The frame's key events in order, each with its shortcut modifiers: AltGr as Ctrl+Alt on
/// Windows ([`with_altgr`]). A modifier key keeps its own: AltGr alone stays `Alt`.
pub(crate) fn chord_keys(input: &egui::InputState) -> Vec<ChordKey> {
    chord_keys_on(input, cfg!(target_os = "windows"))
}

pub(crate) fn chord_keys_on(input: &egui::InputState, windows: bool) -> Vec<ChordKey> {
    let mut altgr = altgr_at_start(input);
    input
        .events
        .iter()
        .filter_map(|e| {
            let egui::Event::Key { key, pressed, repeat, modifiers, .. } = e else { return None };
            if *key == egui::Key::AltRight {
                altgr = *pressed;
            }
            let raw = *modifiers;
            let modifiers = if Modifier::of(*key).is_some() { raw } else { with_altgr(raw, altgr, windows) };
            Some(ChordKey { key: *key, pressed: *pressed, repeat: *repeat, raw, modifiers })
        })
        .collect()
}

/// Whether a key is a modifier by itself (Shift, Ctrl, Alt or Command).
pub(crate) fn is_modifier(key: egui::Key) -> bool {
    Modifier::of(key).is_some()
}

/// The modifier a key is, when it is one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
}

impl Modifier {
    /// The modifier a key is: the left and right keys are the same one.
    fn of(key: egui::Key) -> Option<Self> {
        match key {
            egui::Key::ShiftLeft | egui::Key::ShiftRight => Some(Modifier::Shift),
            egui::Key::ControlLeft | egui::Key::ControlRight => Some(Modifier::Ctrl),
            egui::Key::AltLeft | egui::Key::AltRight => Some(Modifier::Alt),
            // The Super key is the app's Ctrl (the Command key on macOS).
            egui::Key::SuperLeft | egui::Key::SuperRight => Some(Modifier::Ctrl),
            _ => None,
        }
    }

    /// The modifier's name in a shortcut.
    fn name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Ctrl",
            Modifier::Alt => "Alt",
            Modifier::Shift => "Shift",
        }
    }
}

/// The key a command runs from now, the one menus and tooltips show: its first.
pub fn effective(app: &SolveApp, id: &str) -> Option<String> {
    effective_with(&app.keymap, &app.preferences, id)
}

/// [`effective`] without borrowing the whole [`SolveApp`] (for background tabs).
pub(crate) fn effective_with(keymap: &Keymap, preferences: &crate::prefs::Prefs, id: &str) -> Option<String> {
    keys_with(keymap, preferences, id).into_iter().next()
}

/// Every key a command runs from now: the user's own, else the keyboard profile's, else its
/// registered keys.
pub fn keys(app: &SolveApp, id: &str) -> Vec<String> {
    keys_with(&app.keymap, &app.preferences, id)
}

fn keys_with(keymap: &Keymap, preferences: &crate::prefs::Prefs, id: &str) -> Vec<String> {
    match keymap.custom.get(id) {
        Some(keys) => keys.clone(),
        None => base_keys_with(keymap, preferences, id).into_iter().map(str::to_string).collect(),
    }
}

/// The keys a command has until the user changes them: the chosen keyboard profile's (#15302),
/// else its registered keys.
fn base_keys_with<'a>(keymap: &'a Keymap, preferences: &'a crate::prefs::Prefs, id: &str) -> Vec<&'a str> {
    let registered = || default_keys(id, solidcraft_engine::find_command(id).and_then(|c| c.shortcut));
    crate::keyboard_profiles::find(&preferences.keyboard_profile).and_then(|p| p.keys_of_keymap(keymap, id)).unwrap_or_else(registered)
}

/// The command whose own key (one the user set) is `key`, or rules it out ([`overlap`]), when it
/// can't share that key with `id`.
/// A keyboard profile never takes such a key (#15302).
pub(crate) fn user_key_holder(app: &SolveApp, id: &str, key: &str) -> Option<&'static str> {
    user_key_holder_in(&app.keymap, id, key)
}

pub(crate) fn user_key_holder_in(keymap: &Keymap, id: &str, key: &str) -> Option<&'static str> {
    keymap
        .custom
        .iter()
        .filter(|(other, keys)| other.as_str() != id && clash(other, id) && keys.iter().any(|k| overlap(k, key)))
        // A saved key can name a command that no longer exists; it holds nothing.
        .find_map(|(other, _)| solidcraft_engine::find_command(other).map(|c| c.id))
}

/// The keys a command has with no keyboard profile: its registered shortcut, and for Redo also
/// Ctrl+Shift+Z (#12902).
pub(crate) fn default_keys(id: &str, shortcut: Option<&'static str>) -> Vec<&'static str> {
    default_keys_in(id, shortcut, cfg!(target_arch = "wasm32"))
}

/// [`default_keys`] where `in_browser` says the app runs in a browser: a key the browser owns in
/// its own window never reaches the app, so it is not one of the command's keys there (#26128).
pub(crate) fn default_keys_in(id: &str, shortcut: Option<&'static str>, in_browser: bool) -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = shortcut.filter(|k| !k.is_empty() && crate::ui_kit::key_reaches_the_app(k, in_browser)).into_iter().collect();
    if id == "edit.redo" {
        keys.push("Ctrl+Shift+Z");
    }
    keys
}

/// Drag to Zoom has no default binding. Compare the keys and current modifiers using the
/// same chord names as the shortcut recorder.
pub(crate) fn drag_zoom_key(app: &SolveApp, key: egui::Key, modifiers: egui::Modifiers) -> bool {
    app.keymap.custom.get(DRAG_ZOOM).is_some_and(|keys| !keys.is_empty() && keys.contains(&key_name(key, modifiers)))
}

pub(crate) fn drag_zoom_held(app: &SolveApp, input: &egui::InputState) -> bool {
    input.focused && input.keys_down.iter().any(|key| drag_zoom_key(app, *key, input.modifiers))
}

/// Use the spec already available when walking the command list.
fn keys_for_spec<'a>(app: &'a SolveApp, command: &CommandSpec) -> Vec<&'a str> {
    match app.keymap.custom.get(command.id) {
        Some(keys) => keys.iter().map(String::as_str).collect(),
        None => match crate::keyboard_profiles::chosen(app).and_then(|p| p.keys_of(app, command.id)) {
            Some(keys) => keys,
            None => default_keys(command.id, command.shortcut),
        },
    }
}

/// The key every menu row, tooltip and command search row shows beside `id`, as the platform
/// names it (#35620). Every place that shows a command's key asks here, never the registered key.
pub fn display_for(app: &SolveApp, id: &str) -> Option<String> {
    shown_key(app, id).map(|key| crate::ui_kit::chord_label(&key))
}

/// The key shown beside `id`: its first key now (the user's own, else the keyboard profile's,
/// else its registered one), passing over a key that ANOTHER command takes where the view is now
/// (in a sketch M runs Sketch Move, so the model's Move/Copy shows no M there) and a key that Keep
/// model keys out of sketches keeps from running in the open sketch. A key whose command is merely
/// not available here (disabled, or Erase Stroke outside the 3D Brush) is still shown, as on a
/// greyed row: it names the key the command has. `None` when the command has no key left, as when
/// the user gave its key to another command. A display that keeps shown keys between frames keeps
/// [`KeyContext`] beside the bindings and is rebuilt when either changes.
pub(crate) fn shown_key(app: &SolveApp, id: &str) -> Option<String> {
    keys(app, id).into_iter().filter(|key| !hidden_by_another(app, key)).find(|key| {
        match command_here(app, key, |other| solidcraft_engine::find_command(other).is_some()) {
            Some(other) => other == id,
            // No other command takes the key here. It stays this command's, unless Keep model keys out
            // of sketches keeps a model command's key from running in the open sketch.
            None => !kept_out_of_the_sketch(app, id),
        }
    })
}

/// Whether `key` doesn't reach its command where the view is now because of a two-key shortcut: it
/// begins with a key that runs a command here, or it is itself the first key of one.
fn hidden_by_another(app: &SolveApp, key: &str) -> bool {
    has_two_key_shortcuts(app)
        && match first_of(key) {
            Some(first) => !begun_by(app, first).iter().any(|(_, whole)| whole == key),
            None => !begun_by(app, key).is_empty(),
        }
}

/// Everything besides the bindings, the keyboard profile and the sketch variants that decides
/// the key [`shown_key`] gives: where the view is (render, sketch or model; the drawing workspace;
/// the 3D Brush) and Keep model keys out of sketches. A cached display of keys compares it, as it
/// compares the bindings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct KeyContext {
    here: Scope,
    model_view: bool,
    brush: bool,
    sketch_keys_only: bool,
}

impl KeyContext {
    pub(crate) fn read(app: &SolveApp) -> Self {
        let (here, model_view) = view_here(app);
        Self { here, model_view, brush: crate::brush_3d::active(app), sketch_keys_only: app.preferences.sketch_keys_only }
    }
}

/// Where the view is for keys: render, sketch or model; and whether it shows the model (not the
/// render or drawing workspace).
fn view_here(app: &SolveApp) -> (Scope, bool) {
    let here = if crate::render_workspace::active(app) {
        Scope::Render
    } else if app.session.active_sketch.is_some() {
        Scope::Sketch
    } else {
        Scope::Model
    };
    (here, here != Scope::Render && !crate::drawing_workspace::active(app))
}

/// Whether Preferences › Shortcuts › Keep model keys out of sketches keeps `id`'s keys from
/// running now: a model command in an open sketch ([`command_for`]).
fn kept_out_of_the_sketch(app: &SolveApp, id: &str) -> bool {
    app.preferences.sketch_keys_only
        && app.session.active_sketch.is_some()
        && !crate::render_workspace::active(app)
        && scope(id) != Scope::Sketch
        && !runs_everywhere(id)
}

/// The key a sketch shape's menu shows beside `id` (#22247): a family's key starts the variant
/// used last ([`variant_for_key`]), so that variant shows it, and the family's first command,
/// which the key belongs to, shows none while it starts another. Elsewhere, as [`display_for`].
pub fn display_starting(app: &SolveApp, id: &'static str) -> Option<String> {
    if let Some(first) = crate::sketch_families::family(id).and_then(|f| f.commands.first().copied()) {
        let started = variant_for_key(app, first);
        if id == first && started != first {
            return None;
        }
        if id != first && started == id && effective(app, id).is_none() {
            return display_for(app, first);
        }
    }
    display_for(app, id)
}

/// Commands bound to `key` now.
pub fn commands_for(app: &SolveApp, key: &str) -> Vec<&'static str> {
    command_specs().into_iter().filter(|c| keys_for_spec(app, c).contains(&key)).map(|c| c.id).collect()
}

/// Commands with `key`, or with a shortcut that can't work beside it ([`overlap`]).
pub(crate) fn commands_ruling_out(app: &SolveApp, key: &str) -> Vec<&'static str> {
    command_specs().into_iter().filter(|c| keys_for_spec(app, c).iter().any(|k| overlap(k, key))).map(|c| c.id).collect()
}

/// Whether any command has a shortcut of two keys: without one no key waits.
fn has_two_key_shortcuts(app: &SolveApp) -> bool {
    app.keymap.custom.values().flatten().any(|key| first_of(key).is_some())
        || crate::keyboard_profiles::chosen(app).is_some_and(|p| p.base.values().flatten().any(|key| first_of(key).is_some()))
}

/// The two-key shortcuts `key` begins where the view is now, each with its command. None where the
/// key alone runs a command here: it runs at once. A sketch tool and a model command can share a
/// key, so in a sketch the sketch tool's shortcut counts first, and in the model the command's.
pub(crate) fn begun_by(app: &SolveApp, key: &str) -> Vec<(&'static str, String)> {
    // While Review is on, M marks at once.
    if !has_two_key_shortcuts(app) || (app.review.open && key == "M") {
        return Vec::new();
    }
    // Behind a drawing's sheet no model command runs, so none of them owns a key there.
    let sheet = crate::toolbar::drawing_keys(app);
    let runs = |key: &str| {
        let may_run = |id: &str| solidcraft_engine::find_command(id).is_some() && (!sheet || crate::toolbar::on_sheet(app, id, key));
        command_here(app, key, may_run).or_else(|| sketch_tool_for(app, key).filter(|id| may_run(id)))
    };
    let (here, _) = view_here(app);
    let alone = runs(key);
    command_specs()
        .into_iter()
        .flat_map(|c| keys_for_spec(app, c).into_iter().filter(|k| first_of(k) == Some(key)).map(|k| (c.id, k.to_string())))
        .filter(|(id, whole)| runs(whole) == Some(id) && alone.is_none_or(|other| scope(id) == here && !clash(other, id)))
        .collect()
}

/// The keys that, pressed where the view is now, wait for the second key of a shortcut of one of
/// `commands`.
pub(crate) fn firsts_of(app: &SolveApp, commands: &[&str]) -> Vec<String> {
    let mut firsts: Vec<String> = commands.iter().flat_map(|id| keys(app, id)).filter_map(|key| first_of(&key).map(str::to_owned)).collect();
    firsts.sort_unstable();
    firsts.dedup();
    firsts.retain(|first| begun_by(app, first).iter().any(|(id, _)| commands.contains(id)));
    firsts
}

/// Every two-key shortcut whose first key waits now, or would wait for one of `commands`
/// ([`firsts_of`]): what a window that reads its keyboard without the app goes by.
pub(crate) fn two_keys_from(app: &SolveApp, commands: &[&str]) -> Vec<String> {
    let firsts = firsts_of(app, commands);
    let waits = waiting_first(app);
    if firsts.is_empty() && waits.is_none() {
        return Vec::new();
    }
    command_specs()
        .into_iter()
        .flat_map(|c| keys_for_spec(app, c))
        .filter(|key| first_of(key).is_some_and(|first| Some(first) == waits || firsts.iter().any(|f| f == first)))
        .map(str::to_owned)
        .collect()
}

/// Wait for the second key of a two-key shortcut that `key` begins.
pub(crate) fn wait_for_second(app: &mut SolveApp, key: String, now: f64) {
    app.keymap.first_key = Some(FirstKey { key, at: now });
}

/// The first key of a two-key shortcut that waits for the second.
pub(crate) fn waiting_first(app: &SolveApp) -> Option<&str> {
    app.keymap.first_key.as_ref().map(|first| first.key.as_str())
}

/// Stop waiting for a second key; the first one.
pub(crate) fn take_first(app: &mut SolveApp) -> Option<String> {
    app.keymap.first_key.take().map(|first| first.key)
}

/// Stop waiting for a second key if the wait began before this frame.
pub(crate) fn take_first_from_before(app: &mut SolveApp, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    if app.keymap.first_key.as_ref().is_some_and(|first| first.at < now) {
        app.keymap.first_key = None;
    }
}

/// Stop waiting once the time is up, or the pointer or a text field takes over.
pub(crate) fn drop_stale_first(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(at) = app.keymap.first_key.as_ref().map(|first| first.at) else { return };
    let late = ctx.input(|i| !(0.0..SECOND_KEY_SECONDS).contains(&(i.time - at)));
    if late || capturing(app) || input_ends_wait(ctx) {
        app.keymap.first_key = None;
    }
}

/// Whether the input of `ctx`'s window ends the wait for a second key: a press of the pointer, the
/// window left for another, a text field, a menu or a modal card. A text field counts while its
/// window has the keyboard: the first key may have come from a dialog's own window (#34244 review).
pub(crate) fn input_ends_wait(ctx: &egui::Context) -> bool {
    let (left, focused) = ctx.input(|i| {
        let left = i.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false)));
        (left || i.pointer.any_pressed(), i.focused)
    });
    left || (focused && ctx.text_edit_focused()) || ui_kit::Menu::any_open(ctx) || ui_kit::Container::modal_input_blocked(ctx)
}

/// Name the first key that waits beside the pointer, or at the foot of the window while the pointer is
/// elsewhere, so a key that seems to do nothing says why.
pub(crate) fn show_first(app: &SolveApp, ctx: &egui::Context) {
    let Some(first) = app.keymap.first_key.as_ref() else { return };
    let left = SECOND_KEY_SECONDS - ctx.input(|i| i.time - first.at);
    if let Ok(delay) = std::time::Duration::try_from_secs_f64(left) {
        ctx.request_repaint_after(delay);
    }
    let window = ctx.content_rect();
    // Under the sketch's coordinate readout, which starts at the same place.
    let line = solidcraft_theme::Tokens::get().control_height;
    let at = match ctx.pointer_hover_pos() {
        Some(pointer) => pointer + crate::tool_cursor::READOUT + egui::vec2(0.0, line * 0.75),
        // Of several windows, the one with the keyboard.
        None if ctx.input(|i| i.focused) => egui::pos2(window.center().x, window.bottom() - line * 3.0),
        None => return,
    };
    let at = at.min(window.right_bottom() - egui::vec2(line * 3.0, line));
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("sc_first_key")));
    let rect = crate::sketch_cursor_readout::paint(&painter, at, format!("{} …", crate::ui_kit::chord_label(&first.key)));
    crate::scenario::publish_rect("keymap:first_key", rect);
}

/// Where a command's shortcut works: in a sketch (the SKETCH tab's tools), in the model (the
/// other tabs), or everywhere (commands on no tab: undo, views, files).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    Render,
    Sketch,
    Model,
    Everywhere,
}

pub(crate) fn scope(id: &str) -> Scope {
    if id == crate::brush_3d::ERASE {
        return Scope::Sketch;
    }
    if id.starts_with("render.") || matches!(id, "appearance.paint" | "appearance.pick_up") {
        return Scope::Render;
    }
    match solidcraft_engine::find_command(id).map(|c| c.tab) {
        Some("SKETCH") => Scope::Sketch,
        Some(tab) if tab.starts_with("RENDER") => Scope::Render,
        Some("") | None => Scope::Everywhere,
        Some(_) => Scope::Model,
    }
}

/// Whether two commands can't share a key: a sketch tool and a model command can (#4163), each
/// running where it belongs; anything else can't.
pub(crate) fn clash(a: &str, b: &str) -> bool {
    let (x, y) = (scope(a), scope(b));
    x == y || x == Scope::Everywhere || y == Scope::Everywhere
}

/// Whether a command's key runs in a sketch and in the model alike when the two keep their keys
/// apart: one of no tab, and inspecting, views and files wherever their buttons sit (Measure's I).
fn runs_everywhere(id: &str) -> bool {
    scope(id) == Scope::Everywhere || ["inspect.", "view.", "file."].iter().any(|p| id.starts_with(p))
}

/// The enabled command a key press runs, if any: one of the mode the view is in (a sketch tool
/// while a sketch is open, a model command otherwise) before any other. With Preferences ›
/// Shortcuts › Keep model keys out of sketches on, only one of that mode or one that works
/// everywhere: a model command's key pressed in a sketch (E, F) runs nothing, nor a sketch
/// tool's in the model. In the view-only web embed, only a command for viewing
/// (`CommandSpec::viewing`).
pub fn command_for(app: &SolveApp, key: &str) -> Option<&'static str> {
    command_here(app, key, |id| {
        solidcraft_engine::find_command(id)
            .is_some_and(|c| (!app.embedded || c.viewing) && crate::render_workspace::interactive_command_info(app, c).enabled)
    })
}

/// [`command_for`] with `may_run` saying which commands may run: the key's command where the view
/// is now. [`shown_key`] asks it with every command enabled.
fn command_here(app: &SolveApp, key: &str, may_run: impl Fn(&'static str) -> bool) -> Option<&'static str> {
    let (here, model_view) = view_here(app);
    let enabled: Vec<&'static str> = commands_for(app, key)
        .into_iter()
        .filter(|id| {
            let available = match *id {
                crate::brush_3d::COMMAND => model_view,
                crate::brush_3d::ERASE => model_view && here == Scope::Sketch && crate::brush_3d::active(app),
                _ => match scope(id) {
                    Scope::Render => here == Scope::Render,
                    Scope::Sketch => here != Scope::Render,
                    _ => true,
                },
            };
            // Shared panel bindings run only in the host's late input path.
            available && solidcraft_engine::panels::ContextualPanelAction::from_command_id(id).is_none() && may_run(id)
        })
        .collect();
    let brush_shortcut = enabled.iter().any(|&id| matches!(id, crate::brush_3d::COMMAND | crate::brush_3d::ERASE));
    // An existing global custom binding can also hold a new brush shortcut.
    let mine = enabled
        .iter()
        .copied()
        .find(|id| {
            (scope(id) == here || (brush_shortcut && runs_everywhere(id)))
                && app.keymap.custom.get(*id).is_some_and(|keys| keys.iter().any(|binding| binding == key))
        })
        .or_else(|| enabled.iter().copied().find(|id| scope(id) == here));
    if app.preferences.sketch_keys_only && here != Scope::Render {
        mine.or_else(|| enabled.iter().copied().find(|id| runs_everywhere(id)))
    } else {
        mine.or_else(|| enabled.first().copied())
    }
}

/// Run a shortcut key: its enabled command; outside a sketch, a sketch tool's key opens Create
/// Sketch (on the selected plane or planar face, else on the plane picked next) and the tool
/// starts in the new sketch.
pub fn press(app: &mut SolveApp, key: &str, repeat: bool) {
    // While Review is on, M marks (the review's own key); off, M is Move/Copy's as ever.
    if !repeat && !app.embedded && crate::review_pins::take_key(app, key) {
        return;
    }
    if keeps_old_show_hide(app, key) {
        app.start("ui.toggle_visibility");
    } else if let Some(id) = command_for(app, key) {
        // Undo while a spline is being placed takes its last point back, on any of its keys.
        if id == "edit.undo" && crate::tools::undo_spline_point(app) {
            return;
        }
        if matches!(id, crate::brush_3d::COMMAND | crate::brush_3d::ERASE) {
            if !repeat {
                app.start(id);
            }
            return;
        }
        if id == crate::snap_cycle::HOLD {
            crate::snap_cycle::press(app, key, repeat);
            return;
        }
        if repeat && matches!(id, "sketch.line.segment_kind" | "tab.view.pop_out" | "tab.view.move_to_window" | "view.wireframe") {
            return;
        }
        if id == DRAG_ZOOM {
            // The viewport reads the held chord. A key press must not latch Zoom.
            return;
        }
        if crate::navigation::rolls_view(id).is_some() {
            // `navigation::view_key` has rolled the view already, or left it alone while a menu
            // or a rendered result is up.
            return;
        }
        // Pressed again while a tool of the same family is out, with Preferences › Sketch asking
        // for it (#2459): before its first point, the family's next mode (wrapping round); once a
        // point is placed, the tool keeps it. A held key's repeats change nothing.
        if let Some((family, current, started)) = app.tool.as_ref().filter(|_| app.preferences.shortcut_cycles_modes).and_then(|t| {
            let f = crate::sketch_families::family(t.cmd).filter(|f| f.commands.contains(&id))?;
            Some((f, t.cmd, !t.pts.is_empty() || !t.picks.is_empty()))
        }) {
            if !repeat && !started {
                let at = family.commands.iter().position(|c| *c == current).unwrap_or(0);
                if let Some(next) = family.commands.get((at + 1) % family.commands.len()) {
                    app.start(next);
                }
            }
            return;
        }
        if app.preferences.shortcut_cycles_modes
            && !repeat
            && id == "sketch.dimension"
            && app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension)
            && !crate::dim_view::editing()
        {
            crate::dim_view::cycle_dimension_orientation(app);
            return;
        }
        let resolved = variant_for_key(app, id);
        if app.preferences.shortcut_again_ends_tool {
            if repeat {
                return;
            }
            if crate::toolbar::end_running_command(app, resolved) {
                return;
            }
        }
        app.start(resolved);
    } else if (app.session.active_sketch.is_some() || crate::section_look_at::picked(app).is_some())
        && !crate::render_workspace::active(app)
        && commands_for(app, key).contains(&LOOK_AT)
    {
        // Look At's key with no planar face or plane selected: `command_for` skips the disabled
        // command, yet the navigation bar's button and Ctrl+8 then face the open sketch, or the
        // section picked in the Browser. So does the key the button shows. A held key's repeats change nothing: asking again turns
        // the view to the other side.
        if !repeat {
            crate::viewport::look_at_selection(app);
        }
    } else if let Some(id) = sketch_tool_for(app, key) {
        let then = variant_for_key(app, id);
        app.start("sketch.create");
        if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, crate::dialogs::Kind::Sketch)) {
            d.then_start = Some(then);
        }
    }
}

/// V with Shift or Alt has always toggled visibility too. It still does while Show/Hide is on V
/// and nothing else is bound to that chord.
fn keeps_old_show_hide(app: &SolveApp, key: &str) -> bool {
    matches!(key, "Shift+V" | "Alt+V" | "Alt+Shift+V")
        && effective(app, "ui.toggle_visibility").as_deref() == Some("V")
        && commands_for(app, key).is_empty()
}

/// What a family's key starts: the variant used last (#4308), unless that variant has a key of
/// its own; then the family's key starts the command it is bound to, and the other key the
/// variant. With the shape tools' Sketch Palette option on, the key starts the command the menu
/// lists it next to, whichever variant was used last (#22247).
fn variant_for_key(app: &SolveApp, id: &'static str) -> &'static str {
    if app.preferences.shortcut_starts_listed_tool {
        return id;
    }
    let chosen = app.preferences.sketch_variants.resolve(id);
    if chosen != id && effective(app, chosen).is_some() { id } else { chosen }
}

/// Outside a sketch: the SKETCH-tab command bound to `key` that a new sketch would start. Not
/// Normal/Construction (a mode of the drawing in progress), the Finish Sketch panel, a Modify
/// tool other than Offset, or 3D Brush, which starts directly from Model.
fn sketch_tool_for(app: &SolveApp, key: &str) -> Option<&'static str> {
    if app.embedded || app.session.active_sketch.is_some() || crate::render_workspace::active(app) {
        return None;
    }
    commands_for(app, key).into_iter().find(|id| {
        solidcraft_engine::find_command(id).is_some_and(|c| {
            c.tab == "SKETCH"
                && c.panel != "FINISH SKETCH"
                && (c.panel != "MODIFY" || c.id == "sketch.offset")
                && !matches!(c.id, "sketch.construction" | crate::brush_3d::COMMAND)
        })
    })
}

/// Make `key` a command's only key (`""` clears its keys). See [`bind_at`].
pub fn bind(app: &mut SolveApp, id: &str, key: &str, replace: bool) -> Result<(), String> {
    bind_at(app, id, None, key, replace)
}

/// Give a command `key`: as its only key (`slot` `None`), or in place of its key at `slot` (one
/// past the last adds a key; `""` there removes that key). Refused for reserved keys, and when
/// other commands use the key unless `replace` (they lose that key and keep their others). A
/// sketch tool and a model command may share a key: each runs in its own mode.
pub fn bind_at(app: &mut SolveApp, id: &str, slot: Option<usize>, key: &str, replace: bool) -> Result<(), String> {
    let spec = solidcraft_engine::find_command(id).ok_or_else(|| format!("no command `{id}`"))?;
    let canonical = if key.is_empty() { String::new() } else { canonical_key(key).ok_or("unknown shortcut key")? };
    let key = canonical.as_str();
    if first_of(key).is_some() && one_chord_only(id) {
        return Err(format!("{} can't use a shortcut of two keys, one after the other", spec.label));
    }
    if reserved_for(id, key) {
        return Err(format!("{key} is used by SolidCraft itself"));
    }
    let mut list = keys(app, id);
    if slot.is_some_and(|n| n >= list.len()) && list.len() >= MAX_KEYS {
        return Err(format!("a command has at most {MAX_KEYS} keys"));
    }
    if !key.is_empty() {
        let others: Vec<&'static str> = commands_ruling_out(app, key).into_iter().filter(|o| *o != id && clash(o, id)).collect();
        if !others.is_empty() && !replace {
            let names: Vec<String> = others
                .iter()
                .filter_map(|o| {
                    let label = solidcraft_engine::find_command(o)?.label;
                    let theirs: Vec<String> = keys(app, o).into_iter().filter(|k| overlap(k, key)).collect();
                    Some(if theirs.iter().any(|k| k == key) { label.to_string() } else { format!("{label} ({})", theirs.join(", ")) })
                })
                .collect();
            let first = first_of(key).filter(|first| others.iter().any(|o| keys(app, o).iter().any(|k| k == first)));
            return Err(match first {
                Some(first) => format!("{first}, the first key of {key}, is already used by {}", names.join(", ")),
                None => format!("{key} is already used by {}", names.join(", ")),
            });
        }
        for o in others {
            let mut theirs = keys(app, o);
            theirs.retain(|k| !overlap(k, key));
            set_keys(app, o, theirs);
        }
    }
    match slot {
        None => list = vec![key.to_string()],
        Some(n) if n < list.len() && key.is_empty() => drop(list.remove(n)),
        Some(n) => match list.get_mut(n) {
            Some(old) => *old = key.to_string(),
            None => list.push(key.to_string()),
        },
    }
    let mut unique: Vec<String> = Vec::new();
    for k in list {
        // The command's own keys that can't work beside the new one make way for it.
        if !k.is_empty() && !unique.contains(&k) && (k == key || !overlap(&k, key)) {
            unique.push(k);
        }
    }
    set_keys(app, spec.id, unique);
    Ok(())
}

/// Keep a command's keys, as a change only when they aren't the ones it has without the user's
/// (the keyboard profile's, or its registered keys).
fn set_keys(app: &mut SolveApp, id: &str, keys: Vec<String>) {
    // Against the profile's whole list, not `base_keys`: that one leaves out keys other commands'
    // own keys hold now, and a key chosen to match it would be lost when they change.
    let registered = || default_keys(id, solidcraft_engine::find_command(id).and_then(|c| c.shortcut));
    let stable: Vec<&str> = match crate::keyboard_profiles::chosen(app).and_then(|p| p.base.get(id)) {
        Some(list) => list.iter().map(String::as_str).collect(),
        None => registered(),
    };
    if keys.iter().map(String::as_str).eq(stable) {
        app.keymap.custom.remove(id);
    } else {
        app.keymap.custom.insert(id.to_string(), keys);
    }
}

pub fn reset(app: &mut SolveApp, id: Option<&str>) {
    match id {
        Some(id) => drop(app.keymap.custom.remove(id)),
        None => {
            app.keymap.custom.clear();
            app.preferences.preview_reselect_modifier = Default::default();
        }
    }
}

/// The Keyboard profile drop-down (#15302), and the profile's keys that are not applied: keys the
/// app keeps for itself, and keys one of the user's own keys already holds.
fn profile_picker(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::keyboard_profiles::{DEFAULT, all, chosen};
    let standard = tr!(app, "prefs.keyboard_profile_default");
    let current = chosen(app).map_or(standard, |p| p.label.as_str());
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(app, "prefs.keyboard_profile")).backing_on_hover_text(tr!(app, "prefs.keyboard_profile_tip"));
        let combo = ui.allocate_ui(egui::vec2(200.0, ui_kit::row_height()), |ui| {
            ui_kit::dropdown_menu(ui, "keyboard_profile", current, |ui| {
                for (id, label) in std::iter::once((DEFAULT, standard)).chain(all().iter().map(|p| (p.id, p.label.as_str()))) {
                    let handle = format!("prefs:keyboard_profile:{id}");
                    let picked = chosen(app).map_or(DEFAULT, |p| p.id) == id;
                    let response = ui_kit::list_picker(ui, &handle, label, picked);
                    if response.clicked() {
                        app.preferences.keyboard_profile = id.to_string();
                        ui.close();
                    }
                    crate::scenario::publish_handle(&handle, response.rect.center());
                }
            })
        });
        crate::scenario::publish_handle("prefs:keyboard_profile", combo.inner.rect.center());
    });
    let Some(profile) = chosen(app) else { return };
    let command = |id: &'static str| -> &'static str { solidcraft_engine::find_command(id).map_or(id, |c| app.tr_command(c.id, c.label)) };
    let lines: Vec<String> = profile
        .left_out(app)
        .iter()
        .map(|left| {
            let key = crate::ui_kit::chord_label(&left.key);
            match left.taken_by {
                None => tr!("prefs.keyboard_profile_reserved", key = &key, command = command(left.command)),
                Some(other) => tr!("prefs.keyboard_profile_taken", key = &key, command = command(left.command), other = command(other)),
            }
        })
        .collect();
    if !lines.is_empty() {
        ui_kit::text(ui, &lines.join("\n"), ui_kit::Text::Note("keyboard_profile_left_out"));
    }
}

/// Where a shortcut row's keys come from, when not from SolidCraft's registered keys: the user, or
/// the keyboard profile (#15302).
fn key_source(app: &SolveApp, id: &str) -> Option<String> {
    if app.keymap.custom.contains_key(id) {
        return Some(tr!(app, "keymap.changed_by_you").to_string());
    }
    let profile = crate::keyboard_profiles::chosen(app).filter(|p| p.base.contains_key(id))?;
    Some(tr!("keymap.from_profile", profile = &profile.label))
}

fn modifier_keys(app: &mut SolveApp, ui: &mut egui::Ui, query: &str) {
    use crate::tool_modifiers::{Platform, PreviewModifier};
    let platform = Platform::of(ui.ctx());
    let heading = tr!(app, "prefs.modifier_keys");
    let label = tr!(app, "prefs.preview_reselect_modifier");
    let binding = app.preferences.preview_reselect_modifier;
    let key = binding.shown_label(platform, app);
    if !query.is_empty() && ![label, "preview_reselect", key, heading, "Modifier Keys"].iter().any(|text| text.to_lowercase().contains(query)) {
        return;
    }
    ui.strong(heading);
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let combo = ui.allocate_ui(egui::vec2(160.0, ui_kit::row_height()), |ui| {
            ui_kit::dropdown_menu(ui, "preview_reselect_modifier", key, |ui| {
                for choice in PreviewModifier::CHOICES {
                    if platform != Platform::Mac && choice == PreviewModifier::Primary {
                        continue;
                    }
                    let handle = format!("prefs:preview_modifier:{choice:?}");
                    let response =
                        ui_kit::list_picker(ui, &handle, choice.shown_label(platform, app), app.preferences.preview_reselect_modifier == choice);
                    if response.clicked() {
                        app.preferences.preview_reselect_modifier = choice;
                        ui.close();
                    }
                    crate::scenario::publish_handle(&handle, response.rect.center());
                }
            })
        });
        crate::scenario::publish_handle("prefs:preview_modifier", combo.inner.rect.center());
        let reset =
            ui.add_enabled_ui(binding != PreviewModifier::default(), |ui| ui_kit::button(ui, app.tr_label("Reset"), ui_kit::Button::Small)).inner;
        crate::scenario::publish_handle("prefs:preview_modifier_reset", reset.rect.center());
        if reset.clicked() {
            app.preferences.preview_reselect_modifier = PreviewModifier::default();
        }
    });
    ui.separator();
}

/// The Keyboard Shortcuts page of Preferences: search, rebind (click, then press the key), clear,
/// reset; a key another command uses is reported and taken over only on request.
pub fn page(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let filtering = crate::ui_kit::settings_search::querying(ui);
    // A Preferences search lists the matching shortcuts too, and one recorded from there takes
    // the key like one on this page (#10043). Only a search field that has the keyboard keeps
    // its keys: going back to it to type stops the recording.
    if ctx.memory(|m| m.has_focus(crate::prefs::search_id())) && app.keymap.capturing.is_some() {
        stop_capture(app);
    }
    // Keep a pending chord until it has settled and all keys are released. Modifier-only
    // input never starts the timer, so modifiers can be assembled at the user's own pace.
    if let Some(id) = app.keymap.capturing.clone() {
        match ctx.input(|i| app.keymap.recorder.update(i)) {
            Recording::Waiting => {
                if app.keymap.recorder.key.is_some() {
                    let remaining = ctx.input(|i| RECORD_SETTLE_SECONDS - (i.time - app.keymap.recorder.changed_at));
                    if remaining > 0.0
                        && let Ok(delay) = std::time::Duration::try_from_secs_f64(remaining)
                    {
                        ctx.request_repaint_after(delay);
                    }
                }
            }
            Recording::Cancelled => {
                app.keymap.capturing = None;
                // Escape cancels recording first, without also closing Preferences.
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Escape, .. })));
            }
            Recording::MultipleKeys => {
                app.keymap.capturing = None;
                app.keymap.message = Some(tr!(app, "ui.shortcut_two_keys_at_most").to_string());
            }
            Recording::Complete(name) => {
                app.keymap.capturing = None;
                let slot = app.keymap.slot;
                match bind_at(app, &id, Some(slot), &name, false) {
                    Ok(()) => app.keymap.message = None,
                    Err(e) if e.contains("already used") => {
                        app.keymap.conflict =
                            Some((id.clone(), name.clone(), slot, commands_ruling_out(app, &name).iter().map(|s| s.to_string()).collect()));
                        app.keymap.message = Some(e);
                    }
                    Err(e) => app.keymap.message = Some(e),
                }
            }
        }
        // The recorder owns these events. In particular, Enter/Space must not activate
        // the focused binding button again or type into the filter while still pending.
        ctx.input_mut(|i| {
            i.events.retain(|event| !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_)));
        });
    }
    let mut action: Option<(String, &str)> = None;
    ui_kit::scope(ui, |ui| {
        if !filtering {
            let t = solidcraft_theme::Tokens::get();
            let actions_width = ui_kit::icon_label_width(ui, tr!(app, "prefs.profile_export"), Some("export_tray"), false)
                + ui_kit::icon_label_width(ui, tr!(app, "prefs.shortcuts_import"), Some("import_tray"), false)
                + t.space_8 * 2.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_8;
                let width = (ui.available_width() - actions_width).max(t.form_label_width).min(ui.available_width());
                let filter = ui
                    .allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui_kit::search_field(
                            ui,
                            egui::Id::unique("sc_keymap_filter"),
                            &mut app.keymap.filter,
                            solidcraft_ui_text::tr_label("Filter commands or keys"),
                        )
                    })
                    .inner;
                crate::scenario::publish_target("keymap:filter", filter.rect);
                crate::scenario::publish_handle("shortcut:filter", filter.rect.center());
                if filter.clicked() {
                    action = Some((String::new(), "cancel"));
                }
                let export = ui_kit::icon_label_button(ui, tr!(app, "prefs.profile_export"), "export_tray", true, false)
                    .backing_on_hover_text(app.tr_label("Keys, S box favorites and the toolbar, as a file"));
                crate::scenario::publish_target("keymap:export", export.rect);
                if export.clicked() {
                    action = Some((String::new(), "export"));
                }
                let import = ui_kit::icon_label_button(ui, tr!(app, "prefs.shortcuts_import"), "import_tray", true, false);
                crate::scenario::publish_target("keymap:import", import.rect);
                if import.clicked() {
                    action = Some((String::new(), "import"));
                }
            });
            profile_picker(app, ui);
            ui_kit::checkbox(ui, tr!(app, "ui.sketch_keys_only"), &mut app.preferences.sketch_keys_only)
                .backing_on_hover_text(tr!(app, "ui.sketch_keys_only_tip"));
            if let Some(chosen) = outcome(app, ui) {
                action = Some((String::new(), chosen));
            }
            if app.keymap.capturing.is_some() {
                let hint = ctx.input(|input| app.keymap.recorder.hint(input));
                ui_kit::text(ui, app.tr_by_id(hint), ui_kit::Text::Hint("shortcut_capture_state"));
            }
        }
        let q = if filtering { app.prefs_window.shell.filter.trim().to_lowercase() } else { app.keymap.filter.to_lowercase() };
        modifier_keys(app, ui, &q);
        let commands: Vec<_> = command_specs()
            .into_iter()
            .filter_map(|c| {
                let keys = keys_for_spec(app, c);
                let displayed: Vec<_> = keys.iter().map(|key| crate::ui_kit::chord_label(key)).collect();
                let label = app.tr_command(c.id, c.label);
                let group = shortcut_group(c);
                let hit = if filtering {
                    crate::ui_kit::settings_search::shows_all(ui)
                        || crate::ui_kit::settings_search::matches_text(
                            &q,
                            &[c.label, c.id, label, &group]
                                .into_iter()
                                .chain(keys.iter().copied())
                                .chain(displayed.iter().map(String::as_str))
                                .collect::<Vec<_>>(),
                        )
                } else {
                    q.is_empty()
                        || [c.label, c.id, label, &group]
                            .iter()
                            .chain(&keys)
                            .copied()
                            .chain(displayed.iter().map(String::as_str))
                            .any(|s| s.to_lowercase().contains(&q))
                };
                hit.then_some((c, keys, label, group))
            })
            .collect();
        if filtering && commands.is_empty() {
            return;
        }
        let count = commands.len();
        let groups = shortcut_groups(commands);
        let shortcut_title = tr!(app, "prefs.shortcuts").to_string();
        let mut paint = |ui: &mut egui::Ui| {
            if filtering {
                if let Some(chosen) = outcome(app, ui) {
                    action = Some((String::new(), chosen));
                }
                if app.keymap.capturing.is_some() {
                    let hint = ctx.input(|input| app.keymap.recorder.hint(input));
                    ui_kit::text(ui, app.tr_by_id(hint), ui_kit::Text::Hint("shortcut_capture_state"));
                }
            }
            let t = solidcraft_theme::Tokens::get();
            let bindings_width = groups
                .iter()
                .flat_map(|(_, rows)| rows)
                .map(|(command, keys, _)| {
                    let slots = shortcut_slots(app, command, keys);
                    shortcut_width(ui, app, command, &slots)
                        + if !keys.is_empty() && keys.len() < MAX_KEYS { (t.control_height + t.space_8) * 2.0 } else { 0.0 }
                })
                .fold(0.0, f32::max);
            // Wide enough for each row's name and the note under it, after the command icon, so a
            // long name like "Draw Dimensioned Sketch Geometry" shows whole (#9083).
            let name_width = groups
                .iter()
                .flat_map(|(_, rows)| rows)
                .flat_map(|(command, _, label)| {
                    std::iter::once(ui_kit::ContentWidth::label(ui, label))
                        .chain(key_source(app, command.id).map(|source| ui_kit::ContentWidth::label(ui, &source)))
                })
                .map(|width| width + t.space_16 + t.space_8)
                .fold(t.form_label_width, f32::max);
            let columns = [
                ui_kit::Column::new("Command", 1.0).flex().min_content_width(name_width).frozen(),
                ui_kit::Column::new(tr!(app, "prefs.shortcuts"), 1.5).flex().min_content_width(bindings_width),
                ui_kit::Column::new("", 0.0).icon_only().min_content_width(t.control_height * 2.0 + t.space_4),
            ];
            let mut matches = Vec::new();
            if filtering {
                crate::ui_kit::settings_search::reveal(ui);
                crate::ui_kit::settings_search::push_force(ui);
            }
            ui_kit::table_custom(ui, "shortcuts", &columns, tr!(app, "keymap.empty"), |ui, table| {
                table.headers(ui, |_, _| false);
                for (group, rows) in &groups {
                    let state = egui::Id::unique("sc_keymap_group").with(group);
                    let (previous_query, mut open) = ui.data(|data| data.get_temp::<(String, bool)>(state)).unwrap_or((q.clone(), true));
                    let reveal = crate::ui_kit::settings_search::current_reveal(&ctx).filter(|r| !r.expired(ui.input(|i| i.time) * 1000.0));
                    if previous_query != q
                        || rows.iter().any(|(command, _, _)| app.keymap.capturing.as_deref() == Some(command.id))
                        || reveal.is_some_and(|r| {
                            r.label == *group || rows.iter().any(|(c, keys, label)| r.label == shortcut_search_label(c, label, keys))
                        })
                    {
                        open = true;
                    }
                    let heading = table.group(ui, group, group, rows.len(), &mut open);
                    ui.data_mut(|data| data.insert_temp(state, (q.clone(), open)));
                    crate::scenario::publish_rect(&format!("dialog:heading:{group}"), heading.rect);
                    crate::scenario::publish_count(&format!("dialog:table:shortcuts:group:{group}:count"), rows.len() as f64);
                    matches.push((group.clone(), heading.rect));
                    for (command, keys, label) in rows {
                        let search_label = shortcut_search_label(command, label, keys);
                        let rect = if open {
                            let capturing = app.keymap.capturing.as_deref() == Some(command.id);
                            table
                                .row_visible(ui, command.id, capturing, filtering || capturing, |row| {
                                    if let Some(chosen) = shortcut_row(app, row, command, keys, label) {
                                        action = Some(chosen);
                                    }
                                })
                                .rect
                        } else {
                            heading.rect
                        };
                        matches.push((search_label, rect));
                    }
                }
            });
            // Search navigation belongs to the vertical Preferences scroller, outside the
            // table's horizontal viewport, so following a result reveals the complete row.
            for (label, rect) in matches {
                crate::ui_kit::settings_search::follow(ui, &label, rect);
                crate::ui_kit::settings_search::remember(ui, &label, rect);
            }
            if filtering {
                crate::ui_kit::settings_search::pop_force(ui);
            }
        };
        if filtering {
            let open = ui_kit::search_fold(ui, &shortcut_title, count, paint).is_some();
            if !open && let Some(rect) = crate::scenario::rect_of("prefs:search:shortcuts") {
                // Collapsed matches still participate in Up/Down and Enter. Enter lands on
                // the real group or command, where follow() reveals its complete row.
                for (group, rows) in &groups {
                    crate::ui_kit::settings_search::remember(ui, group, rect);
                    for (command, keys, label) in rows {
                        crate::ui_kit::settings_search::remember(ui, &shortcut_search_label(command, label, keys), rect);
                    }
                }
            }
        } else {
            ui_kit::settings_scroll(ui, "sc_keymap_scroll", &mut paint);
        }
    });
    crate::scenario::publish_count("shortcut_recording", f64::from(app.keymap.capturing.is_some()));
    if action.is_some() {
        ctx.request_repaint();
        app.keymap.capturing = None;
        app.keymap.recorder = Recorder::default();
    }
    match action {
        Some((pair, "capture")) => {
            let (id, slot) = pair.split_once('\n').unwrap_or((&pair, "0"));
            app.keymap.slot = slot.parse().unwrap_or(0);
            app.keymap.capturing = Some(id.to_string());
            app.keymap.recorder = Recorder::default();
            app.keymap.conflict = None;
            app.keymap.message = None;
        }
        Some((id, "remove")) => drop(bind(app, &id, "", false)),
        Some((id, "reset")) => reset(app, Some(&id)),
        Some((_, "export")) => {
            let text = crate::toolbar_custom::export(app).to_string();
            app.pick_save("SolidCraft shortcuts.json", &["json"], move |app, path| {
                if let Some(path) = path {
                    // Through `vfs`, like every other save: the web app hands it out as a download.
                    app.keymap.message = solidcraft_engine::io::vfs::write(&path, text.as_bytes()).err().map(|e| format!("export: {e}"));
                }
            });
        }
        Some((_, "import")) => {
            app.pick_open(|app, path| {
                let Some(path) = path else { return };
                // Through `vfs`, like every other import: in the web app a picked file is there.
                let r = solidcraft_engine::io::vfs::read_to_string(&path, crate::toolbar_custom::MAX_IMPORT_BYTES)
                    .map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
                    .and_then(|v| crate::toolbar_custom::import(app, &v));
                app.keymap.message = r.err().map(|e| format!("import: {e}"));
            });
        }
        Some((_, "replace")) => {
            if let Some((id, key, slot, _)) = app.keymap.conflict.take() {
                let _ = bind_at(app, &id, Some(slot), &key, true);
            }
            app.keymap.conflict = None;
            app.keymap.message = None;
        }
        Some((_, "cancel")) => {
            app.keymap.conflict = None;
            app.keymap.message = None;
        }
        _ => {}
    }
}

/// A global search result must be visible even after the page's own filter was used.
pub(crate) fn reveal(app: &mut SolveApp) {
    app.keymap.filter.clear();
}

fn shortcut_group(command: &CommandSpec) -> String {
    let group = if command.tab.is_empty() { command.id.split('.').next().unwrap_or(command.id) } else { command.tab };
    crate::workspace::tab_name(&group.to_uppercase())
}

/// The Shortcuts page's topics, each listing its commands by the name on the row so a command is
/// found by reading down its topic (#11217); two rows with the same name keep command-id order.
/// Topics keep their registry (ribbon) order. No command is lost because it has no ribbon
/// placement: such commands use their registry id's namespace as their topic.
fn shortcut_groups<'a, K>(commands: Vec<(&'a CommandSpec, K, &'a str, String)>) -> Vec<(String, Vec<(&'a CommandSpec, K, &'a str)>)> {
    let mut groups: Vec<(String, Vec<_>)> = Vec::new();
    for (c, keys, label, group) in commands {
        if let Some((_, rows)) = groups.iter_mut().find(|(name, _)| name == &group) {
            rows.push((c, keys, label));
        } else {
            groups.push((group, vec![(c, keys, label)]));
        }
    }
    for (_, rows) in &mut groups {
        rows.sort_by_cached_key(|(c, _, label)| (label.to_lowercase(), c.id));
    }
    groups
}

fn shortcut_search_label(command: &CommandSpec, label: &str, keys: &[&str]) -> String {
    let displayed: Vec<_> = keys.iter().map(|key| crate::ui_kit::chord_label(key)).collect();
    format!("{label} / {} ({}) · {} · {}", command.label, command.id, keys.join(", "), displayed.join(", "))
}

/// Empty rows show Add Shortcut; an assigned row gains a spare slot only while recording it.
fn shortcut_slots(app: &SolveApp, command: &CommandSpec, keys: &[&str]) -> Vec<(usize, String)> {
    let mut slots: Vec<_> = keys.iter().enumerate().map(|(slot, key)| (slot, crate::ui_kit::chord_label(key))).collect();
    if slots.is_empty() || (slots.len() < MAX_KEYS && app.keymap.capturing.as_deref() == Some(command.id) && app.keymap.slot == slots.len()) {
        slots.push((slots.len(), String::new()));
    }
    for (slot, text) in &mut slots {
        if app.keymap.capturing.as_deref() == Some(command.id) && *slot == app.keymap.slot {
            *text = app.keymap.recorder.preview().unwrap_or_else(|| tr!(app, "prefs.shortcuts_press").to_owned());
        }
    }
    slots
}

fn shortcut_width(ui: &egui::Ui, app: &SolveApp, command: &CommandSpec, slots: &[(usize, String)]) -> f32 {
    slots
        .iter()
        .map(|(slot, text)| {
            if app.keymap.capturing.as_deref() == Some(command.id) && *slot == app.keymap.slot {
                ui_kit::ContentWidth::button(ui, text)
            } else {
                ui_kit::shortcut_binding_width(ui, text, tr!(app, "prefs.shortcuts_not_assigned"))
            }
        })
        .sum::<f32>()
        + slots.len().saturating_sub(1) as f32 * solidcraft_theme::Tokens::get().space_16
}

/// Keep the recorder and its automation targets inside the shared table's cells.
fn shortcut_row(app: &SolveApp, row: &mut ui_kit::TableRow<'_>, command: &CommandSpec, keys: &[&str], label: &str) -> Option<(String, &'static str)> {
    let t = solidcraft_theme::Tokens::get();
    let capturing = app.keymap.capturing.as_deref() == Some(command.id);
    let unassigned = tr!(app, "prefs.shortcuts_not_assigned");
    let mut action = None;
    row.cell(|ui| {
        let icon = command.info(&app.session).icon;
        if !icon.is_empty() && !ui_kit::icons::resolve(icon).placeholder {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(t.space_16, t.space_16), egui::Sense::hover());
            ui_kit::icons::paint_icon(ui.painter(), rect, icon, 1.0);
            crate::scenario::publish_rect(&format!("keymap:icon:{}", command.id), rect);
        }
        if let Some(source) = key_source(app, command.id) {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui_kit::text(ui, label, ui_kit::Text::Inline).backing_on_hover_text(command.id);
                let note = ui_kit::text(ui, &source, ui_kit::Text::Hint("shortcut_source"));
                crate::scenario::publish_rect(&format!("keymap:source:{}", command.id), note.rect);
            });
        } else {
            ui_kit::text(ui, label, ui_kit::Text::Cell).backing_on_hover_text(command.id);
        }
    });
    row.cell(|ui| {
        let cell = ui.max_rect();
        crate::scenario::publish_rect(&format!("keymap:bindings:{}", command.id), cell);
        let slots = shortcut_slots(app, command, keys);
        let width = shortcut_width(ui, app, command, &slots);
        let bounds = egui::Rect::from_min_size(
            egui::pos2(cell.left() + (cell.width() - width).max(0.0) * 0.5, cell.center().y - t.control_height * 0.5),
            egui::vec2(width, t.control_height),
        );
        let add_label = app.tr_label("Add");
        let add_id = ui.make_persistent_id(("icon_button", "plus", add_label));
        let mut focused = ui.memory(|memory| memory.has_focus(add_id));
        ui.scope_builder(
            egui::UiBuilder::new().id_salt("bindings").max_rect(bounds).layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (slot, text) in slots {
                    if slot > 0 {
                        ui.add_space(t.space_16);
                    }
                    let capture = if capturing && slot == app.keymap.slot {
                        ui_kit::button(ui, &text, ui_kit::Button::Primary)
                    } else {
                        ui_kit::shortcut_binding(ui, &text, unassigned, true)
                    }
                    .backing_on_hover_text(app.tr_label("Click, then press the new key"));
                    focused |= capture.has_focus();
                    let name = if slot == 0 { command.id.to_owned() } else { format!("{}:{slot}", command.id) };
                    crate::scenario::publish_target(&format!("keymap:capture:{name}"), capture.rect);
                    if ui.is_rect_visible(capture.rect) {
                        crate::scenario::publish_handle(&format!("shortcut:{name}"), capture.rect.center());
                    }
                    if capture.clicked() {
                        capture.surrender_focus();
                        action = Some((format!("{}\n{slot}", command.id), "capture"));
                    }
                }
            },
        );
        if !capturing && !keys.is_empty() && keys.len() < MAX_KEYS && (ui.rect_contains_pointer(cell) || focused) {
            let rect = egui::Rect::from_min_size(bounds.right_top() + egui::vec2(t.space_8, 0.0), egui::Vec2::splat(t.control_height));
            let add = ui_kit::bare_icon_button_at(ui, rect, "plus", add_label);
            crate::scenario::publish_target(&format!("keymap:add:{}", command.id), add.rect);
            crate::scenario::publish_target(&format!("keymap:capture:{}:{}", command.id, keys.len()), add.rect);
            if add.clicked() {
                add.surrender_focus();
                action = Some((format!("{}\n{}", command.id, keys.len()), "capture"));
            }
        }
    });
    row.cell(|ui| {
        crate::scenario::publish_rect(&format!("keymap:actions:{}", command.id), ui.max_rect());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            for (kind, icon, relevant, label) in [
                ("remove", "close", !keys.is_empty(), app.tr_label("Remove")),
                ("reset", "undo", keys != base_keys_with(&app.keymap, &app.preferences, command.id).as_slice(), app.tr_label("Reset")),
            ] {
                if !relevant {
                    continue;
                }
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(t.control_height), egui::Sense::hover());
                let button = ui_kit::bare_icon_button_at(ui, rect, icon, label);
                crate::scenario::publish_target(&format!("keymap:{kind}:{}", command.id), button.rect);
                if kind == "remove" {
                    crate::scenario::publish_target(&format!("keymap:clear:{}", command.id), button.rect);
                }
                if button.clicked() {
                    action = Some((command.id.to_owned(), kind));
                }
            }
        });
    });
    action
}

/// A recording's outcome: its message, and for a key another command uses, Replace and Cancel
/// (the one chosen).
fn outcome(app: &SolveApp, ui: &mut egui::Ui) -> Option<&'static str> {
    let mut chosen = None;
    if let Some(m) = &app.keymap.message {
        ui_kit::text(ui, m, ui_kit::Text::Report("keymap_message", true));
    }
    if let Some((id, key, _, holders)) = app.keymap.conflict.clone() {
        // Says what the one click does (#24303): the key leaves the commands that hold it and
        // goes to the one being changed.
        let name = |c: &str| solidcraft_engine::find_command(c).map(|spec| app.tr_command(spec.id, spec.label).to_string());
        let from: Vec<String> = holders.iter().filter(|o| o.as_str() != id && clash(o, &id)).filter_map(|o| name(o)).collect();
        // The keys that go are other ones where a key would begin a two-key shortcut.
        let mut taken: Vec<String> = Vec::new();
        for theirs in holders.iter().filter(|o| o.as_str() != id && clash(o, &id)).flat_map(|o| keys(app, o)) {
            let theirs = overlap(&theirs, &key).then(|| crate::ui_kit::chord_label(&theirs));
            taken.extend(theirs.filter(|k| !taken.contains(k)));
        }
        let to = name(&id).unwrap_or_else(|| id.clone());
        let shown = crate::ui_kit::chord_label(&key);
        let label = if taken == [shown.clone()] {
            tr!("keymap.move_key", key = &shown, from = &from.join(", "), to = &to)
        } else {
            tr!("keymap.take_key", taken = &taken.join(", "), from = &from.join(", "), key = &shown, to = &to)
        };
        ui.horizontal_wrapped(|ui| {
            let replace = ui_kit::button(ui, label, ui_kit::Button::Primary);
            crate::scenario::publish_target("keymap:replace", replace.rect);
            if replace.clicked() {
                chosen = Some("replace");
            }
            if ui_kit::button(ui, app.tr_label("Cancel"), ui_kit::Button::Normal).clicked() {
                chosen = Some("cancel");
            }
        });
    }
    chosen
}

/// Opens Preferences › Keyboard Shortcuts on one command, already waiting for its new key.
pub fn open_for(app: &mut SolveApp, id: &str) {
    if solidcraft_engine::find_command(id).is_none() {
        return;
    }
    app.prefs_window.shell.clear_search();
    crate::prefs::open_at(app, crate::prefs::PAGE_SHORTCUTS);
    app.keymap.filter = id.to_string();
    app.keymap.recorder = Recorder::default();
    app.keymap.capturing = Some(id.to_string());
    app.keymap.slot = 0;
    app.keymap.conflict = None;
    app.keymap.message = None;
}

/// Stop waiting for a key (the dialog closed).
pub fn stop_capture(app: &mut SolveApp) {
    app.keymap.capturing = None;
    app.keymap.recorder = Recorder::default();
    app.keymap.conflict = None;
    app.keymap.message = None;
    app.keymap.recording_level = false;
    app.keymap.level_error = None;
}

/// The Keep level row of Preferences › Navigation waits for a key from now on (#29141).
pub(crate) fn record_level(app: &mut SolveApp) {
    stop_capture(app);
    app.keymap.recording_level = true;
}

/// Is that row waiting for a key?
pub(crate) fn recording_level(app: &SolveApp) -> bool {
    app.prefs_window.shell.open && app.keymap.recording_level
}

/// Is the page waiting for a key (so the key must not also run a command)? On the Shortcuts page,
/// or in a Preferences search, which shows the matching shortcuts on the page it started from
/// (#10043).
pub fn capturing(app: &SolveApp) -> bool {
    recording_level(app)
        || app.prefs_window.shell.open
            && app.keymap.capturing.is_some()
            && (app.prefs_window.shell.section == crate::prefs::PAGE_SHORTCUTS || !app.prefs_window.shell.filter.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_custom_sketch_mirror_key_outweighs_new_move_default() {
        let mut a = app();
        a.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
        assert_eq!(command_for(&a, "M"), Some("sketch.move"), "fresh sketch uses the new Move default");
        // A preference saved before Move acquired M still owns that key (#18794).
        a.keymap.load(&json!({"sketch.mirror":"M"}));
        assert!(commands_for(&a, "M").contains(&"sketch.mirror"), "the custom key was loaded");
        assert_eq!(command_for(&a, "M"), Some("sketch.mirror"), "saved binding takes precedence");
        let persisted = a.keymap.prefs();
        a.keymap.load(&persisted);
        assert_eq!(command_for(&a, "M"), Some("sketch.mirror"), "precedence survives a reload");
        a.keymap.custom.remove("sketch.mirror");
        assert_eq!(command_for(&a, "M"), Some("sketch.move"), "reset restores the new default");
    }

    #[test]
    fn shortcut_recording_row_uses_selection_and_editable_rows_hover() {
        let t = solidcraft_theme::Tokens::get();
        for recording in [false, true] {
            let mut a = app();
            a.keymap.capturing = recording.then(|| "solid.extrude".to_owned());
            let command = command_specs().into_iter().find(|c| c.id == "solid.extrude").unwrap();
            let ctx = crate::fonts::test_context();
            for hovered in [false, true] {
                let events = if hovered { vec![egui::Event::PointerMoved(egui::pos2(50.0, 50.0))] } else { vec![] };
                let mut rect = egui::Rect::NOTHING;
                let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(500.0, 100.0))),
                        |ui| {
                            ui_kit::scope(ui, |ui| {
                                let columns = [
                                    ui_kit::Column::new("Command", 1.0),
                                    ui_kit::Column::new("Shortcuts", 1.0).flex(),
                                    ui_kit::Column::new("", 0.0).icon_only().min_content_width(t.control_height * 2.0 + t.space_4),
                                ];
                                ui_kit::table_custom(ui, "shortcuts", &columns, "", |ui, table| {
                                    rect = table
                                        .row(ui, command.id, recording, |row| {
                                            shortcut_row(&a, row, command, &["E"], "Extrude");
                                        })
                                        .rect;
                                });
                            });
                        },
                    );
                });
                output.textures_delta.clear();
                // The card token's selection: the selection colour with a touch of the primary, a little more under the pointer.
                let chosen = t.selected_bg.blend(t.form_primary.gamma_multiply(0.15));
                let selected = if hovered { chosen.lerp_to_gamma(t.form_primary, 0.08) } else { chosen };
                assert_eq!(
                    output
                        .shapes
                        .iter()
                        .filter(|s| matches!(&s.shape, egui::Shape::Rect(r)
                    if r.rect == rect && r.fill == selected && r.corner_radius == egui::CornerRadius::same(t.radius_md)))
                        .count(),
                    usize::from(recording)
                );
                assert_eq!(
                    output
                        .shapes
                        .iter()
                        .filter(|s| matches!(&s.shape, egui::Shape::Rect(r)
                    if r.rect == rect && r.fill == t.hover))
                        .count(),
                    usize::from(hovered && !recording)
                );
                assert_eq!(
                    output
                        .shapes
                        .iter()
                        .filter(|s| matches!(&s.shape, egui::Shape::Rect(r)
                    if r.rect == rect && r.fill == t.form_primary && s.clip_rect.width() == t.space_3))
                        .count(),
                    usize::from(recording)
                );
            }
        }
    }

    #[test]
    fn panel_bindings_preserve_contextual_arrows_and_rebind_clear_conflict_and_reset() {
        use solidcraft_engine::panels::ContextualPanelAction;
        let mut a = app();
        let defaults = panel_shortcuts(&a);
        assert_eq!(defaults.len(), 4);
        for (action, shortcut) in defaults {
            assert_eq!(shortcut.modifiers, egui::Modifiers::NONE);
            assert!(keys(&a, action.command_id()).contains(&shortcut.logical_key.name().to_string()));
            assert_eq!(command_for(&a, shortcut.logical_key.name()), None, "arrows stay out of global dispatch");
        }
        bind(&mut a, "panel.sash.left", "Ctrl+Shift+Left", false).unwrap();
        assert!(bind(&mut a, "solid.box", "Ctrl+Left", true).is_err());
        assert!(bind(&mut a, "panel.focus.next", "Escape", true).is_err());
        assert!(bind(&mut a, "panel.focus.next", "Ctrl+Z", true).is_err());
        assert!(bind(&mut a, "panel.focus.next", "Right", false).is_err(), "existing sash binding conflicts");
        bind(&mut a, "panel.focus.next", "Right", true).unwrap();
        assert!(keys(&a, "panel.sash.right").is_empty());
        bind(&mut a, "panel.toggle", "Ctrl+Alt+F12", true).unwrap();
        assert_eq!(command_for(&a, "Ctrl+Alt+F12"), None);
        let saved = a.keymap.prefs();
        let mut restored = app();
        restored.keymap.load(&saved);
        assert_eq!(restored.keymap.prefs(), saved);
        assert_eq!(keys(&restored, "panel.sash.left"), ["Ctrl+Shift+Left"]);
        bind(&mut restored, "panel.sash.left", "", false).unwrap();
        assert!(!panel_shortcuts(&restored).iter().any(|(action, _)| *action == ContextualPanelAction::ResizeLeft));
        reset(&mut restored, Some("panel.sash.left"));
        assert_eq!(keys(&restored, "panel.sash.left"), ["Left"]);
        reset(&mut restored, None);
        assert_eq!(panel_shortcuts(&restored).len(), 4);
        assert!(keys(&restored, "panel.focus.next").is_empty());
        let saved = json!({"panel.sash.up":"Ctrl+Up", "solid.box":"Ctrl+Up", "panel.toggle":"Ctrl+S"});
        restored.keymap.load(&saved);
        assert_eq!(keys(&restored, "panel.sash.up"), ["Ctrl+Up"]);
        assert!(keys(&restored, "solid.box").is_empty());
        assert!(keys(&restored, "panel.toggle").is_empty());
    }

    /// #33137: the command opens no chooser, even when the last style was
    /// chosen from the normal Visual Style menu.
    #[test]
    fn wireframe_shortcut_restores_the_shaded_style() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        let id = "view.wireframe";
        assert!(keys(&h.app, id).is_empty());
        let reply = h.call("ui.shortcut", json!({"command":id,"key":"Shift+E"}));
        assert_eq!(reply["result"]["keys"], json!(["Shift+E"]), "{reply}");
        let before = h.app.session.doc.clone();
        let camera = h.app.cam;
        let tab = h.app.ui.tab.clone();
        for (style, index) in [
            ("shaded_with_edges", 0),
            ("shaded", 1),
            ("shaded_with_hidden_edges", 3),
            ("shaded_with_sharp_edges", 4),
            ("shaded_with_faint_tangents", 5),
        ] {
            h.app.run("view.visual_style", json!({"style":style})).unwrap();
            h.call("ui.key", json!({"key":"E","shift":true}));
            assert_eq!(h.app.ui.visual_style, 2);
            assert!(h.app.viewport.context_menu.is_none());
            press(&mut h.app, "Shift+E", true);
            assert_eq!(h.app.ui.visual_style, 2, "holding the key must not cycle styles");
            h.call("ui.key", json!({"key":"E","shift":true}));
            assert_eq!(h.app.ui.visual_style, index);
        }
        assert_eq!(h.app.ui.tab, tab);
        assert_eq!(h.app.cam, camera);
        assert_eq!(h.app.session.doc, before);
        assert!(h.app.session.undo.is_empty());
        reset(&mut h.app, Some(id));
        assert!(keys(&h.app, id).is_empty());
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.app.keymap.filter = "Wireframe".into();
        h.frames(3);
        assert!(crate::scenario::handle_at("keymap:capture:view.wireframe").is_some());
    }

    #[test]
    fn wireframe_shortcut_keeps_each_views_return_style() {
        let mut a = app();
        let first = a.docs.views.active().id;
        a.run("view.visual_style", json!({"style":"shaded"})).unwrap();
        a.run("view.visual_style", json!({"style":"wireframe"})).unwrap();
        let second = crate::documents::view_duplicate(&mut a, first).unwrap();
        a.run("view.visual_style", json!({"style":"shaded_with_hidden_edges"})).unwrap();
        for _ in 0..2 {
            a.run("view.wireframe", json!({"on":true})).unwrap();
            assert_eq!(a.ui.visual_style, 2);
        }
        assert!(crate::documents::focus_view(&mut a, first));
        assert_eq!(a.ui.visual_style, 2);
        a.run("view.wireframe", json!({})).unwrap();
        assert_eq!(a.ui.visual_style, 1);
        assert!(crate::documents::focus_view(&mut a, second));
        assert_eq!(a.ui.visual_style, 2);
        for _ in 0..2 {
            a.run("view.wireframe", json!({"on":false})).unwrap();
            assert_eq!(a.ui.visual_style, 3);
        }
    }

    #[test]
    fn assistant_shortcut_can_be_rebound_cleared_saved_and_reset() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        assert_eq!(effective(&h.app, "ui.assistant").as_deref(), Some("Ctrl+Shift+A"));
        bind(&mut h.app, "ui.assistant", "Ctrl+Shift+J", false).unwrap();
        h.step(&json!({"key":"A", "cmd":true, "shift":true})).unwrap();
        assert!(!h.app.agent_chat.open, "the old key no longer opens Assistant");
        let held_key = |pressed, repeat| egui::Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed,
            repeat,
            modifiers: egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        };
        h.frame_with(vec![held_key(true, false)]);
        assert!(h.app.agent_chat.open, "the custom key opens Assistant");
        h.frame_with(vec![held_key(true, true)]);
        assert!(h.app.agent_chat.open, "holding the key does not repeatedly toggle");
        h.frame_with(vec![held_key(false, false)]);
        h.step(&json!({"key":"J", "cmd":true, "shift":true})).unwrap();
        assert!(!h.app.agent_chat.open, "the custom key also hides Assistant");
        let saved = h.app.keymap.prefs();
        let mut restored = app();
        restored.keymap.load(&saved);
        assert_eq!(keys(&restored, "ui.assistant"), ["Ctrl+Shift+J"]);
        assert!(bind(&mut h.app, "solid.box", "Ctrl+Shift+J", false).is_err(), "conflicts are reported");
        bind(&mut h.app, "ui.assistant", "", false).unwrap();
        h.step(&json!({"key":"J", "cmd":true, "shift":true})).unwrap();
        assert!(!h.app.agent_chat.open, "clearing disables the shortcut");
        reset(&mut h.app, Some("ui.assistant"));
        h.step(&json!({"key":"A", "cmd":true, "shift":true})).unwrap();
        assert!(h.app.agent_chat.open, "reset restores the original shortcut");
    }

    #[test]
    fn a_released_unbound_assistant_chord_does_not_start_a_plain_letter_command() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        bind(&mut h.app, "ui.assistant", "Ctrl+Shift+J", false).unwrap();
        h.frames(2);
        let modifiers = egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT);
        h.frame_with(vec![
            egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: false, repeat: false, modifiers },
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ]);
        assert!(!h.app.agent_chat.open, "the old chord is unbound");
        assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "Ctrl+Shift+A must not become plain A (Appearance) after release");
    }

    #[test]
    fn assistant_shortcut_respects_text_focus_ai_switch_and_capture() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        bind(&mut h.app, "ui.assistant", "Ctrl+Shift+J", false).unwrap();
        h.app.preferences.ai_features = false;
        h.step(&json!({"key":"J", "cmd":true, "shift":true})).unwrap();
        assert!(!h.app.agent_chat.open);
        h.app.preferences.ai_features = true;
        h.step(&json!({"key":"J", "cmd":true, "shift":true, "alt":true})).unwrap();
        assert!(!h.app.agent_chat.open, "extra modifiers do not match");
        h.step(&json!({"key":"J", "cmd":true, "shift":true})).unwrap();
        assert!(h.app.agent_chat.open);
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("sc_agent_chat_input")));
        h.frames(2);
        h.step(&json!({"key":"J", "cmd":true, "shift":true})).unwrap();
        assert!(!h.app.agent_chat.open, "a chord can hide Assistant from its input field");
        bind(&mut h.app, "ui.assistant", "J", true).unwrap();
        h.call("ui.palette", json!({}));
        h.frames(3);
        h.step(&json!({"key":"J"})).unwrap();
        assert!(!h.app.agent_chat.open, "a bare letter in a text field remains text");
        h.call("ui.palette", json!({"open":false}));
        h.frames(2);
        crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_SHORTCUTS);
        h.app.keymap.capturing = Some("solid.box".into());
        h.step(&json!({"key":"J"})).unwrap();
        assert!(!h.app.agent_chat.open, "recording a shortcut must not activate it");
        assert!(crate::agent_chat::assistant_tip(&h.app, crate::agent_chat::AssistantMark::Ready).contains("(J)"));
        bind(&mut h.app, "ui.assistant", "", false).unwrap();
        assert!(!crate::agent_chat::assistant_tip(&h.app, crate::agent_chat::AssistantMark::Ready).contains("(J)"));
    }

    /// #18233: Ctrl+A (Cmd+A) is Select All in the view, but a focused text field keeps its own.
    #[test]
    fn ctrl_a_selects_all_except_in_a_text_field() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
        assert_eq!(command_for(&h.app, "Ctrl+A"), Some("select.all"));
        h.call("ui.palette", json!({}));
        h.frames(3);
        h.app.session.selection.clear();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        assert!(h.app.session.selection.is_empty(), "the palette's field selects its own text");
        h.call("ui.palette", json!({"open": false}));
        h.frames(2);
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Body { name: "Block".into() }]);
    }

    /// #20639: Undo and Redo are ordinary bindings. The exact chord decides, so Ctrl+Shift+Z
    /// bound to Redo redoes and never undoes, and a removed key does nothing.
    #[test]
    fn undo_and_redo_keys_are_real_bindings_matched_exactly() {
        let press_key = |h: &mut crate::scenario::Harness, shift: bool, key: &str| {
            h.step(&json!({"key": key, "cmd": true, "shift": shift})).unwrap();
            h.frames(2);
        };
        let new_box = || {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
            h
        };
        // The defaults still undo with Ctrl+Z and redo with Ctrl+Y and Ctrl+Shift+Z.
        let mut h = new_box();
        let done = h.app.session.undo.len();
        press_key(&mut h, false, "Z");
        assert_eq!(h.app.session.undo.len(), done - 1, "Ctrl+Z undoes");
        press_key(&mut h, false, "Y");
        assert_eq!(h.app.session.undo.len(), done, "Ctrl+Y redoes");
        press_key(&mut h, false, "Z");
        press_key(&mut h, true, "Z");
        assert_eq!(h.app.session.undo.len(), done, "Ctrl+Shift+Z redoes");
        // Redo moved to Ctrl+Shift+Z alone: it redoes, Ctrl+Y no longer does.
        bind_at(&mut h.app, "edit.redo", None, "Ctrl+Shift+Z", false).unwrap();
        press_key(&mut h, false, "Z");
        assert_eq!(h.app.session.undo.len(), done - 1);
        press_key(&mut h, false, "Y");
        assert_eq!(h.app.session.undo.len(), done - 1, "Ctrl+Y is no longer bound");
        press_key(&mut h, true, "Z");
        assert_eq!(h.app.session.undo.len(), done, "Ctrl+Shift+Z redoes and does not undo");
        // Undo with its key removed: Ctrl+Z runs nothing.
        bind_at(&mut h.app, "edit.undo", Some(0), "", false).unwrap();
        assert!(keys(&h.app, "edit.undo").is_empty());
        press_key(&mut h, false, "Z");
        assert_eq!(h.app.session.undo.len(), done, "Ctrl+Z does nothing without a binding");
        // Reset brings the defaults back.
        reset(&mut h.app, None);
        press_key(&mut h, false, "Z");
        assert_eq!(h.app.session.undo.len(), done - 1);
    }

    fn app() -> SolveApp {
        SolveApp::new(solidcraft_engine::Session::default(), Default::default())
    }

    /// A dialog in its own window steps and runs no key while Keyboard Shortcuts waits for one,
    /// as the main window's shortcuts don't: the window's keys are held elsewhere then (#34244
    /// review).
    #[test]
    fn a_dialog_window_runs_no_key_while_a_shortcut_is_captured() {
        let mut a = app();
        assert!(!crate::dialog_drag_undo::input_held_elsewhere(&a));
        open_for(&mut a, "solid.extrude");
        assert!(capturing(&a));
        assert!(crate::dialog_drag_undo::input_held_elsewhere(&a));
    }

    /// Nor while a file is being picked: an Undo there would change the values the picker keeps
    /// the docked card's editors from changing (#34244 review).
    #[test]
    fn a_dialog_window_runs_no_key_while_a_file_is_picked() {
        let mut a = app();
        a.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
        a.pick_open(|_, _| {});
        assert!(crate::dialog_drag_undo::input_held_elsewhere(&a));
        a.file_picker = None;
        assert!(!crate::dialog_drag_undo::input_held_elsewhere(&a));
    }

    /// Nor while the design waits for a file to open, as the main window's shortcuts then do
    /// nothing (#34244 review).
    #[test]
    fn a_dialog_window_runs_no_key_while_the_design_waits_for_a_file() {
        let mut a = app();
        assert!(!a.file_load_holds() && !crate::dialog_drag_undo::input_held_elsewhere(&a));
        a.preferences.file_operations_wait = true;
        a.file_load.queue_for_test();
        assert!(a.file_load_holds() && crate::dialog_drag_undo::input_held_elsewhere(&a));
    }

    #[test]
    fn open_for_leaves_any_preferences_search_and_filters_to_the_command() {
        let mut a = app();
        a.prefs_window.shell.filter = "grid".into();
        open_for(&mut a, "solid.extrude");
        assert!(a.prefs_window.shell.filter.is_empty());
        assert_eq!(a.prefs_window.shell.section, crate::prefs::PAGE_SHORTCUTS);
        assert_eq!(a.keymap.filter, "solid.extrude");
        assert_eq!(a.keymap.capturing.as_deref(), Some("solid.extrude"));
    }

    #[test]
    fn text_shortcuts_preserve_recorded_keys_and_modifier_aliases() {
        for &key in egui::Key::ALL.iter().filter(|&&key| Modifier::of(key).is_none()) {
            for flags in 0..16 {
                let mods = egui::Modifiers {
                    ctrl: flags & 1 != 0,
                    mac_cmd: flags & 2 != 0,
                    command: flags & 3 != 0,
                    alt: flags & 4 != 0,
                    shift: flags & 8 != 0,
                };
                let recorded = key_name(key, mods);
                assert_eq!(canonical_key(&recorded), Some(recorded.clone()), "{recorded}");
            }
        }
        for (text, expected) in [
            (" shift + CTRL + shift + j ", "Ctrl+Shift+J"),
            ("cmd+option+t", "Ctrl+Alt+T"),
            ("shift+cmd+ctrl+t", "Ctrl+Cmd+Shift+T"),
            ("ctrl++", "Ctrl+Plus"),
            ("+", "Plus"),
            ("Ctrl+ShiftLeft", "Ctrl+Shift"),
            ("shift+shiftright", "Shift"),
            ("shift", "Shift"),
        ] {
            assert_eq!(canonical_key(text).as_deref(), Some(expected), "{text}");
        }
        for text in ["", " ", "+T", "++", "Ctrl+", "Ctrl++T", "Foo+T", "T+Ctrl", "Shift+Shift"] {
            assert_eq!(canonical_key(text), None, "{text}");
        }
        assert_eq!(canonical_key(&"T".repeat(257)), None);
    }

    #[test]
    fn text_shortcuts_use_the_recorded_chord_and_check_conflicts() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for spelling in ["ctrl+shift+j", "Shift+Ctrl+J", "CTRL+SHIFT+J", "Ctrl+Shift+J"] {
            let reply = h.call("ui.shortcut", json!({"command":"solid.box", "key":spelling}));
            assert_eq!(reply["result"]["keys"], json!(["Ctrl+Shift+J"]), "{reply}");
            h.call("ui.key", json!({"key":"J", "cmd":true, "shift":true}));
            assert!(
                matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Primitive { cmd: "solid.box", .. })),
                "{spelling} opens Box"
            );
            h.call("ui.key", json!({"key":"Escape"}));
        }
        let before = h.app.keymap.prefs();
        let conflict = h.call("ui.shortcut", json!({"command":"solid.cylinder", "key":"shift+CTRL+j"}));
        assert!(conflict["error"].as_str().unwrap().contains("already used by Box"));
        for key in ["Foo", "Shift+Shift", "Ctrl+", "Ctrl++T", "T+Ctrl", "escape", "ctrl+z", "delete", "ctrl+comma"] {
            let reply = h.call("ui.shortcut", json!({"command":"solid.box", "key":key}));
            assert_eq!(reply["ok"], false, "{key}: {reply}");
            assert_eq!(h.app.keymap.prefs(), before, "a refused binding changes nothing");
        }
        bind(&mut h.app, "solid.cylinder", "shift+ctrl+j", true).unwrap();
        assert!(keys(&h.app, "solid.box").is_empty());
        assert_eq!(keys(&h.app, "solid.cylinder"), ["Ctrl+Shift+J"]);
    }

    #[test]
    fn text_shortcuts_are_checked_in_settings_and_shortcut_imports() {
        let saved = json!({
            "solid.box":["shift+ctrl+j", "CTRL+SHIFT+J", "Foo", "ctrl+z", "delete", "escape"],
            "solid.cylinder":"alt+f12",
            "solid.extrude":"Shift+ShiftLeft",
            "solid.sphere":""
        });
        let mut a = app();
        a.keymap.load(&saved);
        assert_eq!(keys(&a, "solid.box"), ["Ctrl+Shift+J"]);
        assert_eq!(keys(&a, "solid.cylinder"), ["Alt+F12"]);
        assert_eq!(keys(&a, "solid.extrude"), ["Shift"], "legacy modifier-only keys survive");
        assert!(keys(&a, "solid.sphere").is_empty());
        let mut imported = app();
        crate::toolbar_custom::import(&mut imported, &json!({"format":"solidcraft-shortcuts/1", "shortcuts":saved})).unwrap();
        assert_eq!(imported.keymap.prefs(), a.keymap.prefs());
        let mut h = crate::scenario::Harness::new();
        let profile = json!({"format":crate::settings_profiles::FORMAT, "name":"Text keys", "shortcuts":saved});
        for (command, params) in [("settings.profile.import", json!({"profile":profile})), ("settings.profile.apply", json!({"name":"Text keys"}))] {
            let reply = h.call("engine.execute", json!({"command":command, "params":params}));
            assert_eq!(reply["ok"], true, "{reply}");
        }
        assert_eq!(h.app.keymap.prefs(), a.keymap.prefs());
    }

    #[test]
    fn text_shortcuts_command_catalog_reports_the_current_binding() {
        let mut h = crate::scenario::Harness::new();
        for key in ["Ctrl+Shift+F", ""] {
            bind(&mut h.app, "solid.fillet", key, false).unwrap();
            for (method, params) in [("engine.commands", json!({})), ("engine.execute", json!({"command":"engine.commands", "params":{}}))] {
                let reply = h.call(method, params);
                let row = reply["result"].as_array().unwrap().iter().find(|row| row["id"] == "solid.fillet").unwrap();
                assert_eq!(row["shortcut"], json!(effective(&h.app, "solid.fillet")), "{method}");
            }
        }
    }

    fn recorder_frame(a: &mut SolveApp, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) {
        let raw = egui::RawInput { time: Some(time), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| page(a, ui));
        out.textures_delta.clear();
    }

    #[test]
    fn recorder_waits_for_late_modifiers_instead_of_binding_the_first_key_down() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("solid.chamfer".into());
        recorder_frame(
            &mut a,
            &ctx,
            0.0,
            vec![egui::Event::Key { key: egui::Key::M, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(a.keymap.capturing.is_some(), "the first key-down must remain a preview");
        assert_eq!(effective(&a, "solid.chamfer"), None);
    }

    fn event(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
    }

    #[test]
    fn control_input_preserves_primary_alias_and_explicit_physical_modifiers() {
        for (step, ctrl, mac_cmd) in [
            (json!({"key":"F12","pressed":true,"cmd":true}), true, false),
            (json!({"key":"F12","pressed":true,"cmd":true,"ctrl":false}), false, true),
            (json!({"key":"F12","pressed":true,"cmd":true,"ctrl":true}), true, true),
            (json!({"key":"F12","pressed":true,"ctrl":true}), true, false),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.step(&step).unwrap();
            let modifiers = h.ctx.input(|i| i.modifiers);
            assert_eq!(modifiers.ctrl, ctrl, "{step}");
            assert_eq!(modifiers.mac_cmd, mac_cmd, "{step}");
            assert!(modifiers.command, "{step}");
        }
    }

    #[test]
    fn recorder_previews_each_modifier_and_explains_the_next_step() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.keymap.filter = "solid.chamfer".into();
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.step(&json!({"click":{"handle":"shortcut:solid.chamfer"}})).unwrap();
        h.call("ui.key", json!({"key":"ShiftLeft","pressed":true,"shift":true}));
        assert!(h.widget("Shift+…").is_some(), "show Shift immediately, before any ordinary key");
        assert!(h.widget("Add one ordinary key. Escape cancels.").is_some());
        h.call("ui.key", json!({"key":"SuperLeft","pressed":true,"shift":true,"cmd":true,"ctrl":false}));
        let preview = if cfg!(target_os = "macos") { "Cmd+Shift+…" } else { "Ctrl+Shift+…" };
        assert!(h.widget(preview).is_some(), "show each newly held modifier");
        h.call("ui.key", json!({"key":"SuperLeft","pressed":false,"shift":true}));
        assert!(h.widget("Shift+…").is_some(), "remove released modifiers before an ordinary key");
        h.call("ui.key", json!({"key":"ShiftLeft","pressed":false}));
        assert!(h.widget(h.app.tr_by_id("prefs.shortcuts_press")).is_some(), "the empty recorder explains the next step");
        assert_eq!(effective(&h.app, "solid.chamfer"), None);
        h.call("ui.key", json!({"key":"ShiftRight","pressed":true,"shift":true}));
        h.call("ui.key", json!({"key":"C","pressed":true,"shift":true}));
        assert!(h.widget("Shift+C…").is_some());
        assert!(h.widget("Release all keys to confirm. Escape cancels.").is_some());
        h.call("ui.key", json!({"key":"C","pressed":false,"shift":true}));
        h.call("ui.key", json!({"key":"ShiftRight","pressed":false}));
        assert!(h.widget("Press a second key for a shortcut of two keys, or wait to confirm. Escape cancels.").is_some());
        assert!(h.widget("Shift+C…").is_some(), "retain the proposed chord until confirmed");
        assert_eq!(effective(&h.app, "solid.chamfer"), None);
        h.frames(65);
        assert_eq!(effective(&h.app, "solid.chamfer").as_deref(), Some("Shift+C"));
        assert!(h.widget("Shift+C").is_some());
    }

    #[test]
    fn physical_modifier_keys_are_not_the_ordinary_key_in_a_chord() {
        use egui::Key;
        for (key, mods, expected) in [
            (Key::ShiftLeft, egui::Modifiers::SHIFT, "Shift+C"),
            (Key::ShiftRight, egui::Modifiers::SHIFT, "Shift+C"),
            (Key::ControlLeft, egui::Modifiers::CTRL, "Ctrl+C"),
            (Key::ControlRight, egui::Modifiers::CTRL, "Ctrl+C"),
            (Key::AltLeft, egui::Modifiers::ALT, "Alt+C"),
            (Key::AltRight, egui::Modifiers::ALT, "Alt+C"),
            (Key::SuperLeft, egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND, "Ctrl+C"),
            (Key::SuperRight, egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND, "Ctrl+C"),
        ] {
            let ctx = crate::fonts::test_context();
            let mut recorder = Recorder::default();
            for (time, events, complete) in [
                (0.0, vec![egui::Event::ModifiersChanged(mods), event(key, true, mods)], false),
                (5.0, vec![], false),
                (5.1, vec![event(Key::C, true, mods)], false),
                (5.2, vec![event(Key::C, false, mods)], false),
                (5.3, vec![event(key, false, egui::Modifiers::NONE), egui::Event::ModifiersChanged(egui::Modifiers::NONE)], false),
                (6.2, vec![], true),
            ] {
                let raw = egui::RawInput { time: Some(time), events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    let result = ui.input(|input| recorder.update(input));
                    if complete {
                        assert!(matches!(result, Recording::Complete(ref binding) if binding == expected), "{key:?}");
                    } else {
                        assert!(matches!(result, Recording::Waiting), "{key:?} at {time}");
                    }
                });
                out.textures_delta.clear();
                if time <= 5.0 {
                    assert!(recorder.key.is_none(), "{key:?} must not be recorded as an ordinary key");
                }
            }
        }
    }

    /// The frames' chord keys, as `chord_keys_on` reads them, named as shortcuts.
    fn chord_names(frames: Vec<Vec<egui::Event>>, windows: bool) -> Vec<Vec<String>> {
        let ctx = crate::fonts::test_context();
        frames
            .into_iter()
            .map(|events| {
                let mut names = Vec::new();
                let raw = egui::RawInput { events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    names = ui.input(|input| {
                        chord_keys_on(input, windows).into_iter().filter(|c| c.pressed).map(|c| key_name(c.key, c.modifiers)).collect()
                    });
                });
                out.textures_delta.clear();
                names
            })
            .collect()
    }

    /// #23867: on Windows, with a layout that has AltGr, winit reports neither Ctrl nor Alt while
    /// the right Alt key is down. Shortcuts take that AltGr as Ctrl+Alt, as Windows does; a right
    /// Alt that reports Alt, and other platforms, are unchanged.
    #[test]
    fn altgr_is_ctrl_alt_in_shortcuts_on_windows() {
        use egui::{Key, Modifiers};
        let ctrl_alt = Modifiers { ctrl: true, alt: true, command: true, ..Default::default() };
        assert_eq!(with_altgr(Modifiers::NONE, true, true), ctrl_alt);
        assert_eq!(with_altgr(Modifiers::SHIFT, true, true), ctrl_alt | Modifiers::SHIFT);
        assert_eq!(with_altgr(Modifiers::NONE, false, true), Modifiers::NONE, "AltGr not held");
        assert_eq!(with_altgr(Modifiers::NONE, true, false), Modifiers::NONE, "not Windows");
        assert_eq!(with_altgr(Modifiers::ALT, true, true), Modifiers::ALT, "a right Alt that is Alt");
        let altgr_t = || {
            vec![
                event(Key::AltRight, true, Modifiers::NONE),
                event(Key::T, true, Modifiers::NONE),
                event(Key::T, false, Modifiers::NONE),
                event(Key::AltRight, false, Modifiers::NONE),
                event(Key::T, true, Modifiers::NONE),
            ]
        };
        // AltGr itself stays a bare Alt key; T is Ctrl+Alt+T while it is held, and T after.
        assert_eq!(chord_names(vec![altgr_t()], true), [["Alt", "Ctrl+Alt+T", "T"]]);
        assert_eq!(chord_names(vec![altgr_t()], false), [["Alt", "T", "T"]]);
        // A layout without AltGr: the right Alt key reports Alt.
        let alt_t = vec![event(Key::AltRight, true, Modifiers::ALT), event(Key::T, true, Modifiers::ALT)];
        assert_eq!(chord_names(vec![alt_t], true), [["Alt", "Alt+T"]]);
        // Held from an earlier frame, released in a later one.
        let frames = vec![
            vec![event(Key::AltRight, true, Modifiers::NONE)],
            vec![event(Key::T, true, Modifiers::NONE), event(Key::T, false, Modifiers::NONE)],
            vec![event(Key::AltRight, false, Modifiers::NONE)],
            vec![event(Key::T, true, Modifiers::NONE)],
        ];
        assert_eq!(chord_names(frames, true), [vec!["Alt"], vec!["Ctrl+Alt+T"], vec![], vec!["T"]]);
    }

    /// #23867: AltGr+T records as Ctrl+Alt+T on Windows, and AltGr held alone previews Ctrl+Alt.
    #[test]
    fn recorder_records_altgr_as_ctrl_alt_on_windows() {
        use egui::{Key, Modifiers};
        for (windows, held, expected) in [
            (true, Modifiers::NONE, "Ctrl+Alt+T"),
            (false, Modifiers::NONE, "T"),
            // A layout without AltGr: the right Alt key is Alt.
            (true, Modifiers::ALT, "Alt+T"),
        ] {
            let ctx = crate::fonts::test_context();
            let mut recorder = Recorder::default();
            for (time, events, complete) in [
                (0.0, vec![egui::Event::ModifiersChanged(held), event(Key::AltRight, true, held)], false),
                (0.5, vec![], false),
                (0.6, vec![event(Key::T, true, held)], false),
                (0.7, vec![event(Key::T, false, held)], false),
                (0.8, vec![event(Key::AltRight, false, Modifiers::NONE), egui::Event::ModifiersChanged(Modifiers::NONE)], false),
                (1.9, vec![], true),
            ] {
                let raw = egui::RawInput { time: Some(time), events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    let result = ui.input(|input| recorder.update_on(input, windows));
                    if complete {
                        assert!(matches!(result, Recording::Complete(ref binding) if binding == expected), "{expected}");
                    } else {
                        assert!(matches!(result, Recording::Waiting), "{expected} at {time}");
                    }
                });
                out.textures_delta.clear();
                if time == 0.5 && windows && held.is_none() {
                    let preview = format!("{}…", crate::ui_kit::chord_label("Ctrl+Alt+"));
                    assert_eq!(recorder.preview(), Some(preview), "AltGr alone previews Ctrl+Alt");
                }
            }
        }
    }

    /// #23867: a key bound to Ctrl+Alt+Z runs from AltGr+Z on Windows, but not while a text
    /// field has the keyboard, where AltGr types.
    #[cfg(target_os = "windows")]
    #[test]
    fn altgr_runs_a_ctrl_alt_shortcut_on_windows_but_not_in_a_text_field() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
        bind(&mut h.app, "edit.undo", "Ctrl+Alt+Z", true).unwrap();
        let altgr_z = |h: &mut crate::scenario::Harness| {
            h.step(&json!({"key": "AltRight", "pressed": true})).unwrap();
            h.step(&json!({"key": "Z"})).unwrap();
            h.step(&json!({"key": "AltRight", "pressed": false})).unwrap();
            h.frames(2);
        };
        let done = h.app.session.undo.len();
        h.call("ui.palette", json!({}));
        h.frames(3);
        altgr_z(&mut h);
        assert_eq!(h.app.session.undo.len(), done, "AltGr types in the palette's field");
        h.call("ui.palette", json!({"open": false}));
        h.frames(2);
        h.step(&json!({"key": "Z"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.undo.len(), done, "Z alone is not Ctrl+Alt+Z");
        altgr_z(&mut h);
        assert_eq!(h.app.session.undo.len(), done - 1, "AltGr+Z is Ctrl+Alt+Z");
    }

    /// A harness with one box body, for the Ctrl+Alt chord tests below.
    fn box_harness() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        h
    }

    /// #23867: New, Save and Preferences answer Ctrl+N, Ctrl+S and Ctrl+Comma only. A chord with
    /// Alt (left Ctrl+Alt, or AltGr on Windows) goes to the keymap, so a binding on it runs.
    #[test]
    fn built_in_ctrl_keys_leave_ctrl_alt_chords_to_the_keymap() {
        let mut h = box_harness();
        bind(&mut h.app, "edit.undo", "Ctrl+Alt+N", true).unwrap();
        let done = h.app.session.undo.len();
        h.step(&json!({"key": "N", "cmd": true, "alt": true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1, "Ctrl+Alt+N makes no new design");
        assert_eq!(h.app.session.undo.len(), done - 1, "Ctrl+Alt+N runs the command bound to it");
        h.step(&json!({"key": "Comma", "cmd": true, "alt": true})).unwrap();
        h.frames(2);
        assert!(!h.app.prefs_window.shell.open, "Ctrl+Alt+Comma doesn't open Preferences");
        let mut h = box_harness();
        h.step(&json!({"key": "N", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 2, "Ctrl+N still makes a new design");
    }

    /// Ctrl with 0, Minus, Plus or Equals zooms the interface (`prefs_appearance::zoom_shortcuts`),
    /// which takes the press before any shortcut, with Shift or Alt held too. Those chords are the
    /// app's own, as Ctrl+Z is: binding one is refused, and a saved one is dropped.
    #[test]
    fn interface_zoom_keys_cannot_be_bound() {
        let mut h = box_harness();
        for key in ["Ctrl+0", "Ctrl+Minus", "Ctrl+Plus", "Ctrl+Equals", "Ctrl+Shift+Minus", "Ctrl+Alt+0"] {
            let e = bind(&mut h.app, "edit.undo", key, true).unwrap_err();
            assert!(e.contains("SolidCraft itself"), "{key}: {e}");
            assert_eq!(saved_keys("edit.undo", &json!(key)), Some(Vec::new()), "{key}");
        }
        // The same digit or sign without Ctrl is still free.
        bind(&mut h.app, "edit.undo", "Alt+0", true).unwrap();
        assert_eq!(keys(&h.app, "edit.undo"), vec!["Alt+0".to_string()]);
    }

    /// New, Open and Preferences answer Ctrl+N, Ctrl+O and Ctrl+Comma. A Shift chord on those keys
    /// that the user bound runs its command, as a bound Ctrl+Shift+W does; unbound, it acts as before.
    #[test]
    fn a_bound_ctrl_shift_chord_on_new_open_or_preferences_runs_its_command() {
        for key in ["N", "O", "Comma"] {
            let mut h = box_harness();
            bind(&mut h.app, "edit.undo", &format!("Ctrl+Shift+{key}"), true).unwrap();
            let done = h.app.session.undo.len();
            h.step(&json!({"key": key, "cmd": true, "shift": true})).unwrap();
            h.frames(2);
            assert_eq!(h.app.session.undo.len(), done - 1, "Ctrl+Shift+{key} runs the command bound to it");
            assert_eq!(h.app.docs.count(), 1, "Ctrl+Shift+{key} makes no new design");
            assert!(!h.app.prefs_window.shell.open, "Ctrl+Shift+{key} doesn't open Preferences");
        }
        let mut h = box_harness();
        h.step(&json!({"key": "N", "cmd": true, "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 2, "an unbound Ctrl+Shift+N still makes a new design");
    }

    /// Undo on a key other than Z or Y takes back the spline's last point too, not the whole spline.
    #[test]
    fn undo_on_any_bound_key_takes_back_the_last_spline_point() {
        let mut h = box_harness();
        bind(&mut h.app, "edit.undo", "Ctrl+Shift+Comma", true).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(3);
        h.app.start("sketch.spline.fit_point");
        if let Some(t) = h.app.tool.as_mut() {
            t.pts = vec![Default::default(), Default::default()];
        }
        h.step(&json!({"key": "Comma", "cmd": true, "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1));
    }

    /// A key press, the text the layout typed with it, and its release, in one frame's order as
    /// winit sends them (the harness's `ui.key` puts text after a release into the next frame).
    fn typed_key(h: &mut crate::scenario::Harness, key: egui::Key, modifiers: egui::Modifiers, text: &str) {
        h.app.synthetic.extend([
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Text(text.into()),
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
        ]);
        h.frames(1);
        h.app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.frames(2);
    }

    /// #23867: a Ctrl+Alt chord that runs a command doesn't type: AltGr+Q bound to command search
    /// opens it with an empty field, not with the `@` the layout typed.
    #[test]
    fn a_ctrl_alt_chord_that_runs_a_command_types_nothing() {
        let mut h = box_harness();
        bind(&mut h.app, "ui.palette", "Ctrl+Alt+Q", true).unwrap();
        typed_key(&mut h, egui::Key::Q, egui::Modifiers { ctrl: true, alt: true, command: true, ..Default::default() }, "@");
        assert!(h.app.ui.palette_open, "Ctrl+Alt+Q opens command search");
        assert_eq!(h.app.sbox.text, "", "the typed @ goes nowhere");
        // Z and Y have their own Undo and Redo branch: a command bound there drops its text too.
        let mut h = box_harness();
        bind(&mut h.app, "ui.palette", "Ctrl+Alt+Z", true).unwrap();
        typed_key(&mut h, egui::Key::Z, egui::Modifiers { ctrl: true, alt: true, command: true, ..Default::default() }, "ż");
        assert!(h.app.ui.palette_open, "Ctrl+Alt+Z opens command search");
        assert_eq!(h.app.sbox.text, "", "the typed ż goes nowhere");
    }

    /// #23867: the shortcut pass takes the character a Ctrl+Alt chord typed out of the frame when
    /// the chord runs a command, so nothing drawn later in the frame gets it. Z and Y go through
    /// their own Undo and Redo branch, Q through the general one.
    #[test]
    fn the_shortcut_pass_drops_the_text_of_a_ctrl_alt_chord_that_runs_a_command() {
        let ctrl_alt = egui::Modifiers { ctrl: true, alt: true, command: true, ..Default::default() };
        for (key, chord, text) in [(egui::Key::Q, "Ctrl+Alt+Q", "@"), (egui::Key::Z, "Ctrl+Alt+Z", "ż"), (egui::Key::Y, "Ctrl+Alt+Y", "ÿ")] {
            let mut h = box_harness();
            bind(&mut h.app, "ui.palette", chord, true).unwrap();
            let ctx = crate::fonts::test_context();
            let events = vec![
                egui::Event::ModifiersChanged(ctrl_alt),
                egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: ctrl_alt },
                egui::Event::Text(text.into()),
                egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: ctrl_alt },
            ];
            let mut left = Vec::new();
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                crate::toolbar::shortcuts(&mut h.app, ui.ctx());
                left = ui
                    .input(|i| i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None }).collect::<Vec<_>>());
            });
            out.textures_delta.clear();
            assert!(h.app.ui.palette_open, "{chord} opens command search");
            assert!(left.is_empty(), "{chord}: the typed {text} is still in the frame: {left:?}");
        }
    }

    /// #23867 on Windows: AltGr+N runs a Ctrl+Alt+N binding, not New; AltGr+Q bound to command
    /// search opens it empty; and with a menu open, AltGr+Q runs the menu's Show/Hide when that
    /// is on Ctrl+Alt+Q.
    #[cfg(target_os = "windows")]
    #[test]
    fn altgr_chords_reach_bindings_menus_and_drop_their_character_on_windows() {
        // AltGr as winit reports it on Windows: the right Alt key, then the key and its text with
        // no modifiers at all.
        let altgr = |h: &mut crate::scenario::Harness, key: egui::Key, text: &str| {
            h.step(&json!({"key": "AltRight", "pressed": true})).unwrap();
            typed_key(h, key, egui::Modifiers::NONE, text);
            h.step(&json!({"key": "AltRight", "pressed": false})).unwrap();
            h.frames(2);
        };
        let mut h = box_harness();
        bind(&mut h.app, "edit.undo", "Ctrl+Alt+N", true).unwrap();
        let done = h.app.session.undo.len();
        altgr(&mut h, egui::Key::N, "");
        assert_eq!(h.app.docs.count(), 1, "AltGr+N makes no new design");
        assert_eq!(h.app.session.undo.len(), done - 1, "AltGr+N is Ctrl+Alt+N");

        let mut h = box_harness();
        bind(&mut h.app, "ui.palette", "Ctrl+Alt+Q", true).unwrap();
        altgr(&mut h, egui::Key::Q, "@");
        assert!(h.app.ui.palette_open, "AltGr+Q opens command search");
        assert_eq!(h.app.sbox.text, "", "the @ AltGr+Q typed goes nowhere");

        let mut h = box_harness();
        let body = h.app.session.model.state().bodies[0].name.clone();
        bind(&mut h.app, "ui.toggle_visibility", "Ctrl+Alt+Q", true).unwrap();
        crate::context_menu::open_for(&mut h.app, egui::pos2(300.0, 200.0), crate::context_menu::Target::Body { name: body.clone() });
        h.frames(2);
        altgr(&mut h, egui::Key::Q, "@");
        assert!(h.app.session.visibility.hidden_bodies.contains(&body), "AltGr+Q runs the menu's Show/Hide");
        assert!(h.app.viewport.context_menu.is_none(), "the menu closes as after a click");
    }

    #[test]
    fn recorder_accumulates_late_modifiers_and_settles_for_one_second() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("sketch.mirror".into());
        recorder_frame(&mut a, &ctx, 0.0, vec![event(egui::Key::M, true, egui::Modifiers::NONE)]);
        recorder_frame(&mut a, &ctx, 0.4, vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)]);
        let mods = egui::Modifiers { shift: true, mac_cmd: true, command: true, ..Default::default() };
        recorder_frame(&mut a, &ctx, 0.8, vec![egui::Event::ModifiersChanged(mods)]);
        recorder_frame(&mut a, &ctx, 1.0, vec![event(egui::Key::M, false, mods), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        recorder_frame(&mut a, &ctx, 1.79, vec![]);
        assert!(a.keymap.capturing.is_some());
        assert_eq!(effective(&a, "sketch.mirror"), None);
        recorder_frame(&mut a, &ctx, 1.81, vec![]);
        assert!(a.keymap.capturing.is_none());
        assert_eq!(effective(&a, "sketch.mirror").as_deref(), Some("Ctrl+Shift+M"));
        let mut reloaded = app();
        reloaded.keymap.load(&a.keymap.prefs());
        assert_eq!(effective(&reloaded, "sketch.mirror"), effective(&a, "sketch.mirror"));
    }

    #[test]
    fn recorder_waits_indefinitely_for_modifier_only_input_and_for_release() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("sketch.mirror".into());
        let mods = egui::Modifiers { shift: true, ctrl: true, alt: true, mac_cmd: true, command: true };
        recorder_frame(&mut a, &ctx, 0.0, vec![egui::Event::ModifiersChanged(mods)]);
        recorder_frame(&mut a, &ctx, 10.0, vec![]);
        assert!(a.keymap.capturing.is_some());
        assert_eq!(effective(&a, "sketch.mirror"), None);
        recorder_frame(&mut a, &ctx, 12.0, vec![event(egui::Key::M, true, mods)]);
        let mut repeat = event(egui::Key::M, true, mods);
        if let egui::Event::Key { repeat, .. } = &mut repeat {
            *repeat = true;
        }
        recorder_frame(&mut a, &ctx, 14.0, vec![repeat]);
        assert!(a.keymap.capturing.is_some(), "held keys must not confirm");
        recorder_frame(&mut a, &ctx, 14.1, vec![event(egui::Key::M, false, mods)]);
        assert!(a.keymap.capturing.is_some(), "held modifiers must not confirm");
        recorder_frame(&mut a, &ctx, 14.2, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(effective(&a, "sketch.mirror").as_deref(), Some("Ctrl+Cmd+Alt+Shift+M"));
    }

    #[test]
    fn recorder_rejects_two_ordinary_keys_and_escape_preserves_the_old_binding() {
        for second in [egui::Key::N, egui::Key::Escape] {
            let mut a = app();
            let ctx = crate::fonts::test_context();
            a.keymap.capturing = Some("solid.extrude".into());
            recorder_frame(&mut a, &ctx, 0.0, vec![event(egui::Key::M, true, egui::Modifiers::SHIFT)]);
            recorder_frame(&mut a, &ctx, 0.5, vec![event(second, true, egui::Modifiers::SHIFT)]);
            assert!(a.keymap.capturing.is_none());
            assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("E"));
            assert_eq!(a.keymap.message.is_some(), second != egui::Key::Escape);
        }
    }

    #[test]
    fn recorder_conflicts_only_after_settling_and_plain_keys_still_work() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("solid.chamfer".into());
        recorder_frame(&mut a, &ctx, 0.0, vec![event(egui::Key::M, true, egui::Modifiers::NONE), event(egui::Key::M, false, egui::Modifiers::NONE)]);
        assert!(a.keymap.conflict.is_none());
        recorder_frame(&mut a, &ctx, 1.1, vec![]);
        assert_eq!(a.keymap.conflict.as_ref().map(|(_, key, _, _)| key.as_str()), Some("M"));
        assert_eq!(effective(&a, "solid.move").as_deref(), Some("M"));
        assert_eq!(effective(&a, "solid.chamfer"), None);
        stop_capture(&mut a);
        a.keymap.capturing = Some("solid.extrude".into());
        recorder_frame(&mut a, &ctx, 2.0, vec![event(egui::Key::K, true, egui::Modifiers::NONE), event(egui::Key::K, false, egui::Modifiers::NONE)]);
        recorder_frame(&mut a, &ctx, 3.1, vec![]);
        assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("K"));
    }

    #[test]
    fn recorder_cancels_on_focus_loss_and_dialog_close() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("solid.extrude".into());
        recorder_frame(&mut a, &ctx, 0.0, vec![event(egui::Key::K, true, egui::Modifiers::SHIFT)]);
        let raw = egui::RawInput { time: Some(0.5), focused: false, events: vec![egui::Event::WindowFocused(false)], ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| page(&mut a, ui));
        out.textures_delta.clear();
        assert!(a.keymap.capturing.is_none());
        assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("E"));
        stop_capture(&mut a);
        assert!(a.keymap.recorder.key.is_none());
    }

    #[test]
    fn recording_a_shortcut_does_not_type_into_preferences_search() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_SHORTCUTS);
        h.app.keymap.capturing = Some("solid.extrude".into());
        h.frames(1);
        h.step(&json!({"text": "z"})).expect("key while recording");
        assert!(h.app.prefs_window.shell.filter.is_empty(), "a shortcut being recorded keeps the key");
    }

    /// A shortcut recorded from a Preferences search result takes the key, as on the Shortcuts
    /// page (#10043): the search keeps its query, and the key runs no command behind
    /// Preferences (P is Project's, which would open Create Sketch). P being Project's is
    /// reported there with the choice to use it anyway, as on the page. Going back to the search
    /// field to type stops a recording. The search is "unfix", not "fix", which also finds the
    /// URDF mesh prefix setting on General and pushes the shortcut matches below the window.
    #[test]
    fn a_shortcut_recorded_from_a_preferences_search_takes_the_key() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        h.step(&json!({"text": "unfix"})).expect("search");
        h.frames(3);
        h.step(&json!({"click": {"handle": "prefs:search:shortcuts"}})).expect("unfold the shortcut matches");
        h.frames(2);
        h.step(&json!({"click": {"handle": "shortcut:sketch.constraint.fix"}})).expect("record Fix/Unfix's key");
        assert!(capturing(&h.app), "recording from a search result");
        h.step(&json!({"key": "P", "pressed": true})).unwrap();
        h.step(&json!({"text": "p"})).unwrap();
        h.step(&json!({"key": "P", "pressed": false})).unwrap();
        h.frames(65);
        assert_eq!(h.app.prefs_window.shell.filter, "unfix", "the key went to the search");
        assert!(h.app.dialog.is_none() && h.app.session.active_sketch.is_none(), "the key ran a command");
        assert!(h.app.keymap.capturing.is_none());
        let conflict = h.app.keymap.conflict.as_ref().map(|(id, key, ..)| (id.as_str(), key.as_str()));
        assert_eq!(conflict, Some(("sketch.constraint.fix", "P")), "{:?}", h.app.keymap.message);
        // The search shows why, and the choice, above the shortcuts it found.
        let message = h.app.keymap.message.clone().unwrap_or_default();
        let label = |id: &str| solidcraft_engine_app::find_command(id).map(|c| c.label).unwrap_or_default();
        let holders: Vec<&str> = commands_for(&h.app, "P").into_iter().filter(|o| clash(o, "sketch.constraint.fix")).map(label).collect();
        let button = format!("Move P from {} to {}", holders.join(", "), label("sketch.constraint.fix"));
        assert!(h.widget(&message).is_some() && h.widget(&button).is_some(), "{message} / {button}");
        h.step(&json!({"click": {"handle": "keymap:replace"}})).expect("move P");
        assert_eq!(effective(&h.app, "sketch.constraint.fix").as_deref(), Some("P"));

        let cell = crate::scenario::rect_of("keymap:bindings:sketch.constraint.fix").unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(cell.center())]);
        h.frames(2);
        h.step(&json!({"click": {"handle": "keymap:add:sketch.constraint.fix"}})).expect("record a second key");
        assert!(capturing(&h.app));
        h.step(&json!({"click": {"handle": "prefs:search"}})).expect("back to the search");
        h.step(&json!({"text": "x"})).unwrap();
        h.frames(2);
        assert!(h.app.keymap.capturing.is_none(), "typing in the search stops the recording");
        assert_eq!(h.app.prefs_window.shell.filter, "unfixx");
    }

    /// A key another command uses moves in one click (#24303): the button names the key, the
    /// command losing it and the one getting it, and nothing changes until it is clicked.
    #[test]
    fn a_key_another_command_uses_moves_to_this_one_in_one_click() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        open_for(&mut h.app, "solid.chamfer");
        h.frames(2);
        h.step(&json!({"key": "M", "pressed": true})).unwrap();
        h.step(&json!({"key": "M", "pressed": false})).unwrap();
        h.frames(65);
        assert!(h.app.keymap.conflict.is_some(), "{:?}", h.app.keymap.message);
        assert_eq!(effective(&h.app, "solid.move").as_deref(), Some("M"), "nothing moves before the click");
        assert_eq!(effective(&h.app, "solid.chamfer"), None);
        assert!(h.widget("Move M from Move/Copy to Chamfer").is_some(), "{:?}", h.app.keymap.message);
        h.step(&json!({"click": {"handle": "keymap:replace"}})).expect("move M");
        assert_eq!(effective(&h.app, "solid.chamfer").as_deref(), Some("M"));
        assert!(!keys(&h.app, "solid.move").iter().any(|k| k == "M"), "Move/Copy lost M");
        assert!(h.app.keymap.conflict.is_none() && h.app.keymap.message.is_none());
    }

    /// Dialog OK (`ui.dialog_ok`, #17416) has no default key: a Preferences search finds it on
    /// the shortcuts page, a key recorded there binds it, and `ui.shortcut` reports that key.
    #[test]
    fn dialog_ok_is_found_in_a_preferences_search_and_takes_a_recorded_key() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.prefs", json!({"open": "General"}));
        h.frames(3);
        h.step(&json!({"text": "dialog ok"})).expect("search");
        h.frames(3);
        h.step(&json!({"click": {"handle": "prefs:search:shortcuts"}})).expect("unfold the shortcut matches");
        h.frames(2);
        h.step(&json!({"click": {"handle": "shortcut:ui.dialog_ok"}})).expect("Dialog OK is listed");
        assert!(capturing(&h.app), "recording Dialog OK's key");
        h.step(&json!({"key": "F9", "pressed": true})).unwrap();
        h.step(&json!({"key": "F9", "pressed": false})).unwrap();
        h.frames(65);
        assert!(h.app.keymap.capturing.is_none(), "{:?}", h.app.keymap.message);
        assert_eq!(effective(&h.app, "ui.dialog_ok").as_deref(), Some("F9"));
        let got = h.call("ui.shortcut", json!({"command": "ui.dialog_ok"}));
        assert_eq!(got["result"]["key"], "F9", "{got}");
    }

    #[test]
    fn escape_cancels_only_recording_and_no_command_fires_during_capture() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"open": "Keyboard Shortcuts"}));
        h.app.keymap.capturing = Some("solid.chamfer".into());
        h.call("ui.key", json!({"key": "C", "pressed": true}));
        h.frames(2);
        assert!(h.app.tool.is_none() && h.app.dialog.is_none());
        assert!(h.app.session.active_sketch.is_none(), "C must not start a sketch while recording");
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(3);
        assert!(h.app.prefs_window.shell.open, "Escape should cancel the recorder, not close Preferences");
        assert!(h.app.keymap.capturing.is_none());
        assert_eq!(effective(&h.app, "solid.chamfer"), None);
    }

    #[test]
    fn a_background_control_channel_recording_waits_for_an_actual_focus_loss() {
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("sketch.mirror".into());
        let raw =
            egui::RawInput { time: Some(0.0), focused: false, events: vec![event(egui::Key::M, true, egui::Modifiers::SHIFT)], ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| page(&mut a, ui));
        out.textures_delta.clear();
        assert!(a.keymap.capturing.is_some());
        assert_eq!(effective(&a, "sketch.mirror"), None);
    }

    #[test]
    fn enter_and_space_are_recorded_without_reactivating_the_focused_button() {
        for key in ["Enter", "Space"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.keymap.filter = "sketch.mirror".into();
            h.call("ui.prefs", json!({"open": "Keyboard Shortcuts"}));
            h.step(&json!({"click":{"handle":"shortcut:sketch.mirror"}})).unwrap();
            h.call("ui.key", json!({"key":key}));
            assert!(h.app.keymap.capturing.is_some(), "{key} should still be pending");
            h.frames(65);
            assert_eq!(effective(&h.app, "sketch.mirror").as_deref(), Some(key));
            assert!(h.app.prefs_window.shell.open);
        }
    }

    #[test]
    fn chord_display_and_legacy_primary_modifier_bindings_are_compatible() {
        assert_eq!(crate::ui_kit::chord_label_for_platform("Ctrl+Alt+Shift+M", true), "Cmd+Option+Shift+M");
        assert_eq!(crate::ui_kit::chord_label_for_platform("Ctrl+Cmd+Alt+Shift+M", true), "Ctrl+Cmd+Option+Shift+M");
        assert_eq!(crate::ui_kit::chord_label_for_platform("Ctrl+Alt+Shift+M", false), "Ctrl+Alt+Shift+M");
        let mut a = app();
        a.keymap.load(&json!({"solid.chamfer":"Shift+C", "solid.extrude":"Ctrl+Alt+E"}));
        assert_eq!(effective(&a, "solid.chamfer").as_deref(), Some("Shift+C"));
        let mods = egui::Modifiers { mac_cmd: true, command: true, alt: true, ..Default::default() };
        assert_eq!(commands_for(&a, &key_name(egui::Key::E, mods)), vec!["solid.extrude"]);
        let extra = egui::Modifiers { shift: true, ..mods };
        assert!(commands_for(&a, &key_name(egui::Key::E, extra)).is_empty());
        let both = egui::Modifiers { ctrl: true, ..extra };
        bind(&mut a, "sketch.mirror", &key_name(egui::Key::M, both), false).unwrap();
        assert_eq!(commands_for(&a, &key_name(egui::Key::M, both)), vec!["sketch.mirror"]);
        assert!(commands_for(&a, &key_name(egui::Key::M, extra)).is_empty());
    }

    /// #9083: the Command column is as wide as its longest name, so "Draw Dimensioned Sketch
    /// Geometry" shows whole at 1280 x 720 instead of as "Draw Dimensioned Sketch …".
    #[test]
    fn the_shortcuts_page_shows_a_long_command_name_whole() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.keymap.filter = "sketch.draw.dimensioned".into();
        h.call("ui.prefs", json!({"open": "Keyboard Shortcuts"}));
        h.frames(3);
        let name = "Draw Dimensioned Sketch Geometry";
        let text = h
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(text) if text.galley.job.text == name => Some((text.clone(), s.clip_rect)),
                _ => None,
            })
            .map(|(text, clip)| {
                (text.galley.rows.iter().map(|row| row.text()).collect::<Vec<_>>(), egui::Rect::from_min_size(text.pos, text.galley.size()), clip)
            });
        let (rows, painted, clip) = text.expect("the name is painted");
        assert_eq!(rows, [name], "one line, no ellipsis");
        let cell = crate::scenario::rect_of("dialog:table:shortcuts:sketch.draw.dimensioned:cell:Command").expect("the Command cell");
        assert!(painted.right() <= cell.right() + 0.5, "the name {painted:?} ends inside its cell {cell:?}");
        assert!(painted.right() <= clip.right() + 0.5, "and is not clipped: {painted:?} in {clip:?}");
    }

    #[test]
    fn shortcut_page_only_builds_visible_rows_and_reveals_filtered_rows() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1200, "height": 600}));
        h.call("ui.prefs", json!({"open": "Keyboard Shortcuts"}));
        h.frames(3);
        let filter = crate::scenario::rect_of("keymap:filter").unwrap();
        let mut previous = filter;
        for handle in ["keymap:export", "keymap:import"] {
            let action = crate::scenario::rect_of(handle).unwrap();
            assert!((action.center().y - filter.center().y).abs() <= 1.0, "{handle}: shares the search row");
            assert!(action.left() >= previous.right(), "{handle}: no overlap");
            previous = action;
        }
        let rows = command_specs().into_iter().map(|c| (c, (), h.app.tr_command(c.id, c.label), shortcut_group(c))).collect();
        let groups = shortcut_groups(rows);
        let first = groups.first().unwrap().1.first().unwrap().0.id;
        let last = groups.last().unwrap().1.last().unwrap().0.id;
        let handle = |id| format!("keymap:capture:{id}");
        assert!(crate::scenario::handle_at(&handle(first)).is_some());
        assert!(crate::scenario::handle_at(&handle(last)).is_none(), "off-screen cells should not be built");

        h.app.keymap.filter = last.to_string();
        h.frames(3);
        assert!(crate::scenario::handle_at(&handle(last)).is_some(), "filtering brings the last command into view");
        assert!(crate::scenario::handle_at(&handle(first)).is_none());
    }

    /// #11217: a topic on the Shortcuts page lists its commands by the name on the row, top to
    /// bottom, so a command is found by reading down its topic instead of the whole list.
    #[test]
    fn shortcut_topics_list_their_commands_by_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1200, "height": 1000}));
        h.call("ui.prefs", json!({"open": "Keyboard Shortcuts"}));
        // A topic whose registry order is not already by name, so the check measures the sort.
        let mut topics: Vec<(String, Vec<(String, &str)>)> = Vec::new();
        for c in command_specs() {
            let row = (h.app.tr_command(c.id, c.label).to_lowercase(), c.id);
            let topic = shortcut_group(c);
            match topics.iter_mut().find(|(name, _)| *name == topic) {
                Some((_, rows)) => rows.push(row),
                None => topics.push((topic, vec![row])),
            }
        }
        let (topic, registry) = topics.into_iter().find(|(_, rows)| !rows.is_sorted()).unwrap();
        let mut by_name = registry.clone();
        by_name.sort();
        // The page's own filter keeps the topic near the top: every command of it matches its name.
        h.app.keymap.filter = topic.clone();
        h.frames(3);
        let shown: Vec<_> =
            by_name.iter().filter_map(|(_, id)| crate::scenario::handle_at(&format!("keymap:capture:{id}")).map(|at| (at.y, *id))).collect();
        assert!(shown.len() >= 2, "{topic}: rows on screen {shown:?}");
        assert_eq!(shown.first().unwrap().1, by_name.first().unwrap().1, "{topic}: the first name heads its topic");
        assert!(shown.windows(2).all(|pair| pair[0].0 < pair[1].0), "{topic}: rows top to bottom by name {shown:?}");
        // The rows on screen themselves are out of name order in the registry, so registry order
        // would fail the check above.
        let on_screen: Vec<_> = registry.iter().filter(|(_, id)| shown.iter().any(|(_, s)| s == id)).map(|(_, id)| *id).collect();
        assert_ne!(on_screen, shown.iter().map(|(_, id)| *id).collect::<Vec<_>>(), "{topic}: registry order already by name on screen");
    }

    #[test]
    fn rebinding_detects_conflicts_and_resets() {
        let mut a = app();
        assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("E"));
        // Shift+E is free.
        bind(&mut a, "solid.extrude", "Shift+E", false).unwrap();
        assert_eq!(commands_for(&a, "Shift+E"), vec!["solid.extrude"]);
        assert!(commands_for(&a, "E").is_empty());
        // M belongs to Move/Copy: refused, then taken over on request.
        let e = bind(&mut a, "solid.revolve", "M", false).unwrap_err();
        assert!(e.contains("already used by Move/Copy"), "{e}");
        bind(&mut a, "solid.revolve", "M", true).unwrap();
        // Sketch Move retains M: its sketch scope does not clash with model Revolve.
        assert_eq!(commands_for(&a, "M"), vec!["sketch.move", "solid.revolve"]);
        assert_eq!(command_for(&a, "M"), Some("solid.revolve"));
        assert_eq!(effective(&a, "solid.move"), None);
        assert!(bind(&mut a, "solid.revolve", "Ctrl+Z", false).is_err(), "reserved");
        // Kept between runs.
        let mut b = app();
        b.keymap.load(&a.keymap.prefs());
        assert_eq!(effective(&b, "solid.revolve").as_deref(), Some("M"));
        reset(&mut b, None);
        assert_eq!(effective(&b, "solid.move").as_deref(), Some("M"));
        assert_eq!(key_name(egui::Key::K, egui::Modifiers { ctrl: true, shift: true, ..Default::default() }), "Ctrl+Shift+K");
    }

    /// A command can run from several keys: the first is the one menus show, a key another
    /// command takes over leaves its other keys, and one key is saved as before.
    #[test]
    fn a_command_runs_from_several_keys() {
        let mut a = app();
        bind_at(&mut a, "solid.extrude", Some(1), "Shift+J", false).unwrap();
        assert_eq!(keys(&a, "solid.extrude"), ["E", "Shift+J"]);
        assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("E"), "the first key is shown");
        assert_eq!(commands_for(&a, "E"), vec!["solid.extrude"]);
        assert_eq!(commands_for(&a, "Shift+J"), vec!["solid.extrude"]);
        bind_at(&mut a, "solid.extrude", Some(5), "Shift+J", false).unwrap();
        assert_eq!(keys(&a, "solid.extrude"), ["E", "Shift+J"], "a key is kept once");
        assert!(bind_at(&mut a, "solid.extrude", Some(2), "M", false).is_err(), "Move/Copy's key");
        // Taking a key over leaves the other command its other keys.
        bind_at(&mut a, "solid.revolve", None, "Shift+J", true).unwrap();
        assert_eq!(keys(&a, "solid.extrude"), ["E"]);
        assert!(!a.keymap.custom.contains_key("solid.extrude"), "back to its default");
        // Saved as a list, and one key as a string.
        bind_at(&mut a, "solid.extrude", Some(1), "Shift+K", false).unwrap();
        let saved = a.keymap.prefs();
        assert_eq!(saved["solid.extrude"], json!(["E", "Shift+K"]));
        assert_eq!(saved["solid.revolve"], json!("Shift+J"));
        let mut b = app();
        b.keymap.load(&saved);
        assert_eq!(keys(&b, "solid.extrude"), ["E", "Shift+K"]);
        // A legacy modifier name in a list is renamed, as in a single key (#4582).
        let mut c = app();
        c.keymap.load(&json!({"solid.extrude": ["E", "Ctrl+ShiftLeft"]}));
        assert_eq!(keys(&c, "solid.extrude"), ["E", "Ctrl+Shift"]);
        // `""` at a slot removes that key; without one it clears them all.
        bind_at(&mut b, "solid.extrude", Some(0), "", false).unwrap();
        assert_eq!(keys(&b, "solid.extrude"), ["Shift+K"]);
        bind(&mut b, "solid.extrude", "", false).unwrap();
        assert!(keys(&b, "solid.extrude").is_empty());
        assert_eq!(b.keymap.prefs()["solid.extrude"], json!(""));
        // A hostile settings file can't give one command endless keys.
        let many: Vec<String> = (1..50).map(|n| format!("Ctrl+Alt+F{n}")).collect();
        b.keymap.load(&json!({"solid.extrude": many}));
        assert_eq!(keys(&b, "solid.extrude").len(), MAX_KEYS);
        assert!(bind_at(&mut b, "solid.extrude", Some(MAX_KEYS), "Shift+L", false).is_err());
    }

    /// On the page: the + after a command's key records one more, and both keys run it.
    #[test]
    fn the_shortcuts_page_adds_a_second_key() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.frames(2);
        let cell = crate::scenario::rect_of("keymap:bindings:solid.extrude").unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(cell.center())]);
        h.frames(2);
        h.step(&json!({"click":{"handle":"keymap:add:solid.extrude"}})).unwrap();
        assert_eq!(h.app.keymap.capturing.as_deref(), Some("solid.extrude"));
        h.call("ui.key", json!({"key":"J","pressed":true,"shift":true}));
        h.call("ui.key", json!({"key":"J","pressed":false}));
        h.frames(65);
        assert_eq!(keys(&h.app, "solid.extrude"), ["E", "Shift+J"]);
        assert!(h.widget("E").is_some() && h.widget("Shift+J").is_some(), "both keys are listed");
        let got = h.call("ui.shortcut", json!({"command":"solid.extrude"}));
        assert_eq!(got["result"]["keys"], json!(["E", "Shift+J"]), "{got}");
    }

    /// #4163: one key for a model command and a sketch tool. Binding it to both is allowed (a
    /// second model command still clashes); outside a sketch it runs the model command, in a
    /// sketch the tool.
    #[test]
    fn a_sketch_tool_and_a_model_command_share_a_key() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        bind(&mut h.app, "sketch.create", "Shift+S", false).unwrap();
        bind(&mut h.app, "sketch.point", "Shift+S", false).unwrap();
        assert_eq!(effective(&h.app, "sketch.create").as_deref(), Some("Shift+S"), "the model command keeps it");
        let e = bind(&mut h.app, "solid.revolve", "Shift+S", false).unwrap_err();
        assert!(e.contains("already used by"), "{e}");
        assert!(bind(&mut h.app, "sketch.line", "Shift+S", false).is_err(), "two sketch tools still clash");
        assert_eq!(command_for(&h.app, "Shift+S"), Some("sketch.create"));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(2);
        assert_eq!(command_for(&h.app, "Shift+S"), Some("sketch.point"), "in a sketch the tool runs");
        h.step(&json!({"key": "S", "shift": true})).unwrap();
        h.frames(1);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd.to_string()).as_deref(), Some("sketch.point"));
        assert!(h.app.dialog.is_none(), "no second Create Sketch");
    }

    /// #12190: two chords with a space between them are one shortcut. A modifier alone, a key of the
    /// app's own and a third key are refused, in Preferences, a saved file and `ui.shortcut` alike.
    #[test]
    fn a_two_key_shortcut_is_written_with_a_space() {
        for (text, key) in [("n c", "N C"), (" N   C ", "N C"), ("ctrl+k shift+ctrl+c", "Ctrl+K Ctrl+Shift+C"), ("C C", "C C")] {
            assert_eq!(canonical_key(text).as_deref(), Some(key), "{text}");
            assert_eq!(canonical_key(key).as_deref(), Some(key), "{key} reads back");
        }
        assert_eq!(canonical_key("Ctrl + K").as_deref(), Some("Ctrl+K"), "spaces round the plus sign are still one chord");
        for text in ["N Shift", "Shift N", "N C V", "N Foo", "N +C"] {
            assert_eq!(canonical_key(text), None, "{text}");
        }
        let mut a = app();
        for key in ["N Escape", "Delete N", "Ctrl+Z N", "N Ctrl+C"] {
            assert!(bind(&mut a, "solid.box", key, true).is_err(), "{key} takes a key of the app's own");
        }
        assert!(bind(&mut a, DRAG_ZOOM, "N C", true).is_err(), "Drag to Zoom's key is held");
        a.keymap.load(&json!({"solid.box": ["j k", "J", "Ctrl+J", "J L"], "solid.cylinder": "J Delete", DRAG_ZOOM: "J J"}));
        assert_eq!(keys(&a, "solid.box"), ["J K", "Ctrl+J", "J L"], "J alone can't stand beside J K");
        assert!(keys(&a, "solid.cylinder").is_empty() && keys(&a, DRAG_ZOOM).is_empty());
        let saved = a.keymap.prefs();
        let mut b = app();
        b.keymap.load(&saved);
        assert_eq!(b.keymap.prefs(), saved);
    }

    /// A key alone runs at once, so it can't also begin a shortcut of two keys in the same mode,
    /// and the other way round (#12190).
    #[test]
    fn a_key_alone_and_a_two_key_shortcut_that_begins_with_it_clash() {
        let mut a = app();
        let e = bind(&mut a, "solid.box", "E C", false).unwrap_err();
        assert!(e.contains("E, the first key of E C, is already used by Extrude (E)"), "{e}");
        bind(&mut a, "solid.box", "N K", false).unwrap();
        bind(&mut a, "solid.cylinder", "N N", false).unwrap();
        let e = bind(&mut a, "solid.sphere", "N", false).unwrap_err();
        assert!(e.contains("N is already used by") && e.contains("(N K)") && e.contains("(N N)"), "{e}");
        assert!(bind(&mut a, "solid.sphere", "N K", false).unwrap_err().contains("N K is already used by Box"));
        // The second key is nobody's: K alone is still free.
        bind(&mut a, "solid.sphere", "K", false).unwrap();
        bind(&mut a, "solid.sphere", "N", true).unwrap();
        assert!(keys(&a, "solid.box").is_empty() && keys(&a, "solid.cylinder").is_empty());
        // A command's own key makes way for its new one.
        bind_at(&mut a, "solid.sphere", Some(1), "N K", false).unwrap();
        assert_eq!(keys(&a, "solid.sphere"), ["N K"]);
        // A sketch tool may begin with a model command's key.
        bind(&mut a, "sketch.point", "E C", false).unwrap();
        assert_eq!(keys(&a, "solid.extrude"), ["E"]);
    }

    /// The command of the dialog that is open.
    fn dialog_command(h: &crate::scenario::Harness) -> Option<&'static str> {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Primitive { cmd, .. }) => Some(cmd),
            Some(crate::dialogs::Kind::Extrude { .. }) => Some("solid.extrude"),
            _ => None,
        }
    }

    /// #12190: N waits and says so, and the key after it decides; every other key runs at once.
    #[test]
    fn two_keys_one_after_the_other_run_a_command() {
        let mut h = box_harness();
        bind(&mut h.app, "solid.box", "N K", false).unwrap();
        bind(&mut h.app, "solid.cylinder", "N N", false).unwrap();
        bind(&mut h.app, "solid.sphere", "K", false).unwrap();
        let key = |h: &mut crate::scenario::Harness, name: &str| {
            h.step(&json!({"key": name})).unwrap();
            h.frames(2);
        };
        for (second, command) in [("K", "solid.box"), ("N", "solid.cylinder")] {
            key(&mut h, "N");
            assert_eq!((waiting_first(&h.app), dialog_command(&h)), (Some("N"), None));
            assert!(crate::scenario::rect_of("keymap:first_key").is_some(), "the key that waits is named on screen");
            key(&mut h, second);
            assert_eq!((waiting_first(&h.app), dialog_command(&h)), (None, Some(command)));
            crate::dialogs::cancel(&mut h.app);
            h.frames(2);
        }
        key(&mut h, "K");
        assert_eq!(dialog_command(&h), Some("solid.sphere"), "a key alone waits for nothing");
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        // Escape only ends the wait: the selection stays.
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id }];
        key(&mut h, "N");
        key(&mut h, "Escape");
        assert_eq!((waiting_first(&h.app), dialog_command(&h)), (None, None));
        assert!(h.app.session.has_selection(), "Escape cleared the selection too");
        // So does time.
        key(&mut h, "N");
        h.frames(310);
        assert_eq!(waiting_first(&h.app), None);
        key(&mut h, "K");
        assert_eq!(dialog_command(&h), Some("solid.sphere"), "K long after N is K alone");
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        // A key that completes nothing does its own work.
        key(&mut h, "N");
        key(&mut h, "E");
        assert_eq!((waiting_first(&h.app), dialog_command(&h)), (None, Some("solid.extrude")));
    }

    /// Holding the first key down is one press, and neither key types into the field its command opens.
    #[test]
    fn a_held_first_key_is_one_press_and_two_keys_type_nothing() {
        let mut h = box_harness();
        bind(&mut h.app, "ui.palette", "N N", true).unwrap();
        let none = egui::Modifiers::NONE;
        h.app.synthetic.push(event(egui::Key::N, true, none));
        h.frames(1);
        for _ in 0..3 {
            h.app.synthetic.push(egui::Event::Key { key: egui::Key::N, physical_key: None, pressed: true, repeat: true, modifiers: none });
            h.frames(1);
        }
        h.app.synthetic.push(event(egui::Key::N, false, none));
        h.frames(2);
        assert_eq!((waiting_first(&h.app), h.app.ui.palette_open), (Some("N"), false));
        typed_key(&mut h, egui::Key::N, none, "j");
        assert!(h.app.ui.palette_open);
        assert_eq!(h.app.sbox.text, "");
    }

    /// Letting go of a modifier while the first key is still down is no second key either.
    #[test]
    fn a_first_key_held_past_its_modifier_still_waits() {
        let mut h = box_harness();
        bind(&mut h.app, "solid.box", "Shift+N K", false).unwrap();
        let key = |repeat, modifiers| egui::Event::Key { key: egui::Key::N, physical_key: None, pressed: true, repeat, modifiers };
        h.app.synthetic.push(key(false, egui::Modifiers::SHIFT));
        h.frames(1);
        h.app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.app.synthetic.push(key(true, egui::Modifiers::NONE));
        h.frames(1);
        assert_eq!(waiting_first(&h.app), Some("Shift+N"));
        h.app.synthetic.push(event(egui::Key::N, false, egui::Modifiers::NONE));
        h.frames(1);
        h.step(&json!({"key": "K"})).unwrap();
        h.frames(2);
        assert_eq!(dialog_command(&h), Some("solid.box"));
    }

    /// A click, Copy, another window and an Escape that something else takes end the wait; a click
    /// just before the first key does not.
    #[test]
    fn a_click_a_copy_another_window_or_an_escape_ends_the_wait() {
        let mut h = box_harness();
        bind(&mut h.app, "solid.box", "N K", false).unwrap();
        let none = egui::Modifiers::NONE;
        // Outside the window: only the wait is meant to change.
        let click =
            |pressed| egui::Event::PointerButton { pos: egui::pos2(-50.0, -50.0), button: egui::PointerButton::Primary, pressed, modifiers: none };
        let press = [event(egui::Key::N, true, none), event(egui::Key::N, false, none)];
        let after = |h: &mut crate::scenario::Harness, events: Vec<egui::Event>| {
            take_first(&mut h.app);
            h.app.synthetic.extend(events);
            h.frames(6);
            waiting_first(&h.app).is_some()
        };
        let [down, up] = press.clone();
        assert!(after(&mut h, press.to_vec()));
        assert!(!after(&mut h, vec![down.clone(), up.clone(), click(true), click(false)]), "a click after N");
        assert!(after(&mut h, vec![click(true), click(false), down.clone(), up.clone()]), "a click before N");
        assert!(!after(&mut h, vec![down.clone(), up.clone(), egui::Event::Copy]), "Copy after N");
        assert!(!after(&mut h, vec![down, up, egui::Event::WindowFocused(false)]), "another window after N");
        // Escape taken by another handler while N waits: here the shortcut recorder's.
        assert!(after(&mut h, press.to_vec()));
        h.app.keymap.capturing = Some("solid.cylinder".into());
        h.app.synthetic.push(event(egui::Key::Escape, true, none));
        h.frames(1);
        assert_eq!(waiting_first(&h.app), None);
    }

    /// The key that waits is named beside the pointer, so a moving pointer draws frames meanwhile.
    #[test]
    fn a_waiting_first_key_follows_the_pointer() {
        let mut h = box_harness();
        bind(&mut h.app, "solid.box", "N K", false).unwrap();
        h.app.synthetic.push(egui::Event::PointerMoved(h.ctx.content_rect().center()));
        h.frames(4);
        assert!(h.app.viewport.quiet_motion.is_some(), "a still view, only hovered");
        h.step(&json!({"key": "N"})).unwrap();
        h.frames(2);
        assert!(waiting_first(&h.app).is_some() && h.app.viewport.quiet_motion.is_none());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
        assert!(h.app.viewport.quiet_motion.is_some());
    }

    /// A sketch tool's two keys can begin with a model command's key: they count in a sketch, the
    /// model's key in the model, and each is shown only where it works.
    #[test]
    fn a_sketch_tools_two_keys_leave_the_model_key_alone() {
        let mut h = box_harness();
        bind(&mut h.app, "sketch.point", "E P", false).unwrap();
        assert!(begun_by(&h.app, "E").is_empty());
        assert_eq!((shown_key(&h.app, "solid.extrude").as_deref(), shown_key(&h.app, "sketch.point")), (Some("E"), None));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(2);
        assert_eq!((shown_key(&h.app, "solid.extrude"), shown_key(&h.app, "sketch.point").as_deref()), (None, Some("E P")));
        for name in ["E", "P"] {
            h.step(&json!({"key": name})).unwrap();
            h.frames(2);
        }
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd.to_string()).as_deref(), Some("sketch.point"));
        assert!(h.app.dialog.is_none() && h.app.session.active_sketch.is_some(), "Extrude didn't run");
    }

    /// The recorder takes a second key pressed after the first is let go, keeps a modifier pressed
    /// between the two for the second, and still takes one key alone after its second of quiet.
    #[test]
    fn the_recorder_takes_two_keys_one_after_the_other() {
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let tap = |key, modifiers| vec![event(key, true, modifiers), event(key, false, modifiers)];
        let mut a = app();
        let ctx = crate::fonts::test_context();
        a.keymap.capturing = Some("solid.box".into());
        recorder_frame(&mut a, &ctx, 0.0, tap(egui::Key::N, none));
        assert_eq!(a.keymap.recorder.preview().as_deref(), Some("N…"));
        recorder_frame(&mut a, &ctx, 0.5, vec![egui::Event::ModifiersChanged(shift)]);
        recorder_frame(&mut a, &ctx, 0.6, tap(egui::Key::C, shift));
        assert_eq!(a.keymap.recorder.preview().as_deref(), Some("N, Shift+C…"));
        recorder_frame(&mut a, &ctx, 0.7, vec![egui::Event::ModifiersChanged(none)]);
        assert!(a.keymap.capturing.is_some());
        recorder_frame(&mut a, &ctx, 1.8, vec![]);
        assert_eq!(keys(&a, "solid.box"), ["N Shift+C"]);
        // The same key twice, and a third key.
        for (third, bound) in [(false, true), (true, false)] {
            a.keymap.capturing = Some("solid.cylinder".into());
            a.keymap.recorder = Recorder::default();
            recorder_frame(&mut a, &ctx, 10.0, tap(egui::Key::K, none));
            recorder_frame(&mut a, &ctx, 10.2, tap(egui::Key::K, none));
            if third {
                recorder_frame(&mut a, &ctx, 10.4, tap(egui::Key::K, none));
                assert_eq!((a.keymap.capturing.is_none(), a.keymap.message.is_some()), (true, true));
            }
            recorder_frame(&mut a, &ctx, 11.5, vec![]);
            assert_eq!(keys(&a, "solid.cylinder") == ["K K"], bound);
            bind(&mut a, "solid.cylinder", "", false).unwrap();
        }
    }

    /// Taking a first key says which key goes, not that the new one moves.
    #[test]
    fn recording_two_keys_over_a_used_key_names_the_key_that_goes() {
        let mut h = box_harness();
        open_for(&mut h.app, "solid.chamfer");
        h.frames(2);
        for name in ["M", "C"] {
            h.step(&json!({"key": name})).unwrap();
            h.frames(5);
        }
        h.frames(65);
        assert!(h.widget("Take M from Move/Copy and use M, C for Chamfer").is_some(), "{:?}", h.app.keymap.message);
        h.step(&json!({"click": {"handle": "keymap:replace"}})).expect("take M");
        assert_eq!(keys(&h.app, "solid.chamfer"), ["M C"]);
        assert!(!keys(&h.app, "solid.move").iter().any(|k| k == "M"));
    }

    /// A command on no tab (undo, views) can't share its key with anything.
    #[test]
    fn commands_used_everywhere_share_no_key() {
        let mut a = app();
        let everywhere = command_specs().into_iter().find(|c| c.tab.is_empty()).unwrap();
        bind(&mut a, everywhere.id, "Shift+Q", false).unwrap();
        assert!(bind(&mut a, "sketch.point", "Shift+Q", false).is_err(), "{}", everywhere.id);
        assert!(bind(&mut a, "solid.revolve", "Shift+Q", false).is_err(), "{}", everywhere.id);
        // And the other way round.
        bind(&mut a, "sketch.point", "Shift+Y", false).unwrap();
        assert!(bind(&mut a, everywhere.id, "Shift+Y", false).is_err(), "{}", everywhere.id);
    }

    /// #4582: the Keyboard Shortcuts page named a bound Shift key "Shift+ShiftLeft": the modifier
    /// twice, and the left and right keys as two different shortcuts. A modifier key is the
    /// shortcut itself, and both sides are the same one.
    #[test]
    fn a_bound_modifier_key_is_named_after_itself() {
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        assert_eq!(key_name(egui::Key::ShiftLeft, shift), "Shift");
        assert_eq!(key_name(egui::Key::ShiftRight, shift), "Shift", "both shift keys are the same shortcut");
        assert_eq!(key_name(egui::Key::ControlLeft, egui::Modifiers { ctrl: true, ..Default::default() }), "Ctrl");
        assert_eq!(key_name(egui::Key::AltLeft, egui::Modifiers { alt: true, ..Default::default() }), "Alt");
        // The other keys are named as before.
        assert_eq!(key_name(egui::Key::K, egui::Modifiers { ctrl: true, shift: true, ..Default::default() }), "Ctrl+Shift+K");
        assert_eq!(key_name(egui::Key::E, shift), "Shift+E");
        // A shortcut bound before the change keeps working.
        let mut a = app();
        a.keymap.load(&json!({"solid.extrude": "Shift+ShiftLeft"}));
        assert_eq!(effective(&a, "solid.extrude").as_deref(), Some("Shift"));
        // The bound key runs its command.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(2);
        bind(&mut h.app, "sketch.line", "Shift", true).unwrap();
        press(&mut h.app, "Shift", false);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd.to_string()).as_deref(), Some("sketch.line"), "the bound Shift key starts its command");
    }

    /// #3045: Shift+R starts the last tool again (here a sketch's Line after Escape put it
    /// down), R alone is still the rectangle; the menus show the key on Repeat.
    #[test]
    fn shift_r_repeats_the_last_tool() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(2);
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(1);
        assert!(h.app.tool.is_none());
        h.step(&json!({"key": "R", "shift": true})).unwrap();
        h.frames(1);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd.to_string()).as_deref(), Some("sketch.line"), "Shift+R starts Line again");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.step(&json!({"key": "R"})).unwrap();
        h.frames(1);
        let rectangle = h.app.tool.as_ref().map(|t| t.cmd.to_string()).unwrap_or_default();
        assert!(rectangle.starts_with("sketch.rectangle"), "R alone: {rectangle}");
        let repeat = crate::context_menu::radial_items(&h.app).into_iter().find(|i| i.id == "ui.repeat").unwrap();
        assert_eq!(repeat.shortcut, crate::ui_kit::chord_label("Shift+R"));
    }

    /// #7077: Repeat Last Command is the command `edit.repeat`: Keyboard Shortcuts lists it and
    /// can give it another key (the old one then does nothing, and the menus show the new one),
    /// another command takes its key only on request, and command search finds and starts it.
    /// Typing Shift+R into a field is text, not Repeat.
    /// Undo took Create Sketch back, so Repeat's sketch tool has no sketch: it is greyed in the
    /// menu and says why as guidance, not as a failure of the tool (#28162).
    #[test]
    fn repeat_does_not_run_a_sketch_tool_outside_a_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.sketch_tab_always = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.start("sketch.polygon.inscribed");
        h.frames(2);
        let repeat = |h: &crate::scenario::Harness| crate::context_menu::radial_items(&h.app).into_iter().find(|i| i.id == "ui.repeat").unwrap();
        assert!(repeat(&h).enabled, "in the sketch it repeats");
        h.app.run("sketch.cancel", json!({})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_none());
        assert!(!repeat(&h).enabled, "no sketch: Repeat is greyed");
        h.app.status = None;
        assert!(!h.app.repeat_last());
        let (message, _, error) = h.app.status.clone().expect("Repeat says why");
        assert!(!error && message.contains("no sketch is being edited"), "{message} {error}");
        assert!(h.app.tool.is_none() && h.app.dialog.is_none());
        // On the ANNOTATE tab Dimension works without a sketch, so it still repeats.
        let tab = std::mem::replace(&mut h.app.ui.tab, "ANNOTATE".into());
        h.app.last_command = Some(("sketch.dimension".into(), "Dimension".into()));
        assert_eq!(h.app.repeat_refusal(), None);
        h.app.ui.tab = tab;
        // A 3D sketch tool is refused the same way, and a face's menu keeps Repeat, greyed.
        h.app.last_command = Some(("sketch.line3d".into(), "3D Line".into()));
        assert!(h.app.repeat_refusal().is_some());
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "face", "body": "Body1", "index": 0, "point": [0, 0, 0]}]})).unwrap();
        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        assert!(menu.iter().any(|i| i.id == "ui.repeat" && !i.enabled), "{:?}", menu.iter().map(|i| &i.label).collect::<Vec<_>>());
    }

    #[test]
    fn repeat_last_command_is_a_command_with_a_key_that_can_change() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        assert_eq!(effective(&h.app, "edit.repeat").as_deref(), Some("Shift+R"));
        assert_eq!(commands_for(&h.app, "Shift+R"), ["edit.repeat"], "no other default uses Shift+R");
        assert!(bind(&mut h.app, "solid.extrude", "Shift+R", false).unwrap_err().contains("Repeat Last Command"));
        // Nothing was started yet: Repeat says so and starts nothing.
        h.step(&json!({"key": "R", "shift": true})).unwrap();
        assert!(h.app.dialog.is_none() && h.app.tool.is_none());
        assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some(h.app.tr_by_id("ui.repeat_nothing")));
        h.step(&json!({"start": "solid.box"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_some(), "Box opens its dialog");
        crate::dialogs::cancel(&mut h.app);
        h.frames(1);
        assert!(h.app.dialog.is_none());
        // Another key for Repeat: Shift+R is free again, Alt+Shift+R starts Box's dialog again.
        bind(&mut h.app, "edit.repeat", "Alt+Shift+R", false).unwrap();
        h.step(&json!({"key": "R", "shift": true})).unwrap();
        h.frames(1);
        assert!(h.app.dialog.is_none(), "the old key no longer repeats");
        h.step(&json!({"key": "R", "shift": true, "alt": true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.box"), "the new key repeats");
        let repeat = crate::context_menu::radial_items(&h.app).into_iter().find(|i| i.id == "ui.repeat").unwrap();
        assert_eq!(repeat.shortcut, crate::ui_kit::chord_label("Alt+Shift+R"));
        crate::dialogs::cancel(&mut h.app);
        reset(&mut h.app, Some("edit.repeat"));
        // Command search lists it, and choosing it starts the last command again.
        assert_eq!(crate::shortcut_box::search(&h.app, "repeat last").first().map(|r| r.0), Some("edit.repeat"));
        h.call("ui.palette", json!({"text": "repeat last"}));
        h.frames(3);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(!h.app.ui.palette_open);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.box"), "chosen in command search");
        assert_eq!(h.app.last_command.as_ref().map(|c| c.0.as_str()), Some("solid.box"), "Repeat is never what is repeated");
        crate::dialogs::cancel(&mut h.app);
        h.frames(1);
        // While command search's field takes the keyboard, Shift+R is a letter typed there.
        h.call("ui.palette", json!({}));
        h.frames(3);
        h.step(&json!({"key": "R", "shift": true})).unwrap();
        h.frames(1);
        assert!(h.app.ui.palette_open && h.app.dialog.is_none(), "typing in a field never repeats");
    }

    /// Command search is an ordinary command (#12190): S opens it out of the box, Preferences ›
    /// Shortcuts can move it, and S is then free for another command.
    #[test]
    fn command_search_can_move_off_s_and_s_can_start_another_command() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        assert_eq!(effective(&h.app, "ui.palette").as_deref(), Some("S"));
        h.step(&json!({"key": "S"})).unwrap();
        assert!(h.app.ui.palette_open, "S opens command search by default");
        h.call("ui.palette", json!({"open": false}));
        h.frames(2);
        bind(&mut h.app, "ui.palette", "Shift+J", true).unwrap();
        h.step(&json!({"key": "S"})).unwrap();
        assert!(!h.app.ui.palette_open, "S no longer opens command search");
        h.step(&json!({"key": "J", "shift": true})).unwrap();
        assert!(h.app.ui.palette_open, "its new key does");
        h.call("ui.palette", json!({"open": false}));
        h.frames(2);
        // The closed field shows the key command search has now, and no key once it has none.
        let width = || crate::scenario::rect_of("ribbon:search").map(|r| r.width());
        let shown = display_for(&h.app, "ui.palette");
        assert_eq!(shown.as_deref(), Some("Shift+J"));
        assert_eq!(width(), Some(crate::ui_kit::CommandSearch::closed_width(&h.ctx, shown.as_deref())));
        assert!(width() > Some(crate::ui_kit::CommandSearch::closed_width(&h.ctx, Some("S"))), "not the old S");
        bind(&mut h.app, "ui.palette", "", false).unwrap();
        h.frames(2);
        assert_eq!(width(), Some(crate::ui_kit::CommandSearch::closed_width(&h.ctx, None)));
        bind(&mut h.app, "ui.palette", "Shift+J", true).unwrap();
        h.frames(2);
        bind(&mut h.app, "solid.box", "S", true).unwrap();
        h.step(&json!({"key": "S"})).unwrap();
        h.frames(1);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.box"), "S starts the command given it");
        assert!(!h.app.ui.palette_open);
    }

    /// Show/Hide keeps V out of the box, can move to another key (#13241), and V can then start
    /// another command. A menu's Show/Hide row names the key and answers it.
    #[test]
    fn show_hide_can_move_off_v_and_v_can_start_another_command() {
        use crate::context_menu::{self, Target};
        const ID: &str = "ui.toggle_visibility";
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let body = h.app.session.model.state().bodies[0].name.clone();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": body}]})).unwrap();
        h.frames(2);
        let hidden = |h: &crate::scenario::Harness| h.app.session.visibility.hidden_bodies.contains(&body);
        assert_eq!(effective(&h.app, ID).as_deref(), Some("V"));
        assert_eq!(context_menu::shortcut_shown(&h.app, "V"), "V");
        h.step(&json!({"key": "V"})).unwrap();
        assert!(hidden(&h), "V hides the selection by default");
        h.step(&json!({"key": "V"})).unwrap();
        assert!(!hidden(&h), "and shows it again");
        for chord in ["Shift+V", "Alt+V", "Alt+Shift+V"] {
            press(&mut h.app, chord, false);
            assert!(hidden(&h), "{chord} still toggles while Show/Hide is on V");
            press(&mut h.app, chord, false);
            assert!(!hidden(&h), "{chord} toggles back");
        }

        bind(&mut h.app, ID, "Shift+J", true).unwrap();
        press(&mut h.app, "Shift+V", false);
        assert!(!hidden(&h), "the old chords leave with V");
        h.step(&json!({"key": "V"})).unwrap();
        assert!(!hidden(&h), "V no longer hides");
        h.step(&json!({"key": "J", "shift": true})).unwrap();
        assert!(hidden(&h), "its new key does");
        h.step(&json!({"key": "J", "shift": true})).unwrap();
        assert!(!hidden(&h));

        // With a menu open the new key runs the menu's own Show/Hide, and the row names that key.
        assert_eq!(context_menu::shortcut_shown(&h.app, "V"), "Shift+J");
        let mut rows = [
            crate::ui_kit::Item { shortcut: "V".into(), ..crate::ui_kit::Item::action("solid.extrude", "Extrude", "") },
            crate::ui_kit::Item { shortcut: "V".into(), ..crate::ui_kit::Item::action("ui.hide", "Show/Hide", "") },
        ];
        context_menu::show_current_keys(&h.app, &mut rows);
        assert_eq!(rows[0].shortcut, "V", "another command's V stays on its row");
        assert_eq!(rows[1].shortcut, "Shift+J");
        // A command above Show/Hide in the menu now has V: Show/Hide's key still runs Show/Hide.
        bind(&mut h.app, "component.from_bodies", "V", true).unwrap();
        context_menu::open_for(&mut h.app, egui::pos2(300.0, 200.0), Target::Body { name: body.clone() });
        h.frames(2);
        let report = context_menu::describe(&h.app);
        let show_hide = report["items"].as_array().and_then(|rows| rows.iter().find(|row| row["label"] == "Show/Hide")).unwrap();
        assert_eq!(show_hide["shortcut"], "Shift+J", "`ui.menu` reports the current key");
        h.step(&json!({"key": "J", "shift": true})).unwrap();
        h.frames(2);
        assert!(hidden(&h), "the menu's Show/Hide ran");
        assert!(h.app.viewport.context_menu.is_none(), "the menu closes as after a click");
        bind(&mut h.app, "component.from_bodies", "", false).unwrap();
        h.app.run("browser.visibility", json!({"items": [body], "visible": true})).unwrap();

        bind(&mut h.app, ID, "", false).unwrap();
        assert_eq!(context_menu::shortcut_shown(&h.app, "V"), "", "no key, none on the row");
        bind(&mut h.app, "solid.box", "V", true).unwrap();
        h.step(&json!({"key": "V"})).unwrap();
        h.frames(1);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.box"), "V starts the command given it");
        assert!(!hidden(&h));
    }

    #[test]
    fn preview_modifier_picker_changes_resets_and_cancels() {
        use crate::tool_modifiers::PreviewModifier;
        let mut harness = crate::scenario::Harness::new();
        harness.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        harness.step(&json!({"shot":"preview-modifier-settings"})).unwrap();
        for (choice, binding) in [("Control", PreviewModifier::Control), ("Alt", PreviewModifier::Alt), ("Disabled", PreviewModifier::Disabled)] {
            harness.step(&json!({"click":{"handle":"prefs:preview_modifier"}})).unwrap();
            harness.step(&json!({"click":{"handle":format!("prefs:preview_modifier:{choice}")}})).unwrap();
            assert_eq!(harness.app.preferences.preview_reselect_modifier, binding);
        }
        harness.step(&json!({"widget":"Reset", "near":"Hide preview for reselect"})).unwrap();
        assert_eq!(harness.app.preferences.preview_reselect_modifier, PreviewModifier::PrimaryAtLeast);
        harness.app.preferences.preview_reselect_modifier = PreviewModifier::Shift;
        harness.step(&json!({"widget":"Restore page defaults"})).unwrap();
        assert_eq!(harness.app.preferences.preview_reselect_modifier, PreviewModifier::PrimaryAtLeast);
        harness.call("ui.prefs", json!({"button":"cancel"}));
        assert_eq!(harness.app.preferences.preview_reselect_modifier, PreviewModifier::PrimaryAtLeast);
    }

    #[test]
    fn preview_modifier_filter_and_help_remain_editable() {
        let mut harness = crate::scenario::Harness::new();
        harness.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        harness.app.keymap.filter = "preview".into();
        harness.frame();
        assert!(crate::scenario::handle_at("prefs:preview_modifier").is_some());
        harness.app.keymap.filter = "not a shortcut".into();
        harness.frame();
        assert!(crate::scenario::handle_at("prefs:preview_modifier").is_none());
        harness.app.keymap.filter.clear();
        harness.call("ui.help", json!({"item":"shortcuts"}));
        harness.frame();
        assert!(crate::scenario::handle_at("prefs:preview_modifier").is_some());
        assert!(harness.widget("Hide preview for reselect").is_some());
    }

    #[test]
    fn preview_modifier_exports_imports_and_rejects_invalid_settings_atomically() {
        use crate::tool_modifiers::PreviewModifier;
        let mut source = app();
        for binding in PreviewModifier::CHOICES {
            source.preferences.preview_reselect_modifier = binding;
            let mut restored = app();
            let exported = crate::toolbar_custom::export(&source);
            assert_eq!(exported["navigation_bar"], json!(source.preferences.navigation_bar));
            crate::toolbar_custom::import(&mut restored, &exported).unwrap();
            assert_eq!(restored.preferences.preview_reselect_modifier, binding);
            assert_eq!(json!(restored.preferences.navigation_bar), exported["navigation_bar"]);
        }
        let mut restored = app();
        restored.preferences.preview_reselect_modifier = PreviewModifier::Alt;
        crate::toolbar_custom::import(&mut restored, &json!({"format":"solidcraft-shortcuts/1", "shortcuts":{}})).unwrap();
        assert_eq!(restored.preferences.preview_reselect_modifier, PreviewModifier::Alt);
        let before = crate::toolbar_custom::export(&restored);
        assert!(
            crate::toolbar_custom::import(
                &mut restored,
                &json!({
                    "format":"solidcraft-shortcuts/1", "preview_reselect_modifier":"unknown", "shortcuts":{"solid.extrude":"Shift+E"},
                    "navigation_bar": source.preferences.navigation_bar
                })
            )
            .is_err()
        );
        assert_eq!(crate::toolbar_custom::export(&restored), before);
        assert!(
            crate::toolbar_custom::import(
                &mut restored,
                &json!({"format":"solidcraft-shortcuts/1", "preview_reselect_modifier":"shift", "navigation_bar":"invalid"})
            )
            .is_err()
        );
        assert_eq!(crate::toolbar_custom::export(&restored), before);
        assert_eq!(restored.preferences.preview_reselect_modifier, PreviewModifier::Alt);
    }

    #[test]
    fn every_keyboard_profile_reads_names_real_commands_and_shares_no_key() {
        solidcraft_engine_app::install();
        use crate::keyboard_profiles::{self, BUILTIN};
        assert_eq!(keyboard_profiles::all().len(), BUILTIN.len(), "every shipped profile reads");
        for (id, text) in BUILTIN {
            let file: Value = serde_json::from_str(text).unwrap();
            let profile = keyboard_profiles::find(id).unwrap();
            for (command, keys) in file["keys"].as_object().unwrap() {
                assert!(solidcraft_engine_app::find_command(command).is_some(), "{id}: `{command}` is a command");
                let names: Vec<&str> =
                    keys.as_str().map(|k| vec![k]).unwrap_or_else(|| keys.as_array().unwrap().iter().filter_map(Value::as_str).collect());
                for name in names {
                    let key = canonical_key(name).unwrap_or_else(|| panic!("{id}: `{name}` is a key"));
                    let applied = profile.mapped[command.as_str()].contains(&key);
                    let kept = profile.reserved.iter().any(|left| left.command == command && left.key == key && left.taken_by.is_none());
                    assert!(applied != kept, "{id}: {key} for {command} is either applied or reported");
                    assert_eq!(kept, reserved_for(command, &key), "{id}: only the app's own keys are left out");
                }
            }
            // With the profile chosen, each mapped key is its command's first, and no command that
            // can't share a key with it holds it too.
            let mut a = app();
            a.preferences.keyboard_profile = id.to_string();
            for (command, keys) in &profile.mapped {
                for key in keys {
                    let holders: Vec<_> = commands_for(&a, key).into_iter().filter(|other| other != command && clash(other, command)).collect();
                    assert!(holders.is_empty(), "{id}: {key} for {command} is also on {holders:?}");
                }
                if let Some(first) = keys.first() {
                    assert_eq!(
                        keys_for_spec(&a, solidcraft_engine_app::find_command(command).unwrap()).first(),
                        Some(&first.as_str()),
                        "{id}: {command}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_saved_key_of_a_command_that_no_longer_exists_does_not_hide_the_real_holder() {
        let mut a = app();
        // Sorts before Home View, and clashes with every command.
        a.keymap.custom.insert("no.such.command".into(), vec!["F8".into()]);
        bind(&mut a, "view.home", "F8", false).unwrap();
        a.preferences.keyboard_profile = "nx".into();
        assert_eq!(user_key_holder(&a, "view.normal_to", "F8"), Some("view.home"));
        assert!(!keys(&a, "view.normal_to").contains(&"F8".to_string()));
        let left = crate::keyboard_profiles::chosen(&a).unwrap().left_out(&a);
        assert!(left.iter().any(|l| l.command == "view.normal_to" && l.key == "F8" && l.taken_by == Some("view.home")));
    }

    #[test]
    fn a_keyboard_profile_sits_under_the_users_own_keys_and_survives_save_and_switching() {
        let mut a = app();
        assert_eq!(a.preferences.keyboard_profile, "solidcraft", "SolidCraft's keys by default");
        // Before choosing NX, the user put F8 on Home View.
        bind(&mut a, "view.home", "F8", false).unwrap();
        a.preferences.keyboard_profile = "nx".into();
        assert_eq!(keys(&a, "view.fit"), ["Ctrl+F"], "End went to Isometric View");
        assert_eq!(keys(&a, "view.isometric"), ["End", "Ctrl+7"], "the profile's key first, SolidCraft's kept");
        assert_eq!(command_for(&a, "End"), Some("view.isometric"));
        assert_eq!(keys(&a, "file.save_as"), ["Ctrl+Shift+A", "Ctrl+Shift+S"]);
        assert!(keys(&a, "ui.assistant").is_empty(), "Save As took Ctrl+Shift+A from Assistant");
        a.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
        assert_eq!(command_for(&a, "R"), Some("sketch.rectangle.two_point"), "a sketch tool keeps R in a sketch");
        assert_eq!(command_for(&a, "A"), Some("sketch.arc.three_point"));
        a.run("sketch.finish", json!({})).unwrap();
        assert_eq!(command_for(&a, "R"), Some("solid.revolve"), "and the model gets Revolve");
        // The app's own key and the user's own key are reported, not applied.
        let left = crate::keyboard_profiles::chosen(&a).unwrap().left_out(&a);
        let left: Vec<_> = left.iter().map(|l| (l.command, l.key.as_str(), l.taken_by)).collect();
        assert_eq!(left, [("ui.toggle_visibility", "Ctrl+W", None), ("view.normal_to", "F8", Some("view.home"))]);
        assert_eq!(keys(&a, "ui.toggle_visibility"), ["V"]);
        assert!(!keys(&a, "view.normal_to").contains(&"F8".to_string()));
        assert_eq!(command_for(&a, "F8"), Some("view.home"), "the user's own key wins");
        // A change is a change from the profile: the profile's key isn't one, and Reset goes back to it.
        bind(&mut a, "view.fit", "Ctrl+F", false).unwrap();
        assert!(!a.keymap.custom.contains_key("view.fit"));
        bind(&mut a, "view.fit", "F9", false).unwrap();
        reset(&mut a, Some("view.fit"));
        assert_eq!(keys(&a, "view.fit"), ["Ctrl+F"]);
        bind(&mut a, "view.fit", "F9", false).unwrap();
        // Saved and read back, and through Export and Import.
        let saved = a.keymap.prefs();
        let mut restored = app();
        restored.keymap.load(&saved);
        restored.preferences = serde_json::from_value(serde_json::to_value(&a.preferences).unwrap()).unwrap();
        for name in ["view.fit", "view.home", "view.isometric", "view.normal_to", "ui.assistant"] {
            assert_eq!(keys(&restored, name), keys(&a, name), "{name} after a restart");
        }
        let exported = crate::toolbar_custom::export(&a);
        let mut imported = app();
        crate::toolbar_custom::import(&mut imported, &exported).unwrap();
        assert_eq!(imported.preferences.keyboard_profile, "nx");
        assert_eq!(keys(&imported, "view.fit"), ["F9"]);
        // Back to SolidCraft: the standard keys, and the user's own keys stay.
        a.preferences.keyboard_profile = "solidcraft".into();
        assert_eq!(keys(&a, "view.isometric"), ["Ctrl+7"]);
        assert_eq!(keys(&a, "file.save_as"), ["Ctrl+Shift+S"]);
        assert_eq!(keys(&a, "ui.assistant"), ["Ctrl+Shift+A"]);
        assert_eq!(keys(&a, "view.fit"), ["F9"]);
        assert_eq!(keys(&a, "view.home"), ["F8"]);
    }

    #[test]
    fn onshape_keys_split_between_a_sketch_and_the_model() {
        let mut a = app();
        a.preferences.keyboard_profile = "onshape".into();
        // In the model: Shift+letters build features, F fits, Y shows and hides.
        assert_eq!(command_for(&a, "Shift+E"), Some("solid.extrude"));
        assert_eq!(command_for(&a, "Shift+F"), Some("solid.fillet"));
        assert_eq!(command_for(&a, "Shift+W"), Some("solid.revolve"));
        assert_eq!(command_for(&a, "F"), Some("view.fit"));
        assert_eq!(command_for(&a, "Y"), Some("ui.toggle_visibility"));
        assert_eq!(keys(&a, "view.front"), ["Shift+1", "Ctrl+1"]);
        assert_eq!(keys(&a, "solid.fillet"), ["Shift+F"], "Fit took F");
        // In a sketch: single letters are tools and constraints.
        a.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
        for (key, id) in [
            ("V", "sketch.constraint.vertical"),
            ("H", "sketch.constraint.horizontal"),
            ("E", "sketch.constraint.equal"),
            ("T", "sketch.constraint.tangent"),
            ("M", "sketch.trim"),
            ("Q", "sketch.construction"),
            ("X", "sketch.extend"),
            ("R", "sketch.rectangle.center"),
            ("G", "sketch.rectangle.two_point"),
            ("U", "sketch.project"),
            ("Shift+F", "sketch.fillet"),
            ("Shift+S", "sketch.point"),
        ] {
            assert_eq!(command_for(&a, key), Some(id), "{key} in a sketch");
        }
        assert_eq!(keys(&a, "ui.toggle_visibility"), ["Y"], "Vertical took V");
        assert!(crate::keyboard_profiles::chosen(&a).unwrap().left_out(&a).is_empty(), "Onshape's keys are all used");
    }

    #[test]
    fn older_preferences_and_unknown_profiles_keep_solidcrafts_keys() {
        let older: crate::prefs::Prefs = serde_json::from_value(json!({"nav": "nx", "sketch_keys_only": true})).unwrap();
        assert_eq!(older.keyboard_profile, "solidcraft", "a saved NX mouse preset applies no keys");
        let mut a = app();
        a.preferences = older;
        assert_eq!(keys(&a, "view.fit"), ["End"]);
        a.preferences.keyboard_profile = "a-profile-from-a-newer-version".into();
        assert!(crate::keyboard_profiles::chosen(&a).is_none());
        assert_eq!(keys(&a, "view.fit"), ["End"]);
        assert_eq!(keys(&a, "solid.fillet"), ["F"]);
        // An older shortcuts file has no profile: importing it keeps the one chosen.
        a.preferences.keyboard_profile = "solidworks".into();
        crate::toolbar_custom::import(&mut a, &json!({"format": "solidcraft-shortcuts/1", "shortcuts": {}})).unwrap();
        assert_eq!(a.preferences.keyboard_profile, "solidworks");
        assert_eq!(keys(&a, "view.fit"), ["F", "End"]);
        assert!(keys(&a, "solid.fillet").is_empty(), "Fit took F from Fillet");
        // A key chosen while another command's own key thins the profile's list is still the
        // user's: here Fillet's F leaves Fit only End, and Fit's End must outlive a switch.
        bind(&mut a, "view.fit", "F9", false).unwrap();
        bind(&mut a, "solid.fillet", "F", false).unwrap();
        bind(&mut a, "view.fit", "End", false).unwrap();
        assert_eq!(a.keymap.custom.get("view.fit").map(Vec::as_slice), Some(&["End".to_string()][..]));
        a.preferences.keyboard_profile = "nx".into();
        assert_eq!(keys(&a, "view.fit"), ["End"], "the user's End, not NX's Ctrl+F");
        a.preferences.keyboard_profile = "solidworks".into();
        reset(&mut a, None);
        assert!(crate::toolbar_custom::import(&mut a, &json!({"format": "solidcraft-shortcuts/1", "keyboard_profile": 7})).is_err());
        let long = "x".repeat(65);
        assert!(crate::toolbar_custom::import(&mut a, &json!({"format": "solidcraft-shortcuts/1", "keyboard_profile": long})).is_err());
        assert_eq!(a.preferences.keyboard_profile, "solidworks", "a refused file changes nothing");
    }

    #[test]
    fn a_hostile_profile_file_never_applies_a_reserved_or_unknown_key() {
        solidcraft_engine_app::install();
        let many: Vec<&str> = vec!["X"; 20];
        let file = json!({"label": " Test ", "provenance": "test", "keys": {
            "view.fit": ["Ctrl+S", "Escape", "Shift+F9", "Shift+F9", "Hyper+Q", ""],
            "no.such.command": "Q",
            "solid.shell": many,
        }});
        let profile = crate::keyboard_profiles::parse("test", &file).unwrap();
        assert_eq!(profile.label, "Test");
        assert_eq!(profile.mapped["view.fit"], ["Shift+F9"]);
        assert_eq!(profile.base["view.fit"], ["Shift+F9", "End"]);
        assert_eq!(profile.mapped["solid.shell"], ["X"]);
        assert!(!profile.mapped.contains_key("no.such.command"));
        assert_eq!(profile.reserved.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["Ctrl+S", "Escape"]);
        assert!(!profile.base.contains_key("sketch.construction"), "a sketch tool and a model command share X");
        for bad in [json!({}), json!({"label": "", "keys": {}}), json!({"label": "L", "keys": {"view.fit": 3}}), json!({"label": "L", "keys": []})] {
            assert!(crate::keyboard_profiles::parse("test", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_shortcut_row_says_under_its_name_where_its_keys_come_from() {
        let ctx = crate::fonts::test_context();
        let row_of = |a: &SolveApp, id: &str, label: &str| {
            let command = command_specs().into_iter().find(|c| c.id == id).unwrap();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(500.0, 100.0))),
                    |ui| {
                        ui_kit::scope(ui, |ui| {
                            let t = solidcraft_theme::Tokens::get();
                            let columns = [
                                ui_kit::Column::new("Command", 1.0).flex().min_content_width(t.form_label_width),
                                ui_kit::Column::new("Shortcuts", 1.0).flex(),
                                ui_kit::Column::new("", 0.0).icon_only().min_content_width(t.control_height * 2.0 + t.space_4),
                            ];
                            ui_kit::table_custom(ui, "provenance", &columns, "", |ui, table| {
                                table.row(ui, command.id, false, |row| {
                                    shortcut_row(a, row, command, &keys_for_spec(a, command), label);
                                });
                            });
                        });
                    },
                );
            });
            output.textures_delta.clear();
            let text_info = |label: &str| {
                output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                    _ => None,
                })
            };
            let name = text_info(label)?;
            if let Some(source) = key_source(a, id) {
                let note = text_info(&source)?;
                assert!((note.pos.x - name.pos.x).abs() < 0.5, "the provenance aligns with the name");
                assert!(note.pos.y >= name.pos.y + name.galley.size().y - 1.0, "the provenance is below the name");
                Some((
                    format!("{}\n{}", name.galley.job.text, note.galley.job.text),
                    note.pos.x,
                    name.galley.rows.len() + note.galley.rows.len(),
                    note.pos.y,
                ))
            } else {
                Some((name.galley.job.text.clone(), name.pos.x, name.galley.rows.len(), name.pos.y))
            }
        };
        let source_of = |a: &SolveApp| row_of(a, "view.isometric", "Isometric View");
        let mut a = app();
        let (plain, _, rows, _) = source_of(&a).unwrap();
        assert_eq!((plain.as_str(), rows), ("Isometric View", 1), "SolidCraft's own keys say nothing");
        a.preferences.keyboard_profile = "nx".into();
        let (text, x, rows, last) = source_of(&a).unwrap();
        assert_eq!(text, "Isometric View\nFrom NX");
        assert_eq!(rows, 2, "on its own line");
        assert!(x > 20.0, "the name and provenance follow the table's inset and command icon: {x}");
        assert!(last > 20.0 + solidcraft_theme::Tokens::get().font_label, "below the name: {last}");
        // A name shorter than its note: the note still keeps to one line.
        let (text, _, rows, _) = row_of(&a, "view.fit", "Fit").unwrap();
        assert_eq!((text.as_str(), rows), ("Fit\nFrom NX", 2), "a short name doesn't wrap its note");
        bind(&mut a, "view.isometric", "F9", false).unwrap();
        assert_eq!(source_of(&a).unwrap().0, "Isometric View\nChanged by you");
    }

    #[test]
    fn the_shortcuts_page_chooses_a_keyboard_profile_from_its_drop_down() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::prefs::open_at(&mut h.app, crate::prefs::PAGE_SHORTCUTS);
        h.frames(3);
        let picker = crate::scenario::handle_at("prefs:keyboard_profile").expect("the drop-down is on the page");
        h.step(&json!({"click": {"handle": "prefs:keyboard_profile"}})).unwrap();
        h.frames(2);
        let nx = crate::scenario::handle_at("prefs:keyboard_profile:nx").expect("NX is offered");
        assert!(nx.y > picker.y, "the list opens below the drop-down");
        for id in ["solidcraft", "fusion", "inventor", "onshape", "solidworks"] {
            assert!(crate::scenario::handle_at(&format!("prefs:keyboard_profile:{id}")).is_some(), "{id} is offered");
        }
        h.step(&json!({"click": {"handle": "prefs:keyboard_profile:nx"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.preferences.keyboard_profile, "nx");
        // The note names the key as this platform writes it (the Command key on macOS).
        let note = format!("{} for Show/Hide Selection is not used: SolidCraft keeps this key for itself.", crate::ui_kit::chord_label("Ctrl+W"));
        assert!(h.widget(&note).is_some(), "the left-out key is reported: {note}");
        h.app.keymap.filter = "view.fit".into();
        h.frames(3);
        assert_eq!(keys(&h.app, "view.fit"), ["Ctrl+F"]);
        assert!(crate::scenario::handle_at("keymap:reset:view.fit").is_none(), "the chosen profile is the default");
        let source = key_source(&h.app, "view.fit").unwrap();
        assert!(h.widget(&source).is_some(), "the profile provenance is retained in the name cell");
        let note = crate::scenario::rect_of("keymap:source:view.fit").unwrap();
        let cell = crate::scenario::rect_of("dialog:table:shortcuts:view.fit:cell:Command").unwrap();
        assert!(cell.expand(1.0).contains_rect(note), "the provenance fits inside its name cell: {cell:?}, {note:?}");
        bind(&mut h.app, "view.fit", "F9", false).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("keymap:reset:view.fit").is_some());
        h.step(&json!({"click": {"handle": "keymap:reset:view.fit"}})).unwrap();
        assert_eq!(keys(&h.app, "view.fit"), ["Ctrl+F"], "Reset restores the profile, not the registered End key");
        assert!(crate::scenario::handle_at("keymap:reset:view.fit").is_none());
    }

    #[test]
    fn clean_window_has_no_registered_key_in_a_browser_and_keeps_f11_on_the_desktop() {
        // F11 toggles the browser's own fullscreen and never reaches the app, so it is not one of
        // Clean Window's keys there (#26128). The command search, the tooltips and the Shortcuts
        // page all read a command's keys from here.
        assert!(default_keys_in("tab.window.clean", Some("F11"), true).is_empty());
        assert_eq!(default_keys_in("tab.window.clean", Some("F11"), false), ["F11"], "the desktop keeps it");
        assert_eq!(default_keys_in("edit.redo", Some("Ctrl+Y"), true), ["Ctrl+Y", "Ctrl+Shift+Z"], "only F11 is the browser's own");
    }
}

#[cfg(test)]
#[path = "sketch_shortcut_tests.rs"]
mod sketch_shortcut_tests;

#[cfg(test)]
#[path = "keyboard_profile_blender_tests.rs"]
mod keyboard_profile_blender_tests;

#[cfg(test)]
mod card_tests {
    use super::*;
    use crate::scenario::{self, Harness};

    #[test]
    fn preferences_shortcuts_uses_the_page_heading_and_right_aligned_profile_tag() {
        for theme in ["light", "dark"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.call("ui.prefs", json!({"open":"Shortcuts","theme":theme}));
            h.frames(4);
            let heading = scenario::rect_of("prefs:page_heading").unwrap();
            let body = scenario::rect_of("prefs:page_body").unwrap();
            let tag = scenario::rect_of("prefs:in_profile").unwrap();
            assert!(body.contains_rect(heading));
            assert!((heading.right() - tag.right()).abs() <= 1.0, "the profile tag uses the production page's far-right alignment");
            let mut page_font = false;
            for shape in &h.shapes {
                crate::test_support::each_shape(&shape.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape {
                        page_font |= text.galley.job.text == "Shortcuts"
                            && text
                                .galley
                                .job
                                .sections
                                .iter()
                                .all(|section| section.format.font_id.size == solidcraft_theme::Tokens::get().font_page_heading);
                    }
                });
            }
            assert!(page_font, "the actual Preferences title uses the page-heading font");
        }
    }

    #[test]
    fn escape_stops_recording_and_cancel_restores_the_bundle() {
        let mut h = Harness::new();
        h.app.home.open = false;
        bind_at(&mut h.app, "solid.extrude", Some(1), "Shift+J", false).unwrap();
        let original = crate::toolbar_custom::export(&h.app);
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude:1"}})).unwrap();
        assert_eq!(h.app.keymap.capturing.as_deref(), Some("solid.extrude"));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.keymap.capturing.is_none());
        assert_eq!(keys(&h.app, "solid.extrude"), ["E", "Shift+J"]);
        h.step(&json!({"click":{"handle":"keymap:clear:solid.extrude"}})).unwrap();
        assert!(keys(&h.app, "solid.extrude").is_empty());
        assert!(h.app.keymap.custom.contains_key("solid.extrude"), "Remove clears the row's bindings with a disabled override");
        h.step(&json!({"click":{"handle":"keymap:reset:solid.extrude"}})).unwrap();
        assert_eq!(keys(&h.app, "solid.extrude"), ["E"]);
        assert!(!h.app.keymap.custom.contains_key("solid.extrude"), "Reset restores the registry default");
        h.step(&json!({"click":{"handle":"prefs:cancel"}})).unwrap();
        assert_eq!(crate::toolbar_custom::export(&h.app), original, "Cancel restores the complete customization bundle");
    }

    #[test]
    fn shared_page_defaults_stops_recording_without_resetting_favorites_or_toolbar() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.ai_features = false;
        bind_at(&mut h.app, "solid.extrude", Some(0), "Shift+J", false).unwrap();
        h.app.sbox.pinned = vec!["solid.box".into(), "solid.extrude".into()];
        h.app.toolbar_custom.panels.insert("DESIGN/MODEL/CREATE".into(), vec!["solid.extrude".into(), "solid.box".into()]);
        let favorites = h.app.sbox.pinned.clone();
        let toolbar = h.app.toolbar_custom.prefs();
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        assert!(!h.app.keymap.custom.is_empty(), "the changed binding enables page defaults");
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude"}})).unwrap();
        assert_eq!(h.app.keymap.capturing.as_deref(), Some("solid.extrude"));
        h.step(&json!({"key":"ShiftLeft","shift":true,"pressed":true})).unwrap();
        assert!(h.app.keymap.recorder.modifiers.shift, "the active recorder holds modifier state");
        h.step(&json!({"click":{"handle":"prefs:defaults"}})).unwrap();
        assert!(h.app.prefs_window.shell.open && h.app.keymap.capturing.is_none());
        assert!(h.app.keymap.recorder.key.is_none());
        assert_eq!(h.app.keymap.recorder.modifiers, egui::Modifiers::NONE);
        assert!(h.app.keymap.custom.is_empty());
        assert_eq!(keys(&h.app, "solid.extrude"), ["E"]);
        assert_eq!(h.app.sbox.pinned, favorites);
        assert_eq!(h.app.toolbar_custom.prefs(), toolbar);
        h.step(&json!({"key":"ShiftLeft","pressed":false})).unwrap();
        h.step(&json!({"key":"K","pressed":true})).unwrap();
        h.step(&json!({"key":"K","pressed":false})).unwrap();
        h.frames(65);
        assert!(h.app.keymap.capturing.is_none() && h.app.keymap.custom.is_empty(), "the next chord cannot recreate an override after defaults");
        assert_eq!(keys(&h.app, "solid.extrude"), ["E"]);
        assert_eq!(h.app.sbox.pinned, favorites);
        assert_eq!(h.app.toolbar_custom.prefs(), toolbar);
    }

    #[test]
    fn every_saved_binding_keeps_its_own_recorder_slot() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":780,"height":720}));
        let bindings = ["E", "Shift+J", "Shift+K", "Shift+L", "Alt+J", "Alt+K", "Alt+L", "Ctrl+Alt+Shift+J"];
        for (slot, key) in bindings.iter().enumerate() {
            bind_at(&mut h.app, "solid.extrude", Some(slot), key, true).unwrap();
        }
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        for slot in 1..MAX_KEYS {
            let handle = format!("keymap:capture:solid.extrude:{slot}");
            assert!(scenario::handle_at(&handle).is_some(), "binding {slot} remains reachable");
        }
        let viewport = scenario::rect_of("dialog:table:shortcuts:viewport").unwrap();
        assert!(scenario::count_of("dialog:table:shortcuts:content_width").unwrap() > f64::from(viewport.width()));
        let last = scenario::rect_of("keymap:capture:solid.extrude:7").unwrap();
        let distance = viewport.right() - solidcraft_theme::Tokens::get().space_8 - last.right();
        let speed = h.ctx.options(|options| options.input_options.line_scroll_speed).max(1.0);
        h.frame_with(vec![
            // The clip viewport may be taller than a short table: scroll over its actual row.
            egui::Event::PointerMoved(egui::pos2(viewport.center().x, last.center().y)),
            egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(distance / speed, 0.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ]);
        // Follow egui's wheel smoothing, as the harness does before clicking scrolled content.
        for _ in 0..120 {
            if !h.ctx.input(|input| input.is_scrolling()) {
                break;
            }
            h.frame();
        }
        let viewport = scenario::rect_of("dialog:table:shortcuts:viewport").unwrap();
        let last = scenario::rect_of("keymap:capture:solid.extrude:7").unwrap().center();
        assert!(viewport.contains(last), "the table's horizontal scroll reveals the final binding: {viewport:?}, {last:?}");
        assert_eq!(scenario::handle_at("shortcut:solid.extrude:7"), Some(last));
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude:7"}})).unwrap();
        assert_eq!(h.app.keymap.slot, 7);
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.prefs_window.shell.open && h.app.keymap.capturing.is_none());
        assert_eq!(keys(&h.app, "solid.extrude"), bindings);
    }

    #[test]
    fn shortcut_table_categories_fold_and_filter_reveals_their_rows() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        let command = command_specs().into_iter().find(|c| c.id == "solid.extrude").unwrap();
        let group = shortcut_group(command);
        let band = format!("dialog:table:shortcuts:group:{group}");
        assert_eq!(scenario::count_of(&format!("{band}:count")), Some(1.0));
        let header = scenario::rect_of("dialog:column:shortcuts:Command").unwrap();
        let shortcuts = scenario::rect_of("dialog:column:shortcuts:Shortcuts").unwrap();
        assert_eq!(header.y_range(), shortcuts.y_range(), "one shared header band");
        let capture = "keymap:capture:solid.extrude";
        assert!(scenario::handle_at(capture).is_some());
        h.step(&json!({"click":{"handle":band}})).unwrap();
        assert!(scenario::handle_at(capture).is_none(), "folding omits the category's rows");
        h.app.keymap.filter = "solid.extrud".into();
        h.frames(3);
        assert!(scenario::handle_at(capture).is_some(), "a changed filter opens matching categories");
        h.app.keymap.filter = "there-is-no-such-shortcut".into();
        h.frames(3);
        assert!(scenario::handle_at(capture).is_none());
        assert!(h.widget(solidcraft_ui_text::tr("keymap.empty")).is_some());
    }

    #[test]
    fn live_chord_column_fits_all_modifiers() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.keymap.filter = "sketch.mirror".into();
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.step(&json!({"click":{"handle":"keymap:capture:sketch.mirror"}})).unwrap();
        h.step(&json!({"key":"M","pressed":true,"shift":true,"cmd":true,"ctrl":true,"alt":true})).unwrap();
        let preview = h.app.keymap.recorder.preview().unwrap();
        let cell = scenario::rect_of("keymap:bindings:sketch.mirror").unwrap();
        let ctx = crate::fonts::test_context();
        let mut needed = 0.0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui_kit::scope(ui, |ui| needed = ui_kit::ContentWidth::button(ui, &preview));
        });
        out.textures_delta.clear();
        assert!(cell.width() >= needed, "preview {preview}: cell {} < {needed}", cell.width());
    }

    #[test]
    fn shortcut_card_captures_clears_resets_and_esc_cancels_capture_only() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        for (action, expected) in [("capture", "Shift+E"), ("clear", ""), ("reset", "E")] {
            h.step(&json!({"click":{"handle":format!("keymap:{action}:solid.extrude")}})).unwrap();
            if action == "capture" {
                h.step(&json!({"key":"E","shift":true})).unwrap();
                assert_eq!(effective(&h.app, "solid.extrude").as_deref(), Some("E"), "retain the binding during the grace period");
                h.step(&json!({"key":"ShiftLeft","pressed":false})).unwrap();
                h.frames(65);
            }
            assert_eq!(effective(&h.app, "solid.extrude").unwrap_or_default(), expected);
        }
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude"}})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.prefs_window.shell.open && h.app.keymap.capturing.is_none());
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.app.prefs_window.shell.open);
    }

    /// Export… writes the shortcuts file through `vfs`, like the other saves, so the web app hands
    /// it out as a download (#7192). On the disk it is the same file; a folder scope active while
    /// it is written refuses a path outside it, which shows the write goes through `vfs`.
    #[test]
    fn shortcut_export_writes_through_vfs() {
        use solidcraft_engine::io::vfs;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.frames(2);
        let (root, out) = (h.dir.join("root"), h.dir.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for (path, inside) in [(root.join("keys.json"), true), (out.join("keys.json"), false)] {
            let answer = path.to_string_lossy().to_string();
            h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(answer.clone())))));
            vfs::scoped(Some(vfs::PathScope::new([root.clone()])), || {
                h.step(&json!({"click":{"handle":"keymap:export"}})).unwrap();
                h.frames(4);
            });
            let message = h.app.keymap.message.clone();
            if inside {
                assert_eq!(message, None);
                let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                assert_eq!(file, crate::toolbar_custom::export(&h.app));
            } else {
                assert!(message.as_deref().is_some_and(|m| m.contains("outside the folders this agent may use")), "{message:?}");
                assert!(!path.exists(), "nothing written outside");
            }
        }
    }

    #[test]
    fn help_and_home_shortcuts_are_editable_immediately() {
        for open in ["home", "help"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.keymap.filter = "solid.extrude".into();
            if open == "home" {
                h.app.keymap.open = true;
            } else {
                h.call("ui.help", json!({"item":"shortcuts"}));
            }
            h.frames(4);
            assert!(scenario::rect_of("prefs:page_heading").is_some(), "{open}: shared Preferences composition");
            assert!(scenario::handle_at("keymap:import").is_some());
            assert!(scenario::handle_at("keymap:edit").is_none());
            assert!(scenario::handle_at("keymap:done").is_none());
            h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude"}})).unwrap();
            assert_eq!(h.app.keymap.capturing.as_deref(), Some("solid.extrude"), "{open}");
            assert_eq!(scenario::count_of("shortcut_recording"), Some(1.0));
            assert!(h.widget(solidcraft_ui_text::tr("prefs.shortcuts_press")).is_some(), "{open}: recording is visible before any key is pressed");
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.prefs_window.shell.open && h.app.keymap.capturing.is_none());
        }
    }

    /// Import… reads the shortcuts file through `vfs`, like the other imports: in the web app a
    /// picked file is kept there, where `std::fs` can't read it (#7643). On the disk it is the same
    /// file; a folder scope active while it is read refuses a path outside it, which shows the
    /// read goes through `vfs`.
    #[test]
    fn shortcut_import_reads_through_vfs() {
        use solidcraft_engine::io::vfs;
        let mut h = Harness::new();
        h.app.home.open = false;
        bind(&mut h.app, "solid.extrude", "Shift+E", true).unwrap();
        let text = crate::toolbar_custom::export(&h.app).to_string();
        reset(&mut h.app, None);
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        h.frames(2);
        let (root, out) = (h.dir.join("root"), h.dir.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for (path, inside) in [(out.join("keys.json"), false), (root.join("keys.json"), true)] {
            std::fs::write(&path, &text).unwrap();
            let answer = path.to_string_lossy().to_string();
            h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(answer.clone())))));
            vfs::scoped(Some(vfs::PathScope::new([root.clone()])), || {
                h.step(&json!({"click":{"handle":"keymap:import"}})).unwrap();
                h.frames(4);
            });
            let message = h.app.keymap.message.clone();
            if inside {
                assert_eq!(message, None);
                assert_eq!(effective(&h.app, "solid.extrude").as_deref(), Some("Shift+E"));
            } else {
                assert!(message.as_deref().is_some_and(|m| m.contains("outside the folders this agent may use")), "{message:?}");
                assert_eq!(effective(&h.app, "solid.extrude").as_deref(), Some("E"), "nothing imported");
            }
        }
    }

    #[test]
    fn shortcut_actions_are_relevant_aligned_and_bindings_have_separate_click_targets() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.keymap.filter = "solid.extrude".into();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        let initial = scenario::rect_of("keymap:capture:solid.extrude").unwrap();
        let cell = scenario::rect_of("keymap:bindings:solid.extrude").unwrap();
        let actions = scenario::rect_of("keymap:actions:solid.extrude").unwrap();
        assert!((initial.center().x - cell.center().x).abs() <= 1.0, "the assigned chord is centred");
        let clear = scenario::rect_of("keymap:clear:solid.extrude").unwrap();
        assert!(clear.left() > cell.right());
        assert!((clear.right() - actions.right()).abs() <= 1.0, "Remove is flush with the final column's right edge");
        assert!(scenario::handle_at("keymap:reset:solid.extrude").is_none());
        assert!(h.widget("Add Shortcut").is_none(), "assigned rows have no Add Shortcut prompt");
        assert!(scenario::handle_at("keymap:add:solid.extrude").is_none(), "the secondary add button is hidden without hover or focus");
        // A saved copy of the default is not a changed binding.
        h.app.keymap.load(&json!({"solid.extrude":"E"}));
        h.frames(3);
        assert_eq!(scenario::rect_of("keymap:capture:solid.extrude").unwrap(), initial);
        assert!(scenario::handle_at("keymap:reset:solid.extrude").is_none());
        bind_at(&mut h.app, "solid.extrude", Some(1), "Shift+J", true).unwrap();
        h.frames(3);
        let first = scenario::rect_of("keymap:capture:solid.extrude").unwrap();
        let second = scenario::rect_of("keymap:capture:solid.extrude:1").unwrap();
        let cell = scenario::rect_of("keymap:bindings:solid.extrude").unwrap();
        assert!(second.left() - first.right() >= solidcraft_theme::Tokens::get().space_8);
        assert!((first.union(second).center().x - cell.center().x).abs() <= 1.0, "multiple chords are centred as a group");
        let reset = scenario::rect_of("keymap:reset:solid.extrude").unwrap();
        let clear = scenario::rect_of("keymap:clear:solid.extrude").unwrap();
        assert!(reset.right() <= clear.left());
        assert_eq!(scenario::rect_of("keymap:actions:solid.extrude").unwrap().width(), actions.width());
        assert!(h.widget("Add Shortcut").is_none());
        h.frame_with(vec![egui::Event::PointerMoved(cell.center())]);
        h.frames(2);
        h.step(&json!({"click":{"handle":"keymap:add:solid.extrude"}})).unwrap();
        assert_eq!(h.app.keymap.slot, 2, "the hover add button opens the next recorder slot");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude:1"}})).unwrap();
        assert_eq!(h.app.keymap.slot, 1);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"keymap:remove:solid.extrude"}})).unwrap();
        assert!(keys(&h.app, "solid.extrude").is_empty(), "Remove clears all chords in the row");
        assert!(scenario::handle_at("keymap:clear:solid.extrude").is_none());
        assert!(scenario::handle_at("keymap:reset:solid.extrude").is_some());
        assert!(h.widget("Add Shortcut").is_some());
        assert!(scenario::handle_at("keymap:add:solid.extrude").is_none());
        let reset = scenario::rect_of("keymap:reset:solid.extrude").unwrap();
        let actions_now = scenario::rect_of("keymap:actions:solid.extrude").unwrap();
        assert!((reset.right() - actions_now.right()).abs() <= 1.0, "a lone Reset button is also flush right");
        let empty = scenario::rect_of("keymap:capture:solid.extrude").unwrap();
        let cell = scenario::rect_of("keymap:bindings:solid.extrude").unwrap();
        assert!((empty.center().x - cell.center().x).abs() <= 1.0, "the empty Add Shortcut target is centred");
        assert_eq!(scenario::rect_of("keymap:actions:solid.extrude").unwrap().width(), actions.width());
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude"}})).unwrap();
        assert_eq!(h.app.keymap.capturing.as_deref(), Some("solid.extrude"));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"keymap:reset:solid.extrude"}})).unwrap();
        assert!(scenario::handle_at("keymap:reset:solid.extrude").is_none());
        assert_eq!(keys(&h.app, "solid.extrude"), ["E"]);
    }

    #[test]
    fn shortcut_names_paint_the_registered_command_icon() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.keymap.filter = "solid.extrude".into();
        crate::icon_svg::audit::start();
        h.call("ui.prefs", json!({"open":"Shortcuts"}));
        let requested = crate::icon_svg::audit::take();
        crate::icon_svg::audit::stop();
        let command = solidcraft_engine_app::find_command("solid.extrude").unwrap();
        let icon = command.info(&h.app.session).icon;
        assert!(!icon.is_empty());
        assert!(requested.iter().any(|r| r.name == icon && !r.placeholder));
        assert!(scenario::rect_of("keymap:icon:solid.extrude").is_some());
        let no_icon = CommandSpec::new("test.no_icon", "No icon", command.run);
        let mut output = h.ctx.run_ui(Default::default(), |ui| {
            ui_kit::scope(ui, |ui| {
                let t = solidcraft_theme::Tokens::get();
                let columns = [
                    ui_kit::Column::new("Command", 1.0),
                    ui_kit::Column::new("Shortcuts", 1.0).flex(),
                    ui_kit::Column::new("", 0.0).icon_only().min_content_width(t.control_height * 2.0 + t.space_4),
                ];
                ui_kit::table_custom(ui, "no_icon_case", &columns, "", |ui, table| {
                    table.row(ui, "no_icon", false, |row| {
                        shortcut_row(&h.app, row, &no_icon, &[], "No icon");
                    });
                });
            });
        });
        output.textures_delta.clear();
        assert!(scenario::rect_of("dialog:table:no_icon_case:no_icon:cell:Command").is_some());
        assert!(scenario::rect_of("keymap:icon:test.no_icon").is_none());
        assert!(scenario::handle_at("keymap:remove:test.no_icon").is_none());
        assert!(scenario::handle_at("keymap:reset:test.no_icon").is_none());
    }

    /// #35580: Edit Feature on a key opens the selected feature for editing, as the History bar's
    /// Edit Feature does, instead of running with no feature; with none selected it says so.
    #[test]
    fn an_edit_feature_shortcut_edits_the_selected_feature() {
        for command in ["timeline.edit", "timeline.redefine"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let id = h.app.session.doc.features.last().unwrap().id;
            bind(&mut h.app, command, "Alt+Shift+F11", true).unwrap();
            press(&mut h.app, "Alt+Shift+F11", false);
            h.frames(2);
            assert!(h.app.dialog.is_none(), "{command}: nothing selected, nothing opens");
            let (text, _, error) = h.app.status.clone().expect("a status line says what to select");
            assert!(error && text == tr!("timeline.select_one_feature"), "{command}: {text}");
            h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id }];
            press(&mut h.app, "Alt+Shift+F11", false);
            h.frames(2);
            let editing = h.app.dialog.as_ref().and_then(|d| d.editing).map(|(feature, _)| feature);
            assert_eq!(editing, Some(id), "{command}: the selected feature opens for editing");
        }
    }
}
