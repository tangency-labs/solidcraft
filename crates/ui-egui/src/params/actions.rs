//! Parameter Manager user actions: quick-add, duplicate, dependency navigation,
//! rename-impact calculation, expand/collapse all, and accessible keyboard reordering.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::super::*;
use super::Scope;

pub(in crate::params_dialog) fn reveal_group(d: &mut ParamsDialog, group: Option<u64>) {
    let mut next = group;
    if next.is_none() {
        d.bands.insert("user".into(), true);
    }
    for _ in 0..8 {
        let Some(id) = next else { break };
        d.bands.insert(format!("user-group:{id}"), true);
        next = d.user_groups.iter().find(|g| g.id == id).and_then(|g| g.parent);
    }
}

pub(in crate::params_dialog) fn select_scope(d: &mut ParamsDialog, scope: Scope) {
    if let Scope::Group(id) = scope {
        reveal_group(d, Some(id));
    }
    d.workbench.scope = scope;
    d.reset_scroll = true;
}

pub(in crate::params_dialog) fn expand_all(d: &mut ParamsDialog) {
    d.bands.insert("user".into(), true);
    d.bands.insert("named-dimensions".into(), true);
    for group in &d.user_groups {
        d.bands.insert(format!("user-group:{}", group.id), true);
    }
}

pub(in crate::params_dialog) fn collapse_all(d: &mut ParamsDialog) {
    d.bands.insert("user".into(), false);
    d.bands.insert("named-dimensions".into(), false);
    for group in &d.user_groups {
        d.bands.insert(format!("user-group:{}", group.id), false);
    }
}

fn taken_parameter_names<'a>(doc: &'a solidcraft_engine::doc::Document, d: &'a ParamsDialog) -> HashSet<&'a str> {
    doc.params
        .iter()
        .map(|p| p.name.as_str())
        .chain(doc.text_params.iter().map(|p| p.name.as_str()))
        .chain(doc.features.iter().flat_map(|f| f.param_names.iter().take(f.kind.inputs().len()).map(String::as_str)))
        .chain(d.group_paths.values().map(String::as_str))
        .collect()
}

pub(in crate::params_dialog) fn quick_add(app: &mut SolveApp, d: &mut ParamsDialog, group: Option<u64>) {
    if d.adding && has_draft(d) {
        d.workbench.clear_filters(&mut d.filter);
        if let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
        }
        reveal_group(d, d.new_group);
        refuse_add(app, d, tr!("parameters.hierarchy.finish_draft").to_owned());
        d.focus_new = true;
        return;
    }
    let doc = &app.session.doc;
    let prefix = group
        .and_then(|id| d.user_groups.iter().find(|g| g.id == id && g.namespace))
        .and_then(|g| d.group_paths.get(&g.id))
        .map_or_else(String::new, |p| format!("{p}."));
    let count = d.listed.as_ref().map_or(0, |(_, rows)| rows.iter().filter(|r| r.source == "user" && r.user_group == group).count());
    let taken = taken_parameter_names(doc, d);
    let mut candidate = None;
    for i in count + 1..=count + taken.len() + 2 {
        let mut name = format!("{prefix}param_{i}");
        if name.len() > 64 {
            name = format!("{prefix}p{i}");
        }
        if name.len() > 64 {
            break;
        }
        if !taken.contains(name.as_str()) && !doc.is_driven_param(&name) {
            candidate = Some(name);
            break;
        }
    }
    let Some(name) = candidate else {
        d.new_group = group;
        d.adding = true;
        d.focus_new = true;
        return;
    };
    let unit = UNITS.get(d.new_unit).copied().unwrap_or("mm");
    let mut steps = Vec::new();
    add_steps(&mut steps, group, &name, "0", unit, "");
    if let Err(e) = app.run_as_one(&steps) {
        d.error = Some(e);
        return;
    }
    d.error = None;
    d.clear_add();
    d.workbench.clear_filters(&mut d.filter);
    if let Some(previous) = d.workbench.unfiltered.take() {
        d.bands = previous;
    }
    reveal_group(d, group);
    d.redesign.selected.clear();
    d.workbench.clear_tag_draft();
    d.workbench.inspected = None;
    d.workbench.focus_created = Some(name);
}

