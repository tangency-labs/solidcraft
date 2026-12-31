//! The Navigation page's settings as plain data, with their defaults: the mouse mapping and its
//! presets, the wheel and trackpad, orbit and the view. The app reads them through its
//! preferences; the page in [`crate::prefs_navigation_page`] draws them.
use egui::Modifiers;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

/// The mapping whose right-button mouse gestures are on when the gestures are on.
pub const MOUSE_MODE: &str = "solidworks";
pub const OPENSCAD_NAV: &str = "openscad";
pub const TOUCHPAD_NAV: &str = "touchpad";
pub const FREECAD_GESTURE_NAV: &str = "freecad-gesture";

/// The wheel's zoom speed, the animation speed and the home view's size, as the page accepts them.
pub const WHEEL_ZOOM_SPEED: RangeInclusive<f32> = 0.25..=4.0;
pub const LOOK_AT_SPEED: RangeInclusive<f32> = 0.25..=4.0;
pub const HOME_FIT_SIZE: RangeInclusive<f32> = 0.1..=1.0;
/// Rounded Arcball's angle multiplier, as the page accepts it.
pub const ARCBALL_SENSITIVITY: RangeInclusive<f32> = 0.25..=4.0;

/// What the view's camera does with a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    Orbit,
    Pan,
    Zoom,
}

/// A mouse button that can drag the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavButton {
    Left,
    Middle,
    Right,
    /// The side "back" button (it still goes Back on a plain click).
    Extra1,
    /// The side "forward" button.
    Extra2,
    /// A further button of a mouse with many, by its number (6 to 16, as
    /// [`egui::PointerButton::number`] counts them). Make one with [`NavButton::of_pointer`] or
    /// [`NavButton::from_id`].
    Numbered(u8),
}

/// The setting's names of the further buttons, from button 6.
const NUMBERED_IDS: [&str; 11] =
    ["button6", "button7", "button8", "button9", "button10", "button11", "button12", "button13", "button14", "button15", "button16"];

impl NavButton {
    /// The five buttons every mouse mapping names; the further ones are listed only once mapped.
    pub const ALL: [NavButton; 5] = [NavButton::Left, NavButton::Middle, NavButton::Right, NavButton::Extra1, NavButton::Extra2];

    /// The name the setting and the control channel use: `left`, `middle`, `right`, `extra1`,
    /// `extra2`, or `button6` to `button16`.
    pub fn id(self) -> &'static str {
        match self {
            NavButton::Left => "left",
            NavButton::Middle => "middle",
            NavButton::Right => "right",
            NavButton::Extra1 => "extra1",
            NavButton::Extra2 => "extra2",
            NavButton::Numbered(n) => usize::from(n).checked_sub(6).and_then(|i| NUMBERED_IDS.get(i)).copied().unwrap_or(""),
        }
    }

    /// The button a setting's name names.
    pub fn from_id(id: &str) -> Option<NavButton> {
        Self::ALL.into_iter().find(|b| b.id() == id).or_else(|| {
            let i = NUMBERED_IDS.iter().position(|n| *n == id)?;
            Some(NavButton::Numbered(u8::try_from(i + 6).ok()?))
        })
    }

    /// The button egui reports as `button`.
    pub fn of_pointer(button: egui::PointerButton) -> NavButton {
        match button {
            egui::PointerButton::Primary => NavButton::Left,
            egui::PointerButton::Secondary => NavButton::Right,
            egui::PointerButton::Middle => NavButton::Middle,
            egui::PointerButton::Extra1 => NavButton::Extra1,
            egui::PointerButton::Extra2 => NavButton::Extra2,
            further => NavButton::Numbered(u8::try_from(further.number()).unwrap_or(u8::MAX)),
        }
    }

    /// The button egui reports for this one.
    pub fn pointer(self) -> Option<egui::PointerButton> {
        match self {
            NavButton::Left => Some(egui::PointerButton::Primary),
            NavButton::Right => Some(egui::PointerButton::Secondary),
            NavButton::Middle => Some(egui::PointerButton::Middle),
            NavButton::Extra1 => Some(egui::PointerButton::Extra1),
            NavButton::Extra2 => Some(egui::PointerButton::Extra2),
            NavButton::Numbered(n) => egui::PointerButton::from_number(u16::from(n)).filter(|b| b.number() >= 6),
        }
    }

    /// A button no mouse mapping uses: it does nothing until the user maps it.
    pub fn is_side(self) -> bool {
        matches!(self, NavButton::Extra1 | NavButton::Extra2 | NavButton::Numbered(_))
    }

    /// The further buttons the user mapped, in order of their numbers.
    pub fn mapped_numbered(settings: &NavigationSettings) -> impl Iterator<Item = NavButton> {
        let mut numbered: Vec<NavButton> =
            settings.nav_button_map.keys().filter_map(|id| NavButton::from_id(id)).filter(|b| matches!(b, NavButton::Numbered(_))).collect();
        numbered.sort_by_key(|b| b.pointer().map(egui::PointerButton::number));
        numbered.into_iter()
    }
}

