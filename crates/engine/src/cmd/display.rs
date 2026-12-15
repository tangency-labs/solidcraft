//! Display state commands: save what is shown (and how it looks) under a name, apply, rename,
//! delete and list them. They are saved with the design (see `crate::display_state`).
//!
//! Applying is an undo step like hiding or showing (`browser.visibility`): what is hidden is part
//! of the session's undo snapshot, so one undo puts back the visibility and the looks together.

use serde_json::Value;

use super::CommandSpec;
use solidcraft_doc::display_state::{DisplayScope, NamedDisplayState};

use crate::params::{bad, str_};
use crate::schema::display::{
    DisplayApplied, DisplayApplyParams, DisplayDeleteParams, DisplayDeleted, DisplayListParams, DisplayListResult, DisplayRenameParams,
    DisplayRenamed, DisplaySaveParams, DisplaySaved, DisplayScopeParam, DisplayScopeParams, DisplayScoped,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SAVE_CONTRACT: TypedContract<DisplaySaveParams> = TypedContract::new();
const APPLY_CONTRACT: TypedContract<DisplayApplyParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<DisplayRenameParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<DisplayDeleteParams> = TypedContract::new();
const SCOPE_CONTRACT: TypedContract<DisplayScopeParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<DisplayListParams> = TypedContract::new();

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("display.save", "New Display State", crate::checked!("display.save", save))
        .icon("list")
        .contract(&SAVE_CONTRACT)
        .output(output_schema_for::<DisplaySaved>)
        .params(
        "name? (replaces the state of that name, keeping its place in the list), scope? (`all`, the default, or `configuration`: the active configuration's own state, offered only while it is active). Saves what is shown now and how the bodies look (colours, appearances); the camera is not stored, Named Views do that",
    ),
    CommandSpec::new("display.apply", "Apply Display State", crate::checked!("display.apply", apply))
        .icon("list")
        .contract(&APPLY_CONTRACT)
        .output(output_schema_for::<DisplayApplied>)
        .params(
        "state: name. Shows what the state shows (missing bodies are ignored, bodies added since are shown) and the looks it stored. The camera is not moved. Saved with the design and undone like browser.visibility, in one step",
    ),
    CommandSpec::new("display.scope", "Display State Scope", crate::checked!("display.scope", scope))
        .icon("list")
        .contract(&SCOPE_CONTRACT)
        .output(output_schema_for::<DisplayScoped>)
        .params("state: name, scope (`all` or `configuration`: the active configuration's own). Moves the state between every configuration's and the active configuration's own"),
    CommandSpec::new("display.rename", "Rename Display State", crate::checked!("display.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<DisplayRenamed>)
        .params("state: name, name"),
    CommandSpec::new("display.delete", "Delete Display State", crate::checked!("display.delete", delete))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DisplayDeleted>)
        .params("state: name"),
    CommandSpec::new("display.list", "List Display States", crate::checked!("display.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<DisplayListResult>)
        .params("no parameters → states: [{name, snapshot, appearances?}], the design's display states. Read-only.")
        .doc_only(),
];

/// Where the state `p.state` is: its scope and place in that scope's list.
fn state_at(s: &Session, p: &Value, cmd: &str) -> Result<(DisplayScope, usize)> {
    let k = str_(p, "state").ok_or_else(|| bad(cmd, "`state` must be a display state name"))?;
    let (scope, _) = s.doc.find_display_state(k).ok_or_else(|| bad(cmd, format!("no display state `{k}`")))?;
    let list = match scope {
        DisplayScope::All => &s.doc.display_states,
        DisplayScope::Configuration(id) => s.doc.config_display_states.get(&id).ok_or_else(|| bad(cmd, format!("no display state `{k}`")))?,
    };
    let i = list.iter().position(|v| v.name == k).ok_or_else(|| bad(cmd, format!("no display state `{k}`")))?;
    Ok((scope, i))
}

fn scope_param(scope: DisplayScope) -> DisplayScopeParam {
    match scope {
        DisplayScope::All => DisplayScopeParam::All,
        DisplayScope::Configuration(_) => DisplayScopeParam::Configuration,
    }
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "display.save";
    let n = s.doc.visible_display_states().count();
    let given = match p.get("scope") {
        None | Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value::<DisplayScopeParam>(v.clone()).map_err(|_| bad(cmd, "`scope` must be `all` or `configuration`"))?),
    };
    let name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.len() <= 128 => n.to_string(),
        Some(_) => return Err(bad(cmd, "`name` is too long")),
        None => (n + 1..).map(|k| format!("Display State{k}")).find(|x| !s.doc.display_state_name_taken(x)).unwrap_or_default(),
    };
    // A state of that name keeps its scope; a new one is every configuration's unless asked.
    let existing = s.doc.find_display_state(&name).map(|(scope, _)| scope);
    let scope = match (existing, given) {
        (Some(have), Some(want)) if scope_param(have) != want => {
            return Err(bad(
                cmd,
                format!(
                    "a display state called `{name}` already exists for {}",
                    if want == DisplayScopeParam::All { "the active configuration" } else { "every configuration" }
                ),
            ));
        }
        (Some(have), _) => have,
        (None, Some(DisplayScopeParam::Configuration)) => match s.doc.active_configuration_id() {
            Some(id) => DisplayScope::Configuration(id),
            None => return Err(bad(cmd, "`scope: configuration` needs an active configuration")),
        },
        (None, _) => DisplayScope::All,
    };
    if existing.is_none() && s.doc.display_state_name_taken(&name) {
        return Err(bad(cmd, format!("another configuration has a display state called `{name}`")));
    }
    if n >= 1000 && existing.is_none() {
        return Err(bad(cmd, "too many display states"));
    }
    let snapshot = s.capture_visibility();
    let looks = s.doc.appearances.clone();
    let d = s.doc_mut();
    // Updating a state keeps its place in the list.
    let state = NamedDisplayState { name: name.clone(), snapshot, appearances: Some(looks) };
    let list = d.display_states_mut(scope);
    match list.iter().position(|x| x.name == name) {
        Some(i) => list[i] = state,
        None => list.push(state),
    }
    s.last_display_state = Some(name.clone());
    remember_choice(s, &name);
    reply(cmd, DisplaySaved { state: name, scope: scope_param(scope), param_warnings: Vec::new() })
}

/// Put a display state on the design and remember it as the one the active configuration shows.
/// The visibility goes where `browser.visibility` puts it (the session's own lists), and the
/// looks into the design: the command's undo step covers both.
pub(crate) fn show_state(s: &mut Session, state: &NamedDisplayState) {
    s.apply_visibility(&state.snapshot);
    // The looks the state holds go over the design's: what was painted after it was saved (a body
    // made since, a face painted since) keeps its paint, as a body made since is shown.
    if let Some(looks) = state.appearances.as_ref().filter(|a| !a.shows_in(&s.doc.appearances)) {
        let merged = looks.put_over(&s.doc.appearances);
        s.doc_mut().appearances = merged;
    }
    s.last_display_state = Some(state.name.clone());
    remember_choice(s, &state.name);
}

/// The active configuration shows the state called `name` from now on.
fn remember_choice(s: &mut Session, name: &str) {
    if let Some(id) = s.doc.active_configuration_id()
        && s.doc.config_display_state_choice.get(&id).is_none_or(|c| c != name)
    {
        s.doc_mut().config_display_state_choice.insert(id, name.to_string());
    }
}

/// Switching to a configuration brings back the display state it showed last, when that state is
/// still on offer there. A configuration that showed none leaves the view as it is.
pub(crate) fn show_remembered_state(s: &mut Session) {
    let Some(id) = s.doc.active_configuration_id() else { return };
    let Some(name) = s.doc.config_display_state_choice.get(&id).cloned() else { return };
    if let Some((_, state)) = s.doc.find_display_state(&name) {
        let state = state.clone();
        // The looks the configuration's own appearance columns set stay: the state brings back
        // what is shown and the looks of everything else.
        let before = s.doc.appearances.clone();
        show_state(s, &state);
        keep_column_looks(s, &before);
    }
}

/// Put back, from `before`, the looks that the active configuration's appearance columns decide.
fn keep_column_looks(s: &mut Session, before: &solidcraft_doc::appearance::Appearances) {
    use solidcraft_doc::config::Column;
    let columns = s.doc.configs.columns.clone();
    if !columns.iter().any(|c| matches!(c, Column::Appearance(_) | Column::ComponentAppearance(_) | Column::FaceAppearance(_))) {
        return;
    }
    let mut looks = s.doc.appearances.clone();
    for column in &columns {
        match column {
            Column::Appearance(body) => match before.bodies.get(body) {
                Some(look) => {
                    looks.bodies.insert(body.clone(), look.clone());
                }
                None => {
                    looks.bodies.remove(body);
                }
            },
            Column::ComponentAppearance(id) => match before.components.get(id) {
                Some(look) => {
                    looks.components.insert(*id, look.clone());
                }
                None => {
                    looks.components.remove(id);
                }
            },
            Column::FaceAppearance(target) => {
                // Only the faces this column sets: the state's looks of other faces stay.
                looks.faces.retain(|face| !target.matches(face));
                looks.faces.extend(before.faces.iter().filter(|face| target.matches(face)).cloned());
            }
            _ => {}
        }
    }
    if looks != s.doc.appearances {
        s.doc_mut().appearances = looks;
    }
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "display.apply";
    let (scope, i) = state_at(s, p, cmd)?;
    let state = match scope {
        DisplayScope::All => s.doc.display_states[i].clone(),
        DisplayScope::Configuration(id) => s.doc.config_display_states[&id][i].clone(),
    };
    show_state(s, &state);
    reply(cmd, DisplayApplied { state: state.name, param_warnings: Vec::new() })
}

fn scope(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "display.scope";
    let want = p
        .get("scope")
        .and_then(|v| serde_json::from_value::<DisplayScopeParam>(v.clone()).ok())
        .ok_or_else(|| bad(cmd, "`scope` must be `all` or `configuration`"))?;
    let (have, i) = state_at(s, p, cmd)?;
    let to = match want {
        DisplayScopeParam::All => DisplayScope::All,
        DisplayScopeParam::Configuration => DisplayScope::Configuration(
            s.doc.active_configuration_id().ok_or_else(|| bad(cmd, "`scope: configuration` needs an active configuration"))?,
        ),
    };
    if scope_param(have) == want {
        let k = str_(p, "state").unwrap_or_default();
        return reply(cmd, DisplayScoped { state: k.to_string(), scope: want, param_warnings: Vec::new() });
    }
    let state = s.doc_mut().display_states_mut(have).remove(i);
    if let DisplayScope::Configuration(id) = have
        && s.doc.config_display_states.get(&id).is_some_and(Vec::is_empty)
    {
        s.doc_mut().config_display_states.remove(&id);
    }
    // Other configurations no longer offer it: they stop showing it.
    let active = s.doc.active_configuration_id();
    s.doc_mut().config_display_state_choice.retain(|id, c| *c != state.name || Some(*id) == active);
    let name = state.name.clone();
    s.doc_mut().display_states_mut(to).push(state);
    reply(cmd, DisplayScoped { state: name, scope: want, param_warnings: Vec::new() })
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "display.rename";
    let (scope, i) = state_at(s, p, cmd)?;
    let name =
        str_(p, "name").map(str::trim).filter(|n| !n.is_empty() && n.len() <= 128).ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    // A name is used once, among every configuration's states and each configuration's own.
    if name != str_(p, "state").unwrap_or_default() && s.doc.display_state_name_taken(name) {
        return Err(bad(cmd, format!("another display state is called `{name}`")));
    }
    let old = s.doc.find_display_state(str_(p, "state").unwrap_or_default()).map(|(_, v)| v.name.clone());
    if let Some(v) = s.doc_mut().display_states_mut(scope).get_mut(i) {
        v.name = name.to_string();
    }
    let followed: Vec<u64> = s.doc.config_display_state_choice.iter().filter(|(_, c)| Some(*c) == old.as_ref()).map(|(id, _)| *id).collect();
    for id in followed {
        s.doc_mut().config_display_state_choice.insert(id, name.to_string());
    }
    if s.last_display_state == old {
        s.last_display_state = Some(name.to_string());
    }
    reply(cmd, DisplayRenamed { state: name.to_string(), param_warnings: Vec::new() })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "display.delete";
    let (scope, i) = state_at(s, p, cmd)?;
    let v = s.doc_mut().display_states_mut(scope).remove(i);
    s.doc_mut().config_display_state_choice.retain(|_, c| *c != v.name);
    // An empty list of a configuration is no list.
    if let DisplayScope::Configuration(id) = scope
        && s.doc.config_display_states.get(&id).is_some_and(Vec::is_empty)
    {
        s.doc_mut().config_display_states.remove(&id);
    }
    reply(cmd, DisplayDeleted { deleted: v.name, param_warnings: Vec::new() })
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let configuration = s.doc.configs.active_row().map(|r| r.name.clone());
    let configuration_states = s.doc.active_configuration_id().and_then(|id| s.doc.config_display_states.get(&id).cloned()).unwrap_or_default();
    reply("display.list", DisplayListResult { states: s.doc.display_states.clone(), configuration, configuration_states, param_warnings: Vec::new() })
}
