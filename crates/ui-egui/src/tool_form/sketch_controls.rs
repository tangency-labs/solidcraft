//! Compound form fields used by sketching and placement tools. Each control
//! describes its data and the renderer supplies its interactions and geometry.

/// The symbol of a horizontal alignment (0 left, 1 centre, 2 right): three lines of a paragraph set that way.
fn paragraph_glyph(p: &egui::Painter, r: egui::Rect, align: usize, ink: egui::Color32) {
    let t = solidcraft_theme::Tokens::get();
    let width = r.width().min(t.space_16 + t.space_2);
    let stroke = egui::Stroke::new(1.5, ink);
    for (row, share) in [1.0_f32, 0.6, 0.8].into_iter().enumerate() {
        let length = width * share;
        let left = match align {
            0 => r.center().x - width / 2.0,
            1 => r.center().x - length / 2.0,
            _ => r.center().x + width / 2.0 - length,
        };
        p.hline(left..=left + length, r.center().y + (row as f32 - 1.0) * t.space_4, stroke);
    }
}

/// A table of grouped results that fold, whose rows are clicked ([`Control::PickedResults`]): a click
/// is written to `picked` as the row's group and place in it, and the `selected` row is drawn so.
fn picked_results(
    ui: &mut egui::Ui,
    id: &str,
    [first, second]: [&str; 2],
    groups: Vec<solidcraft_ui_intent::form::ResultGroup>,
    selected: Option<(usize, usize)>,
    picked: &mut Option<(usize, usize)>,
) {
    use solidcraft_ui_intent::form::ResultSeverity;
    let t = solidcraft_theme::Tokens::get();
    // A picked row's name is a place on a body; what was found there is the longer text.
    let columns = [ui_kit::Column::new(first, 1.0).flex(), ui_kit::Column::new(second, 1.7).flex()];
    ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (g, group) in groups.into_iter().enumerate() {
            let fold = ui.make_persistent_id((id, &group.key));
            let mut open = ui.data(|data| data.get_temp(fold)).unwrap_or(true);
            table.group(ui, &group.key, &group.label, group.rows.len(), &mut open);
            ui.data_mut(|data| data.insert_temp(fold, open));
            if !open {
                continue;
            }
            let ink = match group.severity {
                ResultSeverity::Normal => t.text,
                ResultSeverity::Warning => t.warning,
                ResultSeverity::Error => t.error,
            };
            for (i, row) in group.rows.into_iter().enumerate() {
                // Two rows may read the same: their place tells them apart.
                let key = format!("{}:{i}", group.key);
                // The text cells take the click over the row, so each counts.
                let mut clicked = false;
                let response = table.row(ui, &key, selected == Some((g, i)), |cells| {
                    let label = cells.cell(|ui| ui_kit::text(ui, &row.label, ui_kit::Text::Cell));
                    let value = cells
                        .cell(|ui| ui.add(egui::Label::new(egui::RichText::new(&row.value).color(ink)).truncate()).backing_on_hover_text(&row.help));
                    clicked = label.clicked() || value.clicked();
                    crate::scenario::publish_rect(&format!("dialog:label:{}", row.label), label.rect);
                    crate::scenario::publish_rect(&format!("dialog:control:{}", row.label), value.rect);
                });
                crate::scenario::publish_target(&format!("dialog:row:{key}"), response.rect);
                if clicked || response.clicked() {
                    *picked = Some((g, i));
                }
            }
        }
    });
}