/// A drag the user chose for a button in Preferences › Navigation: the action and the keys that
/// must be held. `mode: None` is "Nothing".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavChoice {
    pub keys: NavKeys,
    pub mode: Option<NavMode>,
}

impl NavChoice {
    /// The setting's text: `orbit`, `pan`, `zoom` or `none`, after the keys (`shift+`, `ctrl+`, `alt+`).
    pub fn parse(text: &str) -> Option<NavChoice> {
        let mut keys = NavKeys::NONE;
        let mut rest = text;
        loop {
            if let Some(r) = rest.strip_prefix("shift+") {
                keys.shift = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("ctrl+") {
                keys.ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("alt+") {
                keys.alt = true;
                rest = r;
            } else {
                break;
            }
        }
        let mode = match rest {
            "orbit" => Some(NavMode::Orbit),
            "pan" => Some(NavMode::Pan),
            "zoom" => Some(NavMode::Zoom),
            "none" => None,
            _ => return None,
        };
        Some(NavChoice { keys, mode })
    }

    pub fn text(self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.keys.shift, "shift+"), (self.keys.ctrl, "ctrl+"), (self.keys.alt, "alt+")] {
            if on {
                out.push_str(name);
            }
        }
        out.push_str(match self.mode {
            Some(NavMode::Orbit) => "orbit",
            Some(NavMode::Pan) => "pan",
            Some(NavMode::Zoom) => "zoom",
            None => "none",
        });
        out
    }
}

/// What the user chose for dragging `button` in Preferences, if anything (the preset decides otherwise).
pub fn nav_choice(settings: &NavigationSettings, button: NavButton) -> Option<NavChoice> {
    settings.nav_button_map.get(button.id()).and_then(|text| NavChoice::parse(text))
}

/// Modifier keys a binding needs held (others may be held too).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct NavKeys {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl NavKeys {
    pub const NONE: NavKeys = NavKeys { shift: false, ctrl: false, alt: false };
    const SHIFT: NavKeys = NavKeys { shift: true, ctrl: false, alt: false };
    const CTRL: NavKeys = NavKeys { shift: false, ctrl: true, alt: false };
    const ALT: NavKeys = NavKeys { shift: false, ctrl: false, alt: true };
    const SHIFT_ALT: NavKeys = NavKeys { shift: true, ctrl: false, alt: true };
    const SHIFT_CTRL: NavKeys = NavKeys { shift: true, ctrl: true, alt: false };

    /// All of these keys are held (Ctrl is Cmd on macOS).
    pub fn held(self, m: Modifiers) -> bool {
        (!self.shift || m.shift) && (!self.ctrl || m.ctrl || m.command) && (!self.alt || m.alt)
    }
}

/// One camera binding: dragging `button` with `keys` held does `mode`.
#[derive(Clone, Copy, Debug)]
pub struct NavBinding {
    pub button: NavButton,
    pub keys: NavKeys,
    pub mode: NavMode,
}

const fn bind(button: NavButton, keys: NavKeys, mode: NavMode) -> NavBinding {
    NavBinding { button, keys, mode }
}

/// A mouse mapping: its bindings, most specific first (the first one whose button is dragged
/// with all its keys held wins).
pub struct NavPreset {
    pub id: &'static str,
    pub label_id: &'static str,
    /// What the mouse does, for the Preferences page.
    pub help: &'static str,
    /// Choosing the preset turns the wheel the other way.
    pub reverse_zoom: bool,
    /// Dragging down zooms in instead of out (independent of the wheel preference).
    pub reverse_drag_zoom: bool,
    /// Choosing the preset sets what a middle double-click does (`None` leaves it as it is).
    pub middle_double_click: Option<&'static str>,
    /// Choosing the preset sets "Right drag orbits" (`None` leaves it as it is).
    pub right_drag_orbits: Option<bool>,
    pub bindings: &'static [NavBinding],
    /// While the middle button drags, holding one of these buttons too does its mode instead (NX:
    /// middle + right pans, middle + left zooms, #22063). Empty: a second button changes nothing.
    pub chords: &'static [(NavButton, NavMode)],
    /// A chord's second button let go while the middle button stays down switches the rest of
    /// that middle drag to this mode, until the second button is pressed again (CATIA: zoom,
    /// #14589). `None`: letting go goes back to the middle drag's own mode.
    pub chord_release: Option<NavMode>,
    /// A middle click (no drag) brings the point under the pointer to the middle of the view,
    /// which the next orbit then turns about (CATIA and FreeCAD Gesture).
    pub middle_click_centres: bool,
}

impl NavPreset {
    /// What dragging `button` with `mods` held does, if anything.
    pub fn mode(&self, button: NavButton, mods: Modifiers) -> Option<NavMode> {
        self.bindings.iter().find(|b| b.button == button && b.keys.held(mods)).map(|b| b.mode)
    }
}

