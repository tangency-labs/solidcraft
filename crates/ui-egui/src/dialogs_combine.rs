//! Combine's Placement section (#23542): the one tool placed against the target by assembly
//! constraints. A reference is picked on the tool and one on the target (a planar face, a round edge
//! or face, a point), the rules those fit are offered as in the Constrain dialog, and Add puts the
//! rule on the list. OK sends the list as `solid.combine`'s `placement`, with a rule whose two
//! references are picked but not yet added; the preview shows the tool where the rules put it.

use serde_json::{Value, json};
use solidcraft_engine::doc::CombineConstraint;
use solidcraft_engine::doc::joints::Constraint;

use crate::SolveApp;
use crate::dialogs_assembly::{SNAPS, SnapPt, picked_snap};
use crate::selection::SelInput;
use crate::ui_kit::{self, StatusTone, choice_row, expr_row, status_line};

/// The pick input for the tool's reference, shown while the tool is placed.
pub(crate) const TOOL_REFERENCE: &str = "ui.combine_tool_reference";
/// The pick input for the target's reference.
pub(crate) const TARGET_REFERENCE: &str = "ui.combine_target_reference";

/// The Placement section's state.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementForm {
    /// Place the tool by the rules (the section's checkbox).
    pub on: bool,
    /// The rules added, each as `solid.combine` takes a `placement` entry: picked references, or
    /// for a feature opened to change it, the references it saved.
    pub rules: Vec<Value>,
    /// The rule chosen for the next one, among those its picks fit.
    pub rule: Option<Constraint>,
    /// Its gap (a mate's, flush's, distance's or tangent's), a length or an expression.
    pub offset: String,
    /// An angle rule's angle.
    pub angle: String,
    /// Turn the tool over.
    pub flip: bool,
}

impl Default for PlacementForm {
    fn default() -> Self {
        PlacementForm { on: false, rules: Vec::new(), rule: None, offset: "0 mm".into(), angle: "90 deg".into(), flip: false }
    }
}

impl PlacementForm {
    /// A saved feature's placement, sent back as it was saved when nothing in it changes.
    pub fn loaded(saved: &[CombineConstraint]) -> Self {
        let rules: Vec<Value> = saved.iter().filter_map(|c| serde_json::to_value(c).ok()).collect();
        PlacementForm { on: !rules.is_empty(), rules, ..Default::default() }
    }
}

/// The snap picked in the input labelled `label`.
fn picked(app: &SolveApp, inputs: &[SelInput], label: &str) -> Option<SnapPt> {
    let sel = inputs.iter().find(|i| i.label == label)?.items.first()?.clone();
    picked_snap(app, &sel)
}

/// The rules the two picks fit (target's first, as `solid.combine` puts it on side a), and their
/// references' parameters: `None` until both are picked.
fn pending(app: &SolveApp, inputs: &[SelInput]) -> Option<(Vec<Constraint>, Value, Value)> {
    let (tool, target) = (picked(app, inputs, TOOL_REFERENCE)?, picked(app, inputs, TARGET_REFERENCE)?);
    let fit = Constraint::fitting(crate::dialogs_constrain::shape(&target), crate::dialogs_constrain::shape(&tool));
    Some((fit, target.param, tool.param))
}

/// The next rule as a `placement` entry, from the two picks and the form's rule, gap and angle;
/// `None` until both references are picked. An error when no rule fits them.
fn next_rule(app: &SolveApp, f: &PlacementForm, inputs: &[SelInput]) -> Option<Result<Value, String>> {
    let (fit, target, tool) = pending(app, inputs)?;
    let Some(rule) = f.rule.filter(|c| fit.contains(c)).or(fit.first().copied()) else {
        return Some(Err(tr!("constrain.none_fit").to_string()));
    };
    let mut p = json!({"type": rule.name(), "target": target, "tool": tool});
    match rule {
        Constraint::Angle => p["angle"] = json!(f.angle.trim()),
        Constraint::Mate | Constraint::Flush | Constraint::Distance | Constraint::Tangent => p["offset"] = json!(f.offset.trim()),
        _ => {}
    }
    if f.flip {
        p["flip"] = json!(true);
    }
    Some(Ok(p))
}

/// The `placement` OK sends: the rules added, and the one picked but not yet added. `None` while the
/// tool is not placed. An error with no rule at all, with more than one tool, or for a picked pair
/// no rule fits.
pub(crate) fn placement(app: &SolveApp, f: &PlacementForm, inputs: &[SelInput], tools: usize) -> Option<Result<Value, String>> {
    if !f.on {
        return None;
    }
    if tools != 1 {
        return Some(Err(tr!("ui.combine_placement_one_tool").to_string()));
    }
    let mut rules = f.rules.clone();
    match next_rule(app, f, inputs) {
        Some(Ok(p)) => rules.push(p),
        Some(Err(e)) => return Some(Err(e)),
        None => {}
    }
    if rules.is_empty() {
        return Some(Err(tr!("ui.combine_placement_empty").to_string()));
    }
    Some(Ok(Value::Array(rules)))
}

/// A listed rule's name: its number and its rule in the user's language.
fn rule_label(i: usize, rule: &Value) -> String {
    let name = rule["type"].as_str().and_then(Constraint::parse).map(crate::dialogs_constrain::label).unwrap_or_default();
    format!("{}. {name}", i + 1)
}

