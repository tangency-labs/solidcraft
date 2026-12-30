//! The keys that keep a command window usable without the mouse: Tab out of the value boxes in the
//! view into the window, and the keys that set Symmetric and Reverse (#18121).
use super::{Dialog, SolveApp};
use crate::tool_form::adapter;
use crate::ui_intent::{Act, Availability, Intent, Node, NodeId, NodeKind, Phase, Text, ValueData, ValueType};
use crate::ui_kit;

/// What a key asks of the open command window's form.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SideKey {
    /// Symmetric, and back to the direction it was chosen from.
    Symmetric,
    /// The form's Reverse or Flip.
    Reverse,
}

/// The commands behind the two keys, in the order they are looked for.
const COMMANDS: [(&str, SideKey); 2] = [("ui.dialog_symmetric", SideKey::Symmetric), ("ui.dialog_reverse", SideKey::Reverse)];

/// What the forms call the option that puts the result on both sides alike.
const SYMMETRIC: &str = "Symmetric";
/// What the forms call their switch to the other side.
const REVERSE_LABELS: [&str; 3] = ["Reverse Direction", "Reverse", "Flip"];
/// The same switch in the forms that name it by a message id.
const REVERSE_IDS: [&str; 5] = ["constrain.flip", "ui.construct_reverse_direction", "ui.construct_reverse_normal", "ui.dome_reverse", "ui.flip"];
/// The other side as one of the choices of a direction (Surface Extrude).
const FLIPPED: &str = "Flipped";

impl SideKey {
    pub(crate) fn of(command: &str) -> Option<Self> {
        COMMANDS.iter().find(|(id, _)| *id == command).map(|(_, key)| *key)
    }

    /// The status line where there is nothing to change.
    fn say_missing(self, app: &mut SolveApp) {
        let text = match self {
            Self::Symmetric => tr!(app, "ui.dialog_symmetric_none"),
            Self::Reverse => tr!(app, "ui.dialog_reverse_none"),
        }
        .to_owned();
        app.set_status(text, false);
    }
}

/// Set or change back Symmetric or Reverse in the open command window, on its next frame.
/// Without a window the status line says so.
pub(crate) fn press(app: &mut SolveApp, key: SideKey) {
    match app.dialog.as_mut() {
        Some(d) => d.side_key = Some(key),
        None => key.say_missing(app),
    }
}

/// The two keys while a field of the open command window has the keyboard, where no other
/// shortcut runs. A key that types into the field stays typing, whatever it is bound to. Returns
/// the presses that ran, by their place among the frame's key presses.
pub(crate) fn keys_in_a_field(app: &mut SolveApp, ctx: &egui::Context) -> Vec<usize> {
    if app.dialog.is_none() || !ctx.egui_wants_keyboard_input() {
        return Vec::new();
    }
    let presses: Vec<_> = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect());
    let mut ran = Vec::new();
    for (index, chord) in presses.iter().enumerate() {
        let function_key = chord.key.name().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
        if !(chord.modifiers.alt || chord.modifiers.command || function_key) {
            continue;
        }
        let bound = crate::keymap::commands_for(app, &crate::keymap::key_name(chord.key, chord.modifiers));
        if let Some((_, key)) = COMMANDS.iter().find(|(id, _)| bound.contains(id)) {
            // Held down, the key changes the side once.
            if !chord.repeat {
                press(app, *key);
            }
            ran.push(index);
        }
    }
    ran
}

/// Hand a pressed key to the form as an edit of its own field, so the window reacts as to a click
/// there and the change can be undone. A form without such a field leaves the status line saying so.
pub(super) fn take(app: &mut SolveApp, ctx: &egui::Context, d: &mut Dialog) {
    let Some(key) = d.side_key.take() else { return };
    let form = adapter::descriptions(ctx, |open| open.module == "tool" && open.instance == d.opened).pop();
    let edit = form.and_then(|form| Some((form.instance, find(&form.root, key, &mut d.before_symmetric)?)));
    match edit {
        Some((instance, (node, value))) => {
            adapter::enqueue_if(ctx, Intent { instance, node, act: Act::Set(value), phase: Phase::Commit }, |_| true);
        }
        None => key.say_missing(app),
    }
}

/// The first field of the form the key changes, and its new value.
fn find(node: &Node, key: SideKey, before_symmetric: &mut Option<String>) -> Option<(NodeId, ValueData)> {
    let field = match &node.kind {
        NodeKind::Group { children, .. } => return children.iter().find_map(|child| find(child, key, before_symmetric)),
        NodeKind::Value(field) if field.availability == Availability::Enabled => field,
        _ => return None,
    };
    let is = |text: &Text, name: &str| matches!(text, Text::User(text) if text == solidcraft_ui_text::tr_label(name));
    let value = match (key, &field.ty, &field.value) {
        (SideKey::Reverse, ValueType::Bool, ValueData::Bool(on)) => {
            let label = field.label.as_ref()?;
            REVERSE_LABELS.iter().chain(&REVERSE_IDS).any(|name| is(label, name)).then_some(ValueData::Bool(!on))
        }
        (_, ValueType::Choice { options, .. }, ValueData::Choice(chosen)) => {
            let named = |name: &str| options.iter().find(|option| is(&option.label, name)).map(|option| &option.id);
            let chosen = chosen.first()?;
            let first = options.first().map(|option| &option.id)?;
            let symmetric = named(SYMMETRIC);
            let next = match key {
                SideKey::Symmetric if symmetric == Some(chosen) => {
                    before_symmetric.take().filter(|id| options.iter().any(|option| option.id == *id)).unwrap_or_else(|| first.clone())
                }
                SideKey::Symmetric => {
                    let symmetric = symmetric?.clone();
                    *before_symmetric = Some(chosen.clone());
                    symmetric
                }
                // Symmetric has no other side.
                SideKey::Reverse if symmetric == Some(chosen) => return None,
                SideKey::Reverse => {
                    let flipped = named(FLIPPED)?;
                    if flipped == chosen { first.clone() } else { flipped.clone() }
                }
            };
            Some(ValueData::Choice(vec![next]))
        }
        _ => None,
    }?;
    Some((node.id.clone(), value))
}

/// Tab and Shift+Tab in a value box of the view: to the next or previous box there, and past the
/// last (before the first) into the command window, to the control after (before) the field that
/// shows the same value. The box itself comes before everything else in the window, so Tab used to
/// leave the command for the bars around the view.
pub(super) fn tab_from_view(ctx: &egui::Context, d: &Dialog) {
    let boxes = ui_kit::canvas_value_fields(ctx);
    let Some(at) = ctx.memory(|m| m.focused()).and_then(|id| boxes.iter().position(|(drawn, _)| *drawn == id)) else { return };
    if d.collapsed {
        return;
    }
    let back = ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
    if !back && !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
        return;
    }
    let beside = if back { at.checked_sub(1) } else { at.checked_add(1) }.and_then(|i| boxes.get(i));
    if let Some((id, _)) = beside {
        ctx.memory_mut(|m| m.request_focus(*id));
    } else {
        let label = boxes.get(at).and_then(|(id, _)| ui_kit::value_field_label(ctx, *id));
        let same = d.form_values.iter().find(|id| label.is_some() && ui_kit::value_field_label(ctx, **id) == label);
        ctx.memory_mut(|m| {
            // From that field on, the form's own order decides.
            match same.or_else(|| d.form_values.first()) {
                Some(id) => m.request_focus(*id),
                None => m.stop_text_input(),
            }
            m.move_focus(if back { egui::FocusDirection::Previous } else { egui::FocusDirection::Next });
        });
    }
    ctx.request_repaint();
}