/// The symbol of a vertical alignment: "Ag" with an accent line where the text's anchor is, at the
/// capitals' tops, halfway down them, on the baseline or under the g's tail.
fn vertical_glyph(p: &egui::Painter, r: egui::Rect, align: usize, ink: egui::Color32) {
    let t = solidcraft_theme::Tokens::get();
    let size = t.font_label;
    let galley = p.layout_no_wrap("Ag".to_owned(), crate::ui_kit::type_face::semibold(size), ink);
    let at = r.center() - galley.size() / 2.0;
    // The baseline: where the first row's glyphs stand, else an estimate from the font size.
    let baseline = galley.rows.first().and_then(|row| row.row.glyphs.first().map(|g| row.pos.y + g.pos.y)).unwrap_or(galley.size().y * 0.8);
    let base = at.y + baseline;
    let cap = size * 0.72;
    let y = match align {
        1 => base - cap,
        2 => base - cap / 2.0,
        0 => base,
        _ => base + size * 0.24,
    };
    let half = (galley.size().x / 2.0 + t.space_3).min(r.width() / 2.0);
    p.galley(at, galley, ink);
    p.hline(r.center().x - half..=r.center().x + half, y, egui::Stroke::new(1.5, t.accent));
}
use super::Control;
use crate::ui_kit::{self, BackingTooltipExt as _};

