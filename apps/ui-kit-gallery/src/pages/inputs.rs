//! Inputs: text, numbers, sliders, checkboxes, choices, colours, search and form rows.

use super::{Group, Page};
use crate::{disabled, state};
use solidcraft_ui_kit as ui_kit;

const COUNT: ui_kit::Count<'static> = ui_kit::Count { min: 1, max: 24, eval: &|text: &str| text.trim().parse().ok() };

pub const TEXT_FIELD: Page = Page {
    id: "text-field",
    title: "Text field",
    group: Group::Inputs,
    items: &["text_field", "text_field_tip", "hint_field", "checked_field", "focused_text_field"],
    what: "A one-line box for a name or other plain text. It draws in the form's control style, selects its text when Tab lands in it, and shows its hint while empty.",
    usage: r#"
// Returns (Enter pressed, changed).
let (entered, changed) = ui_kit::text_field(ui, &mut name, "Name");
// With a hover text explaining the value:
ui_kit::text_field_tip(ui, &mut name, "Name", "Shown in the Browser");
"#,
    dos: &["Put it in a `row` so its label lines up with the form's label column.", "Give a hint that says what goes in it, not \"Enter text\"."],
    donts: &[
        "Don't use it for numbers or expressions: use `number_field`, `length_field` or `expr_row`.",
        "Don't build a raw `egui::TextEdit`: it misses the kit's focus, context menu and colours.",
    ],
    demo: |ui, d| {
        state(ui, "Default", |ui| {
            let (entered, changed) = ui_kit::text_field(ui, &mut d.text, "Name");
            if entered || changed {
                d.said(format!("(entered: {entered}, changed: {changed})"));
            }
        });
        state(ui, "Empty, with its hint", |ui| {
            ui_kit::text_field(ui, &mut d.empty, "Name");
        });
        state(ui, "With a hover text (hover it)", |ui| {
            ui_kit::text_field_tip(ui, &mut d.text, "Name", "Shown in the Browser and the timeline");
        });
        state(ui, "Error", |ui| {
            ui_kit::checked_row(ui, "Name", &mut d.empty, "Required", Some("A name is required"));
        });
        disabled(ui, |ui| {
            ui_kit::text_field(ui, &mut d.text, "Name");
        });
    },
};

pub const TEXT_AREA: Page = Page {
    id: "text-area",
    title: "Text area and password",
    group: Group::Inputs,
    items: &["multiline_text_field", "text_area", "password_field", "read_only_text"],
    what: "Text that runs over several lines (a description, a note), a password that stays hidden, and a read-only code box for text the user copies but does not edit.",
    usage: r#"
ui_kit::multiline_text_field(ui, "Description", ui.scope_id().with("desc"), &mut text);
ui_kit::text_area(ui, "Notes", ui.scope_id().with("notes"), &mut text, 4, 2000); // rows, character limit
ui_kit::password_field(ui, ui.scope_id().with("key"), &mut secret, "API key");
ui_kit::read_only_text(ui, &json);
"#,
    dos: &["Give `text_area` a character limit that suits what is stored.", "Use `read_only_text` for logs, file contents and diagnostics."],
    donts: &["Don't show secrets in a plain text field.", "Don't make a text area the only way to enter structured data."],
    demo: |ui, d| {
        state(ui, "Multi-line", |ui| {
            ui_kit::multiline_text_field(ui, "Description", ui.scope_id().with("multi"), &mut d.long);
        });
        state(ui, "Text area (4 rows, 200 characters)", |ui| {
            ui_kit::text_area(ui, "Notes", ui.scope_id().with("area"), &mut d.long, 4, 200);
        });
        state(ui, "Password", |ui| {
            ui_kit::password_field(ui, ui.scope_id().with("password"), &mut d.password, "API key");
        });
        state(ui, "Read-only", |ui| {
            ui_kit::read_only_text(ui, "{\n  \"op\": \"solid.fillet\",\n  \"radius\": \"2 mm\"\n}");
        });
        disabled(ui, |ui| {
            ui_kit::password_field(ui, ui.scope_id().with("password_off"), &mut d.password, "API key");
        });
    },
};

