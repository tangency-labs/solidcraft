//! Buttons: text buttons and their kinds, icon buttons, menu buttons, dialog footers, keys.

use super::{Group, Page};
use crate::{disabled, state};
use egui::vec2;
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

pub const TOUCH_CONTROLS: Page = Page {
    id: "touch-controls",
    title: "gallery.touch.title",
    group: Group::Buttons,
    items: &[
        "touch::action_row",
        "touch::action_row_at",
        "touch::icon_button",
        "touch::icon_button_at",
        "touch::section",
        "touch::section_header",
        "touch::scroll_area",
        "touch::bar",
        "touch::target_size",
        "touch::bar_height",
        "touch::bar_button_at",
        "touch::host_style",
        "touch::card_frame",
        "touch::bar_frame",
        "touch::card",
        "touch::ActionStyle",
        "touch::action_button",
        "touch::switch",
        "touch::segmented",
        "touch::stepper",
        "touch::field",
        "touch::icon_column",
        "touch::corner_disc_at",
        "touch::edge_tab_at",
    ],
    what: "gallery.touch.description",
    usage: r#"
let item = ui_kit::Item {
    selection_applicable: Some(selection_matches),
    ..ui_kit::Item::action("preview", preview_label, "eye")
};
ui_kit::touch::scroll_area().max_height(240.0).show(ui, |ui| {
    ui_kit::touch::section(ui, id.with("section"), section_title, |ui| {
        if ui_kit::touch::action_row(ui, id.with("preview"), &item).clicked() {
            // The host handles the action.
        }
    });
});
ui_kit::touch::bar(ui, id.with("bar"), |ui| {
    ui_kit::touch::icon_button(ui, id.with("disc"), &item);
});
// For an existing band, reserve at least target_size() in both directions:
ui_kit::touch::action_row_at(ui, id.with("header"), &item, reserved_rect);
ui_kit::touch::icon_button_at(ui, id.with("corner"), &item, reserved_icon_rect);
"#,
    dos: &["gallery.touch.do"],
    donts: &["gallery.touch.dont"],
    demo: |ui, d| {
        use ui_kit::touch;
        let _touch = touch::host_style(ui.ctx(), true);
        let t = Tokens::get();
        let text = solidcraft_ui_text::tr_by_id;
        ui.set_max_width(ui.available_width().min(t.form_card_width * 1.35));
        touch::bar(ui, egui::Id::unique("gallery_touch_bar"), |ui| {
            for (id, label, icon) in [("undo", "ui.undo", "undo"), ("redo", "ui.redo", "redo")] {
                let item = ui_kit::Item::action(id, text(label), icon);
                if touch::icon_button(ui, egui::Id::unique(("gallery_touch_disc", id)), &item).clicked() {
                    d.said(text(label));
                }
            }
            let fit = ui_kit::Item::action("fit", text("ui.fit"), "fit");
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(touch::target_size()), egui::Sense::hover());
            if touch::icon_button_at(ui, egui::Id::unique("gallery_touch_fit"), &fit, rect).clicked() {
                d.said(text("ui.fit"));
            }
        });
        ui.add_space(t.space_8);
        let title = ui_kit::Item::action("document", "Bracket.sc", "document_browser");
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), touch::target_size()), egui::Sense::hover());
        if touch::action_row_at(ui, egui::Id::unique("gallery_touch_document"), &title, rect).clicked() {
            d.said("Bracket.sc");
        }
        ui.add_space(t.space_8);
        let flat = ui_kit::Item { lazy_children: true, selected: true, ..title.clone() };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), touch::target_size()), egui::Sense::hover());
        if touch::bar_button_at(ui, egui::Id::unique("gallery_touch_bar_button"), &flat, rect, Some("Bracket.sc")).clicked() {
            d.said("Bracket.sc");
        }
        ui.add_space(t.space_8);
        touch::scroll_area().max_height(t.space_24 * 10.0).show(ui, |ui| {
            touch::section(ui, egui::Id::unique("gallery_touch_section"), "", |ui| {
                let heading = ui_kit::Item::action("section", text("gallery.touch.section"), "");
                if touch::section_header(ui, egui::Id::unique("gallery_touch_heading"), &heading, &heading.label, "4 ›").clicked() {
                    d.said(text("gallery.touch.section"));
                }
                let create = ui_kit::Item { selection_applicable: Some(true), ..ui_kit::Item::action("create", text("New Sketch"), "sketch") };
                if touch::action_row(ui, egui::Id::unique("gallery_touch_create"), &create).clicked() {
                    d.said(text("New Sketch"));
                }
                let preview =
                    ui_kit::Item { selected: d.checked, checked: Some(d.checked), ..ui_kit::Item::action("preview", text("Preview"), "eye") };
                if touch::action_row(ui, egui::Id::unique("gallery_touch_preview"), &preview).clicked() {
                    d.checked = !d.checked;
                    d.said(text("Preview"));
                }
                let unavailable = ui_kit::Item {
                    enabled: false,
                    selection_applicable: Some(false),
                    tip: Some(text("gallery.touch.no_selection").into()),
                    ..ui_kit::Item::action("extrude", text("ui.extrude"), "extrude")
                };
                touch::action_row(ui, egui::Id::unique("gallery_touch_disabled"), &unavailable);
                let long = ui_kit::Item::action("move", text("gallery.touch.long_label"), "move");
                if touch::action_row(ui, egui::Id::unique("gallery_touch_long"), &long).clicked() {
                    d.said(text("gallery.touch.long_label"));
                }
            });
        });
        ui.add_space(t.space_16);
        ui.horizontal_wrapped(|ui| {
            for (label, style) in
                [("Done", touch::ActionStyle::Primary), ("Cancel", touch::ActionStyle::Secondary), ("Clear", touch::ActionStyle::Text)]
            {
                if touch::action_button(ui, egui::Id::unique(("gallery_touch_action", label)), &ui_kit::Item::action(label, label, ""), style)
                    .clicked()
                {
                    d.said(label);
                }
            }
        });
        touch::switch(ui, egui::Id::unique("gallery_touch_switch"), text("ui.touch.labels"), &mut d.second);
        touch::segmented(ui, egui::Id::unique("gallery_touch_segments"), &mut d.segment, &[text("ui.touch.labels"), text("ui.touch.icons_only")]);
        touch::field(ui, egui::Id::unique("gallery_touch_search"), &mut d.search, text("ui.touch.search"), true);
        touch::field(ui, egui::Id::unique("gallery_touch_text"), &mut d.text, text("Name"), false);
        touch::stepper(ui, egui::Id::unique("gallery_touch_stepper"), &mut d.count, text("Count"), |text, step| {
            let value = text.parse::<i64>().ok()?.checked_add(step)?;
            (0..=10).contains(&value).then(|| value.to_string())
        });
        touch::card(ui, egui::Id::unique("gallery_touch_card"), |ui| {
            let row = ui_kit::Item { selected: true, ..ui_kit::Item::action("open", "Bracket.sc", "document_browser") };
            touch::action_row(ui, egui::Id::unique("gallery_touch_card_row"), &row);
            touch::section(ui, egui::Id::unique("gallery_touch_nested"), text("gallery.touch.section"), |ui| {
                touch::action_row(ui, egui::Id::unique("gallery_touch_nested_row"), &ui_kit::Item::action("fillet", text("Fillet"), "fillet"));
            });
        });
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(touch::bar_height(), touch::target_size() * 3.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(touch::bar_height());
                touch::icon_column(ui, egui::Id::unique("gallery_touch_icons"), |ui| {
                    for (id, icon) in [("Fillet", "fillet"), ("Chamfer", "chamfer")] {
                        let row = ui_kit::Item { selection_applicable: Some(true), ..ui_kit::Item::action(id, text(id), icon) };
                        touch::icon_button(ui, egui::Id::unique(("gallery_touch_column", id)), &row);
                    }
                });
            });
            let tab = ui_kit::Item { selection_applicable: Some(true), ..ui_kit::Item::action("model", text("Model"), "document_browser") };
            let (edge, _) = ui.allocate_exact_size(vec2(touch::bar_height(), touch::bar_height() * 2.0), egui::Sense::hover());
            touch::edge_tab_at(ui, egui::Id::unique("gallery_touch_edge"), &tab, edge, false);
            let (disc, _) = ui.allocate_exact_size(egui::Vec2::splat(touch::bar_height()), egui::Sense::hover());
            touch::corner_disc_at(ui, egui::Id::unique("gallery_touch_corner"), &tab, disc);
        });
    },
};