pub(super) fn show(ui: &mut egui::Ui, id: &str, control: Control<'_>, scoped: Option<&str>) -> bool {
    match control {
        Control::Actions { buttons } => {
            ui.horizontal_wrapped(|ui| {
                for (index, (target, label, enabled, clicked)) in buttons.into_iter().enumerate() {
                    // The button is drawn in a scope of its own, which takes what is left of the
                    // row and cuts the label to it: start the next row here when it doesn't fit
                    // (#37664).
                    if index > 0 && ui_kit::ContentWidth::button(ui, label) > ui.available_size_before_wrap().x {
                        ui.end_row();
                    }
                    let response = ui_kit::button(ui, label, ui_kit::Button::Enabled(enabled));
                    crate::scenario::publish_target(target, response.rect);
                    *clicked = response.clicked();
                }
            });
        }
        Control::Playback { playing, action } => {
            use solidcraft_ui_intent::form::Transport::*;
            let toggle = if playing { (Stop, "Stop") } else { (Play, "Play") };
            ui.horizontal_wrapped(|ui| {
                for (what, label) in [(Start, "To the start"), (Back, "Step back"), toggle, (Forward, "Step on"), (End, "To the end")] {
                    if super::motion_controls::transport(ui, what, label).clicked() {
                        *action = Some(what);
                    }
                }
            });
        }
        Control::TimeSlider { label, value, last, changed, dragged } => {
            let r = ui_kit::row(ui, label, |ui| {
                ui_kit::slider(ui, value, 0.0..=f64::from(last), ui_kit::Slider { show_value: false, integer: true, ..Default::default() })
            });
            *changed = super::adapter::changed(ui.ctx(), id) || r.changed();
            *dragged = r.dragged();
        }
        Control::Keyframes { label, keys, last, now } => {
            ui_kit::row(ui, label, |ui| super::motion_controls::key_strip(ui, &keys, last, now, &solidcraft_theme::Tokens::get()));
        }
        Control::Plot { xs, ys, unit, last, now, bands, seek } => {
            *seek = super::motion_controls::chart(ui, xs, ys, unit, last, now, bands, &solidcraft_theme::Tokens::get());
        }
        Control::SymbolChoices { label, choices, selected, picked } => {
            let t = solidcraft_theme::Tokens::get();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(t.space_4, t.space_4);
                for (i, option) in choices.into_iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(t.control_height), egui::Sense::click());
                    crate::scenario::publish_handle(&option.key, rect.center());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *selected == i, format!("{label}: {}", option.label))
                    });
                    if response.hovered() {
                        ui.painter().rect_filled(rect, t.radius_sm, t.hover);
                    }
                    let color = if i == *selected { t.accent } else { t.text };
                    let half = rect.width() * 0.38;
                    let place = |p: [f32; 2]| rect.center() + egui::vec2(p[0], -p[1]) * half;
                    for line in option.lines {
                        ui.painter().add(egui::Shape::line(line.into_iter().map(place).collect(), egui::Stroke::new(1.5, color)));
                    }
                    for (at, r) in option.dots {
                        ui.painter().circle_filled(place(at), r * half, color);
                    }
                    if response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(option.help).clicked() {
                        *selected = i;
                        *picked = true;
                    }
                }
            });
        }
        Control::PickedResults { id, answer, columns, groups, selected, clicked } => {
            ui.push_id(answer, |ui| picked_results(ui, id, columns, groups, selected, clicked));
        }
        Control::Results { id, columns: [first, second], groups, mut picked, mut reveal } => {
            use solidcraft_ui_intent::form::ResultSeverity;
            let t = solidcraft_theme::Tokens::get();
            let columns = [ui_kit::Column::new(first, 1.5).flex(), ui_kit::Column::new(second, 1.0).flex()];
            // Whether the row picked was drawn: not in a closed group.
            let mut met = false;
            ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
                for group in groups {
                    let fold = ui.make_persistent_id((id, &group.key));
                    let mut open = ui.data(|data| data.get_temp(fold)).unwrap_or(!group.folded);
                    table.group(ui, &group.key, &group.label, group.rows.len(), &mut open);
                    ui.data_mut(|data| data.insert_temp(fold, open));
                    if !open {
                        continue;
                    }
                    let ink = |severity| match severity {
                        ResultSeverity::Normal => t.text,
                        ResultSeverity::Warning => t.warning,
                        ResultSeverity::Error => t.error,
                    };
                    for row in group.rows {
                        // Two rows of a group can have one label, as two deleted bodies had one name.
                        let place = row.pick.map(|at| format!("{at}:")).unwrap_or_default();
                        let key = format!("{}:{place}{}", group.key, row.label);
                        let selected = row.pick.is_some() && picked.as_deref().is_some_and(|p| *p == row.pick);
                        let value_ink = ink(row.severity.unwrap_or(group.severity));
                        // The text of a cell can be marked, so it takes the click itself.
                        let mut clicked = false;
                        let response = table.row_visible(ui, &key, selected, false, |cells| {
                            let label = cells.cell(|ui| ui_kit::text(ui, &row.label, ui_kit::Text::Cell));
                            let value = cells.cell(|ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&row.value).color(value_ink)).truncate()).backing_on_hover_text(&row.help)
                            });
                            clicked |= label.clicked() || value.clicked();
                            crate::scenario::publish_rect(&format!("dialog:label:{}", row.label), label.rect);
                            crate::scenario::publish_rect(&format!("dialog:control:{}", row.label), value.rect);
                        });
                        crate::scenario::publish_target(&format!("dialog:row:{}", row.label), response.rect);
                        clicked |= response.clicked();
                        let mut lines = response.rect;
                        if let Some(note) = &row.note {
                            let line = table.note(ui, &format!("{key}:note"), selected, |cells| {
                                let text = egui::Label::new(egui::RichText::new(note).color(t.form_dim)).truncate();
                                clicked |= cells.span(|ui| ui.add(text).backing_on_hover_text(note)).clicked();
                            });
                            clicked |= line.clicked();
                            lines = lines.union(line.rect);
                        }
                        met |= selected;
                        // Until it is seen, not once: the first pass can be laid out in a card that is
                        // not as high yet. With the line under it, where the list is high enough.
                        if selected && let Some(reveal) = reveal.as_deref_mut().filter(|reveal| **reveal) {
                            let view = ui.clip_rect();
                            let seen = if lines.height() <= view.height() {
                                let view = view.expand(1.0).y_range();
                                view.contains(lines.top()) && view.contains(lines.bottom())
                            } else {
                                view.contains(response.rect.center())
                            };
                            if seen {
                                *reveal = false;
                            } else {
                                table.reveal_row(lines);
                            }
                        }
                        if clicked && let (Some(_), Some(picked)) = (row.pick, picked.as_deref_mut()) {
                            *picked = row.pick;
                        }
                    }
                }
            });
            // Nothing to scroll to, and not later either, when that group is opened.
            if let Some(reveal) = reveal.filter(|_| !met) {
                *reveal = false;
            }
        }
        Control::FocusedExpression { id, label, value, select_all } => {
            return ui_kit::row(ui, label, |ui| {
                let editor = egui::Id::unique(id);
                let response = ui_kit::cell_editor(ui, editor, value, "", false);
                crate::params_dialog::complete(ui, &response, value);
                if std::mem::take(select_all) {
                    response.request_focus();
                    let mut state = egui::TextEdit::load_state(ui.ctx(), editor).unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(value.chars().count()),
                    )));
                    state.store(ui.ctx(), editor);
                }
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
            });
        }
        Control::Slider { label, value, range, logarithmic, format, changed } => {
            ui_kit::row(ui, label, |ui| {
                let response = ui_kit::slider(ui, value, range, ui_kit::Slider { format, logarithmic, ..Default::default() });
                crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                *changed = super::adapter::changed(ui.ctx(), id) || response.changed();
            });
        }
        Control::Scrub { value, range, target, changed } => {
            let response = ui_kit::slider(ui, value, range, ui_kit::Slider { show_value: false, ..Default::default() });
            crate::scenario::publish_handle(target, response.rect.center());
            *changed = super::adapter::changed(ui.ctx(), id) || response.changed();
        }

        Control::MixedIcons { label, options, states, caption, chosen } => {
            let options: Vec<_> = options.into_iter().map(|(key, icon, tip)| ui_kit::IconSegment { key, icon, tip, enabled: true }).collect();
            let mut selected = states.iter().position(|v| *v).unwrap_or(usize::MAX);
            if ui_kit::row(ui, label, |ui| ui_kit::segmented_icons(ui, &mut selected, &options, states)) {
                *chosen = Some(selected);
            }
            if !caption.is_empty() {
                ui_kit::caption(ui, label, caption);
            }
        }
        Control::OptionRow { key, label, checked, clicked } => *clicked = ui_kit::checkbox_row(ui, key, label, checked),
        Control::Multiline { label, value, focus_all, help, keyboard_hint, handle } => {
            let id = ui.scope_id().with("text_content");
            let enter =
                ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            let response = ui_kit::multiline_text_field(ui, label, id, value).backing_on_hover_text(help);
            crate::scenario::publish_handle(handle, response.rect.center());
            // Words that start with `=` are an expression of parameters (sketch text): the box
            // lists their names as a value field does (#29737). Plain words list nothing.
            if value.trim_start().starts_with('=') {
                crate::expression_complete::complete_text(ui, &response, value);
            }
            if *focus_all {
                response.request_focus();
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(value.chars().count()),
                )));
                state.store(ui.ctx(), id);
                *focus_all = false;
            }
            if ui.memory(|m| m.has_focus(id)) {
                ui_kit::text(ui, keyboard_hint, ui_kit::Text::Hint("new_line"));
            } else {
                ui_kit::hint_space(ui, keyboard_hint);
            }
            return enter;
        }
        Control::Search { id, label, current, filter, options, custom, pending, font_preview, chosen } => {
            let shown = |name| if font_preview.is_some() { crate::sketch_text::shown_family(name) } else { name };
            // The option in use by its value: once shown in the app's language, two may read alike.
            let in_use = options.iter().find(|(_, label, _)| *label == current).map_or(current, |(value, ..)| *value);
            let options: Vec<_> =
                options.into_iter().map(|(value, label, handle)| ui_kit::SearchOption { value, label: shown(label), handle }).collect();
            let current = shown(current);
            *chosen = ui_kit::row(ui, label, |ui| match font_preview {
                Some(kind) => {
                    let builtin = match kind {
                        solidcraft_ui_intent::form::FontPreview::Sketch => crate::font_preview::BuiltinFont::Sketch,
                        solidcraft_ui_intent::form::FontPreview::Weld => crate::font_preview::BuiltinFont::Weld,
                    };
                    let mut preview = crate::font_preview::FontDropdownPreview::new(ui.ctx(), builtin, in_use);
                    ui_kit::searchable_dropdown_with_painter(ui, id, current, filter, &options, custom, pending, &mut preview)
                }
                None => ui_kit::searchable_dropdown(ui, id, current, filter, &options, custom, pending),
            });
        }
        Control::Emphasis { label, bold, italic, names: [bold_name, italic_name] } => {
            let names = ui_kit::EmphasisLabels { bold: bold_name, italic: italic_name };
            ui_kit::row(ui, label, |ui| ui_kit::text_emphasis(ui, bold, italic, &names));
        }
        Control::TextAlignment { label, vertical, selected, names, targets } => {
            let glyph = if vertical { vertical_glyph } else { paragraph_glyph };
            ui_kit::row(ui, label, |ui| {
                ui_kit::segmented(ui, selected, names, ui_kit::Segments { compact: true, targets, glyphs: Some(&glyph), ..Default::default() })
            });
        }
        Control::Pick { label, text, active, filled, tip, clear_tip, handles, pick, clear } => {
            ui_kit::row(ui, label, |ui| {
                let name = if label.is_empty() { tip } else { label };
                let chip =
                    super::geometry_pick::selection_chip(ui, name, text, ui_kit::Selection { active, filled }, true).backing_on_hover_text(tip);
                crate::scenario::publish_handle(handles[0], chip.rect.center());
                *pick = chip.clicked();
                if filled && !handles[1].is_empty() {
                    let size = solidcraft_theme::Tokens::get().space_24;
                    let rect = egui::Rect::from_center_size(egui::pos2(chip.rect.right() - size / 2.0, chip.rect.center().y), egui::vec2(size, size));
                    let button = ui_kit::icon_button_at(ui, rect, "close", clear_tip);
                    crate::scenario::publish_handle(handles[1], button.rect.center());
                    *clear = super::geometry_pick::cleared(&button, &chip);
                }
            });
        }
        Control::Count { label, value, range, evaluate } => {
            return ui_kit::count_row(ui, label, value, &ui_kit::Count { min: *range.start(), max: *range.end(), eval: evaluate });
        }
        Control::Pair { label, values, axes, names } => return ui_kit::value_pair(ui, label, values, axes, names),
        Control::TextPair { label, values, captions, names, hints } => return ui_kit::text_pair(ui, label, values, captions, names, hints),
        Control::Icons { label, selected, labels, icons, leading, off } => {
            let segments = labels
                .iter()
                .zip(icons)
                .enumerate()
                .map(|(index, (&key, &icon))| {
                    let name = solidcraft_ui_text::tr_label(key);
                    // an option greyed: its hover text says why
                    match off.filter(|(at, _)| *at == index) {
                        Some((_, why)) => ui_kit::IconSegment { key: name, icon, tip: why.to_owned(), enabled: false },
                        None => ui_kit::IconSegment { key: name, icon, tip: name.to_owned(), enabled: true },
                    }
                })
                .collect::<Vec<_>>();
            ui_kit::row(ui, label, |ui| {
                let rtl = solidcraft_ui_text::bidi::has_rtl(solidcraft_ui_text::tr_label(label));
                let layout = if rtl { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
                ui.with_layout(layout, |ui| {
                    if let Some(action) = leading {
                        let height = ui_kit::row_height();
                        let slots = segments.len().saturating_add(1) as f32;
                        let width = height.min(ui.available_width().max(0.0) / slots);
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                        if action.visible {
                            let response = ui_kit::bare_icon_button_at(ui, rect, action.icon, solidcraft_ui_text::tr_label(action.label));
                            super::visible_target(ui, action.target, response.rect);
                            if let Some(scoped) = scoped {
                                super::visible_target(ui, &format!("{scoped}/leading"), response.rect);
                            }
                            *action.clicked = response.clicked();
                        }
                    }
                    ui_kit::segmented_icons(ui, selected, &segments, &[]);
                    if let Some(scoped) = scoped {
                        for (key, segment) in labels.iter().zip(&segments) {
                            if let Some(rect) = solidcraft_ui_registry::rect_of(segment.key) {
                                super::visible_target(ui, &format!("{scoped}/{key}"), rect);
                            }
                        }
                    }
                });
            });
        }
        Control::Toggles { label, items } => {
            ui_kit::row(ui, label, |ui| {
                for (name, icon, value) in items {
                    ui_kit::toggle_icon(ui, label, name, value, icon);
                }
            });
        }
        Control::FullWidthSegments { selected, options, targets } => {
            ui.scope(|ui| {
                ui_kit::segmented(ui, selected, options, ui_kit::Segments { targets, compact: true, proportional: true, ..Default::default() });
            });
        }
    }
    false
}
