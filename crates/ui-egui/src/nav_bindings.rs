//! Mouse navigation bindings: one table of what each mouse button, wheel and held key does in the
//! view (Preferences › Navigation), built from the chosen mouse mapping (`nav`) and the user's own
//! changes to it. `navigation::handle` asks this table, and nothing else, what a press, drag, click
//! or held key does.
//!
//! A binding is written as text, lower case: the keys and buttons joined with `+`, then the gesture
//! after `:`, then any options after `@`:
//!
//! | text                         | meaning                                             |
//! |------------------------------|-----------------------------------------------------|
//! | `ctrl+right:drag`            | Ctrl held, right drag                               |
//! | `middle+right:drag`          | both buttons down, dragged (a chord)                |
//! | `alt+right:drag@zoom=h`      | a zoom drag that zooms by horizontal movement       |
//! | `wheel`, `ctrl+side_wheel`   | the wheel, the side (horizontal) wheel (Zoom only)  |
//! | `left:drag@empty`            | a left drag from empty space only                   |
//!
//! The user's own bindings are drags and wheels. The mappings' bindings also use a few the user
//! doesn't make: `ctrl+left:drag@empty@only` (Ctrl and no other key), `space+left:drag` (an
//! ordinary key held), `shift:move` (the Touchpad's pointer moved with no button down) and the
//! clicks of Select and Context menu (`left:click`, `right:click`).

use crate::prefs::{NavButton, Prefs};
use crate::viewport::NavMode;
use egui::Modifiers;
use std::collections::BTreeMap;

/// The longest binding text read (bytes) and the most tokens in one.
const MAX_TEXT: usize = 64;
const MAX_TOKENS: usize = 12;
/// The most bindings one action keeps.
pub const MAX_PER_ACTION: usize = 8;

/// What a binding does. Ids are stored in settings files: add, never rename.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NavAction {
    Select,
    ContextMenu,
    Orbit,
    Pan,
    Zoom,
    /// An orbit drag that turns the view about the line of sight, like a dial (#22691).
    Roll,
}

impl NavAction {
    /// In the order the Preferences page lists them.
    pub const ALL: [NavAction; 6] = [NavAction::Select, NavAction::ContextMenu, NavAction::Orbit, NavAction::Pan, NavAction::Zoom, NavAction::Roll];

    pub fn id(self) -> &'static str {
        match self {
            NavAction::Select => "select",
            NavAction::ContextMenu => "context_menu",
            NavAction::Orbit => "orbit",
            NavAction::Pan => "pan",
            NavAction::Zoom => "zoom",
            NavAction::Roll => "roll",
        }
    }

    pub fn from_id(id: &str) -> Option<NavAction> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// The camera motion a drag of this action makes (a roll is an orbit).
    pub fn mode(self) -> Option<NavMode> {
        match self {
            NavAction::Orbit | NavAction::Roll => Some(NavMode::Orbit),
            NavAction::Pan => Some(NavMode::Pan),
            NavAction::Zoom => Some(NavMode::Zoom),
            _ => None,
        }
    }

    /// Done by dragging (or, in the Touchpad mapping, by moving the pointer with keys held).
    pub fn is_drag(self) -> bool {
        self.mode().is_some()
    }

    /// Done by clicking.
    pub fn is_click(self) -> bool {
        self.locked()
    }

    /// Shown in Preferences but not changed there: the left click selects and the right click
    /// opens the context menu everywhere in the app.
    pub fn locked(self) -> bool {
        matches!(self, NavAction::Select | NavAction::ContextMenu)
    }

    /// The icon before its name in Preferences (Select, Orbit, Pan and Zoom share their commands').
    pub fn icon(self) -> &'static str {
        match self {
            NavAction::Select => "select",
            NavAction::ContextMenu => "context_menu",
            NavAction::Orbit => "orbit",
            NavAction::Pan => "pan",
            NavAction::Zoom => "zoom",
            NavAction::Roll => "roll",
        }
    }
}

/// The keys a binding needs held: Shift, Ctrl (Cmd on macOS), Alt (Option) and one ordinary key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Keys {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub key: Option<egui::Key>,
}

impl Keys {
    pub const NONE: Keys = Keys { shift: false, ctrl: false, alt: false, key: None };
    const SHIFT: Keys = Keys { shift: true, ..Keys::NONE };
    const CTRL: Keys = Keys { ctrl: true, ..Keys::NONE };
    const ALT: Keys = Keys { alt: true, ..Keys::NONE };
    const SHIFT_ALT: Keys = Keys { shift: true, alt: true, ..Keys::NONE };
    const SPACE: Keys = Keys { key: Some(egui::Key::Space), ..Keys::NONE };

    /// The keys of `mods` (Ctrl and Cmd are one key, as everywhere in the app).
    pub fn of(mods: Modifiers) -> Keys {
        Keys { shift: mods.shift, ctrl: mods.ctrl || mods.command || mods.mac_cmd, alt: mods.alt, key: None }
    }

    pub fn modifier_count(self) -> usize {
        usize::from(self.shift) + usize::from(self.ctrl) + usize::from(self.alt)
    }

    pub fn is_empty(self) -> bool {
        self.modifier_count() == 0 && self.key.is_none()
    }

    /// Whether these keys are held in `mods` (and `key_down`): all of them, and with `exact` no
    /// other modifier.
    fn held(self, mods: Modifiers, key_down: &dyn Fn(egui::Key) -> bool, exact: bool) -> bool {
        let m = Keys::of(mods);
        let modifiers = if exact {
            self.shift == m.shift && self.ctrl == m.ctrl && self.alt == m.alt
        } else {
            (!self.shift || m.shift) && (!self.ctrl || m.ctrl) && (!self.alt || m.alt)
        };
        modifiers && self.key.is_none_or(key_down)
    }

    /// These keys with `other`'s added.
    pub fn with(self, other: Keys) -> Keys {
        Keys { shift: self.shift || other.shift, ctrl: self.ctrl || other.ctrl, alt: self.alt || other.alt, key: self.key.or(other.key) }
    }

    /// Whether every key of `self` is in `other`.
    fn within(self, other: Keys) -> bool {
        (!self.shift || other.shift) && (!self.ctrl || other.ctrl) && (!self.alt || other.alt) && (self.key.is_none() || self.key == other.key)
    }
}

/// Mouse buttons, as a set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct ButtonSet(u16);

impl ButtonSet {
    pub const EMPTY: ButtonSet = ButtonSet(0);

    const fn bit(button: NavButton) -> u16 {
        match button {
            NavButton::Left => 1,
            NavButton::Middle => 1 << 1,
            NavButton::Right => 1 << 2,
            NavButton::Extra1 => 1 << 3,
            NavButton::Extra2 => 1 << 4,
            // Buttons 6 to 16 take bits 5 to 15.
            NavButton::Numbered(n) => {
                if n >= 6 && n <= 16 {
                    1 << (n - 1)
                } else {
                    0
                }
            }
        }
    }

    pub const fn one(button: NavButton) -> ButtonSet {
        ButtonSet(Self::bit(button))
    }

    pub const fn two(a: NavButton, b: NavButton) -> ButtonSet {
        ButtonSet(Self::bit(a) | Self::bit(b))
    }

    pub fn with(self, button: NavButton) -> ButtonSet {
        ButtonSet(self.0 | Self::bit(button))
    }

    pub fn without(self, button: NavButton) -> ButtonSet {
        ButtonSet(self.0 & !Self::bit(button))
    }

    pub fn contains(self, button: NavButton) -> bool {
        let bit = Self::bit(button);
        bit != 0 && self.0 & bit == bit
    }

    pub fn is_subset(self, of: ButtonSet) -> bool {
        self.0 & of.0 == self.0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The buttons, in the order Left, Middle, Right, Back, Forward, then by number.
    pub fn buttons(self) -> impl Iterator<Item = NavButton> {
        (0u8..16).filter(move |i| self.0 & (1 << i) != 0).map(|i| match i {
            0 => NavButton::Left,
            1 => NavButton::Middle,
            2 => NavButton::Right,
            3 => NavButton::Extra1,
            4 => NavButton::Extra2,
            n => NavButton::Numbered(n + 1),
        })
    }

    /// The buttons down in `pointer`.
    pub fn down(pointer: &egui::PointerState) -> ButtonSet {
        egui::PointerButton::ALL.iter().filter(|b| pointer.button_down(**b)).fold(ButtonSet::EMPTY, |set, b| set.with(NavButton::of_pointer(*b)))
    }
}

/// How the buttons are used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gesture {
    Drag,
    /// The clicks of Select and Context menu, shown for reference.
    Click,
}

/// Which wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WheelAxis {
    /// The ordinary wheel.
    Vertical,
    /// A side (thumb, tilt) wheel that scrolls sideways.
    Side,
}

/// What starts a binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trigger {
    Buttons(ButtonSet, Gesture),
    Wheel(WheelAxis),
    /// The pointer moves with no button down, while the keys are held.
    Move,
}

/// Which pointer movement a zoom drag zooms by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ZoomAxis {
    #[default]
    Vertical,
    Horizontal,
    /// Whichever way the pointer moves more.
    Either,
}

/// One binding: its trigger, the keys it needs, and its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    pub trigger: Trigger,
    pub keys: Keys,
    /// Only a press on empty space, not on something that could be picked (a left drag must leave
    /// selecting and dragging geometry alone).
    pub empty_only: bool,
    /// Only with exactly these modifiers held, no others.
    pub exact: bool,
    pub zoom_axis: ZoomAxis,
}

const fn drag(keys: Keys, buttons: ButtonSet) -> Binding {
    Binding { trigger: Trigger::Buttons(buttons, Gesture::Drag), keys, empty_only: false, exact: false, zoom_axis: ZoomAxis::Vertical }
}

const fn on(keys: Keys, button: NavButton) -> Binding {
    drag(keys, ButtonSet::one(button))
}

const fn empty(b: Binding) -> Binding {
    Binding { empty_only: true, ..b }
}