pub const BUTTON: Page = Page {
    id: "button",
    title: "Button",
    group: Group::Buttons,
    items: &["button", "Button", "primary_button", "wide_primary_button", "button_at", "native_button_focus"],
    what: "A push button. `Button` says its kind: the dialog's main action (Primary), an ordinary one (Normal), a small one in a toolbar or row (Small), a destructive one (DangerOutlined) and a quiet one (Ghost).",
    usage: r#"
if ui_kit::button(ui, "Add", ui_kit::Button::Normal).clicked() { /* … */ }
ui_kit::button(ui, "Replace", ui_kit::Button::DangerOutlined);
ui_kit::button(ui, "Apply", ui_kit::Button::Enabled(changed)); // greyed while there is nothing to apply
ui_kit::primary_button(ui, "Export");
"#,
    dos: &[
        "Have one primary button per dialog, the action the dialog is for.",
        "Label buttons with a verb: Export, Replace, Add parameter.",
        "Keep a disabled button visible, and say why on hover where it is not obvious.",
    ],
    donts: &[
        "Don't use `egui::Button` or `ui.button`: they miss the kit's colours, focus ring and handles.",
        "Don't put two primary buttons side by side.",
    ],
    demo: |ui, d| {
        state(ui, "Kinds (hover and press them)", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (label, kind) in [
                    ("Primary", ui_kit::Button::Primary),
                    ("Normal", ui_kit::Button::Normal),
                    ("Small", ui_kit::Button::Small),
                    ("Selected", ui_kit::Button::SmallSelected),
                    ("Ghost", ui_kit::Button::Ghost),
                    ("Delete", ui_kit::Button::DangerOutlined),
                ] {
                    if ui_kit::button(ui, label, kind).clicked() {
                        d.said(format!("{label} clicked"));
                    }
                }
            });
        });
        state(ui, "Wide primary", |ui| {
            ui_kit::wide_primary_button(ui, "Export");
        });
        state(ui, "Enabled(false)", |ui| {
            ui_kit::button(ui, "Apply", ui_kit::Button::Enabled(false));
        });
        disabled(ui, |ui| {
            ui.horizontal(|ui| {
                ui_kit::button(ui, "Primary", ui_kit::Button::Primary);
                ui_kit::button(ui, "Normal", ui_kit::Button::Normal);
            });
        });
    },
};