pub const NUMBER_FIELD: Page = Page {
    id: "number-field",
    title: "Number fields",
    group: Group::Inputs,
    items: &["number_field", "length_field", "angle_field", "whole_number_field", "scalar_field", "vector3_field", "number_fields"],
    what: "Boxes for a number: drag to scrub, type to set. `length_field` and `angle_field` show the design's units; `vector3_field` edits X, Y and Z together.",
    usage: r#"
ui_kit::number_field(ui, &mut value, 0.0..=1.0, 0.01, "");   // range, drag speed, suffix
ui_kit::length_field(ui, &mut mm, "mm", 2);                   // units, decimals
ui_kit::angle_field(ui, &mut degrees);
ui_kit::whole_number_field(ui, &mut count, 1..=100, "");
ui_kit::vector3_field(ui, &mut xyz, -1000.0..=1000.0, "mm");
"#,
    dos: &["Use the field that matches the quantity, so units and rounding are right.", "Clamp with the range, not after the fact."],
    donts: &["Don't parse numbers out of a `text_field`.", "Don't put a unit in the label when the field shows it."],
    demo: |ui, d| {
        state(ui, "Number (0 to 1)", |ui| {
            ui_kit::row(ui, "Opacity", |ui| ui_kit::number_field(ui, &mut d.number, 0.0..=1.0, 0.01, ""));
        });
        state(ui, "Length", |ui| {
            ui_kit::row(ui, "Depth", |ui| ui_kit::length_field(ui, &mut d.length, "mm", 2));
        });
        state(ui, "Angle", |ui| {
            ui_kit::row(ui, "Draft", |ui| ui_kit::angle_field(ui, &mut d.angle));
        });
        state(ui, "Whole number", |ui| {
            ui_kit::row(ui, "Teeth", |ui| ui_kit::whole_number_field(ui, &mut d.whole, 1..=200, ""));
        });
        state(ui, "Scalar", |ui| {
            ui_kit::row(ui, "Scale", |ui| ui_kit::scalar_field(ui, &mut d.number, 0.0..=10.0));
        });
        state(ui, "Vector", |ui| {
            ui_kit::row(ui, "Offset", |ui| ui_kit::vector3_field(ui, &mut d.vector, -1000.0..=1000.0, "mm"));
        });
        disabled(ui, |ui| {
            ui_kit::row(ui, "Depth", |ui| ui_kit::length_field(ui, &mut d.length, "mm", 2));
        });
    },
};

pub const COUNT_FIELD: Page = Page {
    id: "count-field",
    title: "Count field",
    group: Group::Inputs,
    items: &["count_field", "count_row", "Count"],
    what: "A whole count with − and + steppers, such as the copies of a pattern. It takes an expression evaluator, so a parameter name works too.",
    usage: r#"
let limits = ui_kit::Count { min: 1, max: 24, eval: &|text| text.trim().parse().ok() };
ui_kit::count_row(ui, "Copies", &mut text, &limits);
"#,
    dos: &["Set the real minimum and maximum: the steppers stop there."],
    donts: &["Don't use a slider for a count of things."],
    demo: |ui, d| {
        state(ui, "Default", |ui| {
            if ui_kit::count_row(ui, "Copies", &mut d.count, &COUNT) {
                d.said(format!("count = {}", d.count));
            }
        });
        disabled(ui, |ui| {
            ui_kit::count_row(ui, "Copies", &mut d.count, &COUNT);
        });
    },
};