/// Duplicate a user parameter into the same group/namespace with its expression, unit, comment,
/// and tags in one atomic undo step, then focus its new leaf name for immediate rename.
pub(in crate::params_dialog) fn duplicate_parameter(app: &mut SolveApp, d: &mut ParamsDialog, row: &Row) {
    if row.source != "user" {
        return;
    }
    let doc = &app.session.doc;
    let taken = taken_parameter_names(doc, d);
    let (prefix, leaf) = match row.name.rsplit_once('.') {
        Some((p, l)) => (format!("{p}."), l),
        None => (String::new(), row.name.as_str()),
    };
    let mut candidate = None;
    for suffix_idx in 0..=taken.len() + 2 {
        let suffix = if suffix_idx == 0 { "_copy".to_owned() } else { format!("_copy{}", suffix_idx + 1) };
        let max_leaf = 64usize.saturating_sub(prefix.len() + suffix.len());
        let mut clipped_leaf = String::new();
        for ch in leaf.chars() {
            if clipped_leaf.len() + ch.len_utf8() > max_leaf {
                break;
            }
            clipped_leaf.push(ch);
        }
        let name = format!("{prefix}{clipped_leaf}{suffix}");
        if !clipped_leaf.is_empty() && name.len() <= 64 && !taken.contains(name.as_str()) && !doc.is_driven_param(&name) {
            candidate = Some(name);
            break;
        }
    }
    let Some(new_name) = candidate else {
        d.error = Some(tr!("parameters.redesign.invalid_name").to_owned());
        return;
    };
    let expression = if is_text_param(row)
        && let Some(tp) = doc.text_param(&row.name)
    {
        solidcraft_engine::doc::text_params::exported(&tp.text, tp.built)
    } else {
        row.expression.clone()
    };
    let mut steps: Vec<(&'static str, Value)> = Vec::new();
    steps.push((
        "parameters.add",
        json!({
            "name": new_name,
            "expression": expression,
            "unit": row.unit,
            "comment": row.comment,
            "tags": row.tags,
        }),
    ));
    if let Some(group_id) = row.user_group {
        // Organizational group assignment (qualified namespace params are already placed by name).
        if d.user_groups.iter().any(|g| g.id == group_id && !g.namespace) {
            steps.push(("parameters.group.assign", json!({"name": new_name, "group": group_id})));
        }
    }
    if let Err(err) = app.run_as_one(&steps) {
        d.error = Some(err);
        return;
    }
    d.error = None;
    d.redesign.view = redesign::View::Named;
    if d.workbench.favorites {
        // Duplicates start unstarred, so switch to Groups so the new row is visible for rename focus.
        d.workbench.favorites = false;
    }
    if d.workbench.filtered(&d.filter) {
        d.workbench.clear_filters(&mut d.filter);
        if let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
        }
    }
    reveal_group(d, row.user_group);
    d.redesign.selected.clear();
    d.redesign.selected.insert(new_name.clone());
    d.workbench.clear_tag_draft();
    d.workbench.inspected = Some(new_name.clone());
    d.workbench.focus_created = Some(new_name);
}

