//! Pen & Touch preferences, laid out like the 3D mouse page: what the pen in use has shown it can
//! do, the settings for it, and the touchscreen's. Features are named generically (barrel button,
//! eraser), never by device.
use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui_kit::settings_heading(ui, tr!(app, "prefs.structure.pen"), tr!(app, "prefs.structure.pen_note"));
        device(app, ui);
        touch(app, ui);
    });
}

/// The pen's card: "Pen" with a badge for each feature it has reported since the app started, or
/// what to do to see them. Pencil mode, the pen's main switch, sits under it.
fn device(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let caps = app.pointers.pen_caps();
    ui_kit::settings_section(ui, "pen_device", tr!(app, "prefs.navigation.device"), |ui| {
        let card = ui_kit::settings_card(ui, |ui| {
            // Native wrapping labels use the initial row height as their first-line minimum.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), t.control_height),
                egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
                |ui| {
                    if caps.pen {
                        ui_kit::text(ui, tr!(app, "ui.pen"), ui_kit::Text::Inline);
                        ui_kit::settings_state_badge(ui, tr!(app, "ui.pen_in_use"), ui_kit::SettingsBadgeTone::Success);
                        for (has, name) in [
                            (caps.eraser, "ui.pen_eraser"),
                            (caps.barrel, "ui.pen_barrel_button"),
                            (caps.side, "ui.pen_side_button"),
                            (caps.hover, "ui.pen_hover"),
                        ] {
                            if has {
                                ui_kit::settings_state_badge(ui, app.tr_by_id(name), ui_kit::SettingsBadgeTone::Neutral);
                            }
                        }
                    } else {
                        // Only the web app reads pens yet (docs/input-sources.md): elsewhere the prompt could never complete.
                        let status = if cfg!(target_arch = "wasm32") { tr!(app, "ui.pen_none") } else { tr!(app, "ui.pen_not_read_here") };
                        let response = ui_kit::text(ui, status, ui_kit::Text::Report("pen_status", false));
                        crate::scenario::publish_target("prefs:pen_status", response.rect);
                    }
                },
            );
        });
        crate::scenario::publish_rect("prefs:pen_device_card", card.response.rect);
        // Only the web app reads pens yet (docs/input-sources.md).
        #[cfg(target_arch = "wasm32")]
        super::sketch::check(ui, "pencil_mode", "prefs.pencil_mode", Some("prefs.pencil_mode_tip"), &mut app.preferences.pencil_mode);
    });
}

/// Finger settings: moved here from Navigation with their stored keys and defaults unchanged.
fn touch(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_section(ui, "pen_touch", tr!(app, "prefs.pen.touch"), |ui| {
        let touch = setting::touchscreen_navigation(app, ui).backing_on_hover_text(tr!("nav.touchscreen.help"));
        crate::scenario::publish_target("prefs:touchscreen_navigation", touch.rect);
    });
}
