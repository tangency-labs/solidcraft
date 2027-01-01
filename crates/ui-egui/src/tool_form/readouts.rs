//! Copyable, optionally selectable results in a compact table (with a narrow two-line fallback),
//! or stacked rows that wrap to the width. A row can end in a button of its own.
use crate::ui_kit::{self, BackingTooltipExt as _};
use solidcraft_ui_intent::form::Readout;

/// What the pointer did to the rows, by their index.
pub(super) struct Events<'a> {
    pub chosen: &'a mut Option<usize>,
    pub hovered: &'a mut Option<usize>,
    pub acted: &'a mut Option<usize>,
}

/// The buttons at the end of a row: its own, then Copy. `size` is the height and width of an icon.
fn trailing(ui: &mut egui::Ui, namespace: &str, i: usize, entry: &Readout, size: f32, acted: &mut Option<usize>) {
    let key = entry.key.as_str();
    if let Some(action) = &entry.action {
        let response = ui
            .push_id((key, action.key), |ui| {
                let button = |ui: &mut egui::Ui| match action.icon {
                    Some(icon) => {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                        ui_kit::icon_button_at(ui, rect, icon, &action.help)
                    }
                    None => ui_kit::button(ui, action.label.as_str(), ui_kit::Button::Small).backing_on_hover_text(&action.help),
                };
                ui.add_enabled_ui(action.enabled, button).inner.backing_on_disabled_hover_text(&action.help)
            })
            .inner;
        crate::scenario::publish_target(&format!("{namespace}:{}:{key}", action.key), response.rect);
        // One press, one action: once a row is deleted, the next one is under the pointer.
        if response.clicked() && !response.double_clicked() {
            *acted = Some(i);
        }
    }
    if entry.copy {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let button = ui.push_id(key, |ui| ui_kit::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
        crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
        if button.clicked() {
            ui.ctx().copy_text(entry.copy_text.clone());
        }
    }
}

/// How wide [`trailing`] draws `entry`'s buttons.
fn trailing_width(ui: &egui::Ui, entry: &Readout, size: f32) -> f32 {
    let action = entry.action.as_ref().map(|a| if a.icon.is_some() { size } else { ui_kit::ContentWidth::button(ui, &a.label) });
    let copy = entry.copy.then_some(size);
    let both = action.is_some() && copy.is_some();
    action.unwrap_or_default() + copy.unwrap_or_default() + if both { ui.spacing().item_spacing.x } else { 0.0 }
}

/// The line under a row that says why it is as it is.
fn note(ui: &mut egui::Ui, entry: &Readout) {
    let Some(text) = &entry.note else { return };
    let key = format!("{}_note", entry.key);
    ui_kit::text(ui, text, if entry.flagged { ui_kit::Text::Report(&key, true) } else { ui_kit::Text::Note(&key) });
}

/// One step of indent in a tree of rows, as the History's folders indent theirs
/// (`FOLDER_INDENT` in `timeline_left.rs`).
const TREE_INDENT: f32 = 14.0;

/// A row of a tree of rows (`tree`: a refusal's features, and an open feature's faces under it),
/// drawn as the History's folders are. Every row has one fold column, the fold arrow in it where the
/// row opens (`open`) and empty where it doesn't, so the text of every row at one level starts at one
/// place. The row is one tree row high (`ui_kit::TREE_ROW_HEIGHT`), or as high as its text where that
/// wraps. A row that opens, or that can be picked (`pickable`), is clicked anywhere on it. One that
/// opens tells a screen reader whether it is open; every row tells it `name` in full, a face's with
/// its feature's name.
fn tree_row(
    ui: &mut egui::Ui,
    key: &str,
    name: &str,
    tree: &solidcraft_ui_intent::form::ReadoutTree,
    open: Option<bool>,
    flagged: bool,
    pickable: bool,
) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let size = t.form_section_icon_size;
    // one line in the font a report's text is drawn in (`ui_kit::Text::Report`)
    let line = ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(t.font_label)));
    let pad = ((ui_kit::TREE_ROW_HEIGHT - line) / 2.0).max(0.0);
    let top = ui.cursor().top();
    let behind = ui.painter().add(egui::Shape::Noop);
    let shown = tree.shown.as_deref().unwrap_or(name);
    let column = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(pad);
            let column = ui
                .horizontal_top(|ui| {
                    ui.add_space(f32::from(tree.depth) * TREE_INDENT);
                    let (column, _) = ui.allocate_exact_size(egui::vec2(size, line), egui::Sense::hover());
                    let width = ui.available_width().max(0.0);
                    ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui_kit::text(ui, shown, ui_kit::Text::Report(&format!("{key}_name"), flagged));
                    });
                    column
                })
                .inner;
            ui.add_space(pad);
            column
        })
        .inner;
    let bottom = ui.min_rect().bottom().max(top + ui_kit::TREE_ROW_HEIGHT);
    let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=bottom);
    let id = ui.make_persistent_id(("readout_tree", key));
    let response = if open.is_some() || pickable {
        ui.interact(row, id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        ui.interact(row, id, egui::Sense::hover())
    };
    if response.hovered() {
        ui.painter().set(behind, egui::Shape::rect_filled(row, t.radius_sm, t.hover));
    }
    match open {
        Some(open) => {
            let ink = if response.hovered() || response.has_focus() { t.form_ink } else { t.form_dim };
            ui_kit::disclosure(ui.painter(), column.center(), open, ink);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, ui.is_enabled(), open, name));
            ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(open));
            crate::scenario::publish_target(&format!("dialog:list:{key}"), row);
        }
        None => {
            let role = if pickable { egui::Role::Button } else { egui::Role::Label };
            response.widget_info(|| egui::WidgetInfo::labeled(role, ui.is_enabled(), name));
            crate::scenario::publish_rect(&format!("dialog:report:{key}"), row);
            if pickable {
                crate::scenario::publish_target(&format!("dialog:pick:{key}"), row);
            }
        }
    }
    response
}