const fn horizontal(b: Binding) -> Binding {
    Binding { zoom_axis: ZoomAxis::Horizontal, ..b }
}

const fn click(button: NavButton, gesture: Gesture) -> Binding {
    Binding {
        trigger: Trigger::Buttons(ButtonSet::one(button), gesture),
        keys: Keys::NONE,
        empty_only: false,
        exact: false,
        zoom_axis: ZoomAxis::Vertical,
    }
}

const fn moving(keys: Keys) -> Binding {
    Binding { trigger: Trigger::Move, keys, empty_only: false, exact: true, zoom_axis: ZoomAxis::Vertical }
}

const WHEEL: Binding =
    Binding { trigger: Trigger::Wheel(WheelAxis::Vertical), keys: Keys::NONE, empty_only: false, exact: false, zoom_axis: ZoomAxis::Vertical };

/// Names a binding's text cannot give an ordinary key: they are the other tokens.
const RESERVED: [&str; 8] = ["shift", "ctrl", "alt", "left", "middle", "right", "wheel", "side_wheel"];

fn key_token(key: egui::Key) -> Option<String> {
    let name = key.name().to_ascii_lowercase();
    let ok = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !RESERVED.contains(&name.as_str())
        && NavButton::from_id(&name).is_none();
    ok.then_some(name)
}

fn key_of_token(token: &str) -> Option<egui::Key> {
    egui::Key::ALL.iter().copied().find(|k| key_token(*k).as_deref() == Some(token))
}

impl Binding {
    /// The binding's text (see the module's documentation).
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (on, name) in [(self.keys.shift, "shift"), (self.keys.ctrl, "ctrl"), (self.keys.alt, "alt")] {
            if on {
                parts.push(name.into());
            }
        }
        if let Some(key) = self.keys.key.and_then(key_token) {
            parts.push(key);
        }
        let gesture = match self.trigger {
            Trigger::Buttons(set, gesture) => {
                parts.extend(set.buttons().map(|b| b.id().to_string()));
                Some(match gesture {
                    Gesture::Drag => "drag",
                    Gesture::Click => "click",
                })
            }
            Trigger::Wheel(WheelAxis::Vertical) => {
                parts.push("wheel".into());
                None
            }
            Trigger::Wheel(WheelAxis::Side) => {
                parts.push("side_wheel".into());
                None
            }
            Trigger::Move => Some("move"),
        };
        let mut out = parts.join("+");
        if let Some(g) = gesture {
            out.push(':');
            out.push_str(g);
        }
        if self.empty_only {
            out.push_str("@empty");
        }
        if self.exact && self.trigger != Trigger::Move {
            out.push_str("@only");
        }
        match self.zoom_axis {
            ZoomAxis::Vertical => {}
            ZoomAxis::Horizontal => out.push_str("@zoom=h"),
            ZoomAxis::Either => out.push_str("@zoom=any"),
        }
        out
    }

    /// Reads a binding's text; `None` for anything else. Never panics, whatever the text.
    pub fn parse(text: &str) -> Option<Binding> {
        if text.is_empty() || text.len() > MAX_TEXT || !text.is_ascii() {
            return None;
        }
        let mut sections = text.split('@');
        let body = sections.next()?;
        let mut options = Vec::new();
        for option in sections {
            if options.len() >= 3 {
                return None;
            }
            options.push(option);
        }
        let (tokens, gesture) = match body.split_once(':') {
            Some((tokens, gesture)) => (tokens, Some(gesture)),
            None => (body, None),
        };
        let mut keys = Keys::NONE;
        let mut buttons = ButtonSet::EMPTY;
        let mut wheel = None;
        let mut count = 0;
        for token in tokens.split('+') {
            count += 1;
            if count > MAX_TOKENS || token.is_empty() {
                return None;
            }
            match token {
                "shift" if !keys.shift => keys.shift = true,
                "ctrl" if !keys.ctrl => keys.ctrl = true,
                "alt" if !keys.alt => keys.alt = true,
                "wheel" if wheel.is_none() => wheel = Some(WheelAxis::Vertical),
                "side_wheel" if wheel.is_none() => wheel = Some(WheelAxis::Side),
                other => {
                    if let Some(button) = NavButton::from_id(other) {
                        if buttons.contains(button) {
                            return None;
                        }
                        buttons = buttons.with(button);
                    } else {
                        let key = key_of_token(other)?;
                        if keys.key.is_some() {
                            return None;
                        }
                        keys.key = Some(key);
                    }
                }
            }
        }
        let trigger = match (wheel, gesture) {
            (Some(axis), None) if buttons.is_empty() => Trigger::Wheel(axis),
            (None, Some("move")) if buttons.is_empty() && !keys.is_empty() => Trigger::Move,
            (None, Some(g)) if !buttons.is_empty() => Trigger::Buttons(
                buttons,
                match g {
                    "drag" => Gesture::Drag,
                    "click" => Gesture::Click,
                    _ => return None,
                },
            ),
            _ => return None,
        };
        let mut binding = Binding { trigger, keys, empty_only: false, exact: trigger == Trigger::Move, zoom_axis: ZoomAxis::Vertical };
        for option in options {
            match option {
                "empty" if !binding.empty_only => binding.empty_only = true,
                "only" if !binding.exact => binding.exact = true,
                "zoom=h" | "zoom=any" | "zoom=v" if binding.zoom_axis == ZoomAxis::Vertical => {
                    binding.zoom_axis = match option {
                        "zoom=h" => ZoomAxis::Horizontal,
                        "zoom=any" => ZoomAxis::Either,
                        _ => ZoomAxis::Vertical,
                    }
                }
                _ => return None,
            }
        }
        Some(binding)
    }

    /// Whether this binding can belong to `action` at all; why not as a message id.
    pub fn fits(&self, action: NavAction) -> Result<(), &'static str> {
        let left_only = matches!(self.trigger, Trigger::Buttons(set, _) if set == ButtonSet::one(NavButton::Left));
        match self.trigger {
            Trigger::Wheel(_) if !matches!(action, NavAction::Zoom | NavAction::Roll) => return Err("nav.bindings.why.wheel"),
            Trigger::Wheel(_) if self.keys.key.is_some() => return Err("nav.bindings.why.wheel_keys"),
            Trigger::Move if !action.is_drag() => return Err("nav.bindings.why.drag"),
            Trigger::Buttons(_, Gesture::Drag) if !action.is_drag() => return Err("nav.bindings.why.drag"),
            Trigger::Buttons(_, Gesture::Click) if !action.is_click() => return Err("nav.bindings.why.locked"),
            _ => {}
        }
        if self.zoom_axis != ZoomAxis::Vertical
            && !(action == NavAction::Zoom && matches!(self.trigger, Trigger::Buttons(_, Gesture::Drag) | Trigger::Move))
        {
            return Err("nav.bindings.why.zoom_axis");
        }
        if self.empty_only && !matches!(self.trigger, Trigger::Buttons(_, Gesture::Drag)) {
            return Err("nav.bindings.why.empty");
        }
        // A left click selects, and a plain right click opens the context menu: neither moves.
        if let Trigger::Buttons(set, Gesture::Click) = self.trigger {
            let left = set == ButtonSet::one(NavButton::Left) && self.keys.is_empty();
            let right = set == ButtonSet::one(NavButton::Right) && self.keys.is_empty();
            if !((left && action == NavAction::Select) || (right && action == NavAction::ContextMenu)) {
                return Err("nav.bindings.why.locked");
            }
        }
        // A plain left drag selects (box select) and drags geometry: only empty space is free.
        if left_only && self.keys.is_empty() && !self.empty_only && action.is_drag() {
            return Err("nav.bindings.why.left");
        }
        Ok(())
    }

    /// The same input, whatever the options: two of these can't do two things.
    pub fn same_input(&self, other: &Binding) -> bool {
        self.trigger == other.trigger && self.keys == other.keys
    }

    /// How specific the binding is, compared first: an ordinary key, more buttons, then more
    /// modifiers. Equal ones go by where they came from (`Origin`), then exact modifiers first.
    fn specificity(&self) -> (bool, usize, usize) {
        let buttons = match self.trigger {
            Trigger::Buttons(set, _) => set.len(),
            _ => 0,
        };
        (self.keys.key.is_some(), buttons, self.keys.modifier_count())
    }
}

/// Where a binding in the table came from. Of two equally specific bindings, the earlier origin
/// wins: the mapping's own, then the user's, then the ones every mapping has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// The mouse mapping's own.
    Preset,
    /// Added by the user.
    User,
    /// Every mouse mapping has it.
    Common,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub action: NavAction,
    pub binding: Binding,
    pub origin: Origin,
}

/// A mouse mapping's own bindings, most specific first.
pub struct PresetBindings {
    pub id: &'static str,
    pub bindings: &'static [(NavAction, Binding)],
}

use NavAction::{Orbit, Pan, Zoom};
use NavButton::{Left, Middle, Right};

