//! The Appearance page's shared settings as plain data, with their defaults: the theme and the
//! themes for day and night, the accent, colour vision, the interface scale and the interface
//! font. A host keeps them with its preferences; the page in [`crate::prefs_appearance_page`] draws
//! them, and [`apply_ui_scale`] and [`zoom_shortcuts`] put the scale into effect.
use serde::{Deserialize, Serialize};
use solidcraft_theme::ColorVision;
use std::ops::RangeInclusive;

/// The theme id that follows the operating system: the day theme while it is light, the night
/// theme while it is dark.
pub const SYSTEM_THEME: &str = "system";

/// The interface scale the page and the zoom shortcuts accept (1 = 100 %).
pub const UI_SCALE: RangeInclusive<f32> = 0.5..=2.5;

/// The scales offered as presets under the interface scale's slider.
pub const UI_SCALE_PRESETS: [f32; 6] = [0.75, 1.0, 1.1, 1.25, 1.5, 2.0];

/// What one press of a zoom shortcut (Ctrl/Cmd + or -) adds to or takes from the scale.
pub const UI_SCALE_STEP: f32 = 0.1;

/// The accent presets, as `#rrggbb`: blue, green, teal, purple, pink, red, orange and amber.
pub const ACCENTS: [&str; 8] = ["#3b82f6", "#22c55e", "#14b8a6", "#8b5cf6", "#ec4899", "#ef4444", "#f97316", "#eab308"];

/// The keys the settings are stored under, in the order of the struct. A test keeps this list equal
/// to the struct's serialized keys.
pub const FIELDS: &[&str] = &["accent", "color_vision", "theme", "theme_day", "theme_night", "ui_font", "ui_scale"];

/// The Appearance page's shared settings. Every field's default is the one a fresh install starts
/// from, and the page's Restore Defaults puts them all back. SolidCraft's saved preferences hold
/// these fields at the top level under the same keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    /// An accent colour (`#rrggbb`) over a theme that accepts one; empty (the default): the theme's.
    pub accent: String,
    /// Colour vision mode (#778): `off`, `protan`, `deutan` or `tritan`.
    pub color_vision: ColorVision,
    /// `dark`, `light` or [`SYSTEM_THEME`] (follow the operating system), or a theme file's id.
    pub theme: String,
    /// The theme used while the operating system is light; an unknown id reads as `light`.
    pub theme_day: String,
    /// The theme used while the operating system is dark; an unknown id reads as `dark`.
    pub theme_night: String,
    /// Interface font: an installed font family (or a font file), or empty for the built-in one.
    pub ui_font: String,
    /// Interface scale (1 = 100 %), within [`UI_SCALE`].
    pub ui_scale: f32,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            accent: String::new(),
            color_vision: ColorVision::Off,
            theme: "dark".into(),
            theme_day: "light".into(),
            theme_night: "dark".into(),
            ui_font: String::new(),
            ui_scale: 1.0,
        }
    }
}

impl AppearanceSettings {
    /// The theme follows the operating system (Day and Night).
    pub fn follows_system(&self) -> bool {
        self.theme == SYSTEM_THEME
    }

    /// The day (`night` false) or night theme's id; `known` says which other ids are themes.
    pub fn slot(&self, night: bool, known: impl Fn(&str) -> bool) -> &str {
        theme_slot(&self.theme_day, &self.theme_night, night, known)
    }

    /// The id of the theme in use while the operating system is dark (`system_dark`) or light.
    pub fn active_theme(&self, system_dark: bool, known: impl Fn(&str) -> bool) -> &str {
        active_theme(&self.theme, &self.theme_day, &self.theme_night, system_dark, known)
    }

    /// The accent asked for, if it reads as a colour; `None` keeps the theme's.
    pub fn accent_colour(&self) -> Option<egui::Color32> {
        solidcraft_theme::parse_accent(&self.accent)
    }

    /// Takes into `self` each field `edited` has changed from `before`, keeping the others as they
    /// are: what the page writes back after a frame, so a value the host changed in the meantime
    /// (in one of its own rows) is not undone.
    pub fn take_changes(&mut self, before: &Self, edited: &Self) {
        if edited.accent != before.accent {
            self.accent.clone_from(&edited.accent);
        }
        if edited.color_vision != before.color_vision {
            self.color_vision = edited.color_vision;
        }
        if edited.theme != before.theme {
            self.theme.clone_from(&edited.theme);
        }
        if edited.theme_day != before.theme_day {
            self.theme_day.clone_from(&edited.theme_day);
        }
        if edited.theme_night != before.theme_night {
            self.theme_night.clone_from(&edited.theme_night);
        }
        if edited.ui_font != before.ui_font {
            self.ui_font.clone_from(&edited.ui_font);
        }
        if edited.ui_scale != before.ui_scale {
            self.ui_scale = edited.ui_scale;
        }
    }
}

/// The day (`night` false) or night theme's id: `light` and `dark`, and an id `known` accepts, as
/// they are; any other (a hand-edited or removed theme) the base of its slot. Never
/// [`SYSTEM_THEME`], even when `known` accepts it, so following the system cannot follow itself.
pub fn theme_slot<'a>(day: &'a str, night_theme: &'a str, night: bool, known: impl Fn(&str) -> bool) -> &'a str {
    let (id, fallback) = if night { (night_theme, "dark") } else { (day, "light") };
    if matches!(id, "light" | "dark") || (id != SYSTEM_THEME && known(id)) { id } else { fallback }
}

/// The id of the theme in use: `theme`, or while it follows the system the day or night theme
/// ([`theme_slot`]) for the operating system's `system_dark`.
pub fn active_theme<'a>(theme: &'a str, day: &'a str, night_theme: &'a str, system_dark: bool, known: impl Fn(&str) -> bool) -> &'a str {
    if theme == SYSTEM_THEME { theme_slot(day, night_theme, system_dark, known) } else { theme }
}

/// Puts the interface scale into effect as the context's zoom factor. Not while the pointer is
/// held: scaling under a dragged slider moves it and feeds a different value back into it, so the
/// change waits for the drag to end. An unusable scale changes nothing.
pub fn apply_ui_scale(ctx: &egui::Context, ui_scale: f32) {
    let z = ui_scale.clamp(*UI_SCALE.start(), *UI_SCALE.end());
    if z.is_finite() && !ctx.input(|i| i.pointer.any_down()) && (ctx.zoom_factor() - z).abs() > 1e-3 {
        ctx.set_zoom_factor(z);
    }
}

/// The desktop zoom shortcuts (Ctrl/Cmd +, - and 0), taken from the input into `ui_scale`. egui's
/// own handling at the end of a frame changes only its context, which the saved scale would undo on
/// the next frame. Nothing is taken while the context does not zoom with the keyboard.
pub fn zoom_shortcuts(ctx: &egui::Context, ui_scale: &mut f32) {
    use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
    if !ctx.options(|o| o.zoom_with_keyboard) {
        return;
    }
    if ctx.input_mut(|i| i.consume_shortcut(&ZOOM_RESET)) {
        *ui_scale = 1.0;
    } else {
        let zoom_in = ctx.input_mut(|i| i.consume_shortcut(&ZOOM_IN) || i.consume_shortcut(&ZOOM_IN_SECONDARY));
        let zoom_out = ctx.input_mut(|i| i.consume_shortcut(&ZOOM_OUT));
        if zoom_in != zoom_out {
            *ui_scale = (*ui_scale + if zoom_in { UI_SCALE_STEP } else { -UI_SCALE_STEP }).clamp(*UI_SCALE.start(), *UI_SCALE.end());
        }
    }
}
