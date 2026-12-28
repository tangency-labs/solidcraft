//! Present a plugin's schema values with the same controls used by built-in commands.
use super::{Field, Input, Kind, Listed, stored_input, within};
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, desktop_fields};
use crate::tool_form::{Accessory, Field as Row, Numeric, QuickPick, register_choice_image};
use craft_plugin::layout::{Presets, format_preset_number};
use serde_json::Value;

/// Register decoded package artwork on the desktop before presenting its semantic resource IDs.
fn images(ui: &egui::Ui, plugin: &Listed, field: &Field) -> Vec<Option<String>> {
    let artwork = plugin.swatches.get();
    let has_tiles = field.swatches.iter().chain(&field.pictures).any(Option::is_some);
    if artwork.is_none() && has_tiles {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    if has_tiles {
        field
            .available
            .iter()
            .map(|i| {
                let artwork = artwork?;
                let picture = field.pictures.get(*i).and_then(Option::as_ref).and_then(|rel| artwork.pictures.get(rel).map(|p| ("picture", rel, p)));
                let (kind, rel, image) =
                    picture.or_else(|| field.swatches.get(*i)?.as_ref().and_then(|rel| artwork.swatches.get(rel).map(|p| ("swatch", rel, p))))?;
                let key = format!("{}:{kind}:{rel}", plugin.id);
                register_choice_image(ui.ctx(), &key, image.texture(ui.ctx()));
                Some(key)
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    }
}

/// Whether a number field is a length in millimetres: its own unit is `mm`, not one a sibling
/// choice sets (`x-solidcraft-unit-from`), where the plugin reads the number in the chosen unit.
pub(super) fn is_length(field: &Field) -> bool {
    field.layout.unit_from.is_none() && matches!(&field.kind, Kind::Number { unit: Some(unit), .. } if unit.trim() == "mm")
}

fn show<'a>(host: &mut impl ToolBody, target: &'a str, field: &'a Field, row: Row<'a>) {
    let row = if let Some(tip) = &field.tip { row.with_help(tip) } else { row };
    host.show([row.target(target).enabled(field.enabled)]);
}

pub(super) fn field_row(app: &SolveApp, ui: &mut egui::Ui, plugin: &Listed, field: &Field, input: &mut Input) -> (bool, bool, Option<String>) {
    let images = if matches!(input, Input::Choice(_)) { images(ui, plugin, field) } else { Vec::new() };
    desktop_fields(ui, |host| describe_field(app, host, plugin, field, input, images))
}

pub(super) fn describe_field(
    app: &SolveApp,
    host: &mut impl ToolBody,
    plugin: &Listed,
    field: &Field,
    input: &mut Input,
    images: Vec<Option<String>>,
) -> (bool, bool, Option<String>) {
    if !field.visible {
        return (false, false, None);
    }
    let label = if field.required { format!("{} *", field.label) } else { field.label.clone() };
    let id = format!("plugin_field_{}", field.key);
    let target = format!("plugin_dialog:field:{}", field.key);
    let hint = if field.required { tr!(app, "ui.plugin_dialog_required_hint") } else { "" };
    if let Input::Raw(text) = input {
        let mut changed = false;
        show(host, &target, field, Row::tracked_text(&id, &label, text, "", &mut changed));
        if changed
            && let Ok(v) = serde_json::from_str(text)
            && let Some(parsed) = stored_input(field, &v)
        {
            *input = parsed;
        }
        changed |= preset_row(host, &id, &label, field, input);
        return (false, changed, None);
    }
    let mut browse = false;
    let mut highlighted = None;
    let edited = match (&field.kind, &mut *input) {
        (Kind::Number { min, max, step, unit, .. }, Input::Number(value)) => {
            let before = *value;
            let speed = step.unwrap_or_else(|| match (min, max) {
                (Some(lo), Some(hi)) if hi > lo => ((hi - lo) / 200.0).min(1.0),
                _ => 0.1,
            });
            let range = min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY);
            let suffix = unit.as_ref().map(|u| format!(" {u}")).unwrap_or_default();
            let control = if is_length(field) {
                // A length in millimetres is shown and typed as the built-in lengths are: in the
                // design's units, taking arithmetic and explicit units ("1/4 in"). The plugin
                // still gets millimetres.
                Numeric::BoundedLength(&label, value, &app.session.doc.units, app.preferences.length_decimals, range, speed)
            } else {
                Numeric::Number(&label, value, range, speed, &suffix)
            };
            show(host, &target, field, Row::numeric(&id, control));
            before != *value
        }
        (Kind::Integer { min, max, unit }, Input::Integer(value)) => {
            let before = *value;
            let suffix = unit.as_ref().map(|u| format!(" {u}")).unwrap_or_default();
            show(
                host,
                &target,
                field,
                Row::numeric(&id, Numeric::Integer(&label, value, min.unwrap_or(i64::MIN)..=max.unwrap_or(i64::MAX), &suffix)),
            );
            before != *value
        }
        (Kind::Number { unit, .. } | Kind::Integer { unit, .. }, Input::Typed(text)) => {
            // A length without a number yet is typed in the design's units, like the others.
            let unit = if is_length(field) { &Some(app.session.doc.units.clone()) } else { unit };
            let hint = match (field.required, unit) {
                (true, Some(unit)) => format!("{hint} ({unit})"),
                (_, Some(unit)) => unit.clone(),
                (_, None) => hint.to_owned(),
            };
            let mut changed = false;
            show(host, &target, field, Row::tracked_text(&id, &label, text, &hint, &mut changed));
            changed
        }
        (Kind::Boolean, Input::Boolean(value)) => {
            let before = *value;
            show(host, &target, field, Row::toggle(&id, &label, value));
            before != *value
        }
        (Kind::Choice { titles, .. }, Input::Choice(chosen)) => {
            let before = *chosen;
            let valid = chosen.and_then(|i| field.available.iter().position(|v| *v == i));
            let placeholder = chosen
                .filter(|_| valid.is_none())
                .and_then(|i| titles.get(i))
                .map(String::as_str)
                .unwrap_or_else(|| tr!(app, "ui.plugin_dialog_choose"));
            if images.iter().any(Option::is_some) {
                let mut selected = valid;
                show(
                    host,
                    &target,
                    field,
                    Row::accessory(
                        &id,
                        Accessory::ImageChoice {
                            label: &label,
                            titles: field.available.iter().filter_map(|i| titles.get(*i).cloned()).collect(),
                            images,
                            selected: &mut selected,
                            placeholder,
                            search_hint: if field.pictured { app.tr_by_id("Search") } else { tr!(app, "ui.plugin_swatch_search") },
                            preview: field.pictured,
                        },
                    ),
                );
                if selected != valid {
                    *chosen = selected.and_then(|i| field.available.get(i).copied());
                }
            } else {
                let lead = valid.is_none();
                let labels: Vec<_> = lead
                    .then_some(placeholder)
                    .into_iter()
                    .chain(field.available.iter().filter_map(|i| titles.get(*i).map(String::as_str)))
                    .collect();
                let original = valid.unwrap_or(0);
                let mut index = original;
                let icons = (!field.images.is_empty())
                    .then(|| {
                        field
                            .available
                            .iter()
                            .map(|i| field.images.get(*i).and_then(|rel| plugin.images.get(rel)).map(String::as_str))
                            .collect::<Option<Vec<_>>>()
                    })
                    .flatten();
                if let Some(icons) = icons {
                    let options = labels.into_iter().zip(lead.then_some(crate::plugin_images::GENERIC).into_iter().chain(icons)).collect();
                    show(host, &target, field, Row::accessory(&id, Accessory::IconChoice { label: &label, options, selected: &mut index }));
                } else {
                    show(host, &target, field, Row::choice(&id, &label, &mut index, &labels));
                }
                if index != original {
                    *chosen = index.checked_sub(usize::from(lead)).and_then(|i| field.available.get(i).copied());
                }
            }
            *chosen != before
        }
        (Kind::Text { .. }, Input::Text(text)) if field.font => {
            let before = text.clone();
            let families = host.font_families();
            let names =
                || std::iter::once(solidcraft_engine::sketch::DEFAULT_FONT_FAMILY).chain(families.iter().flat_map(|f| f.iter().map(String::as_str)));
            let targets = names().map(|name| format!("plugin_dialog:font:{}:{name}", field.key)).collect::<Vec<_>>();
            show(
                host,
                &target,
                field,
                Row::accessory(
                    &format!("plugin_font_{}", field.key),
                    Accessory::FilteredChoice {
                        highlighted: &mut highlighted,
                        label: &label,
                        value: text,
                        placeholder: tr!(app, "ui.plugin_dialog_choose"),
                        options: names().zip(targets.iter().map(String::as_str)).collect(),
                        pending: families.is_none().then(|| tr!(app, "sketch_text.loading_fonts")),
                        font_preview: Some(solidcraft_ui_intent::form::FontPreview::Sketch),
                    },
                ),
            );
            *text != before
        }
        // A listed string: a dropdown of the titles the hook's reply gives, sending the value of
        // the one chosen. A value the list doesn't offer stays shown, as the first entry, until
        // another is chosen.
        (Kind::Text { .. }, Input::Text(text)) if !super::listed_choices(field).is_empty() => {
            let options = super::listed_choices(field);
            let current = options.iter().position(|(value, _)| value == text);
            let lead = current.is_none();
            let placeholder = if text.is_empty() { tr!(app, "ui.plugin_dialog_choose") } else { text.as_str() };
            let labels: Vec<&str> = lead.then_some(placeholder).into_iter().chain(options.iter().map(|(_, title)| title.as_str())).collect();
            let original = current.map_or(0, |i| i + usize::from(lead));
            let mut index = original;
            show(host, &target, field, Row::choice(&id, &label, &mut index, &labels));
            match index.checked_sub(usize::from(lead)).and_then(|i| options.get(i)) {
                Some((value, _)) if index != original => {
                    *text = value.clone();
                    true
                }
                _ => false,
            }
        }
        (Kind::Text { directory: true, .. }, Input::Text(text)) if !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some() => {
            let before = text.clone();
            let action_target = format!("plugin_dialog:browse:{}", field.key);
            show(
                host,
                &target,
                field,
                Row::accessory(
                    &id,
                    Accessory::TextAction {
                        label: &label,
                        value: text,
                        hint,
                        action: tr!(app, "ui.plugin_dialog_browse"),
                        target: &action_target,
                        clicked: &mut browse,
                    },
                ),
            );
            *text != before
        }
        (Kind::Text { .. }, Input::Text(text)) => {
            let mut changed = false;
            show(host, &target, field, Row::tracked_text(&id, &label, text, hint, &mut changed));
            changed
        }
        _ => false,
    };
    let preset_picked = preset_row(host, &id, &label, field, input);
    (browse, edited || preset_picked, highlighted)
}

/// Quick-pick preset chips under a `number` or `integer` field, aligned with its input box.
fn preset_row(host: &mut impl ToolBody, id: &str, label: &str, field: &Field, input: &mut Input) -> bool {
    let Some(presets) = &field.layout.presets else { return false };
    match (&field.kind, presets) {
        (Kind::Number { .. }, Presets::Number(values)) => {
            let current = match input {
                Input::Number(v) => Some(*v),
                Input::Typed(text) => super::typed_number(field, text),
                _ => None,
            };
            // Allow for unit conversion and arithmetic, but highlight only the nearest
            // qualifying preset. An exact match always has the smallest distance.
            let selected = current.and_then(|current| {
                values
                    .iter()
                    .copied()
                    .filter(|&v| (current - v).abs() <= 1e-9 * v.abs().max(1.0))
                    .min_by(|a, b| (current - a).abs().total_cmp(&(current - b).abs()))
            });
            let mut labels: Vec<String> = values.iter().map(|&v| format_preset_number(v)).collect();
            let targets: Vec<String> = labels.iter().map(|l| format!("plugin_dialog:preset:{}:{l}", field.key)).collect();
            // A length preset is in millimetres. In other design units a bare number in a
            // default-less field would be read in those units instead.
            if field.length_scale.is_some_and(|scale| scale != 1.0) {
                for text in &mut labels {
                    text.push_str(" mm");
                }
            }
            let items: Vec<QuickPick<'_>> = values
                .iter()
                .zip(labels.iter())
                .zip(targets.iter())
                .map(|((&v, text), target)| QuickPick {
                    label: text,
                    target,
                    selected: selected == Some(v),
                    enabled: field.enabled && within(&field.kind, &Value::from(v)),
                })
                .collect();
            let mut chosen = None;
            host.show([Row::accessory(&format!("{id}_presets"), Accessory::QuickPicks { label, items, chosen: &mut chosen }).enabled(field.enabled)]);
            if let Some(index) = chosen
                && let Some(&v) = values.get(index)
                && let Some(formatted) = labels.get(index)
            {
                match input {
                    Input::Number(current) => *current = v,
                    Input::Typed(text) => *text = formatted.clone(),
                    Input::Raw(_) => *input = Input::Number(v),
                    _ => return false,
                }
                return true;
            }
            false
        }
        (Kind::Integer { .. }, Presets::Integer(values)) => {
            let current = match input {
                Input::Integer(v) => Some(*v),
                Input::Typed(text) => text.trim().parse::<i64>().ok(),
                _ => None,
            };
            let labels: Vec<String> = values.iter().map(i64::to_string).collect();
            let targets: Vec<String> = labels.iter().map(|l| format!("plugin_dialog:preset:{}:{l}", field.key)).collect();
            let items: Vec<QuickPick<'_>> = values
                .iter()
                .zip(labels.iter())
                .zip(targets.iter())
                .map(|((&v, text), target)| QuickPick {
                    label: text,
                    target,
                    selected: current == Some(v),
                    enabled: field.enabled && within(&field.kind, &Value::from(v)),
                })
                .collect();
            let mut chosen = None;
            host.show([Row::accessory(&format!("{id}_presets"), Accessory::QuickPicks { label, items, chosen: &mut chosen }).enabled(field.enabled)]);
            if let Some(index) = chosen
                && let Some(&v) = values.get(index)
                && let Some(formatted) = labels.get(index)
            {
                match input {
                    Input::Integer(current) => *current = v,
                    Input::Typed(text) => *text = formatted.clone(),
                    Input::Raw(_) => *input = Input::Integer(v),
                    _ => return false,
                }
                return true;
            }
            false
        }
        _ => false,
    }
}