/// The bindings of each mouse mapping in `prefs::NAV_PRESETS`, by its id, as Preferences gives them
/// when the mapping is chosen. A mapping not listed has none of its own.
pub const PRESET_BINDINGS: &[PresetBindings] = &[
    PresetBindings { id: "fusion", bindings: &[(Orbit, on(Keys::SHIFT, Middle)), (Pan, on(Keys::NONE, Middle)), (Orbit, on(Keys::NONE, Right))] },
    PresetBindings {
        id: "right-drag-orbit",
        bindings: &[(Pan, on(Keys::CTRL, Right)), (Orbit, on(Keys::NONE, Right)), (Pan, on(Keys::NONE, Middle))],
    },
    // Chosen, SolidWorks leaves the right button to the context menu and mouse gestures (#6492).
    PresetBindings { id: "solidworks", bindings: &[(Pan, on(Keys::CTRL, Middle)), (Zoom, on(Keys::SHIFT, Middle)), (Orbit, on(Keys::NONE, Middle))] },
    PresetBindings { id: "creo", bindings: &[(Zoom, on(Keys::CTRL, Middle)), (Pan, on(Keys::SHIFT, Middle)), (Orbit, on(Keys::NONE, Middle))] },
    // CATIA: middle drag pans; middle + left or middle + right orbits (and letting that button go
    // zooms, `NavPreset::chord_release`); Shift+middle orbits, Ctrl+middle zooms.
    PresetBindings {
        id: "catia",
        bindings: &[
            (Orbit, drag(Keys::NONE, ButtonSet::two(Middle, Left))),
            (Orbit, drag(Keys::NONE, ButtonSet::two(Middle, Right))),
            (Orbit, on(Keys::SHIFT, Middle)),
            (Zoom, on(Keys::CTRL, Middle)),
            (Pan, on(Keys::NONE, Middle)),
        ],
    },
    // NX's CAD1 scheme: middle + right pans, middle + left zooms (#22063).
    PresetBindings {
        id: "nx",
        bindings: &[
            (Pan, drag(Keys::NONE, ButtonSet::two(Middle, Right))),
            (Zoom, drag(Keys::NONE, ButtonSet::two(Middle, Left))),
            (Pan, on(Keys::SHIFT, Middle)),
            (Zoom, on(Keys::CTRL, Middle)),
            (Orbit, on(Keys::NONE, Middle)),
        ],
    },
    PresetBindings {
        id: "inventor",
        bindings: &[(Orbit, on(Keys::SHIFT, Middle)), (Zoom, on(Keys::CTRL, Middle)), (Pan, on(Keys::NONE, Middle)), (Orbit, on(Keys::NONE, Right))],
    },
    PresetBindings {
        id: "alias",
        bindings: &[
            (Orbit, on(Keys::SHIFT_ALT, Left)),
            (Pan, on(Keys::SHIFT_ALT, Middle)),
            (Zoom, on(Keys::SHIFT_ALT, Right)),
            (Zoom, on(Keys::CTRL, Middle)),
            (Pan, on(Keys::NONE, Middle)),
            (Orbit, on(Keys::NONE, Right)),
        ],
    },
    PresetBindings {
        id: "maya",
        bindings: &[
            (Orbit, on(Keys::ALT, Left)),
            (Pan, on(Keys::ALT, Middle)),
            (Zoom, horizontal(on(Keys::ALT, Right))),
            (Pan, on(Keys::NONE, Middle)),
        ],
    },
    PresetBindings { id: "blender", bindings: &[(Pan, on(Keys::SHIFT, Middle)), (Zoom, on(Keys::CTRL, Middle)), (Orbit, on(Keys::NONE, Middle))] },
    PresetBindings { id: "tinkercad", bindings: &[(Pan, on(Keys::SHIFT, Right)), (Orbit, on(Keys::NONE, Right)), (Pan, on(Keys::NONE, Middle))] },
    // Left drag orbits only from empty space with no tool or dialog open; Shift+left box-selects.
    PresetBindings {
        id: crate::prefs::OPENSCAD_NAV,
        bindings: &[
            (Orbit, empty(on(Keys::NONE, Left))),
            (Zoom, on(Keys::SHIFT, Right)),
            (Zoom, on(Keys::SHIFT, Middle)),
            (Pan, on(Keys::NONE, Right)),
            (Pan, on(Keys::NONE, Middle)),
        ],
    },
    // FreeCAD: middle drag pans; middle + left or middle + right orbits; the right button alone
    // stays for the context menu.
    PresetBindings {
        id: "freecad",
        bindings: &[
            (Orbit, drag(Keys::NONE, ButtonSet::two(Middle, Left))),
            (Orbit, drag(Keys::NONE, ButtonSet::two(Middle, Right))),
            (Pan, on(Keys::NONE, Middle)),
        ],
    },
    // Ctrl+left orbit is the drag from empty space every mapping has.
    PresetBindings { id: "hfss", bindings: &[(Zoom, on(Keys::SHIFT_ALT, Left)), (Pan, on(Keys::ALT, Left))] },
    PresetBindings {
        id: crate::prefs::TOUCHPAD_NAV,
        bindings: &[(Pan, moving(Keys::SHIFT)), (Orbit, moving(Keys::ALT)), (Pan, on(Keys::NONE, Middle)), (Orbit, on(Keys::NONE, Right))],
    },
];

/// Mappings that leave the right button to the context menu when chosen (their right drag orbited
/// before #6492 unless "Right drag orbits" is turned off).
const RIGHT_DRAG_FREED: [(&str, bool); 3] = [("solidworks", true), ("nx", false), ("freecad", false)];

/// Whether choosing the mapping `nav` by name (`ui.prefs`, a script) without `right_drag_orbits`
/// keeps the right-drag orbit of the mapping in use, as it did before `nav_bindings`: that setting
/// stayed as it was, and only the Preferences picker turned it off for these mappings (#6492).
pub fn keeps_right_drag_orbit(before: &Prefs, nav: &str) -> bool {
    let nav = crate::prefs::nav_preset(nav).id;
    RIGHT_DRAG_FREED.iter().any(|(id, had)| *id == nav && *had)
        && table(before)
            .resolve_drag(Right, ButtonSet::one(Right), Modifiers::NONE, &|_| false, &PressContext::FREE)
            .is_some_and(|e| e.action == Orbit)
}

fn preset_bindings(id: &str) -> &'static [(NavAction, Binding)] {
    PRESET_BINDINGS.iter().find(|p| p.id == id).map_or(&[], |p| p.bindings)
}

/// The bindings every mouse mapping has, after its own.
fn common() -> [(NavAction, Binding); 5] {
    [
        (NavAction::Select, click(Left, Gesture::Click)),
        (NavAction::ContextMenu, click(Right, Gesture::Click)),
        // Ctrl+left drag from empty space orbits (Cmd on macOS); a Ctrl+click still selects.
        (Orbit, Binding { exact: true, ..empty(on(Keys::CTRL, Left)) }),
        // Hold Space for a momentary pan: the hand tool of design apps.
        (Pan, on(Keys::SPACE, Left)),
        (Zoom, WHEEL),
    ]
}

/// The table a mouse mapping gives with nothing changed.
pub fn base(nav: &str) -> Vec<Entry> {
    let nav = crate::prefs::nav_preset(nav).id;
    let mut entries: Vec<Entry> =
        preset_bindings(nav).iter().map(|(action, binding)| Entry { action: *action, binding: *binding, origin: Origin::Preset }).collect();
    entries.extend(common().into_iter().map(|(action, binding)| Entry { action, binding, origin: Origin::Common }));
    entries
}

/// The context a press is resolved in.
pub struct PressContext<'a> {
    /// Whether the press is on empty space (asked only when a binding needs it).
    pub empty: &'a dyn Fn() -> bool,
    /// No tool is open (a dialog may be: its picks are clicks, #22918).
    pub tool_free: bool,
    /// Mouse gestures have the right button.
    pub gestures: bool,
}

impl PressContext<'_> {
    /// A press on empty space with nothing open.
    pub const FREE: PressContext<'static> = PressContext { empty: &|| true, tool_free: true, gestures: false };
}

/// The bindings of one mouse mapping with the user's changes, ready to answer what an input does.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    entries: Vec<Entry>,
    /// Indices of `entries`, most specific first.
    order: Vec<usize>,
}

impl Table {
    pub fn new(entries: Vec<Entry>) -> Table {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|a, b| {
            let (ea, eb) = (entries.get(*a), entries.get(*b));
            let key = |e: Option<&Entry>| e.map(|e| (std::cmp::Reverse(e.binding.specificity()), e.origin, !e.binding.exact));
            key(ea).cmp(&key(eb))
        });
        Table { entries, order }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The bindings of `action`, in the order they were added.
    pub fn of(&self, action: NavAction) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.action == action)
    }

    fn ordered(&self) -> impl Iterator<Item = &Entry> {
        self.order.iter().filter_map(|i| self.entries.get(*i))
    }

    /// What a drag owned by `owner`, with `down` buttons down and `mods` held, does: the most
    /// specific binding whose buttons include `owner`, are all down, and whose keys are held.
    pub fn resolve_drag(
        &self,
        owner: NavButton,
        down: ButtonSet,
        mods: Modifiers,
        key_down: &dyn Fn(egui::Key) -> bool,
        ctx: &PressContext<'_>,
    ) -> Option<&Entry> {
        self.resolve_drag_of(owner, down, mods, key_down, ctx, &|_| true)
    }

    /// [`Table::resolve_drag`] among the entries `keep` keeps.
    pub fn resolve_drag_of(
        &self,
        owner: NavButton,
        down: ButtonSet,
        mods: Modifiers,
        key_down: &dyn Fn(egui::Key) -> bool,
        ctx: &PressContext<'_>,
        keep: &dyn Fn(&Entry) -> bool,
    ) -> Option<&Entry> {
        let down = down.with(owner);
        self.ordered().filter(|e| keep(e)).find(|e| {
            let Trigger::Buttons(set, Gesture::Drag) = e.binding.trigger else { return false };
            if !e.action.is_drag() || !set.contains(owner) || !set.is_subset(down) || !e.binding.keys.held(mods, key_down, e.binding.exact) {
                return false;
            }
            if ctx.gestures && set.contains(Right) {
                return false;
            }
            if e.binding.empty_only {
                // Shift+left belongs to box select unless the binding asks for Shift.
                if set.contains(Left) && mods.shift && !e.binding.keys.shift {
                    return false;
                }
                // Tools and dialogs keep their own left drags on empty space; only a drag with
                // exactly Ctrl held, which none of them uses, still navigates there.
                if set.contains(Left) && !(e.binding.keys.ctrl && e.binding.exact) && !ctx.tool_free {
                    return false;
                }
                if !(ctx.empty)() {
                    return false;
                }
            }
            true
        })
    }

    /// The action of a left drag with an ordinary key held (Space pans), which takes the drag over
    /// whatever the press began, for as long as the key is down.
    pub fn held_key_left(&self, mods: Modifiers, key_down: &dyn Fn(egui::Key) -> bool) -> Option<NavAction> {
        self.ordered()
            .find(|e| {
                e.binding.keys.key.is_some()
                    && e.action.is_drag()
                    && matches!(e.binding.trigger, Trigger::Buttons(set, Gesture::Drag) if set == ButtonSet::one(Left))
                    && e.binding.keys.held(mods, key_down, e.binding.exact)
            })
            .map(|e| e.action)
    }

    /// What turning `axis`'s wheel with `mods` held does: zoom, roll or nothing.
    pub fn wheel_action(&self, axis: WheelAxis, mods: Modifiers) -> Option<NavAction> {
        self.ordered().find(|e| e.binding.trigger == Trigger::Wheel(axis) && e.binding.keys.held(mods, &|_| false, e.binding.exact)).map(|e| e.action)
    }

    /// Whether the wheel is bound as every mapping binds it: the plain wheel zooms, nothing else.
    pub fn default_wheel(&self) -> bool {
        let mut wheels = self.entries.iter().filter(|e| matches!(e.binding.trigger, Trigger::Wheel(_)));
        wheels.next().is_some_and(|e| e.action == NavAction::Zoom && e.binding == WHEEL) && wheels.next().is_none()
    }

    /// What moving the pointer with `mods` held, and no button down, does.
    pub fn resolve_motion(&self, mods: Modifiers, key_down: &dyn Fn(egui::Key) -> bool) -> Option<NavAction> {
        self.ordered().find(|e| e.binding.trigger == Trigger::Move && e.binding.keys.held(mods, key_down, true)).map(|e| e.action)
    }

    /// The zoom axis of the zoom binding a drag resolved to.
    pub fn zoom_axis(entry: Option<&Entry>) -> ZoomAxis {
        entry.filter(|e| e.action == NavAction::Zoom).map_or(ZoomAxis::Vertical, |e| e.binding.zoom_axis)
    }

    /// The modifier that turns an orbit binding into `action` (Roll): the one key a
    /// binding of `action` adds to an orbit binding with the same trigger. The navigation bar's
    /// Orbit Mode uses it, as its drags have no binding of their own.
    pub fn orbit_variant_key(&self, action: NavAction) -> Option<Keys> {
        self.of(action).find_map(|v| {
            self.of(Orbit).find_map(|o| {
                let same = o.binding.trigger == v.binding.trigger && o.binding.keys.key == v.binding.keys.key;
                let extra = Keys {
                    shift: v.binding.keys.shift && !o.binding.keys.shift,
                    ctrl: v.binding.keys.ctrl && !o.binding.keys.ctrl,
                    alt: v.binding.keys.alt && !o.binding.keys.alt,
                    key: None,
                };
                (same && o.binding.keys.within(v.binding.keys) && extra.modifier_count() == 1).then_some(extra)
            })
        })
    }
}