pub const SLIDER: Page = Page {
    id: "slider",
    title: "Slider",
    group: Group::Inputs,
    items: &["slider", "Slider", "mixed_slider"],
    what: "A value picked along a range, with its value at the right. For settings where the feel matters more than the exact number (opacity, blur, quality).",
    usage: r#"
ui_kit::slider(ui, &mut value, 0.0..=1.0, ui_kit::Slider::default());
ui_kit::slider(ui, &mut scale, 0.5..=2.5, ui_kit::Slider {
    step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default()
});
ui_kit::mixed_slider(ui, &mut value, 0.0..=1.0, Some("Mixed")); // several objects differ
"#,
    dos: &["Format the value the way the user thinks of it (percent, mm).", "Use `mixed_slider` when a selection holds different values."],
    donts: &["Don't add a slider to a dialog for a model dimension: dimensions scrub by dragging their label."],
    demo: |ui, d| {
        state(ui, "Default", |ui| {
            ui_kit::row(ui, "Opacity", |ui| ui_kit::slider(ui, &mut d.number, 0.0..=1.0, ui_kit::Slider::default()));
        });
        state(ui, "Percent with a step", |ui| {
            ui_kit::row(ui, "Scale", |ui| {
                ui_kit::slider(
                    ui,
                    &mut d.fraction,
                    0.0..=2.0,
                    ui_kit::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                )
            });
        });
        state(ui, "Mixed", |ui| {
            ui_kit::row(ui, "Roughness", |ui| ui_kit::mixed_slider(ui, &mut d.number, 0.0..=1.0, Some("Mixed")));
        });
        disabled(ui, |ui| {
            ui_kit::row(ui, "Opacity", |ui| ui_kit::slider(ui, &mut d.number, 0.0..=1.0, ui_kit::Slider::default()));
        });
    },
};

pub const CHECKBOX: Page = Page {
    id: "checkbox",
    title: "Checkbox",
    group: Group::Inputs,
    items: &["checkbox", "checkbox_indeterminate", "checkbox_row", "checkbox_grid", "options"],
    what: "An on/off setting with its label. A mixed box shows a selection whose items differ; a grid lays several out in columns.",
    usage: r#"
ui_kit::checkbox(ui, "Show origin", &mut on);
ui_kit::checkbox_indeterminate(ui, "Visible", &mut on, mixed);
ui_kit::checkbox_grid(ui, &mut [("Faces", &mut faces), ("Edges", &mut edges)], 2);
"#,
    dos: &["Label it with what is on when it is checked.", "Use the mixed state when several selected items differ."],
    donts: &["Don't use a checkbox for a choice between two named options: use `segmented`.", "Don't negate the label (\"Don't show…\")."],
    demo: |ui, d| {
        state(ui, "On and off (hover them)", |ui| {
            if ui_kit::checkbox(ui, "Show origin", &mut d.checked).changed() {
                d.said(format!("Show origin = {}", d.checked));
            }
            ui_kit::checkbox(ui, "Show grid", &mut d.second);
        });
        state(ui, "Mixed", |ui| {
            ui_kit::checkbox_indeterminate(ui, "Visible", &mut d.third, true);
        });
        state(ui, "Grid of two columns", |ui| {
            ui_kit::checkbox_grid(ui, &mut [("Faces", &mut d.checked), ("Edges", &mut d.second), ("Vertices", &mut d.third)], 2);
        });
        disabled(ui, |ui| {
            ui_kit::checkbox(ui, "Show origin", &mut d.checked);
            ui_kit::checkbox(ui, "Show grid", &mut d.second);
        });
    },
};