/// The section's rows, under the Combine dialog's own; `tools` is how many tool bodies are picked.
/// True when Enter was pressed in a value.
pub(crate) fn rows(
    app: &SolveApp,
    ui: &mut egui::Ui,
    f: &mut PlacementForm,
    inputs: &mut Vec<SelInput>,
    active: &mut usize,
    tools: usize,
    slots: &mut crate::dialogs::PickSlots,
) -> bool {
    let mut enter = false;
    ui_kit::section(ui, "combine_placement", tr!("ui.combine_placement"), f.on, |ui| {
        let one = tools == 1;
        ui.add_enabled_ui(one, |ui| {
            let r = ui_kit::checkbox(ui, tr!("ui.combine_place_tool"), &mut f.on);
            crate::scenario::publish_handle("dialog:combine_place_tool", r.rect.center());
        });
        if !one {
            status_line(ui, tr!("ui.combine_placement_one_tool"), StatusTone::Dim);
        }
        let shown = f.on && one;
        let had = inputs.iter().any(|i| i.label == TOOL_REFERENCE);
        crate::dialogs::set_object_accepting(inputs, active, TOOL_REFERENCE, SNAPS, shown);
        crate::dialogs::set_object_accepting(inputs, active, TARGET_REFERENCE, SNAPS, shown);
        // Just shown: the first pick is the tool's, as the hint asks (adding Target Reference made
        // it the active one). Later, the input the user chose stays active.
        if shown
            && !had
            && let Some(at) = inputs.iter().position(|i| i.label == TOOL_REFERENCE)
        {
            *active = at;
        }
        // The two references, right under the switch that shows them.
        slots.draw(ui, inputs, *active, TOOL_REFERENCE);
        slots.draw(ui, inputs, *active, TARGET_REFERENCE);
        if !shown {
            return;
        }
        // The rules added, each with its Remove button.
        let mut remove = None;
        for (i, rule) in f.rules.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(rule_label(i, rule));
                let r = ui_kit::button(ui, tr!("ui.combine_placement_remove"), ui_kit::Button::Normal);
                crate::scenario::publish_handle(&format!("dialog:combine_remove:{}", i + 1), r.rect.center());
                if r.clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            f.rules.remove(i);
        }
        // The next rule: the rules its picks fit, its gap or angle, and Add.
        match pending(app, inputs) {
            None => {
                status_line(ui, tr!("ui.combine_placement_hint"), StatusTone::Dim);
            }
            Some((fit, ..)) if fit.is_empty() => {
                status_line(ui, tr!("constrain.none_fit"), StatusTone::Error);
            }
            Some((fit, ..)) => {
                let mut pos = f.rule.and_then(|r| fit.iter().position(|c| *c == r)).unwrap_or(0);
                let labels: Vec<&str> = fit.iter().map(|c| crate::dialogs_constrain::label(*c)).collect();
                choice_row(ui, tr!("constrain.type"), "combine_rule", &mut pos, &labels);
                f.rule = fit.get(pos).copied();
                match f.rule {
                    Some(Constraint::Angle) => enter |= expr_row(ui, tr!("constrain.angle"), &mut f.angle),
                    Some(Constraint::Mate | Constraint::Flush | Constraint::Distance | Constraint::Tangent) => {
                        enter |= expr_row(ui, tr!("constrain.offset"), &mut f.offset)
                    }
                    _ => {}
                }
                ui_kit::checkbox(ui, tr!("constrain.flip"), &mut f.flip);
                let r = ui_kit::button(ui, tr!("ui.combine_placement_add"), ui_kit::Button::Normal);
                crate::scenario::publish_handle("dialog:combine_add", r.rect.center());
                if r.clicked()
                    && let Some(Ok(p)) = next_rule(app, f, inputs)
                {
                    f.rules.push(p);
                    f.flip = false;
                    for input in inputs.iter_mut().filter(|i| i.label == TOOL_REFERENCE || i.label == TARGET_REFERENCE) {
                        input.items.clear();
                        input.from_face.clear();
                    }
                    *active = inputs.iter().position(|i| i.label == TOOL_REFERENCE).unwrap_or(*active);
                }
            }
        }
        if let Some((text, warn)) = freedom(app, inputs) {
            let r = status_line(ui, &text, if warn { StatusTone::Warning } else { StatusTone::Dim });
            crate::scenario::publish_handle("dialog:combine_freedom", r.rect.center());
        }
    });
    // A closed section keeps the references out of sight with it.
    slots.hide(TOOL_REFERENCE);
    slots.hide(TARGET_REFERENCE);
    enter
}

/// How free the previewed rules leave the tool, in the Constrain dialog's words with the tool's
/// name for the part; true when it is a warning (the rules can't all be met). `None` while nothing
/// placed is previewed.
fn freedom(app: &SolveApp, inputs: &[SelInput]) -> Option<(String, bool)> {
    let placed = app.preview.placed.as_ref()?;
    if let Some(e) = placed["error"].as_str() {
        return Some((e.to_string(), true));
    }
    let dof = placed["dof"].as_u64()?;
    let tool = match inputs.get(1).and_then(|i| i.items.first()) {
        Some(solidcraft_engine::Sel::Body { name }) => name.clone(),
        _ => String::new(),
    };
    let text = match dof {
        0 => tr!("constrain.fixed", part = &tool),
        1 => tr!("constrain.dof_one", part = &tool),
        n => tr!("constrain.dof", part = &tool, count = &n.to_string()),
    };
    Some((text, false))
}

#[cfg(test)]
#[path = "dialogs_combine_tests.rs"]
mod tests;
