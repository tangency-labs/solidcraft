//! The plugin UI vocabulary: every kit control a plugin may name, each drawn by exactly one kit
//! function. Adding an entry grows the plugin API; it goes to review with 1280x720 pictures
//! (docs/design/plugin-ui.md). Names and props are frozen once released; only `draw` follows the kit.

use serde_json::Value;

use super::{Control, Event, Fallback, Prop};
use crate::{Button, Slider, Text, button, checkbox, row, slider, text, text_field_reserving};

pub static CONTROLS: &[Control] = &[
    Control {
        name: "column",
        since: 2,
        summary: "Its children, one under the other.",
        children: true,
        props: &[],
        events: &[],
        draw: |ui, node, out| {
            ui.vertical(|ui| node.children(ui, out));
        },
    },
    Control {
        name: "line",
        since: 2,
        summary: "Its children side by side, wrapping when the panel is narrow.",
        children: true,
        props: &[],
        events: &[],
        draw: |ui, node, out| {
            ui.horizontal_wrapped(|ui| node.children(ui, out));
        },
    },
    Control {
        name: "label",
        since: 2,
        summary: "A line of text.",
        children: false,
        props: &[
            Prop::text("text", "The text.").required(),
            Prop::choice("role", &["note", "hint", "heading"], "`hint` for dim help text, `heading` above a group.").fixed(),
        ],
        events: &[],
        draw: |ui, node, out| {
            let shown = node.text("text", out);
            // The style's key names the text's scenario handle; the plugin-scoped one keeps two
            // plugins' labels apart.
            let key = out.handle(node);
            let style = match node.text("role", out).as_str() {
                "hint" => Text::Hint(&key),
                "heading" => Text::Heading(&key),
                _ => Text::Note(&key),
            };
            let response = text(ui, &shown, style);
            out.publish(node, &response);
        },
    },
    Control {
        name: "paragraph",
        since: 4,
        summary: "Plain text wrapped to the panel width. Never a link.",
        children: false,
        props: &[Prop::text("text", "The plugin's own words.").required()],
        events: &[],
        draw: |ui, node, out| {
            let response = crate::paragraph(ui, &node.text("text", out));
            out.publish(node, &response);
        },
    },
    Control {
        name: "heading",
        since: 4,
        summary: "A panel heading above a label's heading role.",
        children: false,
        props: &[Prop::text("text", "The heading's words.").required()],
        events: &[],
        draw: |ui, node, out| {
            let response = crate::heading(ui, &node.text("text", out));
            out.publish(node, &response);
        },
    },
    Control {
        name: "image",
        since: 4,
        summary: "A still picture from the plugin package, bounded to the panel width.",
        children: false,
        props: &[
            Prop::text("file", "The package-relative picture path.").required().fixed(),
            Prop::text("alt", "A description of the picture."),
        ],
        events: &[],
        draw: |ui, node, out| {
            let file = node.text("file", out);
            let id = egui::Id::unique(("plugin-ui-image", out.host.prefix, file.as_str()));
            let texture = ui.ctx().data_mut(|data| data.get_temp::<egui::load::SizedTexture>(id));
            let alt = node.text("alt", out);
            let response = if let Some(texture) = texture {
                crate::picture(ui, texture, &alt)
            } else {
                crate::paragraph(ui, &alt)
            };
            out.publish(node, &response);
        },
    },
    Control {
        name: "button",
        since: 2,
        summary: "A push button. Runs its entry when pressed.",
        children: false,
        props: &[
            Prop::text("label", "What the button says.").required(),
            Prop::choice("tone", &["normal", "primary"], "`primary` for the panel's main action.").fixed(),
            Prop::flag("enabled", "Off greys the button out.").or(Fallback::Flag(true)),
        ],
        events: &[Event::PRESS],
        draw: |ui, node, out| {
            let label = node.text("label", out);
            let options = if node.text("tone", out) == "primary" { Button::Primary } else { Button::Normal };
            // Not `Button::Enabled`: that one looks the label up in the app's catalogues.
            let response = ui.add_enabled_ui(node.flag("enabled", out), |ui| button(ui, label, options)).inner;
            out.publish(node, &response);
            if response.clicked() {
                out.press(node);
            }
        },
    },
    Control {
        name: "checkbox",
        since: 2,
        summary: "An on/off box with its label. Sends the new state when clicked.",
        children: false,
        props: &[Prop::text("label", "What it turns on.").required(), Prop::flag("value", "On or off.")],
        events: &[Event::CHANGE],
        draw: |ui, node, out| {
            let label = node.text("label", out);
            let source = node.flag("value", out);
            let mut on = out.shown(ui, node, Value::Bool(source)).as_bool().unwrap_or(source);
            let response = checkbox(ui, &label, &mut on);
            out.publish(node, &response);
            if response.changed() {
                out.hold(ui, node, Value::Bool(source), Value::Bool(on));
                out.change(node, Value::Bool(on));
            }
        },
    },
    Control {
        name: "slider",
        since: 2,
        summary: "A number picked on a track, in a labelled row. Sends the value when let go.",
        children: false,
        props: &[
            Prop::text("label", "The row's label.").required(),
            Prop::number("value", "The value."),
            Prop::number("min", "The lowest value.").fixed(),
            Prop::number("max", "The highest value.").or(Fallback::Number(1.0)).fixed(),
            Prop::number("step", "The step between values; 0 for any value.").fixed(),
        ],
        events: &[Event::CHANGE],
        draw: |ui, node, out| {
            let label = node.text("label", out);
            let (min, max) = (node.number("min", out), node.number("max", out));
            let (min, max) = if min <= max { (min, max) } else { (max, min) };
            let source = node.number("value", out).clamp(min, max);
            let mut value = out.shown(ui, node, number(source)).as_f64().unwrap_or(source);
            let step = node.number("step", out);
            let options = Slider { step: (step > 0.0).then_some(step), ..Default::default() };
            let response = row(ui, &label, |ui| slider(ui, &mut value, min..=max, options));
            out.publish(node, &response);
            if response.changed() || response.dragged() {
                out.hold(ui, node, number(source), number(value));
            }
            let finished = response.drag_stopped() || (response.changed() && !response.dragged());
            if finished && value != source {
                out.change(node, number(value));
            }
        },
    },
    Control {
        name: "file",
        since: 3,
        summary: "A file's path in a labelled row, with Browse… for the system's file dialog. Sends the path when one is chosen, or typed and confirmed with Enter or by leaving the field.",
        children: false,
        props: &[
            Prop::text("label", "The row's label, and the file dialog's title.").required(),
            Prop::text("value", "The path shown."),
            Prop::extensions("extensions", "What Browse offers: extensions without dots, comma-separated (`stl,obj`). Any file when left out. A typed path of another kind is still sent.")
                .fixed(),
            Prop::choice(
                "grant",
                &["none", "read"],
                "`read` lets the entry its change runs read the chosen file, and only that file, for that run (capability `folders@0.1`). Nothing is remembered.",
            )
            .fixed(),
        ],
        events: &[Event::CHANGE],
        draw: |ui, node, out| {
            let label = node.text("label", out);
            let source = node.text("value", out);
            // Once the user edits the text it is theirs while the field has focus; then the usual
            // draft holds it until the plugin's value follows. Until they do, the field shows the
            // plugin's value, and leaving it sends nothing: with `grant` a path sent is a path
            // the plugin may read.
            let editing = ui.scope_id().with(("plugin-ui-file-text", node.id));
            let typed = ui.ctx().data_mut(|data| data.get_temp::<String>(editing));
            let mut edited = typed.is_some();
            let mut path = typed.unwrap_or_else(|| {
                out.shown(ui, node, Value::String(source.clone())).as_str().map_or_else(|| source.clone(), str::to_owned)
            });
            let (mut enter, mut browse) = (false, None);
            let response = row(ui, &label, |ui| {
                let Some(words) = out.browse_words() else {
                    let (pressed, response) = text_field_reserving(ui, &mut path, "", 0.0);
                    enter = pressed;
                    return response;
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    browse = Some(button(ui, words, Button::Normal));
                    let (pressed, response) = text_field_reserving(ui, &mut path, "", 0.0);
                    enter = pressed;
                    response
                })
                .inner
            });
            out.publish(node, &response);
            edited |= response.changed();
            if !response.has_focus() {
                ui.ctx().data_mut(|data| data.remove::<String>(editing));
            } else if edited {
                ui.ctx().data_mut(|data| data.insert_temp(editing, path.clone()));
            }
            if edited && (enter || response.lost_focus()) && path != source {
                out.hold(ui, node, Value::String(source), Value::String(path.clone()));
                out.change(node, Value::String(path));
            }
            if let Some(browse) = browse {
                solidcraft_ui_registry::publish_rect(&format!("{}:browse", out.handle(node)), browse.rect);
                if browse.clicked() {
                    out.browse(node);
                }
            }
            if node.text("grant", out) == "read" {
                let key = format!("{}:read-once", out.handle(node));
                let note = text(ui, out.read_once_words(), Text::Note(&key));
                solidcraft_ui_registry::publish_rect(&key, note.rect);
            }
        },
    },
];

fn number(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}