pub const PAGE_SWITCH: Page = Page {
    id: "page_switch",
    title: "Page switch",
    group: Group::Inputs,
    items: &["PageSwitch", "SelectionBar", "SelectionAction"],
    what: "Counted page navigation and actions for selected rows.",
    usage: r#"
ui_kit::PageSwitch::new("pages", &["Named", "Dimensions"])
    .counts(&[8, 41]).show(ui, &mut selected);
"#,
    dos: &["Keep page labels short.", "Use a stable id and honour reduced motion."],
    donts: &["Don't use page navigation to change a modelling option.", "Don't put counts in the page's identity."],
    demo: |ui, d| {
        for (title, id, labels, counts, reduced, selected) in [
            ("Counted pages · 140 ms ease-out", "counted_pages", &["Named", "Dimensions"][..], &[8, 41][..], false, &mut d.segment),
            ("Without counts", "uncounted_pages", &["Overview", "Details", "History"][..], &[][..], false, &mut d.choice),
            ("Reduced motion", "static_pages", &["Named", "Dimensions"][..], &[8, 41][..], true, &mut d.selected),
        ] {
            state(ui, title, |ui| {
                ui_kit::PageSwitch::new(id, labels).counts(counts).reduced_motion(reduced).show(ui, selected);
            });
        }
        disabled(ui, |ui| {
            ui_kit::PageSwitch::new("disabled_pages", &["Named", "Dimensions"]).counts(&[8, 41]).show(ui, &mut d.segment);
        });
        state(ui, "Selection actions", |ui| {
            ui_kit::SelectionBar { id: "selection_specimen", label: "3 selected", clear_label: "Clear selection" }.show(
                ui,
                &[
                    ui_kit::SelectionAction { label: "Pin", icon: "star", enabled: true },
                    ui_kit::SelectionAction { label: "Copy", icon: "copy", enabled: true },
                    ui_kit::SelectionAction { label: "Delete", icon: "delete", enabled: false },
                ],
            );
        });
    },
};

pub const SEGMENTED: Page = Page {
    id: "segmented",
    title: "Segmented control",
    group: Group::Inputs,
    items: &["segmented", "Segments", "segmented_icons", "IconSegment"],
    what: "Two to five mutually exclusive options side by side, all visible at once. An option can be unavailable and say why.",
    usage: r#"
ui_kit::segmented(ui, &mut selected, &["One side", "Two sides", "Symmetric"], ui_kit::Segments::default());
ui_kit::segmented(ui, &mut selected, &options, ui_kit::Segments {
    enabled: &[true, false, true],
    disabled: &[None, Some("Needs a closed profile"), None],
    ..Default::default()
});
"#,
    dos: &["Keep labels short; use icons only where the icon is well known.", "Give a disabled option its reason."],
    donts: &["Don't use it for more than five options: use a `dropdown`.", "Don't hide unavailable options: fade them and explain."],
    demo: |ui, d| {
        state(ui, "Default", |ui| {
            ui_kit::row(ui, "Direction", |ui| {
                if ui_kit::segmented(ui, &mut d.segment, &["One side", "Two sides", "Symmetric"], ui_kit::Segments::default()) {
                    d.said(format!("selected = {}", d.segment));
                }
            });
        });
        state(ui, "With an unavailable option (hover it)", |ui| {
            ui_kit::row(ui, "Operation", |ui| {
                ui_kit::segmented(
                    ui,
                    &mut d.choice,
                    &["Join", "Cut", "New body"],
                    ui_kit::Segments { enabled: &[true, false, true], disabled: &[None, Some("Nothing to cut yet"), None], ..Default::default() },
                );
            });
        });
        state(ui, "Icons", |ui| {
            ui_kit::row(ui, "Style", |ui| {
                ui_kit::segmented_icons(
                    ui,
                    &mut d.selected,
                    &[
                        ui_kit::IconSegment { key: "shaded", icon: "style_shaded", tip: "Shaded".into(), enabled: true },
                        ui_kit::IconSegment { key: "translucent", icon: "style_translucent", tip: "Translucent".into(), enabled: true },
                        ui_kit::IconSegment { key: "wireframe", icon: "style_wireframe", tip: "Wireframe".into(), enabled: true },
                    ],
                    &[],
                );
            });
        });
        disabled(ui, |ui| {
            ui_kit::row(ui, "Direction", |ui| ui_kit::segmented(ui, &mut d.segment, &["One side", "Two sides"], ui_kit::Segments::default()));
        });
    },
};

