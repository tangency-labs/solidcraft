use serde_json::{Value, json};
use solidcraft_doc::DisplayState;

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::display_state::{
    DisplayStateName, DisplayStateResult, DisplayStatesResult, ListDisplayStates, RenameDisplayState, SaveDisplayState,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SAVE: TypedContract<SaveDisplayState> = TypedContract::new();
const NAME: TypedContract<DisplayStateName> = TypedContract::new();
const RENAME: TypedContract<RenameDisplayState> = TypedContract::new();
const LIST: TypedContract<ListDisplayStates> = TypedContract::new();
const LIMIT: usize = 128;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("display.save", "Save Display State", crate::checked!("display.save", save))
        .icon("save")
        .contract(&SAVE)
        .output(output_schema_for::<DisplayStateResult>)
        .params("name?: state name, generated when omitted"),
    CommandSpec::new("display.apply", "Apply Display State", crate::checked!("display.apply", apply))
        .icon("eye")
        .contract(&NAME)
        .output(output_schema_for::<DisplayStateResult>)
        .params("name: saved display state"),
    CommandSpec::new("display.delete", "Delete Display State", crate::checked!("display.delete", delete))
        .icon("delete")
        .contract(&NAME)
        .output(output_schema_for::<DisplayStateResult>)
        .params("name: saved display state"),
    CommandSpec::new("display.rename", "Rename Display State", crate::checked!("display.rename", rename))
        .icon("rename")
        .contract(&RENAME)
        .output(output_schema_for::<DisplayStateResult>)
        .params("name: saved display state; to: new name"),
    CommandSpec::new("display.list", "List Display States", crate::checked!("display.list", list))
        .icon("list")
        .read_only()
        .contract(&LIST)
        .output(output_schema_for::<DisplayStatesResult>)
        .params("No parameters"),
];

fn name<'a>(cmd: &str, params: &'a Value, key: &str) -> Result<&'a str> {
    str_(params, key)
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control))
        .ok_or_else(|| bad(cmd, format!("`{key}` must be a nonempty name of at most 128 characters")))
}

fn save(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "display.save";
    let key = if params.get("name").is_some_and(|name| !name.is_null()) {
        name(cmd, params, "name")?.to_owned()
    } else {
        (1..=LIMIT)
            .map(|i| format!("Display State {i}"))
            .find(|name| !s.doc.display_states.contains_key(name))
            .ok_or_else(|| bad(cmd, "there are too many display states"))?
    };
    if s.doc.display_states.len() >= LIMIT && !s.doc.display_states.contains_key(&key) {
        return Err(bad(cmd, "there are too many display states"));
    }
    let captured = DisplayState::capture(&s.doc, &s.model.state(), &s.visibility);
    if s.doc.display_states.get(&key) != Some(&captured) {
        s.doc_mut().display_states.insert(key.clone(), captured);
    }
    Ok(json!(DisplayStateResult { name: key }))
}

fn apply(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "display.apply";
    let key = name(cmd, params, "name")?;
    let saved = s.doc.display_states.get(key).ok_or_else(|| bad(cmd, format!("no display state `{key}`")))?;
    let (visibility, looks) = saved.resolve(&s.doc, &s.model.state(), &s.visibility);
    s.visibility = visibility;
    if s.doc.appearances.bodies != looks {
        s.doc_mut().appearances.bodies = looks;
    }
    Ok(json!(DisplayStateResult { name: key.to_owned() }))
}

fn delete(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "display.delete";
    let key = name(cmd, params, "name")?;
    s.doc_mut().display_states.remove(key).ok_or_else(|| bad(cmd, format!("no display state `{key}`")))?;
    Ok(json!(DisplayStateResult { name: key.to_owned() }))
}

fn rename(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "display.rename";
    let key = name(cmd, params, "name")?;
    let to = name(cmd, params, "to")?;
    if key != to && s.doc.display_states.contains_key(to) {
        return Err(bad(cmd, format!("another display state is named `{to}`")));
    }
    let state = s.doc_mut().display_states.remove(key).ok_or_else(|| bad(cmd, format!("no display state `{key}`")))?;
    s.doc_mut().display_states.insert(to.to_owned(), state);
    Ok(json!(DisplayStateResult { name: to.to_owned() }))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!(DisplayStatesResult { names: s.doc.display_states.keys().cloned().collect() }))
}
