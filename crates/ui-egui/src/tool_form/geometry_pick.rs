//! One field for geometry picked in the viewport, including the optional chain and item list.
use crate::ui_kit::{self as kit, BackingTooltipExt as _};
use solidcraft_ui_intent::form::{GeometryPick, PickColour, PickOutcome, PickTone};

/// The same accessible selection status for ordinary and inline geometry pickers.
pub(super) fn selection_chip(ui: &mut egui::Ui, label: &str, text: &str, state: kit::Selection, enabled: bool) -> egui::Response {
    let chip = ui.add_enabled_ui(enabled, |ui| kit::selection_field(ui, text, state)).inner;
    chip.widget_info(|| {
        let name = if label.is_empty() { text } else { solidcraft_ui_text::tr_label(label) };
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && enabled, name);
        info.current_text_value = Some(text.to_owned());
        info
    });
    chip
}

/// Whether a pick field's clear button was clicked. It goes with the picks, so when Enter or Space
/// clicked it the keyboard moves to the field itself: with no field holding it, the same Enter would
/// also press the window's OK.
pub(super) fn cleared(clear: &egui::Response, chip: &egui::Response) -> bool {
    if clear.clicked() && clear.has_focus() {
        chip.request_focus();
    }
    clear.clicked()
}

/// The theme's colour for a box's picks in the view, and for the strip beside the box.
pub(crate) fn pick_colour(colour: PickColour) -> egui::Color32 {
    let t = solidcraft_theme::Tokens::get();
    match colour {
        PickColour::Selection => t.sel_face,
        PickColour::FirstAxis => t.principal_axis_1,
        PickColour::ThirdAxis => t.principal_axis_3,
    }
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, pick: &GeometryPick<'_>, out: &mut PickOutcome) {
    let t = solidcraft_theme::Tokens::get();
    out.shown = true;
    // the box's colour: a strip down the left of its chip and of each of its rows
    let strip = |ui: &egui::Ui, rect: egui::Rect| {
        if let Some(colour) = pick.colour {
            let at = egui::Rect::from_min_size(rect.min, egui::vec2(t.space_4, rect.height()));
            ui.painter().rect_filled(at, 0.0, pick_colour(colour));
        }
    };
    // (the row lays the box out itself: a `horizontal` in it starts as high as a dense form's small
    // controls, and hung the box too low, its bottom edge cut off by the row)
    kit::row(ui, pick.label, |ui| {
        let chip = selection_chip(ui, pick.label, pick.prompt, kit::Selection { active: pick.active, filled: pick.filled }, pick.available)
            .backing_on_hover_text(pick.help);
        let chip_rect = chip.rect;
        strip(ui, chip_rect);
        out.activate = chip.clicked();
        out.chip_hovered = chip.hovered();
        if pick.clearable {
            let square = egui::Vec2::splat(t.space_24);
            let rect = egui::Rect::from_center_size(egui::pos2(chip_rect.right() - square.x / 2.0, chip_rect.center().y), square);
            let clear = kit::icon_button_at(ui, rect, "close", "Clear the selection");
            crate::scenario::publish_handle(&format!("dialog:clear:{}", pick.label), clear.rect.center());
            out.clear = cleared(&clear, &chip);
            if let Some(open) = pick.expanded {
                let at = rect.translate(egui::vec2(-square.x, 0.0));
                let tip = if open { tr!("ui.picked_items_hide") } else { tr!("ui.picked_items_show") };
                let toggle = kit::disclosure_button_at(ui, at, open, tip);
                crate::scenario::publish_handle(&format!("dialog:list_toggle:{}", pick.label), toggle.rect.center());
                out.toggle = toggle.clicked();
            }
            // A pointer click leaves neither button nor field the keyboard.
            out.by_keyboard = (out.activate || out.clear) && chip.has_focus();
        }
    });
    if let Some(before) = pick.chain {
        let mut ticked = before;
        kit::row(ui, "", |ui| kit::checkbox_grid(ui, &mut [("Tangent Chain", &mut ticked)], 1));
        if ticked != before {
            out.chain = Some(ticked);
        }
    }
    if let Some(list) = &pick.listed {
        // A row takes its height and the item spacing twice: after itself and after its ✕'s own
        // scope (`kit::list_row`). The scroll area is told so, or it places and counts rows short.
        let spacing = ui.spacing().item_spacing.y;
        let row_height = kit::row_height() + spacing;
        let step = row_height + spacing;
        // Ten rows (or the list's own number) before it scrolls, and half the next to show that it does.
        let most = f32::from(list.rows.unwrap_or(10)) + 0.5;
        // Low in a long form no room is left under it: it shows four rows there too, and the form scrolls.
        let least = most.min(4.5);
        // The rows stand clear of their colour strip.
        let clear = if pick.colour.is_some() { t.space_8 } else { 0.0 };
        let mut margin = ui.spacing().scroll.content_margin;
        margin.left = margin.left.saturating_add(clear as i8);
        let area = egui::ScrollArea::vertical().id_salt(id).content_margin(margin).min_scrolled_height(step * least).max_height(step * most);
        area.show_rows(ui, row_height, list.count, |ui, visible| {
            solidcraft_ui_registry::publish_rect(&format!("dialog:list_view:{}", pick.label), ui.clip_rect());
            // The row lit from the view is scrolled into sight (a row in sight stays put).
            if let Some(lit) = list.lit {
                let top = ui.max_rect().top() + (lit as f32 - visible.start as f32) * step;
                let rect = egui::Rect::from_min_size(egui::pos2(ui.max_rect().left(), top), egui::vec2(1.0, kit::row_height()));
                ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
            }
            for index in visible {
                let key = format!("{}:{index}", pick.label);
                // A saved pick that finds nothing any more reads in the error colour (#26245),
                // and rows carrying warning/error tones (such as suppressed or missing picks) use
                // their corresponding theme ink. A warning colour that doesn't read on the row, lit or
                // not, gives way to an ink that does (#40795): Light's orange is 2.47:1 on white. The
                // row's words still say what is wrong.
                let tone = if index < list.missing { PickTone::Error } else { list.tone.map_or(PickTone::Normal, |tone| tone(index)) };
                let ground = if list.lit == Some(index) { solidcraft_theme::composite(t.hover, t.dialog_body) } else { t.dialog_body };
                let ink = match tone {
                    PickTone::Normal => t.form_ink,
                    PickTone::Warning => kit::ink_on(&t, ground, t.warning, 4.5),
                    PickTone::Error => t.form_error,
                };
                let background = ui.painter().add(egui::Shape::Noop);
                // A row with a turn of its own (a Frame Member's path line, an Endplate Connector's end) shows it, and how to turn it.
                let row = match list.turn.and_then(|turn| turn(index)) {
                    Some(degrees) => {
                        let (row, turned) = kit::list_row_turned(ui, &key, &(list.label)(index), ink, degrees, list.flip);
                        if let Some(degrees) = turned {
                            out.turned = Some((index, degrees));
                        }
                        row
                    }
                    None => match list.detail.and_then(|detail| detail(index)) {
                        Some(detail) => kit::list_row_with_detail(ui, &key, &(list.label)(index), &detail, ink),
                        None => kit::list_row_inked(ui, &key, &(list.label)(index), ink),
                    },
                };
                strip(ui, row.rect.translate(egui::vec2(-clear, 0.0)));
                if list.lit == Some(index) {
                    ui.painter().set(background, egui::Shape::rect_filled(row.rect, t.radius_sm, t.hover));
                    solidcraft_ui_registry::publish_rect(&format!("dialog:lit:{key}"), row.rect);
                }
                if row.hovered() {
                    out.hovered = Some(index);
                }
                if row.clicked() {
                    out.removed = Some(index);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_theme::{Tokens, composite, contrast_ratio};

    /// #40795: a row with a warning reads in every look, at rest and lit from the view, at 4.5:1 or
    /// as well as the theme's own inks do. It keeps the warning colour where that reads.
    #[test]
    fn a_warning_row_reads_in_every_look() {
        crate::test_support::host_data();
        let own = json!({"format": "solidcraft-theme/1", "name": "Own", "base": "light", "colors": {"warning": "#ffe680"}});
        let own = crate::theme_files::from_value(&own).unwrap();
        let mut looks = vec![("Dark".to_owned(), Tokens::dark()), ("Light".to_owned(), Tokens::light())];
        looks.extend(crate::theme_files::builtin().iter().chain([&own]).map(|theme| (theme.id.clone(), crate::theme_files::resolve(theme))));
        let h = crate::scenario::Harness::new();
        let mut failures = Vec::new();
        let mut kept = 0;
        let label = |index: usize| format!("Warned {index}");
        let tone = |_: usize| PickTone::Warning;
        for (name, t) in &looks {
            let _look = solidcraft_theme::scoped_tokens(*t);
            let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut outcome = PickOutcome::default();
                let pick = GeometryPick {
                    label: "Objects",
                    prompt: "Selected",
                    help: "",
                    active: true,
                    filled: true,
                    available: true,
                    clearable: true,
                    expanded: Some(true),
                    chain: None,
                    listed: Some(solidcraft_ui_intent::form::PickList {
                        count: 2,
                        label: &label,
                        detail: None,
                        tone: Some(&tone),
                        missing: 0,
                        lit: Some(1),
                        turn: None,
                        rows: None,
                    }),
                    colour: None,
                };
                show(ui, "test_pick", &pick, &mut outcome);
            });
            output.textures_delta.clear();
            for (row, ground) in [("Warned 0", t.dialog_body), ("Warned 1", composite(t.hover, t.dialog_body))] {
                let mut inks = Vec::new();
                for clipped in &output.shapes {
                    kit::test_support::each_shape(&clipped.shape, &mut |shape| {
                        if let egui::Shape::Text(text) = shape
                            && text.galley.text() == row
                        {
                            inks.push(text.galley.job.sections[0].format.color);
                        }
                    });
                }
                let &[ink] = inks.as_slice() else { panic!("{name}: {row} is drawn once: {inks:?}") };
                let reads = |ink| contrast_ratio(ink, ground);
                let floor = reads(t.form_ink).max(reads(t.selected_ink)).min(4.5);
                if reads(ink) < floor {
                    failures.push(format!("{name}: {row} {:.2}:1 (floor {floor:.2})", reads(ink)));
                }
                if reads(t.warning) >= 4.5 {
                    assert_eq!(ink, t.warning, "{name}: {row} keeps the warning colour");
                    kept += 1;
                }
            }
        }
        assert!(failures.is_empty(), "warning rows that don't read:\n{}", failures.join("\n"));
        assert!(kept > 0, "some looks show the warning colour");
    }
}