pub const DROPDOWN: Page = Page {
    id: "dropdown",
    title: "Dropdown",
    group: Group::Inputs,
    items: &["dropdown", "dropdown_icons", "searchable_dropdown", "SearchOption", "dropdown_menu", "choice_row"],
    what: "One choice from a list that is too long to show at once. The searchable one filters as you type, for lists of materials, fonts or parameters.",
    usage: r#"
ui_kit::dropdown(ui, "units", &mut selected, &["mm", "cm", "in"]);
ui_kit::choice_row(ui, "Units", "units", &mut selected, &["mm", "cm", "in"]); // with its label
let picked: Option<String> = ui_kit::searchable_dropdown(ui, "material", current, &mut filter, &options, None, None);
"#,
    dos: &["Use `choice_row` in a form so the label lines up.", "Switch to `searchable_dropdown` past about fifteen options."],
    donts: &["Don't use a dropdown for two or three options: use `segmented`.", "Don't open an `egui::ComboBox`: it is not the kit's popup."],
    demo: |ui, d| {
        state(ui, "Default (open it)", |ui| {
            if ui_kit::choice_row(ui, "Units", "units", &mut d.selected, &["Millimetres", "Centimetres", "Inches"]).changed() {
                d.said(format!("selected = {}", d.selected));
            }
        });
        state(ui, "With icons", |ui| {
            ui_kit::row(ui, "Style", |ui| {
                ui_kit::dropdown_icons(
                    ui,
                    "style",
                    &mut d.choice,
                    &[("Shaded", "style_shaded"), ("Hidden edges", "style_hidden_edges"), ("Wireframe", "style_wireframe")],
                )
            });
        });
        state(ui, "Searchable", |ui| {
            ui_kit::row(ui, "Material", |ui| {
                let options = [
                    ui_kit::SearchOption { value: "aluminium", label: "Aluminium 6061", handle: None },
                    ui_kit::SearchOption { value: "steel", label: "Steel, mild", handle: None },
                    ui_kit::SearchOption { value: "abs", label: "ABS plastic", handle: None },
                    ui_kit::SearchOption { value: "pla", label: "PLA plastic", handle: None },
                ];
                if let Some(picked) = ui_kit::searchable_dropdown(ui, "material", "Aluminium 6061", &mut d.filter, &options, None, None) {
                    d.said(format!("picked {picked}"));
                }
            });
        });
        disabled(ui, |ui| {
            ui_kit::choice_row(ui, "Units", "units_off", &mut d.selected, &["Millimetres", "Centimetres", "Inches"]);
        });
    },
};

pub const COLOR: Page = Page {
    id: "color",
    title: "Colour field and swatches",
    group: Group::Inputs,
    items: &["color_field", "color_field_with_opacity", "mixed_color_field", "color_swatch", "swatch_grid"],
    what: "A colour box that opens the kit's picker, and swatches for the colours already in the design, which can be dragged onto things.",
    usage: r#"
ui_kit::color_field(ui, &mut rgb);                         // [u8; 3]
ui_kit::swatch_grid(ui, &colours, |ui, c| {
    ui_kit::color_swatch(ui, ui.scope_id().with(c.id), c.colour, c.id == picked, &c.name, c.id);
});
"#,
    dos: &["Show the design's own colours as swatches before the full picker."],
    donts: &["Don't hard-code colours for UI: take them from `Tokens`."],
    demo: |ui, d| {
        state(ui, "Colour field (click it)", |ui| {
            ui_kit::row(ui, "Colour", |ui| ui_kit::color_field(ui, &mut d.rgb));
        });
        state(ui, "Swatches", |ui| {
            let t = solidcraft_theme::Tokens::get();
            let colours = [t.accent, t.axis_x, t.axis_y, t.axis_z, t.warning, t.error];
            let mut clicked = None;
            ui_kit::swatch_grid(ui, &[0usize, 1, 2, 3, 4, 5], |ui, i| {
                if ui_kit::color_swatch(ui, ui.scope_id().with(("swatch", *i)), colours[*i], d.swatch == *i, "Drag onto a face", *i).clicked() {
                    clicked = Some(*i);
                }
            });
            if let Some(i) = clicked {
                d.swatch = i;
                d.said(format!("swatch {i}"));
            }
        });
        disabled(ui, |ui| {
            ui_kit::row(ui, "Colour", |ui| ui_kit::color_field(ui, &mut d.rgb));
        });
    },
};