use NavButton::{Left, Middle, Right};
use NavMode::{Orbit, Pan, Zoom};

/// The mouse mappings. The first is the default.
pub const NAV_PRESETS: &[NavPreset] = &[
    NavPreset {
        id: "fusion",
        label_id: "nav.preset.fusion",
        help: "Middle drag pans, Shift+middle orbits, Ctrl+Shift+middle zooms, right drag orbits",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[
            bind(Middle, NavKeys::SHIFT_CTRL, Zoom),
            bind(Middle, NavKeys::SHIFT, Orbit),
            bind(Middle, NavKeys::NONE, Pan),
            bind(Right, NavKeys::NONE, Orbit),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    // Public navigation documentation; no product code or assets are used.
    // https://cad.onshape.com/help/Content/View/view_navigation_and_the_view_cube.htm
    NavPreset {
        id: "right-drag-orbit",
        label_id: "nav.right-drag-orbit.label",
        help: "Right drag orbits; middle drag or Ctrl/Cmd+right drag pans; wheel zooms",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        // Restore orbit even when the previous mapping left the right button to its menu.
        right_drag_orbits: Some(true),
        bindings: &[bind(Right, NavKeys::CTRL, Pan), bind(Right, NavKeys::NONE, Orbit), bind(Middle, NavKeys::NONE, Pan)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "solidworks",
        label_id: "nav.preset.solidworks",
        help: "Middle drag orbits, Ctrl+middle pans, Shift+middle zooms, right drag orbits",
        reverse_zoom: true,
        reverse_drag_zoom: false,
        // Picked here, the right button is left to the context menu and mouse gestures (#6492).
        middle_double_click: Some("fit"),
        right_drag_orbits: Some(false),
        bindings: &[
            bind(Middle, NavKeys::CTRL, Pan),
            bind(Middle, NavKeys::SHIFT, Zoom),
            bind(Middle, NavKeys::NONE, Orbit),
            bind(Right, NavKeys::NONE, Orbit),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    // Public Creo Parametric dynamic-viewing bindings; no product code or assets are used.
    // https://support.ptc.com/help/creo/creo_pma/r12/usascii/fundamentals/fundamentals/About_Dynamic_Viewing.html
    NavPreset {
        id: "creo",
        label_id: "nav.preset.creo",
        help: "Middle drag orbits, Shift+middle pans, Ctrl+middle drag vertically zooms (down to zoom in); scroll the wheel to zoom",
        reverse_zoom: false,
        reverse_drag_zoom: true,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[bind(Middle, NavKeys::CTRL, Zoom), bind(Middle, NavKeys::SHIFT, Pan), bind(Middle, NavKeys::NONE, Orbit)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    // CATIA V5's mouse (#14589): the middle button alone pans; holding left or right too turns the
    // view (the chords); letting that button go with the middle one still down zooms for the rest
    // of the drag (`chord_release`). A middle click centres the view on the point under the
    // pointer. From public descriptions of CATIA-compatible navigation; no product code or
    // assets are used.
    // https://support.ptc.com/help/wnc/r12.1.0.0/en/Windchill_Help_Center/common_thingview/Mouse_Navigation_Modes_CATIA.html
    NavPreset {
        id: "catia",
        label_id: "nav.preset.catia",
        help: "Middle drag pans; hold middle and hold left or right to orbit; press and release that side button with middle still held to zoom; Shift+middle orbits and Ctrl+middle zooms; middle double-click fits, a middle click centers the view",
        reverse_zoom: false,
        // CATIA zooms in by pushing the pointer away, which is the drag up this build already does.
        reverse_drag_zoom: false,
        middle_double_click: Some("fit"),
        right_drag_orbits: None,
        bindings: &[bind(Middle, NavKeys::SHIFT, Orbit), bind(Middle, NavKeys::CTRL, Zoom), bind(Middle, NavKeys::NONE, Pan)],
        chords: &[(Left, Orbit), (Right, Orbit)],
        chord_release: Some(Zoom),
        middle_click_centres: true,
    },
    NavPreset {
        id: "nx",
        label_id: "nav.preset.nx",
        // NX's CAD1 scheme drags middle to rotate, middle + left to zoom and middle + right to
        // pan (the chords, #22063); Shift and Ctrl with the middle drag do the same.
        help: "Middle drag orbits, middle + right drag or Shift+middle pans, middle + left drag or Ctrl+middle zooms; right drag leaves the camera",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: Some("fit"),
        right_drag_orbits: Some(false),
        bindings: &[bind(Middle, NavKeys::SHIFT, Pan), bind(Middle, NavKeys::CTRL, Zoom), bind(Middle, NavKeys::NONE, Orbit)],
        chords: &[(Right, Pan), (Left, Zoom)],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "inventor",
        label_id: "nav.preset.inventor",
        help: "Middle drag pans, Shift+middle orbits, Ctrl+middle zooms, right drag orbits",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[
            bind(Middle, NavKeys::SHIFT, Orbit),
            bind(Middle, NavKeys::CTRL, Zoom),
            bind(Middle, NavKeys::NONE, Pan),
            bind(Right, NavKeys::NONE, Orbit),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "alias",
        label_id: "nav.preset.alias",
        help: "Shift+Alt+left drag orbits, Shift+Alt+middle pans, Shift+Alt+right zooms; middle drag also pans and right drag orbits",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[
            bind(Left, NavKeys::SHIFT_ALT, Orbit),
            bind(Middle, NavKeys::SHIFT_ALT, Pan),
            bind(Right, NavKeys::SHIFT_ALT, Zoom),
            bind(Middle, NavKeys::CTRL, Zoom),
            bind(Middle, NavKeys::NONE, Pan),
            bind(Right, NavKeys::NONE, Orbit),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "maya",
        label_id: "nav.preset.maya",
        help: "Alt+left drag orbits, Alt+middle pans, Alt+right zooms; middle drag also pans",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[
            bind(Left, NavKeys::ALT, Orbit),
            bind(Middle, NavKeys::ALT, Pan),
            bind(Right, NavKeys::ALT, Zoom),
            bind(Middle, NavKeys::NONE, Pan),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "blender",
        label_id: "nav.preset.blender",
        help: "Middle drag orbits, Shift+middle pans, Ctrl+middle zooms; right drag leaves the camera alone",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[bind(Middle, NavKeys::SHIFT, Pan), bind(Middle, NavKeys::CTRL, Zoom), bind(Middle, NavKeys::NONE, Orbit)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: "tinkercad",
        label_id: "nav.preset.tinkercad",
        help: "Right drag orbits, middle or Shift+right drag pans",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[bind(Right, NavKeys::SHIFT, Pan), bind(Right, NavKeys::NONE, Orbit), bind(Middle, NavKeys::NONE, Pan)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: OPENSCAD_NAV,
        label_id: "nav.preset.openscad",
        help: "Left drag on empty space orbits, Shift+left drag box-selects, sketch geometry drags edit; right or middle drag pans, Shift+right or Shift+middle drag zooms",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[
            bind(Left, NavKeys::NONE, Orbit),
            bind(Right, NavKeys::SHIFT, Zoom),
            bind(Middle, NavKeys::SHIFT, Zoom),
            bind(Right, NavKeys::NONE, Pan),
            bind(Middle, NavKeys::NONE, Pan),
        ],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    // FreeCAD's default CAD navigation scheme: middle drags pan, and with the middle held the
    // left or right button orbits (the wiki's two rotate methods); the right button alone stays
    // for the context menu. https://wiki.freecad.org/Mouse_navigation
    NavPreset {
        id: "freecad",
        label_id: "nav.preset.freecad",
        help: "Middle drag pans, middle + left or middle + right drag orbits; right drag leaves the camera",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: Some(false),
        bindings: &[bind(Middle, NavKeys::NONE, Pan)],
        chords: &[(Left, Orbit), (Right, Orbit)],
        chord_release: None,
        middle_click_centres: false,
    },
    // FreeCAD's public Gesture navigation guide describes left drag to rotate, right drag to
    // pan, wheel zoom and a middle click to choose the rotation centre. In an edit mode, Alt
    // takes the left drag for rotation. No FreeCAD code or assets are used.
    // https://github.com/FreeCAD/FreeCAD-documentation/blob/main/wiki/Mouse_navigation.md
    NavPreset {
        id: FREECAD_GESTURE_NAV,
        label_id: "nav.preset.freecad_gesture",
        help: "Left drag orbits, right drag pans, left+right sideways drag tilts, wheel or two-finger scroll zooms; in a sketch hold Alt and left drag to orbit; middle click sets the rotation center",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[bind(Left, NavKeys::ALT, Orbit), bind(Left, NavKeys::NONE, Orbit), bind(Right, NavKeys::NONE, Pan)],
        chords: &[],
        chord_release: None,
        middle_click_centres: true,
    },
    NavPreset {
        id: "hfss",
        label_id: "nav.preset.hfss",
        help: "Alt+left drag pans, Shift+Alt+left zooms, Ctrl+left drag on empty space orbits",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        // Ctrl+left orbit is the drag from empty space every preset has: as a binding it would
        // also take a Ctrl+click on geometry, which adds to the selection.
        bindings: &[bind(Left, NavKeys::SHIFT_ALT, Zoom), bind(Left, NavKeys::ALT, Pan)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
    NavPreset {
        id: TOUCHPAD_NAV,
        label_id: "nav.touchpad.label",
        help: "Hold Shift and move the pointer to pan; hold Alt/Option and move it to orbit. No mouse button is needed. Vertical scroll zooms.",
        reverse_zoom: false,
        reverse_drag_zoom: false,
        middle_double_click: None,
        right_drag_orbits: None,
        bindings: &[bind(Middle, NavKeys::NONE, Pan), bind(Right, NavKeys::NONE, Orbit)],
        chords: &[],
        chord_release: None,
        middle_click_centres: false,
    },
];

impl NavPreset {
    /// Button-free motion has exact modifiers, unlike the additive drag bindings.
    pub fn motion_mode(&self, mods: Modifiers) -> Option<NavMode> {
        if self.id != TOUCHPAD_NAV || mods.ctrl || mods.command || mods.mac_cmd {
            return None;
        }
        match (mods.shift, mods.alt) {
            (true, false) => Some(Pan),
            (false, true) => Some(Orbit),
            _ => None,
        }
    }

    pub fn translated_label(&self) -> &str {
        solidcraft_ui_text::tr_by_id(self.label_id)
    }

    pub fn translated_help(&self) -> &str {
        match self.id {
            "catia" => solidcraft_ui_text::tr_by_id("nav.catia.help"),
            "creo" => solidcraft_ui_text::tr_by_id("nav.creo.help"),
            FREECAD_GESTURE_NAV => solidcraft_ui_text::tr_by_id("nav.freecad-gesture.help"),
            "right-drag-orbit" => solidcraft_ui_text::tr_by_id("nav.right-drag-orbit.help"),
            _ => solidcraft_ui_text::tr_label(self.help),
        }
    }
}

/// The preset with this id (the first, the default, for an unknown one).
pub fn nav_preset(id: &str) -> &'static NavPreset {
    NAV_PRESETS.iter().find(|p| p.id == id).unwrap_or(&NAV_PRESETS[0])
}

/// The gesture settings, kept with the preferences: whether the right-button ring is on and the
/// tool lists a studio has of its own. The app reads these; the gesture logic is the app's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseGestureSettings {
    /// Gestures are on (they also need the SolidWorks mouse mode).
    pub enabled: bool,
    /// A studio's own list of tool ids, clockwise from the top, by studio key. A studio without an
    /// entry uses its default tools.
    pub wheels: BTreeMap<String, Vec<String>>,
}

/// How the navigator figure of the view shows its axes or a custom body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigatorStyle {
    /// Also what a navigator this version doesn't know reads as (`lenient`).
    #[default]
    Axes,
    /// A body of the user's choice; the signed axes until one is chosen.
    Custom,
}

impl NavigatorStyle {
    pub const ALL: [Self; 2] = [Self::Axes, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Axes => "Signed axes",
            Self::Custom => "Custom",
        }
    }
}

/// How the custom view gizmo colours its body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigatorTexture {
    /// The navigator's colours.
    Themed,
    /// The body's own appearance, as the viewport shows it (the default). Also what a value this
    /// version doesn't know reads as (`lenient`).
    #[default]
    Modeled,
}

/// What an orbit turns around (Preferences: "Orbit around").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbitAround {
    /// The world origin: the view turns about it and keeps it still on screen.
    Origin,
    /// The view's centre: what Pan moves and Fit frames (the default, as it always was).
    #[default]
    ViewCentre,
    /// The model point under the cursor when the drag began.
    Cursor,
    /// The model point in the middle of the view when the turn began (over empty space, the
    /// middle of the bodies in view). The same point for the mouse, the trackpad and the 3D mouse,
    /// which has no pointer to aim with.
    Traced,
}

/// The sole modifier that turns vertical scroll into wheel-style zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackpadZoomModifier {
    Cmd,
    Alt,
    Ctrl,
    /// The default: scroll keeps its usual meaning until a key is chosen.
    #[default]
    Off,
}

impl TrackpadZoomModifier {
    pub const ALL: [Self; 4] = [Self::Cmd, Self::Alt, Self::Ctrl, Self::Off];

    pub fn modifiers(self) -> Option<Modifiers> {
        match self {
            Self::Cmd => Some(Modifiers::COMMAND),
            Self::Alt => Some(Modifiers::ALT),
            Self::Ctrl => Some(Modifiers::CTRL),
            Self::Off => None,
        }
    }

    /// The message id of the choice's label; `mac` names Cmd on macOS.
    pub fn label_id(self, mac: bool) -> &'static str {
        match self {
            Self::Cmd if mac => "prefs.trackpad_zoom_modifier.cmd",
            Self::Alt => "prefs.trackpad_zoom_modifier.alt",
            Self::Cmd | Self::Ctrl => "prefs.trackpad_zoom_modifier.ctrl",
            Self::Off => "prefs.trackpad_zoom_modifier.off",
        }
    }
}

/// What a middle-button double-click in the view does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiddleDoubleClick {
    /// Go Home (the iso view, framing what is shown).
    Home,
    /// Frame what is shown, keeping the orientation.
    Fit,
    Off,
}

impl MiddleDoubleClick {
    pub const ALL: [(MiddleDoubleClick, &'static str, &'static str); 3] =
        [(MiddleDoubleClick::Home, "home", "Home"), (MiddleDoubleClick::Fit, "fit", "Fit"), (MiddleDoubleClick::Off, "off", "Off")];

    /// The setting for `id` (Home for an unknown one).
    pub fn of_id(id: &str) -> MiddleDoubleClick {
        Self::parse(id).unwrap_or(MiddleDoubleClick::Home)
    }

    pub fn parse(id: &str) -> Option<MiddleDoubleClick> {
        Self::ALL.iter().find(|(_, i, _)| *i == id).map(|(m, _, _)| *m)
    }

    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(m, _, _)| *m == self).map_or("Home", |(_, _, l)| l)
    }
}

/// The key that turns a mouse orbit drag into the other orbit style (`free_orbit_key`), or, as
/// the Roll key (`roll_key`, #22691), makes it roll the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeOrbitKey {
    Off,
    Alt,
    Ctrl,
}

impl FreeOrbitKey {
    pub const ALL: &[(FreeOrbitKey, &str)] = &[(FreeOrbitKey::Off, "none"), (FreeOrbitKey::Alt, "alt"), (FreeOrbitKey::Ctrl, "ctrl")];

    /// The free-orbit key the settings hold (no key for an unknown one).
    pub fn of(settings: &NavigationSettings) -> FreeOrbitKey {
        Self::parse(&settings.free_orbit_key).unwrap_or(FreeOrbitKey::Off)
    }

    /// The Roll key the settings hold, from the same keys (no key for an unknown one).
    pub fn roll_of(settings: &NavigationSettings) -> FreeOrbitKey {
        Self::parse(&settings.roll_key).unwrap_or(FreeOrbitKey::Off)
    }

    pub fn parse(id: &str) -> Option<FreeOrbitKey> {
        Self::ALL.iter().find(|(_, i)| *i == id).map(|(k, _)| *k)
    }

    /// Whether this key is down in `mods` (Ctrl is Cmd on macOS). No key is never held.
    pub fn held(self, mods: Modifiers) -> bool {
        match self {
            FreeOrbitKey::Off => false,
            FreeOrbitKey::Alt => mods.alt,
            FreeOrbitKey::Ctrl => mods.ctrl || mods.command,
        }
    }

    /// `mods` with this key let go.
    pub fn released(self, mods: Modifiers) -> Modifiers {
        match self {
            FreeOrbitKey::Off => mods,
            FreeOrbitKey::Alt => Modifiers { alt: false, ..mods },
            FreeOrbitKey::Ctrl => Modifiers { ctrl: false, command: false, ..mods },
        }
    }
}

/// The keys the settings are stored under, in the order of the struct. A test keeps this list equal
/// to the struct's serialized keys.
pub const FIELDS: &[&str] = &[
    "nav",
    "nav_button_map",
    "arcball_orbit",
    "arcball_sensitivity",
    "free_orbit",
    "free_orbit_key",
    "roll_key",
    "free_orbit_upright",
    "right_drag_orbits",
    "nav_drag_keeps_mode",
    "orbit_cursor_wrap",
    "mark_orbit_point",
    "upright_orbit_unrolls",
    "navigator_style",
    "navigator_texture",
    "navigator_arrows",
    "navigator_home",
    "navigator_turn_around",
    "radial_context_menu",
    "quick_menu_after_selection",
    "mouse_gestures",
    "zoom_reverse",
    "catia_edge_roll",
    "freecad_edge_roll",
    "maya_horizontal_zoom",
    "prefer_option_drag_rotation",
    "orbit_around",
    "space_mouse_orbit_differs",
    "space_mouse_orbit_around",
    "orbit_around_selection",
    "orbit_keep_selection_centre",
    "orbit_cursor",
    "browser_arrow_keys",
    "zoom_to_cursor",
    "wheel_zoom_speed",
    "zoom_stop_at_model",
    "smooth_wheel_zoom",
    "keep_hover_while_navigating",
    "touchpad_auto_preset",
    "trackpad_pan",
    "trackpad_zoom_modifier",
    "pan_reverse_x",
    "pan_reverse_y",
    "orbit_reverse",
    "trackpad_twist_turns",
    "trackpad_twist_rolls",
    "look_at_anim",
    "look_at_speed",
    "middle_double_click",
    "navigator_fit",
    "invert_navigator_arrows",
    "invert_curved_roll_arrows",
    "home_fit_size",
];

/// The Navigation page's settings. Every field's default is the one a fresh install starts from,
/// and the page's Restore Defaults puts them all back. The saved preferences hold these fields at
/// the top level, as they always were, so a file saved before they moved here still loads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavigationSettings {
    /// Mouse mapping: a preset's id (`fusion`, `solidworks`, ...).
    pub nav: String,
    /// What dragging a mouse button does when the user has chosen it, by button (`left`, `middle`,
    /// `right`, `extra1`, `extra2`, `button6` to `button16`): `orbit`, `pan`, `zoom` or `none`,
    /// after any keys (`shift+`, `ctrl+`, `alt+`). A button that is absent follows the mouse
    /// mapping. Empty by default.
    pub nav_button_map: BTreeMap<String, String>,
    /// FreeCAD-style Rounded Arcball orbit: the sphere rolls when the pointer moves near a screen
    /// corner. Independent of the Turntable/Free choice and of the orbit keys.
    pub arcball_orbit: bool,
    /// Angle multiplier for Rounded Arcball, matching FreeCAD's default sensitivity of 2.
    pub arcball_sensitivity: f32,
    /// Opt in to rotation through both poles with roll, without the Shift axis-snap spring.
    pub free_orbit: bool,
    /// A key that, held when a mouse orbit drag starts, makes that drag the other orbit style:
    /// free where the orbit is turntable, turntable where `free_orbit` is on (#20917). `none`
    /// (default), `alt` or `ctrl`. A key the mouse mapping already needs for that orbit does nothing.
    pub free_orbit_key: String,
    /// A key that, held when a mouse orbit drag starts, makes that drag roll the view about the
    /// line of sight through the orbit point instead, like a dial (#22691). `none` (default), `alt`
    /// or `ctrl`; while it is the same key as `free_orbit_key`, that one wins.
    pub roll_key: String,
    /// With free orbit, mouse drags turn sideways about the world's up axis.
    pub free_orbit_upright: bool,
    /// Off: a right drag that the mouse mapping would orbit leaves the camera alone (#6492).
    pub right_drag_orbits: bool,
    /// A middle or right drag keeps the mode it started with until its button is released (#9557).
    pub nav_drag_keeps_mode: bool,
    /// An orbit drag that reaches the edge of the view wraps to the opposite edge and keeps turning.
    pub orbit_cursor_wrap: bool,
    /// While an orbit turns about a point, a faint ball marks it (#17474).
    pub mark_orbit_point: bool,
    /// The upright orbit stands a rolled view up as the pointer moves (#12458).
    pub upright_orbit_unrolls: bool,
    /// View orientation widget: the signed axes (default) or a custom body.
    pub navigator_style: NavigatorStyle,
    /// The custom view gizmo's colours: the theme's or the body's own.
    pub navigator_texture: NavigatorTexture,
    /// The custom view gizmo has the orbit and roll arrows around it.
    pub navigator_arrows: bool,
    /// The custom view gizmo has the Home button beside it.
    pub navigator_home: bool,
    /// Show the axes navigator's half-turn button; off restores the previous layout.
    pub navigator_turn_around: bool,
    /// Show the radial ring and enable hold/flick gestures for viewport context menus.
    pub radial_context_menu: bool,
    /// The quick menu also opens by itself shortly after a click in the viewport selects something (#5501).
    pub quick_menu_after_selection: bool,
    /// Mouse gestures: a ring of tools on the right button.
    pub mouse_gestures: MouseGestureSettings,
    /// The wheel zooms out when turned forward.
    pub zoom_reverse: bool,
    /// In a CATIA two-button drag, roll at the edge until the pointer enters the center circle.
    pub catia_edge_roll: bool,
    /// Roll at the edge during a two-button turn with the `freecad` mouse preset.
    pub freecad_edge_roll: bool,
    /// Maya Alt+right drag uses horizontal motion; off restores the former vertical zoom.
    pub maya_horizontal_zoom: bool,
    /// Lets an Option/Alt-drag rotate a free component or ink stroke. The mouse binding still
    /// applies when no rotation can start.
    pub prefer_option_drag_rotation: bool,
    /// What an orbit turns around: a drag's, a trackpad twist's, and the 3D mouse's unless it has
    /// its own (`space_mouse_orbit_differs`).
    pub orbit_around: OrbitAround,
    /// The 3D mouse turns about `space_mouse_orbit_around` instead of Orbit around. Off by
    /// default: the 3D mouse follows Orbit around, as the mouse does.
    pub space_mouse_orbit_differs: bool,
    /// What the 3D mouse turns around while `space_mouse_orbit_differs` is on.
    pub space_mouse_orbit_around: OrbitAround,
    /// While something is selected, a mouse orbit, a trackpad twist and the 3D mouse turn about the
    /// middle of the selection's box instead of the Orbit around point. Off by default: the
    /// selection does not move the orbit point, as before.
    pub orbit_around_selection: bool,
    /// With Orbit around the selection on, clearing the selection keeps the middle of the last
    /// selection as the orbit point until something else is selected. Off by default: with nothing
    /// selected the view turns about the Orbit around point.
    pub orbit_keep_selection_centre: bool,
    /// The cursor preference as releases before the origin option saved it (`true` = the point
    /// under the cursor). The migration folds it into `orbit_around`; this version writes `false`.
    pub orbit_cursor: bool,
    /// Arrow keys browse the document browser.
    pub browser_arrow_keys: bool,
    /// The wheel zooms toward the point under the cursor (off: toward the view's centre).
    pub zoom_to_cursor: bool,
    /// The wheel's zoom speed, 0.25 to 4.
    pub wheel_zoom_speed: f32,
    /// The wheel zoom stops at the model's extent.
    pub zoom_stop_at_model: bool,
    /// Smooth wheel zoom: off applies each wheel event immediately.
    pub smooth_wheel_zoom: bool,
    /// The hover highlight stays on while navigating.
    pub keep_hover_while_navigating: bool,
    /// A touchpad scroll or pinch borrows the Touchpad preset; a mouse wheel notch or middle press
    /// gives the chosen one back (#22442). Off by default: the preset never changes.
    pub touchpad_auto_preset: bool,
    /// Two-finger trackpad scroll pans.
    pub trackpad_pan: bool,
    /// The modifier that turns vertical scroll into zoom.
    pub trackpad_zoom_modifier: TrackpadZoomModifier,
    /// Horizontal two-finger scrolling and the thumb wheel pan the other way.
    pub pan_reverse_x: bool,
    /// Vertical two-finger scrolling pans the other way.
    pub pan_reverse_y: bool,
    /// Shift with two-finger scrolling orbits the other way.
    pub orbit_reverse: bool,
    /// A two-finger twist turns the view.
    pub trackpad_twist_turns: bool,
    /// With the twist on, it rolls the view about the line of sight through the Orbit around point
    /// instead of turning it about the up axis (#22691).
    pub trackpad_twist_rolls: bool,
    /// Animate view changes.
    pub look_at_anim: bool,
    /// The view animation's speed, 0.25 to 4.
    pub look_at_speed: f32,
    /// What a middle double-click in the view does: `home`, `fit` or `off`.
    pub middle_double_click: String,
    /// The navigator's fit to the view.
    pub navigator_fit: bool,
    /// Invert the navigator's arrows.
    pub invert_navigator_arrows: bool,
    /// Invert the curved roll arrows.
    pub invert_curved_roll_arrows: bool,
    /// The home view's size as a share of the view, 0.1 to 1.
    pub home_fit_size: f32,
}

impl Default for NavigationSettings {
    fn default() -> Self {
        Self {
            nav: "fusion".into(),
            nav_button_map: BTreeMap::new(),
            arcball_orbit: false,
            arcball_sensitivity: 2.0,
            free_orbit: false,
            free_orbit_key: "none".into(),
            roll_key: "none".into(),
            free_orbit_upright: false,
            right_drag_orbits: true,
            nav_drag_keeps_mode: true,
            orbit_cursor_wrap: true,
            mark_orbit_point: true,
            upright_orbit_unrolls: true,
            navigator_style: NavigatorStyle::default(),
            navigator_texture: NavigatorTexture::default(),
            navigator_arrows: true,
            navigator_home: true,
            navigator_turn_around: true,
            radial_context_menu: false,
            quick_menu_after_selection: false,
            mouse_gestures: MouseGestureSettings::default(),
            zoom_reverse: false,
            catia_edge_roll: false,
            freecad_edge_roll: false,
            maya_horizontal_zoom: true,
            prefer_option_drag_rotation: false,
            orbit_around: OrbitAround::default(),
            space_mouse_orbit_differs: false,
            space_mouse_orbit_around: OrbitAround::Traced,
            orbit_around_selection: false,
            orbit_keep_selection_centre: false,
            orbit_cursor: false,
            browser_arrow_keys: true,
            zoom_to_cursor: true,
            wheel_zoom_speed: 1.0,
            zoom_stop_at_model: false,
            smooth_wheel_zoom: true,
            keep_hover_while_navigating: true,
            touchpad_auto_preset: false,
            trackpad_pan: true,
            trackpad_zoom_modifier: TrackpadZoomModifier::default(),
            pan_reverse_x: false,
            pan_reverse_y: false,
            orbit_reverse: false,
            trackpad_twist_turns: false,
            trackpad_twist_rolls: false,
            look_at_anim: true,
            look_at_speed: 1.0,
            middle_double_click: "home".into(),
            navigator_fit: false,
            invert_navigator_arrows: false,
            invert_curved_roll_arrows: false,
            home_fit_size: 1.0,
        }
    }
}

impl NavigationSettings {
    /// Gestures are on and the mouse mapping allows them.
    pub fn gestures_active(&self) -> bool {
        self.mouse_gestures.enabled && self.nav == MOUSE_MODE
    }

    /// Picks `preset` the way the Preferences page does: its bindings, its wheel direction and,
    /// when the preset names them, middle double-click and "Right drag orbits".
    pub fn choose_preset(&mut self, preset: &NavPreset) {
        self.nav = preset.id.into();
        self.zoom_reverse = preset.reverse_zoom;
        if let Some(double_click) = preset.middle_double_click {
            self.middle_double_click = double_click.into();
        }
        if let Some(orbits) = preset.right_drag_orbits {
            self.right_drag_orbits = orbits;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_the_keys_the_settings_are_stored_under() {
        let value = serde_json::to_value(NavigationSettings::default()).unwrap();
        let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        let mut fields = FIELDS.to_vec();
        keys.sort_unstable();
        fields.sort_unstable();
        assert_eq!(keys, fields, "every stored key is listed in FIELDS, and only those");
    }
}