pub const ICON_BUTTONS: Page = Page {
    id: "icon-buttons",
    title: "Icon buttons",
    group: Group::Buttons,
    items: &[
        "icon_label_button",
        "compact_icon_label_button",
        "icon_action",
        "compact_button",
        "icon_button_at",
        "quiet_icon_button_at",
        "mirrored_icon_button_at",
    ],
    what: "Buttons drawn as an icon, with or without a label: row actions, toolbars, the small up and down arrows of a list. The icon names come from the installed icon set.",
    usage: r#"
ui_kit::icon_label_button(ui, "Copy path", "copy", true, false);   // enabled, danger
ui_kit::icon_action(ui, "Delete", "delete", true, true);
ui_kit::compact_button(ui, ui_kit::MOVE_UP, "Move up", enabled, selected);
ui_kit::icon_button_at(ui, rect, "settings", "Settings");            // at a rect you laid out
"#,
    dos: &["Every icon-only button has a label: it is the hover text and the accessible name.", "Use the danger flag for actions that delete."],
    donts: &[
        "Don't add a tiny + where a row can be added: tables use `add_prompt`.",
        "Don't draw an icon with the painter and sense clicks on it yourself.",
    ],
    demo: |ui, d| {
        state(ui, "With labels", |ui| {
            ui.horizontal(|ui| {
                if ui_kit::icon_label_button(ui, "Copy path", "copy", true, false).clicked() {
                    d.said("Copy path");
                }
                ui_kit::compact_icon_label_button(ui, "Export", "export", true);
                ui_kit::icon_action(ui, "Delete", "delete", true, true);
            });
        });
        state(ui, "Icon only (hover for the label)", |ui| {
            let t = Tokens::get();
            let size = vec2(t.control_height, t.control_height);
            ui.horizontal(|ui| {
                let rect = ui.allocate_exact_size(size, egui::Sense::hover()).0;
                if ui_kit::icon_button_at(ui, rect, "settings", "Settings").clicked() {
                    d.said("Settings");
                }
                let rect = ui.allocate_exact_size(size, egui::Sense::hover()).0;
                ui_kit::quiet_icon_button_at(ui, rect, "eye", "Hide");
                let rect = ui.allocate_exact_size(size, egui::Sense::hover()).0;
                ui_kit::mirrored_icon_button_at(ui, rect, "undo", "Redo");
                ui_kit::compact_button(ui, ui_kit::MOVE_UP, "Move up", true, false);
                ui_kit::compact_button(ui, ui_kit::MOVE_DOWN, "Move down", true, true);
            });
        });
        disabled(ui, |ui| {
            ui.horizontal(|ui| {
                ui_kit::icon_label_button(ui, "Copy path", "copy", false, false);
                ui_kit::compact_button(ui, ui_kit::MOVE_UP, "Move up", false, false);
            });
        });
    },
};

