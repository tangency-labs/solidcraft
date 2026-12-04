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

fn show<'a>(host: &mut impl ToolBody, target: &'a str, field: &'a Field, row: Row<'a>) {
    let row = if let Some(tip) = &field.tip { row.with_help(tip) } else { row };
    host.show([row.target(target).enabled(field.enabled)]);
}

pub(super) fn field_row(app: &SolveApp, ui: &mut egui::Ui, plugin: &Listed, field: &Field, input: &mut Input) -> (bool, bool) {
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
) -> (bool, bool) {
    if !field.visible {
        return (false, false);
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
        return (false, changed);
    }
    let mut browse = false;
    let edited = match (&field.kind, &mut *input) {
        (Kind::Number { min, max, step, unit, .. }, Input::Number(value)) => {
            let before = *value;
            let speed = step.unwrap_or_else(|| match (min, max) {
                (Some(lo), Some(hi)) if hi > lo => ((hi - lo) / 200.0).min(1.0),
                _ => 0.1,
            });
            let suffix = unit.as_ref().map(|u| format!(" {u}")).unwrap_or_default();
            show(
                host,
                &target,
                field,
                Row::numeric(&id, Numeric::Number(&label, value, min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY), speed, &suffix)),
            );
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
                        label: &label,
                        value: text,
                        placeholder: tr!(app, "ui.plugin_dialog_choose"),
                        options: names().zip(targets.iter().map(String::as_str)).collect(),
                        pending: families.is_none().then(|| tr!(app, "sketch_text.loading_fonts")),
                    },
                ),
            );
            *text != before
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
    (browse, edited || preset_picked)
}

/// Quick-pick preset chips under a `number` or `integer` field, aligned with its input box.
fn preset_row(host: &mut impl ToolBody, id: &str, label: &str, field: &Field, input: &mut Input) -> bool {
    let Some(presets) = &field.layout.presets else { return false };
    match (&field.kind, presets) {
        (Kind::Number { .. }, Presets::Number(values)) => {
            let current = match input {
                Input::Number(v) => Some(*v),
                Input::Typed(text) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
                _ => None,
            };
            let labels: Vec<String> = values.iter().map(|&v| format_preset_number(v)).collect();
            let targets: Vec<String> = labels.iter().map(|l| format!("plugin_dialog:preset:{}:{l}", field.key)).collect();
            let items: Vec<QuickPick<'_>> = values
                .iter()
                .zip(labels.iter())
                .zip(targets.iter())
                .map(|((&v, text), target)| QuickPick {
                    label: text,
                    target,
                    selected: current.is_some_and(|c| (c - v).abs() <= 1e-9 * v.abs().max(1.0)),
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