/// The text of a modifier-only key preference (`free_orbit_key`, `roll_key`): `alt` or `ctrl`.
fn legacy_key(text: &str) -> Option<Keys> {
    match text {
        "alt" => Some(Keys::ALT),
        "ctrl" => Some(Keys::CTRL),
        _ => None,
    }
}

/// The settings releases before `nav_bindings` kept changes to the mouse mapping in. Read from
/// saved preferences and accepted by `ui.prefs`, then folded into `nav_bindings`; never written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Legacy {
    /// Off: the mapping's right drag doesn't orbit (#6492).
    pub right_drag_orbits: Option<bool>,
    /// Off: Maya's Alt+right drag zooms by vertical movement.
    pub maya_horizontal_zoom: Option<bool>,
    /// A drag chosen for a button instead of the mapping's (`NavChoice`'s text), by button id.
    pub nav_button_map: Option<BTreeMap<String, String>>,
    /// `none`, `alt` or `ctrl`: held as an orbit drag starts, a roll (#22691).
    pub roll_key: Option<String>,
}

impl Legacy {
    /// The names `ui.prefs` and saved preferences give these settings.
    pub const KEYS: [&'static str; 4] = ["maya_horizontal_zoom", "nav_button_map", "right_drag_orbits", "roll_key"];

    /// Takes the settings out of `p`, leaving none there.
    pub fn take(p: &mut Prefs) -> Legacy {
        Legacy {
            right_drag_orbits: p.right_drag_orbits.take(),
            maya_horizontal_zoom: p.maya_horizontal_zoom.take(),
            nav_button_map: p.nav_button_map.take(),
            roll_key: p.roll_key.take(),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Legacy::default()
    }

    /// What a release before `nav_bindings` saved when nothing was changed.
    #[cfg(test)]
    pub fn old_defaults() -> Legacy {
        Legacy {
            right_drag_orbits: Some(true),
            maya_horizontal_zoom: Some(true),
            nav_button_map: Some(BTreeMap::new()),
            roll_key: Some("none".into()),
        }
    }

    /// Why a value `ui.prefs` was given can't be used, if it can't.
    pub fn check(&self) -> Result<(), String> {
        let key_ok = |k: &Option<String>| k.as_deref().is_none_or(|k| matches!(k, "none" | "alt" | "ctrl"));
        if !key_ok(&self.roll_key) {
            return Err("`roll_key` must be none, alt or ctrl".into());
        }
        for (button, choice) in self.nav_button_map.iter().flatten() {
            if NavButton::from_id(button).is_none() || crate::prefs::NavChoice::parse(choice).is_none() {
                return Err("`nav_button_map` maps left, middle, right, extra1, extra2 or button6 to button16 to orbit, pan, zoom or none, after shift+, ctrl+ or alt+".into());
            }
        }
        Ok(())
    }
}

/// Puts `binding` in `action`'s row as the user's own, taking it from any other row.
fn put(entries: &mut Vec<Entry>, action: NavAction, binding: Binding) {
    entries.retain(|e| e.binding != binding);
    entries.push(Entry { action, binding, origin: Origin::User });
}

/// Folds each of `legacy`'s settings into `entries`, as the release that had it applied it to
/// the mapping `nav`. Folding a release's every setting into the mapping's base gives exactly what
/// that release did. `free` is the free-orbit key (`free_orbit_key`), which the Roll key gave way to.
pub fn fold(entries: &mut Vec<Entry>, nav: &str, legacy: &Legacy, free: Option<Keys>) {
    let preset = crate::prefs::nav_preset(nav).id;
    // The drags chosen per button replaced the mapping's bindings of those buttons; a mapped
    // middle button also ended the mapping's chords. A button absent from the map follows the
    // mapping again, as the map is always the whole set of choices.
    if let Some(map) = &legacy.nav_button_map {
        let numbered = (6..=16u8).map(NavButton::Numbered);
        for button in NavButton::ALL.into_iter().chain(numbered) {
            let owns = |b: &Binding| match b.trigger {
                Trigger::Buttons(set, Gesture::Drag) => set == ButtonSet::one(button) || (button == Middle && set.len() > 1 && set.contains(Middle)),
                _ => false,
            };
            let choice = map.get(button.id()).and_then(|text| crate::prefs::NavChoice::parse(text));
            entries.retain(|e| e.origin == Origin::Common || !owns(&e.binding));
            match choice {
                Some(choice) => {
                    if let Some(mode) = choice.mode {
                        let action = match mode {
                            NavMode::Orbit => Orbit,
                            NavMode::Pan => Pan,
                            NavMode::Zoom => Zoom,
                        };
                        let keys = Keys { shift: choice.keys.shift, ctrl: choice.keys.ctrl, alt: choice.keys.alt, key: None };
                        // OpenSCAD's left button navigates only from empty space with nothing open,
                        // and a left drag with no key at all must leave selecting to the left button.
                        let binding = if button == Left && (preset == crate::prefs::OPENSCAD_NAV || keys.is_empty()) {
                            empty(on(keys, button))
                        } else {
                            on(keys, button)
                        };
                        put(entries, action, binding);
                    }
                }
                None => {
                    for b in base(preset).into_iter().filter(|b| b.origin == Origin::Preset && owns(&b.binding)) {
                        if !entries.iter().any(|e| e.binding.same_input(&b.binding)) {
                            entries.push(b);
                        }
                    }
                }
            }
        }
    }
    // "Right drag orbits": a mapping that frees the right button when chosen orbited with it
    // before. A right drag chosen for the right button itself stays.
    if let Some(orbits) = legacy.right_drag_orbits {
        let right = on(Keys::NONE, Right);
        let had =
            preset_bindings(preset).iter().any(|(a, b)| *a == Orbit && *b == right) || RIGHT_DRAG_FREED.iter().any(|(id, had)| *id == preset && *had);
        let chosen = legacy.nav_button_map.as_ref().is_some_and(|m| m.contains_key(NavButton::Right.id()));
        if !orbits && !chosen {
            entries.retain(|e| !(e.action == Orbit && e.binding == right));
        } else if orbits && had && !chosen && !entries.iter().any(|e| e.binding.same_input(&right)) {
            put(entries, Orbit, right);
        }
    }
    if let Some(horizontal) = legacy.maya_horizontal_zoom {
        for e in entries.iter_mut().filter(|e| e.action == Zoom) {
            if !horizontal && e.binding.zoom_axis == ZoomAxis::Horizontal {
                e.binding.zoom_axis = ZoomAxis::Vertical;
            } else if horizontal && preset == "maya" && e.binding == on(Keys::ALT, Right) {
                e.binding.zoom_axis = ZoomAxis::Horizontal;
            }
        }
    }
    // The Roll key: held as an orbit drag started, it made it a roll, when the drag would orbit
    // with and without it. One key can't do two jobs; the free-orbit key kept it.
    if let Some(roll) = legacy.roll_key.as_deref() {
        entries.retain(|e| e.action != NavAction::Roll);
        if let Some(key) = legacy_key(roll).filter(|k| Some(*k) != free) {
            add_orbit_variants(entries, NavAction::Roll, key);
        }
    }
}

/// The mapping `nav`'s table with the user's changes `diffs` (`nav_bindings`): in each action's
/// list, `-text` takes the mapping's binding away and `text` adds one, taking it from any other
/// action. Entries that can't be read are skipped.
pub fn apply(nav: &str, diffs: &BTreeMap<String, Vec<String>>) -> Vec<Entry> {
    let mut entries = base(nav);
    let lists = || NavAction::ALL.into_iter().filter_map(|a| diffs.get(a.id()).map(|list| (a, list)));
    for (action, list) in lists() {
        for text in list.iter().filter_map(|t| t.strip_prefix('-')) {
            if let Some(binding) = Binding::parse(text) {
                entries.retain(|e| !(e.action == action && e.binding == binding));
            }
        }
    }
    for (action, list) in lists() {
        for binding in list.iter().filter(|t| !t.starts_with('-')).filter_map(|t| Binding::parse(t)) {
            put(&mut entries, action, binding);
        }
    }
    entries
}

/// The changes (`nav_bindings`) that give `entries` from the mapping `nav`'s own table.
pub fn diff(nav: &str, entries: &[Entry]) -> BTreeMap<String, Vec<String>> {
    let base = base(nav);
    let mut out = BTreeMap::new();
    for action in NavAction::ALL {
        let mut list: Vec<String> = base
            .iter()
            .filter(|b| b.action == action && !entries.iter().any(|e| e.action == action && e.binding == b.binding))
            .map(|b| format!("-{}", b.binding.text()))
            .collect();
        list.extend(
            entries
                .iter()
                .filter(|e| e.action == action && !base.iter().any(|b| b.action == action && b.binding == e.binding))
                .map(|e| e.binding.text()),
        );
        if !list.is_empty() {
            out.insert(action.id().to_string(), list);
        }
    }
    out
}

/// Folds the settings of releases before `nav_bindings` that `p` holds into its `nav_bindings`,
/// leaving none of them. Nothing changes without them.
pub fn fold_legacy(p: &mut Prefs) {
    let legacy = Legacy::take(p);
    if legacy.is_empty() {
        return;
    }
    let mut entries = if p.nav_custom { apply(&p.nav, &p.nav_bindings) } else { base(&p.nav) };
    fold(&mut entries, &p.nav, &legacy, legacy_key(&p.free_orbit_key));
    let diffs = diff(&p.nav, &entries);
    // Changes make the Custom mapping, from the mapping in use.
    if p.nav_custom || !diffs.is_empty() {
        p.nav_custom_base = p.nav.clone();
        p.nav_bindings = diffs;
        p.nav_custom = true;
    }
}

/// Sets one of the settings before `nav_bindings` (`Legacy::KEYS`) the way a release with it
/// did, folding it into `nav_bindings`: for tests written against those settings.
#[cfg(test)]
pub fn set_legacy(p: &mut Prefs, key: &str, value: serde_json::Value) {
    fn read<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Option<T> {
        serde_json::from_value(v).ok()
    }
    match key {
        "right_drag_orbits" => p.right_drag_orbits = read(value),
        "maya_horizontal_zoom" => p.maya_horizontal_zoom = read(value),
        "nav_button_map" => p.nav_button_map = read(value),
        "roll_key" => p.roll_key = read(value),
        _ => {}
    }
    fold_legacy(p);
}

/// The mapping `nav`'s own one-button zoom drags: the button and the keys, for tests.
#[cfg(test)]
pub fn preset_zoom_drags(nav: &str) -> Vec<(NavButton, Keys)> {
    preset_bindings(nav)
        .iter()
        .filter(|(a, _)| *a == Zoom)
        .filter_map(|(_, b)| match b.trigger {
            Trigger::Buttons(set, Gesture::Drag) if set.len() == 1 => set.buttons().next().map(|button| (button, b.keys)),
            _ => None,
        })
        .collect()
}

/// The most entries one action's list of changes holds, and the most lists.
const MAX_LIST: usize = 2 * MAX_PER_ACTION;

/// Why `diffs` can't be the user's changes, if it can't: an unknown action, a binding that can't
/// be read or doesn't fit its action, a change to the rows that can't change, too many.
pub fn check(nav: &str, diffs: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
    for (id, list) in diffs {
        let action = NavAction::from_id(id).ok_or_else(|| format!("`nav_bindings` has no action `{id}`"))?;
        if action.locked() && !list.is_empty() {
            return Err(format!("`nav_bindings`: `{id}` can't be changed"));
        }
        if list.len() > MAX_LIST {
            return Err(format!("`nav_bindings`: `{id}` lists more than {MAX_LIST} changes"));
        }
        for text in list {
            let removal = text.strip_prefix('-');
            let binding = Binding::parse(removal.unwrap_or(text)).ok_or_else(|| format!("`nav_bindings`: `{text}` isn't a binding"))?;
            if removal.is_none() {
                binding.fits(action).map_err(|why| format!("`nav_bindings`: `{text}` for {id}: {}", solidcraft_ui_text::tr_by_id(why)))?;
                if binding.trigger == Trigger::Move {
                    return Err(format!("`nav_bindings`: `{text}`: moving the pointer with keys held is the Touchpad mapping's own, not one to add"));
                }
            }
        }
    }
    let entries = apply(nav, diffs);
    if let Some(action) = NavAction::ALL.into_iter().find(|a| entries.iter().filter(|e| e.action == *a).count() > MAX_PER_ACTION) {
        return Err(format!("`nav_bindings`: {} has more than {MAX_PER_ACTION} bindings", action.id()));
    }
    Ok(())
}

/// Keeps only the changes in `p.nav_bindings` that can be used, each once, so a hand-edited file
/// can't carry nonsense. `ui.prefs` refuses those instead (`check`).
pub fn sanitize(p: &mut Prefs) {
    // The Custom mapping starts from a known mapping, and while in use it is the mapping `nav`.
    if !p.nav_custom_base.is_empty() {
        p.nav_custom_base = crate::prefs::nav_preset(&p.nav_custom_base).id.to_string();
    }
    if p.nav_custom {
        if p.nav_custom_base.is_empty() {
            p.nav_custom_base = p.nav.clone();
        }
        p.nav = p.nav_custom_base.clone();
    }
    let base_id = custom_base(p).to_string();
    let mut kept: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, list) in std::mem::take(&mut p.nav_bindings) {
        let Some(action) = NavAction::from_id(&id).filter(|a| !a.locked()) else {
            log::warn!("preferences: `nav_bindings` has no changeable action `{id}`; leaving it out");
            continue;
        };
        let good: Vec<String> = list
            .into_iter()
            .take(MAX_LIST)
            .filter(|text| {
                let removal = text.strip_prefix('-');
                let ok = Binding::parse(removal.unwrap_or(text))
                    .is_some_and(|b| removal.is_some() || (b.fits(action).is_ok() && b.trigger != Trigger::Move));
                if !ok {
                    log::warn!("preferences: `nav_bindings` {id} `{text}` can't be used; leaving it out");
                }
                ok
            })
            .collect();
        kept.insert(id, good);
    }
    let mut entries = apply(&base_id, &kept);
    for action in NavAction::ALL {
        while entries.iter().filter(|e| e.action == action).count() > MAX_PER_ACTION {
            if let Some(last) = entries.iter().rposition(|e| e.action == action) {
                entries.remove(last);
            }
        }
    }
    p.nav_bindings = diff(&base_id, &entries);
}

/// Adds, for each orbit drag, the same drag with `key` held too as `action`.
fn add_orbit_variants(entries: &mut Vec<Entry>, action: NavAction, key: Keys) {
    {
        let table = Table::new(entries.clone());
        let mut added = Vec::new();
        // Not the drag every mapping has (Ctrl+left on empty space): its Ctrl is all it takes.
        for o in table.entries().iter().filter(|e| e.action == Orbit && e.origin != Origin::Common) {
            let Trigger::Buttons(set, Gesture::Drag) = o.binding.trigger else { continue };
            if key.within(o.binding.keys) {
                continue;
            }
            let binding = Binding { keys: o.binding.keys.with(key), ..o.binding };
            let mods = modifiers(binding.keys);
            let no_key = |_: egui::Key| false;
            let owner = set.buttons().next().unwrap_or(Left);
            let still_orbits = table.resolve_drag(owner, set, mods, &no_key, &PressContext::FREE).is_some_and(|e| e.action == Orbit);
            let taken = entries.iter().chain(added.iter()).any(|e: &Entry| e.binding == binding);
            if still_orbits && !taken {
                added.push(Entry { action, binding, origin: Origin::User });
            }
        }
        entries.extend(added);
    }
}

/// Why a binding couldn't be set (`set`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It can't do that action: the message id.
    Unfit(&'static str),
    /// Another action has the same input; `force` moves it.
    Taken(NavAction),
    /// The action has as many bindings as it may.
    Full,
}

/// Sets `binding` for `action` in `prefs`, in place of `replacing` (one of `action`'s) or as one
/// more. The same input held by another action is refused unless `force`, which takes it from
/// that action; one of a row that can't change is always refused. The change goes to the Custom
/// mapping, which starts from the mapping in use when it isn't the one in use (Preferences asks
/// first when that replaces a Custom mapping).
pub fn set(prefs: &mut Prefs, action: NavAction, replacing: Option<Binding>, binding: Binding, force: bool) -> Result<(), Refusal> {
    binding.fits(action).map_err(Refusal::Unfit)?;
    if action.locked() {
        return Err(Refusal::Unfit("nav.bindings.why.locked"));
    }
    let was = (prefs.nav_custom, prefs.nav_custom_base.clone(), prefs.nav_bindings.clone());
    if !prefs.nav_custom {
        start_custom(prefs);
    }
    let result = set_in_custom(prefs, action, replacing, binding, force);
    if result.is_err() {
        (prefs.nav_custom, prefs.nav_custom_base, prefs.nav_bindings) = was;
    }
    result
}

fn set_in_custom(prefs: &mut Prefs, action: NavAction, replacing: Option<Binding>, binding: Binding, force: bool) -> Result<(), Refusal> {
    let mut entries = apply(&prefs.nav, &prefs.nav_bindings);
    if let Some(other) = entries.iter().find(|e| e.binding.same_input(&binding) && Some(e.binding) != replacing.filter(|_| e.action == action)) {
        if other.action.locked() {
            return Err(Refusal::Unfit("nav.bindings.why.locked"));
        }
        if other.action != action && !force {
            return Err(Refusal::Taken(other.action));
        }
    }
    if let Some(old) = replacing {
        entries.retain(|e| !(e.action == action && e.binding == old));
    }
    entries.retain(|e| !e.binding.same_input(&binding));
    entries.push(Entry { action, binding, origin: Origin::User });
    if entries.iter().filter(|e| e.action == action).count() > MAX_PER_ACTION {
        return Err(Refusal::Full);
    }
    prefs.nav_bindings = diff(&prefs.nav, &entries);
    Ok(())
}

/// Takes `binding` away from `action`.
pub fn remove(prefs: &mut Prefs, action: NavAction, binding: Binding) {
    if action.locked() {
        return;
    }
    if !prefs.nav_custom {
        start_custom(prefs);
    }
    let mut entries = apply(&prefs.nav, &prefs.nav_bindings);
    entries.retain(|e| !(e.action == action && e.binding == binding));
    prefs.nav_bindings = diff(&prefs.nav, &entries);
}

/// Takes every binding away from `action`.
pub fn clear_action(prefs: &mut Prefs, action: NavAction) {
    if action.locked() {
        return;
    }
    if !prefs.nav_custom {
        start_custom(prefs);
    }
    let mut entries = apply(&prefs.nav, &prefs.nav_bindings);
    entries.retain(|e| e.action != action);
    prefs.nav_bindings = diff(&prefs.nav, &entries);
}

/// The Custom mapping's id, where a mapping is chosen by id (the status bar's menu).
pub const CUSTOM: &str = "custom";

/// Whether there is a Custom mapping (in use or not).
pub fn custom_exists(prefs: &Prefs) -> bool {
    !prefs.nav_custom_base.is_empty()
}

/// The mapping the Custom one starts from, or the mapping in use while there is none.
pub fn custom_base(prefs: &Prefs) -> &str {
    if prefs.nav_custom_base.is_empty() { &prefs.nav } else { &prefs.nav_custom_base }
}

/// Starts the Custom mapping afresh from the mapping in use, and uses it.
pub fn start_custom(prefs: &mut Prefs) {
    prefs.nav_custom_base = crate::prefs::nav_preset(&prefs.nav).id.to_string();
    prefs.nav = prefs.nav_custom_base.clone();
    prefs.nav_bindings.clear();
    prefs.nav_custom = true;
}

/// Uses the Custom mapping again, with what its starting mapping sets when chosen (the wheel's
/// direction, the middle double-click). Without one, starts it from the mapping in use with no
/// bindings but the ones that can't change, for the user to add their own.
pub fn choose_custom(prefs: &mut Prefs) {
    if !custom_exists(prefs) {
        start_custom(prefs);
        let kept: Vec<Entry> = base(&prefs.nav).into_iter().filter(|e| e.action.locked()).collect();
        prefs.nav_bindings = diff(&prefs.nav, &kept);
        return;
    }
    let base = crate::prefs::nav_preset(&prefs.nav_custom_base);
    crate::prefs::choose_nav_preset(prefs, base);
    prefs.nav_custom = true;
}

/// What a new binding starts as, before the user chooses its buttons and keys: a drag of no
/// button yet, which is no binding until a button (or for Zoom and Roll a wheel) is chosen.
pub fn new_binding() -> Binding {
    Binding { trigger: Trigger::Buttons(ButtonSet::EMPTY, Gesture::Drag), ..on(Keys::NONE, Middle) }
}

/// Whether `binding` has its input chosen: some button, or a wheel.
pub fn chosen(binding: &Binding) -> bool {
    !matches!(binding.trigger, Trigger::Buttons(set, _) if set.is_empty())
}
/// Whether Shift held during an orbit drag that doesn't need it snaps the view (OpenSCAD's Shift
/// belongs to box select instead).
pub fn shift_snaps(nav: &str) -> bool {
    crate::prefs::nav_preset(nav).id != crate::prefs::OPENSCAD_NAV
}

/// Whether a drag of both `a` and `b` is one of the table's chords (so a click of either during
/// it is not a click of its own).
pub fn chord_with(prefs: &Prefs, a: NavButton, b: NavButton) -> bool {
    table(prefs)
        .entries()
        .iter()
        .any(|e| matches!(e.binding.trigger, Trigger::Buttons(set, Gesture::Drag) if set.len() > 1 && set.contains(a) && set.contains(b)))
}

/// What a middle drag does once a chord's second button has been let go (CATIA's zoom,
/// `NavPreset::chord_release`): the mapping's own plain middle drag doing `mode`.
pub fn chord_release_entry(mode: NavMode) -> Entry {
    let action = match mode {
        NavMode::Orbit => Orbit,
        NavMode::Pan => Pan,
        NavMode::Zoom => Zoom,
    };
    Entry { action, binding: on(Keys::NONE, Middle), origin: Origin::Preset }
}

/// The modifiers of `keys`, as egui gives them.
pub fn modifiers(keys: Keys) -> Modifiers {
    Modifiers { alt: keys.alt, ctrl: keys.ctrl, shift: keys.shift, mac_cmd: false, command: keys.ctrl }
}

/// The table the app navigates with.
pub fn table(prefs: &Prefs) -> std::rc::Rc<Table> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(Key, std::rc::Rc<Table>)>> = const { std::cell::RefCell::new(None) };
    }
    let key = Key::of(prefs);
    CACHE.with(|cache| {
        if let Some((k, t)) = cache.borrow().as_ref()
            && *k == key
        {
            return t.clone();
        }
        let entries = if prefs.nav_custom { apply(&prefs.nav, &prefs.nav_bindings) } else { base(&prefs.nav) };
        let table = std::rc::Rc::new(Table::new(entries));
        *cache.borrow_mut() = Some((key, table.clone()));
        table
    })
}

