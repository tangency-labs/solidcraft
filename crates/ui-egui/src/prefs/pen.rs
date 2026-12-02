//! Pen & Touch preferences, laid out like the 3D mouse page: what the pen in use has shown it can
//! do, the settings for it, and the touchscreen's. Features are named generically (barrel button,
//! eraser), never by device.
use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui_kit::settings_heading(ui, tr!(app, "prefs.structure.pen"), tr!(app, "prefs.structure.pen_note"));
        device(app, ui);
        reports(app, ui);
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
        // Some pens' second button turns the tip into an eraser, and the platform says so only on
        // contact: until then nothing tells it from a pen without one.
        if caps.pen && !caps.eraser {
            hint_under_controls(ui, tr!(app, "ui.pen_eraser_hint"), "pen_eraser_hint");
        }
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

/// What the pen and the fingers report, as the app reads them (a platform's own button numbering
/// may already be renamed by its reader): a diagnostic for testers, with no interpretation beyond
/// naming the source and splitting the button bits.
fn reports(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::input_sources::{Phase, Source};
    let reading = app.pointers.pen_reading();
    let none = solidcraft_ui_text::tr_label("None").to_string();
    let source = |s: Source| match s {
        Source::Pen => tr!(app, "ui.pen").to_string(),
        Source::Eraser => tr!(app, "ui.pen_eraser").to_string(),
        Source::Mouse => tr!(app, "ui.pen_report_mouse").to_string(),
        Source::Touch => tr!(app, "prefs.pen.touch").to_string(),
        Source::Unknown => tr!(app, "ui.pen_report_unknown").to_string(),
    };
    let pointer = app.pointers.latest().map_or_else(|| none.clone(), |(s, _)| source(s));
    let buttons = reading.map_or_else(|| none.clone(), |r| button_bits(r.buttons));
    let pressure = reading.and_then(|r| r.sample.pressure).map_or_else(
        || none.clone(),
        |p| if (p - 0.5).abs() < f32::EPSILON { format!("{p:.2}, {}", tr!(app, "ui.pen_report_maybe_default")) } else { format!("{p:.2}") },
    );
    let tilt = reading.map(|r| r.sample.tilt).and_then(|t| match (t.x, t.y, t.altitude, t.azimuth) {
        (Some(x), Some(y), _, _) => Some(format!("x {x:.0}°, y {y:.0}°")),
        (_, _, Some(alt), Some(az)) => Some(format!("{:.0}° / {:.0}°", alt.to_degrees(), az.to_degrees())),
        _ => None,
    });
    let twist = reading.and_then(|r| r.sample.twist).map(|t| format!("{t:.0}°"));
    let contact = reading.map_or_else(
        || none.clone(),
        |r| match r.phase {
            Phase::Leave | Phase::Cancel => tr!(app, "ui.pen_report_away").to_string(),
            _ if r.buttons & (1 | 32) != 0 => tr!(app, "ui.pen_report_touching").to_string(),
            _ => tr!(app, "ui.pen_report_hovering").to_string(),
        },
    );
    let fingers = app.pointers.fingers_down().to_string();
    let rows = [
        (tr!(app, "ui.3d_mouse_buttons"), buttons),
        (tr!(app, "ui.pen_report_pressure"), pressure),
        (tr!(app, "ui.pen_report_tilt"), tilt.unwrap_or_else(|| none.clone())),
        (tr!(app, "ui.twist"), twist.unwrap_or_else(|| none.clone())),
        (tr!(app, "ui.pen_report_contact"), contact),
    ];
    ui_kit::settings_section(ui, "pen_reports", tr!(app, "prefs.pen.reports"), |ui| {
        ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
            hint_under_controls(ui, tr!(app, "prefs.pen.reports_hint"), "pen_reports");
            ui_kit::row(ui, tr!(app, "ui.pen_report_pointer"), |ui| {
                ui_kit::text(ui, &pointer, ui_kit::Text::Inline);
            });
            ui_kit::row(ui, tr!(app, "ui.pen_report_fingers"), |ui| {
                ui_kit::text(ui, &fingers, ui_kit::Text::Inline);
            });
            ui_kit::text(ui, tr!(app, "ui.pen_report_last_sample"), ui_kit::Text::Heading("pen_last_sample"));
            for (label, value) in &rows {
                ui_kit::row(ui, label, |ui| {
                    ui_kit::text(ui, value, ui_kit::Text::Inline);
                });
            }
        });
    });
}

/// The platform's button bits as a number and the bits it is made of: `5 = 1 + 4`.
fn button_bits(buttons: u16) -> String {
    let bits: Vec<String> = (0..16).map(|i| 1u16 << i).filter(|b| buttons & b != 0).map(|b| b.to_string()).collect();
    if bits.len() > 1 { format!("{buttons} = {}", bits.join(" + ")) } else { buttons.to_string() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mouse_pointer_leaves_readings_under_last_pen_sample() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let mut pen = PointerEvent::new(Source::Pen, 3, Phase::Down, egui::pos2(10.0, 10.0), 0.0);
        pen.buttons = 3;
        pen.sample.pressure = Some(0.75);
        let mut frame = PointerFrame::default();
        frame.push(pen);
        app.pointers.begin_frame(frame, &[]);
        let mut frame = PointerFrame::default();
        frame.push(PointerEvent::new(Source::Mouse, 1, Phase::Move, egui::pos2(20.0, 20.0), 1.0));
        app.pointers.begin_frame(frame, &[]);

        let ctx = crate::fonts::test_context();
        let output = ctx.run_ui(Default::default(), |ui| super::reports(&mut app, ui));
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        let index = |text: &str| texts.iter().position(|drawn| drawn == text).unwrap_or_else(|| panic!("{text:?} missing from {texts:?}"));
        assert!(index("Last pointer") < index("Mouse"));
        assert!(index("Mouse") < index("Last pen sample"));
        assert!(index("Fingers down") < index("Last pen sample"));
        for text in ["Buttons", "3 = 1 + 2", "Pressure", "0.75", "Contact", "Touching"] {
            assert!(index("Last pen sample") < index(text), "{text} belongs to the retained pen sample");
        }
    }

    #[test]
    fn button_bits_name_each_bit() {
        assert_eq!(super::button_bits(0), "0");
        assert_eq!(super::button_bits(4), "4");
        assert_eq!(super::button_bits(5), "5 = 1 + 4");
        assert_eq!(super::button_bits(33), "33 = 1 + 32");
    }
}
