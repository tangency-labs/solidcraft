//! Shared controls for personal Hole presets and Sheet Rules. Storage stays with each tool.
use super::{Accessory, Content, Control, Field};
use crate::dialogs::tool_body::{ToolBody, render};
use solidcraft_ui_text::tr_by_id;
use std::borrow::Cow;

/// Hand a host a borrowed caption, including when a source formats one on demand.
fn captions<'a>(get: impl Fn(usize) -> Option<Cow<'a, str>>) -> impl Fn(usize, &mut dyn FnMut(&str)) {
    move |index, visit| {
        if let Some(name) = get(index) {
            visit(&name);
        }
    }
}

/// The open list may describe options in more detail than the selected value.
pub(crate) fn pick<'a>(
    host: &mut impl ToolBody,
    id: &str,
    label: &str,
    display: &str,
    active: Option<usize>,
    count: usize,
    caption: impl Fn(usize) -> Option<Cow<'a, str>>,
) -> Option<usize> {
    let target = format!("dialog:{label}");
    let mut selected = None;
    render(
        host,
        [Field::accessory(
            id,
            Accessory::SavedChoice { label, display, count, with_caption: &captions(caption), active, selected: &mut selected, save: None },
        )
        .target(&target)],
    );
    selected
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NamePrompt {
    pub name: String,
    pub renaming: bool,
    /// Serialized record snapshot when Rename started, so confirming never renames a different
    /// record that took the same name in another tab (#33554).
    pub target: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PersonalState {
    pub selected: String,
    pub prompt: Option<NamePrompt>,
    /// Serialized record snapshot when Delete was clicked; `None` when not confirming (#33554).
    pub confirming_delete: Option<serde_json::Value>,
    pub error: Option<&'static str>,
}

/// Whether `current` still matches the record snapshot captured when a pending action opened.
pub(crate) fn same_record<T: serde::Serialize>(current: &T, expected: &serde_json::Value) -> bool {
    serde_json::to_value(current).ok().as_ref() == Some(expected)
}

pub(crate) struct Personal<'a> {
    pub prefix: &'a str,
    pub label: &'a str,
    pub count: usize,
    pub name: &'a dyn Fn(usize) -> Option<&'a str>,
    pub active: Option<usize>,
    pub selected: &'a str,
    pub modified: bool,
    pub confirming: bool,
    pub error: Option<&'a str>,
}

#[derive(Default)]
pub(crate) struct PersonalIntent {
    pub select: Option<String>,
    pub overwrite: bool,
    pub save: bool,
    pub rename: bool,
    pub delete: bool,
    pub confirm: bool,
    pub cancel: bool,
}

pub(crate) fn personal(host: &mut impl ToolBody, spec: Personal<'_>) -> PersonalIntent {
    let mut intent = PersonalIntent::default();
    let text = |name| format!("{}.{name}", spec.prefix);
    render(host, [Field::hint("scope", tr_by_id(&text("scope")))]);
    let empty_key = text("select");
    let empty = tr_by_id(&empty_key);
    let chosen = spec.active.is_some();
    let display = match (chosen, spec.modified) {
        (false, _) => Cow::Borrowed(empty),
        (true, false) => Cow::Borrowed(spec.selected),
        (true, true) => Cow::Owned(format!("* {}", spec.selected)),
    };
    let picker_key = format!("{}.{}", spec.prefix, spec.label);
    let picker_target = format!("dialog:{picker_key}");
    let save_target = format!("dialog:{}:overwrite", spec.prefix);
    let active = Some(spec.active.map_or(0, |index| index + 1));
    let caption = |index: usize| if index == 0 { Some(Cow::Borrowed(empty)) } else { (spec.name)(index - 1).map(Cow::Borrowed) };
    let mut selected = None;
    render(
        host,
        [Field::accessory(
            "selection",
            Accessory::SavedChoice {
                label: &picker_key,
                display: &display,
                count: spec.count.saturating_add(1),
                with_caption: &captions(caption),
                active,
                selected: &mut selected,
                save: Some((tr_by_id(&text("overwrite")), &save_target, spec.modified, &mut intent.overwrite)),
            },
        )
        .target(&picker_target)],
    );
    if let Some(index) = selected {
        intent.select = Some(if index == 0 { String::new() } else { (spec.name)(index - 1).unwrap_or_default().to_owned() });
    }
    let keys = ["save", "rename", "delete"].map(text);
    let targets = ["save", "rename", "delete"].map(|action| format!("dialog:{}:{action}", spec.prefix));
    let buttons = targets
        .iter()
        .zip(&keys)
        .zip([true, chosen, chosen])
        .zip([&mut intent.save, &mut intent.rename, &mut intent.delete])
        .map(|(((target, label), enabled), clicked)| (target.as_str(), tr_by_id(label), enabled, clicked))
        .collect();
    render(host, [Field::control("preset_actions", Control::Actions { buttons })]);
    if spec.confirming {
        let confirm = format!("dialog:{}:confirm_delete", spec.prefix);
        let cancel = format!("dialog:{}:cancel_delete", spec.prefix);
        render(
            host,
            [
                Field::hint("confirmation", tr_by_id(&text("delete_prompt"))),
                Field::control(
                    "confirm_actions",
                    Control::Actions {
                        buttons: vec![
                            (&confirm, tr_by_id(&text("confirm_delete")), true, &mut intent.confirm),
                            (&cancel, tr!("ui.cancel"), true, &mut intent.cancel),
                        ],
                    },
                ),
            ],
        );
    }
    if let Some(error) = spec.error {
        render(host, [Field::content("preset_error", Content::Error(tr_by_id(error)))]);
    }
    intent
}