/// The settings a table is built from.
#[derive(Clone, PartialEq)]
struct Key {
    nav: String,
    nav_custom: bool,
    nav_bindings: BTreeMap<String, Vec<String>>,
}

impl Key {
    fn of(p: &Prefs) -> Key {
        Key { nav: p.nav.clone(), nav_custom: p.nav_custom, nav_bindings: p.nav_bindings.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How releases before `nav_bindings` resolved a press, kept as the reference the migrated
    /// table is checked against: the mappings' bindings (most specific first, the first one held
    /// wins), "Right drag orbits", the buttons mapped in Preferences, the NX chords, the Roll and
    /// free-orbit keys, the Touchpad's button-free motion and the middle double-click.
    mod old {
        use super::super::NavAction;
        use crate::prefs::NavButton::{self, Left, Middle, Right};
        use crate::viewport::NavMode::{self, Orbit, Pan, Zoom};
        use egui::Modifiers;
        use std::collections::BTreeMap;

        #[derive(Clone, Copy)]
        pub struct K(bool, bool, bool);
        const N: K = K(false, false, false);
        const S: K = K(true, false, false);
        const C: K = K(false, true, false);
        const A: K = K(false, false, true);
        const SA: K = K(true, false, true);

        fn held(k: K, m: Modifiers) -> bool {
            (!k.0 || m.shift) && (!k.1 || m.ctrl || m.command) && (!k.2 || m.alt)
        }

        type Bindings = &'static [(NavButton, K, NavMode)];
        const PRESETS: &[(&str, Bindings, &[(NavButton, NavMode)])] = &[
            ("fusion", &[(Middle, S, Orbit), (Middle, N, Pan), (Right, N, Orbit)], &[]),
            ("right-drag-orbit", &[(Right, C, Pan), (Right, N, Orbit), (Middle, N, Pan)], &[]),
            ("solidworks", &[(Middle, C, Pan), (Middle, S, Zoom), (Middle, N, Orbit), (Right, N, Orbit)], &[]),
            ("creo", &[(Middle, C, Zoom), (Middle, S, Pan), (Middle, N, Orbit)], &[]),
            ("catia", &[(Middle, S, Orbit), (Middle, C, Zoom), (Middle, N, Pan)], &[(Left, Orbit), (Right, Orbit)]),
            ("nx", &[(Middle, S, Pan), (Middle, C, Zoom), (Middle, N, Orbit)], &[(Right, Pan), (Left, Zoom)]),
            ("inventor", &[(Middle, S, Orbit), (Middle, C, Zoom), (Middle, N, Pan), (Right, N, Orbit)], &[]),
            ("alias", &[(Left, SA, Orbit), (Middle, SA, Pan), (Right, SA, Zoom), (Middle, C, Zoom), (Middle, N, Pan), (Right, N, Orbit)], &[]),
            ("maya", &[(Left, A, Orbit), (Middle, A, Pan), (Right, A, Zoom), (Middle, N, Pan)], &[]),
            ("blender", &[(Middle, S, Pan), (Middle, C, Zoom), (Middle, N, Orbit)], &[]),
            ("tinkercad", &[(Right, S, Pan), (Right, N, Orbit), (Middle, N, Pan)], &[]),
            ("openscad", &[(Left, N, Orbit), (Right, S, Zoom), (Middle, S, Zoom), (Right, N, Pan), (Middle, N, Pan)], &[]),
            ("freecad", &[(Middle, N, Pan)], &[(Left, Orbit), (Right, Orbit)]),
            ("hfss", &[(Left, SA, Zoom), (Left, A, Pan)], &[]),
            ("touchpad", &[(Middle, N, Pan), (Right, N, Orbit)], &[]),
        ];

        /// The settings the old resolver read.
        pub struct Old<'a> {
            pub nav: &'a str,
            pub right_drag_orbits: bool,
            pub gestures: bool,
            pub map: &'a BTreeMap<String, String>,
            pub free: &'a str,
            pub roll: &'a str,
        }

        impl Old<'_> {
            fn preset(&self) -> &'static (&'static str, Bindings, &'static [(NavButton, NavMode)]) {
                PRESETS.iter().find(|p| p.0 == self.nav).unwrap_or(&PRESETS[0])
            }

            fn choice(&self, button: NavButton) -> Option<crate::prefs::NavChoice> {
                self.map.get(button.id()).and_then(|t| crate::prefs::NavChoice::parse(t))
            }

            /// `nav_mode`.
            pub fn mode(&self, button: NavButton, mods: Modifiers) -> Option<NavMode> {
                if button == Right && self.gestures {
                    return None;
                }
                if let Some(c) = self.choice(button) {
                    return c.mode.filter(|_| held(K(c.keys.shift, c.keys.ctrl, c.keys.alt), mods));
                }
                let mode = self.preset().1.iter().find(|b| b.0 == button && held(b.1, mods)).map(|b| b.2);
                if button == Right && mode == Some(Orbit) && !self.right_drag_orbits {
                    return None;
                }
                mode
            }

            /// `nav_chord`.
            pub fn chord(&self, other: NavButton) -> Option<NavMode> {
                if self.choice(Middle).is_some() {
                    return None;
                }
                self.preset().2.iter().find(|c| c.0 == other).map(|c| c.1)
            }

            /// `motion_mode`.
            pub fn motion(&self, mods: Modifiers) -> Option<NavMode> {
                if self.nav != crate::prefs::TOUCHPAD_NAV || mods.ctrl || mods.command || mods.mac_cmd {
                    return None;
                }
                match (mods.shift, mods.alt) {
                    (true, false) => Some(Pan),
                    (false, true) => Some(Orbit),
                    _ => None,
                }
            }

            fn key_held(key: &str, m: Modifiers) -> bool {
                match key {
                    "alt" => m.alt,
                    "ctrl" => m.ctrl || m.command,
                    _ => false,
                }
            }

            fn released(key: &str, m: Modifiers) -> Modifiers {
                match key {
                    "alt" => Modifiers { alt: false, ..m },
                    "ctrl" => Modifiers { ctrl: false, command: false, ..m },
                    _ => m,
                }
            }

            /// The action of an orbit drag with the Roll and free-orbit keys (`decide_orbit_*`),
            /// given whether the drag still orbits with a key let go.
            pub fn variant(&self, mode: Option<NavMode>, mods: Modifiers, still_orbits: &dyn Fn(Modifiers) -> bool) -> Option<NavAction> {
                let spare = |key: &str| Self::key_held(key, mods) && still_orbits(Self::released(key, mods));
                match mode {
                    Some(Orbit) if self.roll != self.free && spare(self.roll) => Some(NavAction::Roll),
                    Some(Orbit) => Some(NavAction::Orbit),
                    Some(Pan) => Some(NavAction::Pan),
                    Some(Zoom) => Some(NavAction::Zoom),
                    None => None,
                }
            }
        }
    }

    /// Saved preferences from before `nav_bindings`, read as this version reads them, navigate
    /// exactly as they did: every mapping, button and set of keys, with each old setting.
    #[test]
    fn old_saved_navigation_settings_migrate_to_the_same_behaviour() {
        use crate::prefs::{NAV_PRESETS, NavButton};
        let maps: [&[(&str, &str)]; 6] = [
            &[],
            &[("right", "ctrl+pan")],
            &[("middle", "zoom")],
            &[("extra1", "shift+orbit"), ("button7", "pan")],
            &[("left", "alt+orbit")],
            &[("right", "none")],
        ];
        let keys = ["none", "alt", "ctrl"];
        let buttons = [NavButton::Left, NavButton::Middle, NavButton::Right, NavButton::Extra1, NavButton::Extra2, NavButton::Numbered(7)];
        let mut mod_sets = Vec::new();
        for bits in 0..8u8 {
            let base = Modifiers { shift: bits & 1 != 0, ctrl: bits & 2 != 0, alt: bits & 4 != 0, ..Modifiers::NONE };
            mod_sets.push(base);
            if base.ctrl {
                mod_sets.push(Modifiers { ctrl: false, command: true, ..base });
            }
        }
        let none = |_: egui::Key| false;
        let mut checked = 0usize;
        for preset in NAV_PRESETS {
            for right_drag_orbits in [true, false] {
                for gestures in [false, true] {
                    for map in maps {
                        for free in keys {
                            for roll in keys {
                                let map: BTreeMap<String, String> = map.iter().map(|(b, c)| ((*b).to_string(), (*c).to_string())).collect();
                                let old = old::Old {
                                    nav: preset.id,
                                    right_drag_orbits,
                                    gestures: gestures && preset.id == "solidworks",
                                    map: &map,
                                    free,
                                    roll,
                                };
                                // As a release before `nav_bindings` saved it.
                                let saved = serde_json::json!({
                                    "nav": preset.id, "right_drag_orbits": right_drag_orbits, "nav_button_map": map,
                                    "free_orbit_key": free, "roll_key": roll, "middle_double_click": "home", "maya_horizontal_zoom": true,
                                    "mouse_gestures": {"enabled": gestures},
                                });
                                let mut prefs = crate::prefs::lenient(&saved);
                                prefs.mouse_gestures.enabled = gestures;
                                let table = table(&prefs);
                                let label =
                                    format!("{} map {map:?} free {free} roll {roll} right orbits {right_drag_orbits} gestures {gestures}", preset.id);
                                let ctx_gestures = gestures && preset.id == "solidworks";
                                for mods in &mod_sets {
                                    let mods = *mods;
                                    for button in buttons {
                                        let one = ButtonSet::one(button);
                                        if button == Left {
                                            for (empty, tool_free) in [(true, true), (true, false), (false, true)] {
                                                let openscad = preset.id == crate::prefs::OPENSCAD_NAV;
                                                let gated = |m: Modifiers| !openscad || (tool_free && !m.shift && empty);
                                                let left = if gated(mods) { old.mode(button, mods) } else { None };
                                                let ctrl_orbit = (mods.ctrl || mods.command) && !mods.shift && !mods.alt && empty;
                                                let mode = left.or(ctrl_orbit.then_some(NavMode::Orbit));
                                                // The old keys asked the mapping without OpenSCAD's own conditions;
                                                // the table asks with them.
                                                let want = old.variant(mode, mods, &|rest| {
                                                    gated(rest) && old.mode(NavButton::Left, rest) == Some(NavMode::Orbit)
                                                });
                                                let empty_fn = || empty;
                                                let ctx = PressContext { empty: &empty_fn, tool_free, gestures: ctx_gestures };
                                                let got = table.resolve_drag(button, one, mods, &none, &ctx).map(|e| e.action);
                                                assert_eq!(got, want, "{label}: left {mods:?} empty {empty} tool free {tool_free}");
                                                checked += 1;
                                            }
                                            continue;
                                        }
                                        let mode = old.mode(button, mods);
                                        let want = old.variant(mode, mods, &|rest| old.mode(button, rest) == Some(NavMode::Orbit));
                                        let ctx = PressContext { gestures: ctx_gestures, ..PressContext::FREE };
                                        let got = table.resolve_drag(button, one, mods, &none, &ctx).map(|e| e.action);
                                        assert_eq!(got, want, "{label}: {button:?} {mods:?}");
                                        checked += 1;
                                    }
                                    for other in [NavButton::Right, NavButton::Left] {
                                        let ctx = PressContext { gestures: ctx_gestures, ..PressContext::FREE };
                                        let got = table
                                            .resolve_drag(NavButton::Middle, ButtonSet::two(NavButton::Middle, other), mods, &none, &ctx)
                                            .filter(|e| matches!(e.binding.trigger, Trigger::Buttons(set, _) if set.len() > 1))
                                            .and_then(|e| e.action.mode());
                                        assert_eq!(got, old.chord(other), "{label}: chord {other:?}");
                                    }
                                    assert_eq!(
                                        table.resolve_motion(mods, &none).and_then(|a| a.mode()),
                                        old.motion(mods),
                                        "{label}: motion {mods:?}"
                                    );
                                }
                                assert!(prefs.nav_button_map.is_none() && prefs.right_drag_orbits.is_none() && prefs.roll_key.is_none());
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000, "{checked}");
        for horizontal in [true, false] {
            let prefs = crate::prefs::lenient(&serde_json::json!({"nav": "maya", "maya_horizontal_zoom": horizontal}));
            let entry =
                table(&prefs).resolve_drag(NavButton::Right, ButtonSet::one(NavButton::Right), Modifiers::ALT, &none, &PressContext::FREE).copied();
            assert_eq!(Table::zoom_axis(entry.as_ref()), if horizontal { ZoomAxis::Horizontal } else { ZoomAxis::Vertical });
        }
    }

    /// Preferences saved by this version have none of the old settings: nothing is folded in again
    /// (a SolidWorks mapping keeps its right button free), and saving writes none of them.
    #[test]
    fn new_saved_navigation_settings_fold_nothing_and_write_no_old_setting() {
        let prefs = crate::prefs::lenient(&serde_json::json!({"nav": "solidworks"}));
        assert!(prefs.nav_bindings.is_empty());
        let none = |_: egui::Key| false;
        assert_eq!(table(&prefs).resolve_drag(Right, ButtonSet::one(Right), Modifiers::NONE, &none, &PressContext::FREE), None);
        let old = crate::prefs::lenient(&serde_json::json!({"nav": "solidworks", "right_drag_orbits": true, "middle_double_click": "home"}));
        assert!(!old.nav_bindings.is_empty());
        let saved = serde_json::to_value(&old).unwrap_or_default();
        for key in Legacy::KEYS {
            assert!(saved.get(key).is_none(), "{key} is not written");
        }
        let again = crate::prefs::lenient(&saved);
        assert_eq!(again.nav_bindings, old.nav_bindings, "reading it back changes nothing");
        assert_eq!(Legacy::old_defaults().check(), Ok(()));
    }

    #[test]
    fn set_moves_a_taken_binding_only_when_forced_and_refuses_what_cant_be() {
        let mut prefs = crate::prefs::Prefs::default();
        let b = |t: &str| Binding::parse(t).unwrap_or(WHEEL);
        assert_eq!(set(&mut prefs, Pan, None, b("right:drag"), false), Err(Refusal::Taken(Orbit)));
        assert!(prefs.nav_bindings.is_empty() && !prefs.nav_custom && !custom_exists(&prefs), "a refused change makes no Custom mapping");
        assert_eq!(set(&mut prefs, Pan, None, b("right:drag"), true), Ok(()));
        assert!(prefs.nav_custom && prefs.nav_custom_base == "fusion", "the first change makes the Custom mapping, from Fusion");
        assert_eq!(prefs.nav_bindings.get("orbit"), Some(&vec!["-right:drag".to_string()]));
        assert_eq!(prefs.nav_bindings.get("pan"), Some(&vec!["right:drag".to_string()]));
        assert_eq!(set(&mut prefs, Zoom, None, b("left:click"), true), Err(Refusal::Unfit("nav.bindings.why.locked")));
        assert_eq!(set(&mut prefs, Pan, None, b("right:click"), true), Err(Refusal::Unfit("nav.bindings.why.locked")));
        assert_eq!(set(&mut prefs, Pan, None, b("left:drag"), true), Err(Refusal::Unfit("nav.bindings.why.left")));
        assert_eq!(set(&mut prefs, Pan, None, b("shift+wheel"), true), Err(Refusal::Unfit("nav.bindings.why.wheel")));
        assert_eq!(set(&mut prefs, NavAction::Roll, None, b("shift+wheel"), true), Ok(()), "Roll takes the wheel too");
        assert_eq!(set(&mut prefs, NavAction::Select, None, b("ctrl+left:click"), true), Err(Refusal::Unfit("nav.bindings.why.locked")));
        assert!(check(&prefs.nav, &prefs.nav_bindings).is_ok());
        // A preset chosen keeps the Custom mapping, unused; choosing Custom brings it back.
        let custom = prefs.nav_bindings.clone();
        crate::prefs::choose_nav_preset(&mut prefs, crate::prefs::nav_preset("solidworks"));
        assert!(!prefs.nav_custom && custom_exists(&prefs) && prefs.nav_bindings == custom);
        let none = |_: egui::Key| false;
        assert_eq!(
            table(&prefs).resolve_drag(Right, ButtonSet::one(Right), Modifiers::NONE, &none, &PressContext::FREE),
            None,
            "SolidWorks as it is"
        );
        choose_custom(&mut prefs);
        assert!(prefs.nav_custom && prefs.nav == "fusion");
        let got = table(&prefs).resolve_drag(Right, ButtonSet::one(Right), Modifiers::NONE, &none, &PressContext::FREE).map(|e| e.action);
        assert_eq!(got, Some(Pan), "the Custom mapping again");
        // Choosing Custom before there is one starts it empty but for the rows that can't change.
        for preset in crate::prefs::NAV_PRESETS {
            let mut fresh = crate::prefs::Prefs::default();
            crate::prefs::choose_nav_preset(&mut fresh, preset);
            choose_custom(&mut fresh);
            assert!(fresh.nav_custom && fresh.nav_custom_base == preset.id && fresh.nav == preset.id, "{}", preset.id);
            assert!(table(&fresh).entries().iter().all(|e| e.action.locked()), "{}: only Select and Context menu", preset.id);
            assert!(check(&fresh.nav, &fresh.nav_bindings).is_ok(), "{}", preset.id);
            let saved = fresh.nav_bindings.clone();
            sanitize(&mut fresh);
            assert_eq!(fresh.nav_bindings, saved, "{}: reads back the same", preset.id);
            assert_eq!(set(&mut fresh, Orbit, None, b("right:drag"), false), Ok(()), "{}: then adds its own", preset.id);
        }
        let bad: BTreeMap<String, Vec<String>> = [("select".to_string(), vec!["ctrl+left:click".to_string()])].into();
        assert!(check("fusion", &bad).is_err());
        let bad: BTreeMap<String, Vec<String>> = [("spin".to_string(), vec![])].into();
        assert!(check("fusion", &bad).is_err());
        let mut junk = crate::prefs::Prefs {
            nav_bindings: [("orbit".to_string(), vec!["nonsense".to_string(), "right:click".to_string(), "alt+middle:drag".to_string()])].into(),
            ..Default::default()
        };
        sanitize(&mut junk);
        assert_eq!(junk.nav_bindings.get("orbit"), Some(&vec!["alt+middle:drag".to_string()]));
    }

    #[test]
    fn an_action_clears() {
        let mut prefs = crate::prefs::Prefs::default();
        crate::prefs::choose_nav_preset(&mut prefs, crate::prefs::nav_preset("fusion"));
        clear_action(&mut prefs, Zoom);
        assert_eq!(table(&prefs).of(Zoom).count(), 0);
        assert!(check(&prefs.nav, &prefs.nav_bindings).is_ok());
        // Select and Context menu never change.
        clear_action(&mut prefs, NavAction::Select);
        assert_eq!(table(&prefs).of(NavAction::Select).count(), 1);
        // On a preset, it starts the Custom mapping from it.
        let mut preset = crate::prefs::Prefs::default();
        crate::prefs::choose_nav_preset(&mut preset, crate::prefs::nav_preset("solidworks"));
        clear_action(&mut preset, Pan);
        assert!(preset.nav_custom && preset.nav_custom_base == "solidworks" && table(&preset).of(Pan).count() == 0);
        assert!(NavAction::ALL.iter().all(|a| !a.icon().is_empty()));
    }

    #[test]
    fn every_binding_reads_back_from_its_text() {
        for preset in crate::prefs::NAV_PRESETS {
            for e in base(preset.id) {
                let text = e.binding.text();
                assert_eq!(Binding::parse(&text), Some(e.binding), "{text}");
            }
        }
        for text in [
            "ctrl+right:drag",
            "middle+right:drag",
            "ctrl+left:drag@empty@only",
            "space+left:drag",
            "alt+right:drag@zoom=h",
            "shift+middle:drag@zoom=any",
            "right:click",
            "wheel",
            "ctrl+side_wheel",
            "shift:move",
            "space:move",
            "button9:drag",
        ] {
            let parsed = Binding::parse(text).unwrap_or_else(|| panic!("{text} should parse"));
            assert_eq!(parsed.text(), text);
        }
    }

    #[test]
    fn hostile_binding_text_is_refused_without_panicking() {
        for text in [
            "",
            ":",
            "@",
            "+",
            "left",
            "left:",
            "left:fly",
            "shift+shift+left:drag",
            "left+left:drag",
            "wheel:drag",
            "wheel+left:drag",
            "space+a+left:drag",
            "shift:drag",
            ":move",
            "left:drag@nope",
            "left:drag@empty@empty",
            "left:drag@zoom=h@zoom=any",
            "button17:drag",
            "button5:drag",
            "ünïcode:drag",
            &"shift+".repeat(40),
            &"a".repeat(1000),
            "left:drag@@",
            "arrowleft+left:drag",
            "middle:double",
        ] {
            assert_eq!(Binding::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_binding_fits_only_the_actions_it_can_do() {
        let fits = |text: &str, action| Binding::parse(text).map(|b| b.fits(action).is_ok());
        assert_eq!(fits("ctrl+wheel", NavAction::Zoom), Some(true));
        assert_eq!(fits("shift+wheel", NavAction::Pan), Some(false));
        assert_eq!(fits("right:drag", NavAction::Select), Some(false));
        assert_eq!(fits("left:drag", NavAction::Orbit), Some(false));
        assert_eq!(fits("left:drag@empty", NavAction::Orbit), Some(true));
        assert_eq!(fits("alt+left:drag", NavAction::Orbit), Some(true));
        assert_eq!(fits("right:drag@empty", NavAction::Orbit), Some(true));
        assert_eq!(fits("wheel@empty", NavAction::Zoom), Some(false));
        assert_eq!(fits("ctrl+side_wheel", NavAction::Roll), Some(true));
        assert_eq!(fits("right:drag@zoom=h", NavAction::Zoom), Some(true));
        assert_eq!(fits("right:drag@zoom=h", NavAction::Pan), Some(false));
        assert_eq!(fits("left:click", NavAction::Select), Some(true));
        assert_eq!(fits("left:click", NavAction::Pan), Some(false));
        assert_eq!(fits("right:click", NavAction::Zoom), Some(false));
        assert_eq!(fits("ctrl+right:click", NavAction::ContextMenu), Some(false));
        assert_eq!(fits("shift:move", NavAction::Pan), Some(true));
        assert_eq!(fits("shift:move", NavAction::Select), Some(false));
    }

    #[test]
    fn the_most_specific_binding_wins_and_ties_keep_the_mappings_order() {
        let table = Table::new(base("creo"));
        let none = |_: egui::Key| false;
        let both = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };
        let got = table.resolve_drag(Middle, ButtonSet::one(Middle), both, &none, &PressContext::FREE).map(|e| e.action);
        assert_eq!(got, Some(Zoom), "Creo lists Ctrl+middle first");
        let table = Table::new(base("nx"));
        let got = table.resolve_drag(Middle, ButtonSet::two(Middle, Right), Modifiers::SHIFT, &none, &PressContext::FREE).map(|e| e.action);
        assert_eq!(got, Some(Pan), "a chord beats a modifier");
        // The user's own SolidWorks variation: right drag orbits, Ctrl pans, Shift zooms.
        let mut entries = base("solidworks");
        for (action, text) in [(Orbit, "right:drag"), (Pan, "ctrl+right:drag"), (Zoom, "shift+right:drag")] {
            entries.push(Entry { action, binding: Binding::parse(text).unwrap_or(WHEEL), origin: Origin::User });
        }
        let table = Table::new(entries);
        let right = |mods| table.resolve_drag(Right, ButtonSet::one(Right), mods, &none, &PressContext::FREE).map(|e| e.action);
        assert_eq!(right(Modifiers::NONE), Some(Orbit));
        assert_eq!(right(Modifiers::CTRL), Some(Pan));
        assert_eq!(right(Modifiers::SHIFT), Some(Zoom));
    }
}