pub const TEXT_BUTTONS: Page = Page {
    id: "text-buttons",
    title: "Text and menu buttons",
    group: Group::Buttons,
    items: &["text_button", "command_menu_button", "action_menu", "icon_label_action", "selection_actions"],
    what: "A link-like text button for a secondary action inside text, a menu row that runs a command with its icon and shortcut, and a button that opens a small menu of actions.",
    usage: r#"
ui_kit::text_button(ui, "Show all", true);
ui_kit::command_menu_button(ui, "save", "Save", "save", "Ctrl+S", true); // id, label, icon, shortcut, enabled
ui_kit::action_menu(ui, "Actions", &[ui_kit::Item::action("duplicate", "Duplicate", "copy")]);
"#,
    dos: &["Show the shortcut in command menus so people learn it."],
    donts: &["Don't use a text button for the dialog's main action."],
    demo: |ui, d| {
        state(ui, "Text button", |ui| {
            if ui_kit::text_button(ui, "Show all", true).clicked() {
                d.said("Show all");
            }
        });
        state(ui, "Command menu button", |ui| {
            ui.set_max_width(260.0);
            ui_kit::command_menu_button(ui, "save", "Save", "save", "Ctrl+S", true);
            ui_kit::command_menu_button(ui, "export", "Export…", "export", "", true);
        });
        state(ui, "Action menu (open it)", |ui| {
            let items = [ui_kit::Item::action("duplicate", "Duplicate", "copy"), ui_kit::Item::action("rename", "Rename", "rename")];
            if let Some(item) = ui_kit::action_menu(ui, "Actions", &items) {
                d.said(item.label);
            }
        });
        disabled(ui, |ui| {
            ui_kit::text_button(ui, "Show all", false);
            ui.set_max_width(260.0);
            ui_kit::command_menu_button(ui, "save_off", "Save", "save", "Ctrl+S", false);
        });
    },
};