/// Navigate directly to a parameter clicked from `Reads` or `Used by` chips in the inspector:
/// switch tab if needed, clear conflicting scope/filters so the row is reachable, auto-expand
/// its ancestor group or component chain, select & inspect it, and queue scroll reveal.
pub(in crate::params_dialog) fn navigate_to_parameter(
    d: &mut ParamsDialog,
    all: &[Row],
    components: &[solidcraft_engine::doc::Component],
    target: &str,
) {
    let Some(row) = all.iter().find(|r| r.name == target) else { return };
    let is_named = redesign::named(row);
    if is_named {
        d.redesign.view = redesign::View::Named;
        if d.workbench.favorites && !row.favorite {
            d.workbench.favorites = false;
        }
    } else {
        d.redesign.view = redesign::View::Dimensions;
        d.workbench.favorites = false;
    }
    if !super::model::matches_row(d, row) {
        d.workbench.clear_filters(&mut d.filter);
        if let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
        }
    }
    if is_named {
        if d.workbench.scope != Scope::All {
            d.workbench.scope = Scope::All;
        }
        if row.source == "user" {
            reveal_group(d, row.user_group);
        } else {
            d.bands.insert("named-dimensions".into(), true);
        }
    } else {
        if !row.group.is_empty() {
            d.bands.insert(format!("model:{}", row.group), true);
        }
        let mut component = row.component;
        for _ in 0..components.len() {
            let Some(parent) = components.iter().find(|c| c.id == component && c.id != 0) else { break };
            d.bands.insert(format!("component:{}", parent.id), true);
            component = parent.parent;
        }
    }
    d.redesign.selected.clear();
    d.redesign.selected.insert(row.name.clone());
    d.redesign.anchor = Some(row.name.clone());
    if d.workbench.inspected.as_deref() != Some(row.name.as_str()) {
        d.workbench.clear_tag_draft();
    }
    d.workbench.inspected = Some(row.name.clone());
    d.workbench.inspector_enabled = true;
    d.workbench.scroll_to_param = Some(row.name.clone());
}

/// Count `(parameters_in_subtree, external_references)` affected by renaming namespace `group_id`.
pub(in crate::params_dialog) fn namespace_rename_impact(app: &mut SolveApp, d: &ParamsDialog, group_id: u64) -> (usize, usize) {
    let mut subtree = HashSet::from([group_id]);
    for g in &d.user_groups {
        if g.parent.is_some_and(|p| subtree.contains(&p)) {
            subtree.insert(g.id);
        }
    }
    let Some((_, all)) = d.listed.as_ref() else { return (0, 0) };
    let mut params = 0usize;
    let mut refs = 0usize;
    for row in all.iter() {
        if row.source == "user" && row.user_group.is_some_and(|id| subtree.contains(&id)) {
            params += 1;
            refs += row.readers.len();
            if let Ok(users) = app.session.execute("parameters.users", &json!({"name": row.name})) {
                refs += redesign::other_uses(&users).len();
            }
        }
    }
    (params, refs)
}

/// Accessible keyboard shortcuts when no text box owns keyboard focus:
/// - `Ctrl+F` focuses Search.
/// - `Alt+Up` / `Alt+Down` moves a single selected user parameter within its band when unsorted.
pub(in crate::params_dialog) fn handle_keyboard_shortcuts(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, visible: &[&Row]) {
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    let ctrl_f_unbound = crate::keymap::commands_for(app, &crate::keymap::key_name(egui::Key::F, egui::Modifiers::COMMAND)).is_empty();
    let ctrl_f = ctrl_f_unbound && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
    if ctrl_f {
        d.workbench.focus_search = true;
        return;
    }
    if d.sort != ui_kit::Sort::Listed || d.redesign.selected.len() != 1 {
        return;
    }
    let alt_up_unbound = crate::keymap::commands_for(app, &crate::keymap::key_name(egui::Key::ArrowUp, egui::Modifiers::ALT)).is_empty();
    let alt_down_unbound = crate::keymap::commands_for(app, &crate::keymap::key_name(egui::Key::ArrowDown, egui::Modifiers::ALT)).is_empty();
    let alt_up = alt_up_unbound && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp));
    let alt_down = !alt_up && alt_down_unbound && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown));
    if !alt_up && !alt_down {
        return;
    }
    let Some(name) = d.redesign.selected.iter().next().cloned() else { return };
    let Some(row) = visible.iter().copied().find(|r| r.name == name && r.source == "user" && !is_text_param(r)) else {
        return;
    };
    let siblings: Vec<&Row> = visible.iter().copied().filter(|r| r.source == "user" && !is_text_param(r) && r.user_group == row.user_group).collect();
    let Some(pos) = siblings.iter().position(|r| r.name == name) else { return };
    let neighbour = if alt_up {
        pos.checked_sub(1).and_then(|i| siblings.get(i)).map(|r| ("before", r.name.as_str()))
    } else {
        siblings.get(pos + 1).map(|r| ("after", r.name.as_str()))
    };
    if let Some((side, target)) = neighbour {
        d.error = app.run("parameters.move", json!({"name": name, side: target})).err();
    }
}
