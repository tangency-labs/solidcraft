//! Appearance's theme browser: the kit's ([`ui_kit::prefs_appearance_themes`]), drawn over
//! SolidCraft's preferences through its `AppearanceHost`. Only the Day/Night assignments are saved
//! preferences. These are the browser's rules on SolidCraft's preferences, by the names the rest of
//! Preferences and its tests use.
use super::*;
use ui_kit::prefs_appearance_themes as themes;

#[cfg(test)]
pub(super) use themes::{Classification, ThemePickerState as State, theme_traits};

/// No recursion through `system`, even for hand-edited or removed theme ids (the kit's rule).
pub(super) fn slot_id(p: &Prefs, night: bool) -> &str {
    ui_kit::prefs_appearance::theme_slot(&p.theme_day, &p.theme_night, night, |id| crate::theme_files::find(id, &p.custom_themes).is_some())
}

pub(super) fn active_id(p: &Prefs, system_dark: bool) -> &str {
    ui_kit::prefs_appearance::active_theme(&p.theme, &p.theme_day, &p.theme_night, system_dark, |id| {
        crate::theme_files::find(id, &p.custom_themes).is_some()
    })
}

#[cfg(test)]
pub(super) fn entries(app: &SolveApp) -> Vec<themes::ThemeEntry> {
    themes::theme_entries(app)
}

#[cfg(test)]
pub(super) fn switch_mode(app: &mut SolveApp, follow: bool, dark: bool) {
    themes::switch_mode(app, follow, dark);
}

pub(super) fn choose(app: &mut SolveApp, night: bool, id: &str) {
    themes::choose(app, night, id);
}