/// `wrapped` (asked for, not the narrow fallback): a row with no value shows its name alone, as one
/// line even when it can be chosen.
fn show_stacked(ui: &mut egui::Ui, namespace: &str, wrapped: bool, rows: &[Readout], events: &mut Events<'_>) {
    if rows.iter().any(|row| row.tree.is_some()) {
        // a tree's rows follow one another with no gap, as the History's do
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            stacked_rows(ui, namespace, wrapped, rows, events);
        });
    } else {
        stacked_rows(ui, namespace, wrapped, rows, events);
    }
}

fn stacked_rows(ui: &mut egui::Ui, namespace: &str, wrapped: bool, rows: &[Readout], events: &mut Events<'_>) {
    let size = solidcraft_theme::Tokens::get().form_close_size;
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, secondary, selected, flagged, tree, pickable, .. } = entry;
        let key = key.as_str();
        let name_alone = wrapped && value.is_empty();
        let top = ui.cursor().top();
        let mut head = |ui: &mut egui::Ui| match (tree, selected) {
            (Some(tree), _) => {
                let response = tree_row(ui, key, name, tree, *selected, *flagged, *pickable);
                if response.clicked() && !response.double_clicked() && !response.triple_clicked() {
                    *events.chosen = Some(i);
                }
            }
            (None, Some(active)) => {
                let picker = if name_alone { ui_kit::line_picker } else { ui_kit::list_picker };
                let response = picker(ui, key, name, *active);
                // The second click of a double-click marks a word; it does not choose again.
                if response.clicked() && !response.double_clicked() && !response.triple_clicked() {
                    *events.chosen = Some(i);
                }
            }
            (None, None) => {
                let shown = ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
                if name_alone {
                    crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown.rect);
                }
                if *pickable {
                    let at = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), shown.rect.y_range());
                    let id = ui.make_persistent_id(("readout_pick", key));
                    let response = ui.interact(at, id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
                    crate::scenario::publish_target(&format!("dialog:pick:{key}"), at);
                    if response.clicked() && !response.double_clicked() && !response.triple_clicked() {
                        *events.chosen = Some(i);
                    }
                }
            }
        };
        let buttons = trailing_width(ui, entry, size);
        if buttons > 0.0 {
            ui.horizontal_top(|ui| {
                let width = (ui.available_width() - buttons - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_width(width);
                    head(ui);
                });
                trailing(ui, namespace, i, entry, size, events.acted);
            });
        } else {
            head(ui);
        }
        if !name_alone {
            let primary = ui_kit::text(ui, value, ui_kit::Text::Report(&format!("{key}_value"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}"), primary.rect);
        }
        if let Some(text) = secondary.as_deref() {
            let sec = ui_kit::text(ui, text, ui_kit::Text::Report(&format!("{key}_secondary"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), sec.rect);
        }
        note(ui, entry);
        let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
        if ui.rect_contains_pointer(row) {
            *events.hovered = Some(i);
        }
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    id: &str,
    namespace: &str,
    secondary_label: Option<&str>,
    wrapped: bool,
    rows: &[Readout],
    events: &mut Events<'_>,
) {
    if wrapped {
        show_stacked(ui, namespace, wrapped, rows, events);
        return;
    }
    let primary_width = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.value)).fold(ui_kit::row_height(), f32::max);
    let value_label = solidcraft_ui_text::tr_label("Value");
    // With a button on its rows, the value takes no more room than it needs and leaves the rest to
    // the name, which tells the rows apart.
    let value_column = if secondary_label.is_none() && rows.iter().any(|entry| entry.action.is_some()) {
        ui_kit::Column::new(value_label, 0.0).min_content_width(primary_width.max(ui_kit::ContentWidth::label(ui, value_label)))
    } else {
        ui_kit::Column::new(value_label, 2.0).flex().min_content_width(primary_width)
    };
    let mut columns = vec![ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 1.0).flex(), value_column];
    if let Some(label) = secondary_label {
        let secondary_width = rows
            .iter()
            .filter_map(|entry| entry.secondary.as_deref())
            .map(|value| ui_kit::ContentWidth::label(ui, value))
            .fold(ui_kit::ContentWidth::label(ui, label).max(ui_kit::row_height()), f32::max);
        columns.push(ui_kit::Column::new(label, 2.0).flex().min_content_width(secondary_width));
    }
    let size = ui_kit::row_height() - solidcraft_theme::Tokens::get().space_2;
    let buttons = rows.iter().map(|entry| trailing_width(ui, entry, size)).fold(0.0, f32::max);
    columns.push(ui_kit::Column::new("", 0.0).icon_only().min_content_width(buttons));
    if secondary_label.is_some() && ui_kit::table_min_width(ui, &columns) > ui.available_width().min(ui.clip_rect().width()) {
        show_stacked(ui, namespace, wrapped, rows, events);
        return;
    }
    ui_kit::report_list_in_form(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (i, entry) in rows.iter().enumerate() {
            // a flagged row is drawn in the error colour only when stacked (`wrapped`), and its note
            let Readout { key, name, value, secondary, selected, .. } = entry;
            let key = key.as_str();
            let mut clicked = false;
            let response = table.row(ui, key, selected.unwrap_or(false), |row| {
                clicked |= row.cell(|ui| ui_kit::text(ui, name, ui_kit::Text::Cell)).clicked();
                let cell = row.cell(|ui| ui_kit::text(ui, value, ui_kit::Text::Cell));
                clicked |= cell.clicked();
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), cell.rect);
                if secondary_label.is_some() {
                    if let Some(text) = secondary.as_deref() {
                        let secondary_cell = row.cell(|ui| ui_kit::text(ui, text, ui_kit::Text::Cell));
                        clicked |= secondary_cell.clicked();
                        crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), secondary_cell.rect);
                    } else {
                        row.cell(|_| {});
                    }
                }
                row.cell(|ui| trailing(ui, namespace, i, entry, size, events.acted));
            });
            crate::scenario::publish_target(&format!("dialog:row:{name}"), response.rect);
            if ui.rect_contains_pointer(response.rect) {
                *events.hovered = Some(i);
            }
            if selected.is_some() {
                crate::scenario::publish_target(&format!("dialog:list:{key}"), response.rect);
                if clicked || response.clicked() {
                    *events.chosen = Some(i);
                }
            }
            if entry.note.is_some() {
                ui_kit::Table::row_note(ui, |ui| note(ui, entry));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use solidcraft_ui_intent::form::{Readout, ReadoutTree};

    fn row(key: &str, name: &str, selected: Option<bool>, flagged: bool, tree: Option<(u8, Option<&str>)>) -> Readout {
        Readout {
            key: key.into(),
            name: name.into(),
            selected,
            flagged,
            tree: tree.map(|(depth, shown)| ReadoutTree { depth, shown: shown.map(str::to_string) }),
            ..Default::default()
        }
    }

    fn painted<'a>(output: &'a egui::FullOutput, text: &str) -> Option<&'a egui::epaint::TextShape> {
        fn find<'a>(shape: &'a egui::Shape, text: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.job.text == text => Some(shape),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|shape| find(&shape.shape, text))
    }

    fn ink(shape: &egui::epaint::TextShape) -> (egui::Color32, Option<egui::Color32>) {
        (shape.fallback_color, shape.galley.job.sections.first().map(|s| s.format.color))
    }

    /// A refusal's list is a tree, as the app's History is. Shut, a feature's row "Extrude4 · 9
    /// faces" has the fold arrow; a feature with one face, "Extrude5 · hole wall", has none, but its
    /// text starts where the folded row's does, in the same red. Open, its faces are one step in under
    /// it, by their kind alone ("hole wall 1"), and the next feature is back at the outer level. A
    /// click anywhere on the feature's row opens it. A row that can be picked outside a tree stays a
    /// line of its own, with no room for a fold arrow.
    #[test]
    fn a_refused_list_is_a_tree_whose_single_rows_line_up_with_the_folded_ones() {
        let ctx = egui::Context::default();
        let width = 300.0;
        let frame = |rows: &[Readout], events: Vec<egui::Event>| {
            let (mut chosen, mut hovered, mut acted) = (None, None, None);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_max_width(width);
                let mut events = super::Events { chosen: &mut chosen, hovered: &mut hovered, acted: &mut acted };
                super::show_stacked(ui, "refused", true, rows, &mut events);
            });
            (output, chosen)
        };
        let shut = [
            row("0:0", "Extrude4 · 9 faces", Some(false), true, Some((0, None))),
            row("0:1", "Extrude5 · hole wall", None, true, Some((0, None))),
            row("1:0", "Component 1", Some(false), false, None),
        ];
        let (output, chosen) = frame(&shut, Vec::new());
        assert_eq!(chosen, None);
        let fold = painted(&output, "Extrude4 · 9 faces").expect("the feature's row");
        let single = painted(&output, "Extrude5 · hole wall").expect("the one face's row");
        let pick = painted(&output, "Component 1").expect("the pick row");
        assert_eq!(ink(fold), ink(single), "a feature's row is in its faces' red");
        assert_ne!(ink(pick), ink(single), "a pick row outside a tree keeps its own ink");
        assert!((fold.pos.x - single.pos.x).abs() < 0.5, "one face's text lines up with a folded row's: {} against {}", single.pos.x, fold.pos.x);
        let column = solidcraft_theme::Tokens::get().form_section_icon_size;
        let left = crate::scenario::rect_of("dialog:list:0:0").expect("the feature's row is published").left();
        assert!(fold.pos.x >= left + column - 0.5, "the text starts after the fold column: {} against the row's left {left}", fold.pos.x);
        assert!(pick.pos.x < fold.pos.x - 0.5, "a pick row's text starts before the tree's: {} against {}", pick.pos.x, fold.pos.x);
        // a click on the feature's row, right of its name, opens it
        let rect = crate::scenario::rect_of("dialog:list:0:0").expect("the feature's row");
        let at = egui::pos2(rect.right() - 8.0, rect.center().y);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&shut, vec![egui::Event::PointerMoved(at), press(true)]);
        let (_, chosen) = frame(&shut, vec![press(false)]);
        assert_eq!(chosen, Some(0), "a click on the row opens it");
        let open = [
            row("0:0", "Extrude4 · 9 faces", Some(true), true, Some((0, None))),
            row("0:1", "Extrude4 · hole wall 1", None, true, Some((1, Some("hole wall 1")))),
            row("0:2", "Extrude4 · hole wall 2", None, true, Some((1, Some("hole wall 2")))),
            row("0:3", "Extrude5 · hole wall", None, true, Some((0, None))),
        ];
        let (output, _) = frame(&open, Vec::new());
        let outer = painted(&output, "Extrude4 · 9 faces").expect("the open feature's row").pos.x;
        let under = painted(&output, "hole wall 1").expect("its first face, by its kind").pos.x;
        assert!((under - outer - super::TREE_INDENT).abs() < 0.5, "a face of an open feature is one step in: {under} against {outer}");
        assert!(painted(&output, "Extrude4 · hole wall 1").is_none(), "its row doesn't repeat the feature's name");
        let next = painted(&output, "Extrude5 · hole wall").expect("the next feature").pos.x;
        assert!((next - outer).abs() < 0.5, "the next feature is back at the outer level: {next} against {outer}");
    }
}