pub const SEARCH_FIELD: Page = Page {
    id: "search-field",
    title: "Search field",
    group: Group::Inputs,
    items: &["search_field", "menu_filter"],
    what: "A field that filters a list as you type, with a magnifier and a clear button. `menu_filter` is the compact one at the top of a long menu.",
    usage: r#"
ui_kit::search_field(ui, ui.scope_id().with("search"), &mut query, "Search parameters");
ui_kit::menu_filter(ui, ui.scope_id().with("filter"), &mut query, "Filter");
"#,
    dos: &["Filter as the user types; no Search button.", "Say what is searched in the hint."],
    donts: &["Don't clear the query when the list refreshes."],
    demo: |ui, d| {
        state(ui, "Default", |ui| {
            ui_kit::search_field(ui, ui.scope_id().with("search"), &mut d.search, "Search parameters");
        });
        state(ui, "Menu filter", |ui| {
            ui_kit::menu_filter(ui, ui.scope_id().with("filter"), &mut d.search, "Filter");
        });
        disabled(ui, |ui| {
            ui_kit::search_field(ui, ui.scope_id().with("search_off"), &mut d.search, "Search parameters");
        });
    },
};

pub const CHIPS: Page = Page {
    id: "chips",
    title: "Chips and toggles",
    group: Group::Inputs,
    items: &["choice_chip", "add_choice", "preset_chips", "PresetChip", "toggle_icon", "tool_choices", "ToolChoice"],
    what: "Small selectable chips for a choice among named things (shots, presets), quick-pick chips under a number field, an icon that toggles a mode on and off, and a palette of tools.",
    usage: r#"
if ui_kit::choice_chip(ui, "shot1", "Shot 1", selected).clicked() { /* select */ }
if ui_kit::add_choice(ui, "Add shot").clicked() { /* add */ }
if let Some(i) = ui_kit::preset_chips(ui, "Finger gap", &chips) { /* apply values[i] */ }
ui_kit::toggle_icon(ui, "Alignment", "Centre", &mut centred, "pattern_center");
"#,
    dos: &["End a chip list with `add_choice` when the user can add more."],
    donts: &["Don't use chips for settings that are just on or off: use a `checkbox`."],
    demo: |ui, d| {
        state(ui, "Choice chips", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["Shot 1", "Shot 2", "Shot 3"].iter().enumerate() {
                    if ui_kit::choice_chip(ui, &format!("shot{i}"), name, d.choice == i).clicked() {
                        d.choice = i;
                        d.said(format!("{name} chosen"));
                    }
                }
                if ui_kit::add_choice(ui, "Add shot").clicked() {
                    d.said("add");
                }
            });
        });
        state(ui, "Quick-pick presets", |ui| {
            let value_id = ui.make_persistent_id("gallery_preset_gap");
            let mut gap = ui.data(|data| data.get_temp::<f64>(value_id)).unwrap_or(15.0);
            ui_kit::row(ui, "Finger gap", |ui| ui_kit::number_field(ui, &mut gap, 0.0..=100.0, 1.0, " mm"));
            let values = [10.0, 15.0, 20.0, 25.0, 30.0];
            let labels = ["10", "15", "20", "25", "30"];
            let targets = ["gallery:preset:10", "gallery:preset:15", "gallery:preset:20", "gallery:preset:25", "gallery:preset:30"];
            let chips: Vec<_> = values
                .iter()
                .zip(labels)
                .zip(targets)
                .map(|((&v, label), target)| ui_kit::PresetChip { label, target, selected: (gap - v).abs() < 1e-9, enabled: true })
                .collect();
            if let Some(index) = ui_kit::preset_chips(ui, "Finger gap", &chips) {
                gap = values[index];
                d.said(format!("preset {} mm", labels[index]));
            }
            ui.data_mut(|data| data.insert_temp(value_id, gap));
        });
        state(ui, "Toggle icon", |ui| {
            ui_kit::toggle_icon(ui, "Alignment", "Centre", &mut d.checked, "pattern_center");
        });
        state(ui, "Tool choices", |ui| {
            let choices = [
                ui_kit::ToolChoice { key: "line", icon: "line", label: "Line", enabled: true },
                ui_kit::ToolChoice { key: "arc", icon: "arc3", label: "Arc", enabled: true },
                ui_kit::ToolChoice { key: "spline", icon: "spline", label: "Spline", enabled: false },
            ];
            if let Some(key) = ui_kit::tool_choices(ui, "Draw", "line", &choices) {
                d.said(format!("tool {key}"));
            }
        });
        disabled(ui, |ui| {
            ui_kit::choice_chip(ui, "shot_off", "Shot 1", true);
        });
    },
};