pub const FOOTER: Page = Page {
    id: "footer",
    title: "Dialog footer",
    group: Group::Buttons,
    items: &["footer", "Footer", "Action", "button_pair", "PairButton"],
    what: "The OK and Cancel row at the foot of a dialog, with Apply and a status when asked. It returns which one was chosen; Enter and Escape choose OK and Cancel.",
    usage: r#"
match ui_kit::footer(ui, "OK", "Cancel", valid, ui_kit::Footer::default()) {
    ui_kit::Action::Ok => { /* run the command */ }
    ui_kit::Action::Cancel => { /* close */ }
    _ => {}
}
ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer { apply: Some("Apply"), nothing_to_apply: !changed, ..Default::default() });
"#,
    dos: &[
        "Disable OK while the input is invalid, and say what is wrong above it.",
        "Let Apply be disabled until something changed (`nothing_to_apply`).",
    ],
    donts: &["Don't lay out OK and Cancel yourself: the order and keys are the kit's.", "Don't close a dialog on OK before the command succeeded."],
    demo: |ui, d| {
        state(ui, "OK and Cancel", |ui| {
            let action = ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer::default());
            if action != ui_kit::Action::None {
                d.said(format!("{action:?}"));
            }
        });
        state(ui, "With Apply", |ui| {
            ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer { apply: Some("Apply"), ..Default::default() });
        });
        state(ui, "Computing", |ui| {
            ui_kit::footer(ui, "OK", "Cancel", true, ui_kit::Footer { status: Some("Computing…"), ..Default::default() });
        });
        state(ui, "Invalid input (OK disabled)", |ui| {
            ui_kit::footer(ui, "OK", "Cancel", false, ui_kit::Footer::default());
        });
        state(ui, "Button pair", |ui| {
            ui_kit::button_pair(
                ui,
                "gallery_pair",
                [false, true],
                [
                    ui_kit::PairButton { key: "look_at", label: "Look at", icon: Some("lookat") },
                    ui_kit::PairButton { key: "slice", label: "Slice", icon: None },
                ],
            );
        });
    },
};

pub const KEYBOARD: Page = Page {
    id: "keyboard",
    title: "Keyboard",
    group: Group::Buttons,
    items: &["keyboard", "install_keyboard_focus", "select_all_text", "cell_key", "land_in_cell"],
    what: "The kit's keyboard rules: Escape cancels and Enter submits a valid dialog (`keyboard`); Tab into a text box selects its text so typing replaces it (`install_keyboard_focus`); Enter in a table cell moves down a row (`cell_key`).",
    usage: r#"
ui_kit::install_keyboard_focus(ctx);                 // once per context, cheap every frame
match ui_kit::keyboard(ui.ctx(), ok_enabled) {      // in a dialog without a `footer`
    ui_kit::Action::Ok => run(),
    ui_kit::Action::Cancel => close(),
    _ => {}
}
"#,
    dos: &["Let every dialog close on Escape.", "Install the focus plugin in every context that draws kit text boxes."],
    donts: &["Don't make Enter run a destructive action without a confirmation."],
    demo: |ui, d| {
        ui_kit::install_keyboard_focus(ui.ctx());
        state(ui, "Press Tab to move between the boxes: the text is selected", |ui| {
            ui_kit::text_row(ui, "First", &mut d.text, "");
            ui_kit::text_row(ui, "Second", &mut d.rename, "");
        });
        state(ui, "Press Enter or Escape with nothing focused", |ui| {
            let action = ui_kit::keyboard(ui.ctx(), true);
            if action != ui_kit::Action::None {
                d.said(format!("{action:?}"));
            }
            ui_kit::text(ui, "The result shows below.", ui_kit::Text::Note("keys"));
        });
    },
};