pub const ROWS: Page = Page {
    id: "rows",
    title: "Form rows",
    group: Group::Inputs,
    items: &["row", "text_row", "hint_row", "checked_row", "choice_row", "count_row", "value_pair", "settings_form", "caption", "warning_caption"],
    what: "A label in the form's label column and a control beside it. Every dialog is built from rows, so labels line up and the keyboard moves through them in order.",
    usage: r#"
ui_kit::row(ui, "Depth", |ui| ui_kit::length_field(ui, &mut depth, "mm", 2));
ui_kit::text_row(ui, "Name", &mut name, "Body1");
let (changed, response) = ui_kit::checked_row(ui, "Name", &mut name, "Required", warning);
ui_kit::value_pair(ui, "Position", [&mut x, &mut y], ["X", "Y"], None);
ui_kit::caption(ui, "Depth", "Measured from the sketch plane");
"#,
    dos: &["Use a `row` for every labelled control in a dialog.", "Put an explanation under its row with `caption`, aligned to the label."],
    donts: &[
        "Don't lay out labels and fields with `ui.horizontal`.",
        "Don't add rows to an existing dialog without the owner's review and a 1280×720 screenshot.",
    ],
    demo: |ui, d| {
        state(ui, "Rows", |ui| {
            ui_kit::text_row(ui, "Name", &mut d.text, "Body1");
            ui_kit::hint_row(ui, "Tag", &mut d.empty, "Optional");
            ui_kit::row(ui, "Depth", |ui| ui_kit::length_field(ui, &mut d.length, "mm", 2));
            ui_kit::caption(ui, "Depth", "Measured from the sketch plane");
        });
        state(ui, "Error", |ui| {
            ui_kit::checked_row(ui, "Name", &mut d.empty, "Required", Some("A name is required"));
            ui_kit::warning_caption(ui, "Name", "Names must be unique in the design");
        });
        state(ui, "Value pair", |ui| {
            let mut x = format!("{}", d.vector[0]);
            let mut y = format!("{}", d.vector[1]);
            ui_kit::value_pair(ui, "Position", [&mut x, &mut y], ["X", "Y"], None);
        });
        state(ui, "Settings form (a wider label column)", |ui| {
            ui_kit::settings_form(ui, 160.0, |ui| {
                ui_kit::choice_row(ui, "Default units", "rows_units", &mut d.selected, &["Millimetres", "Inches"]);
            });
        });
        disabled(ui, |ui| {
            ui_kit::text_row(ui, "Name", &mut d.text, "Body1");
        });
    },
};
