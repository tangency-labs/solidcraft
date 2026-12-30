//! A `controls` panel widget: a tree of the app's own UI kit controls (docs/design/plugin-ui.md).
//!
//! The tree is data: every node is an object `{"control": name, "id": id, <props>..., "children":
//! [...]}`. This crate is app-neutral, so it checks only the shape every app shares: ids, depth,
//! size, printable text, and that each `on_<event>` prop names a declared command entry. Which
//! controls and props exist is the app's vocabulary, checked by the app before it draws.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{EventKind, MAX_PANEL_BYTES, MAX_WIDGETS, UiEvent, check_path, limit};
use crate::{EntryKind, Result, RuntimeManifest, invalid, valid_id};

/// The UI version that introduced `controls`.
pub const CONTROLS_SINCE: u32 = 2;
/// The UI version whose nodes are calls to the kit's functions: snake_case names, and any JSON as a prop.
const KIT_CALLS_SINCE: u32 = 3;
pub const MAX_DEPTH: usize = 16;
pub const MAX_PROPS: usize = 32;
pub const MAX_TEXT: usize = 4096;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlsSpec {
    /// The root node of the tree.
    pub root: Value,
}

/// The prop a node names an event's entry with: `on_press`, `on_change`.
pub fn event_prop(kind: EventKind) -> Option<&'static str> {
    match kind {
        EventKind::Press => Some("on_press"),
        EventKind::Change => Some("on_change"),
        _ => None,
    }
}

impl ControlsSpec {
    /// The tree a component's `describe` returns: its root node as JSON text, at most 1 MiB. The parser
    /// stops at the nesting it stops at in a manifest, and [`Self::validate`] checks the tree itself.
    /// Trees are compared value by value, so spacing and key order don't matter. A number keeps its
    /// kind as it does in a manifest: `1` and `1.0` are different values.
    pub fn from_json(text: &str) -> Result<Self> {
        if text.len() > MAX_PANEL_BYTES {
            return Err(limit("ui.controls: at most 1 MiB of JSON text"));
        }
        let root =
            serde_json::from_str(text).map_err(|error| invalid("runtime.ui.controls", format!("the component's tree is not JSON: {error}")))?;
        Ok(Self { root })
    }

    /// The number of nodes in the tree (the caller has validated it).
    pub fn count(&self) -> usize {
        fn count(node: &Value) -> usize {
            1 + children(node).iter().map(count).sum::<usize>()
        }
        count(&self.root)
    }

    pub fn validate(&self, runtime: &RuntimeManifest) -> Result<()> {
        let mut ids = BTreeSet::new();
        let mut nodes = 0usize;
        let kit_calls = runtime.ui.as_ref().is_some_and(|ui| ui.ui_version >= KIT_CALLS_SINCE);
        validate_node(&self.root, 0, &mut ids, &mut nodes, runtime, kit_calls)
    }

    /// The entry an event names: the node whose `id` is the event's path, through its
    /// `on_<event>` prop. Never a plugin-supplied command id.
    pub fn entry_for(&self, event: &UiEvent) -> Option<&str> {
        let prop = event_prop(event.event)?;
        find(&self.root, &event.path, 0)?.get(prop)?.as_str()
    }
}

fn children(node: &Value) -> &[Value] {
    node.get("children").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn find<'a>(node: &'a Value, id: &str, depth: usize) -> Option<&'a Map<String, Value>> {
    let object = node.as_object()?;
    if object.get("id").and_then(Value::as_str) == Some(id) {
        return Some(object);
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    children(node).iter().find_map(|child| find(child, id, depth + 1))
}

/// A prop name: snake_case, like the rest of the manifest.
fn prop_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
}

fn printable(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT && !text.chars().any(char::is_control)
}

fn validate_node(
    node: &Value,
    depth: usize,
    ids: &mut BTreeSet<String>,
    nodes: &mut usize,
    runtime: &RuntimeManifest,
    kit_calls: bool,
) -> Result<()> {
    const FIELD: &str = "runtime.ui.controls";
    if depth >= MAX_DEPTH {
        return Err(limit("ui.controls: at most 16 levels deep"));
    }
    *nodes += 1;
    if *nodes > MAX_WIDGETS {
        return Err(limit("ui.controls: at most 512 nodes"));
    }
    let Some(object) = node.as_object() else { return Err(invalid(FIELD, "each node is an object")) };
    let control = object.get("control").and_then(Value::as_str).unwrap_or_default();
    if !valid_id(control) && !(kit_calls && prop_name(control)) {
        return Err(invalid(FIELD, "each node names its control in lowercase"));
    }
    let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
    if !valid_id(id) || !ids.insert(id.to_owned()) {
        return Err(invalid(FIELD, "each node has an id, unique in its panel: lowercase letters, digits and dashes, at most 64"));
    }
    if object.len() > MAX_PROPS + 3 {
        return Err(limit("ui.controls: at most 32 props per node"));
    }
    for (key, value) in object {
        match key.as_str() {
            "control" | "id" => {}
            "children" => {
                let Some(list) = value.as_array() else { return Err(invalid(FIELD, "children is a list of nodes")) };
                for child in list {
                    validate_node(child, depth + 1, ids, nodes, runtime, kit_calls)?;
                }
            }
            prop if !prop_name(prop) => return Err(invalid(FIELD, format!("`{id}`: prop names are lowercase snake_case"))),
            prop if prop.starts_with("on_") => {
                let entry = value.as_str().unwrap_or_default();
                if !runtime.entries.iter().any(|declared| declared.kind == EntryKind::Command && declared.name == entry) {
                    return Err(invalid(FIELD, format!("`{id}`: {prop} must name a declared command entry")));
                }
            }
            _ if kit_calls => validate_json(id, value)?,
            _ => validate_value(id, value)?,
        }
    }
    Ok(())
}

/// A prop is a flag, a finite number, printable text, or `{"bind": "/path"}` into panel data.
fn validate_value(id: &str, value: &Value) -> Result<()> {
    let ok = match value {
        Value::Bool(_) => true,
        Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
        Value::String(text) => printable(text),
        Value::Object(object) if object.len() == 1 => match object.get("bind") {
            Some(Value::String(path)) => return check_path(path),
            _ => false,
        },
        _ => false,
    };
    if ok { Ok(()) } else { Err(invalid("runtime.ui.controls", format!("`{id}`: a prop is a flag, a number, text or {{\"bind\": \"/path\"}}"))) }
}

/// A prop of a kit call is any JSON the parameter's type reads, which the app checks as it draws:
/// here only that numbers are finite, text printable, and a `{"bind": "/path"}` a valid path.
fn validate_json(id: &str, value: &Value) -> Result<()> {
    match value {
        Value::Null => Ok(()),
        Value::Array(list) => list.iter().try_for_each(|value| validate_json(id, value)),
        Value::Object(object) if object.len() != 1 || !object.contains_key("bind") => object.values().try_for_each(|value| validate_json(id, value)),
        value => validate_value(id, value),
    }
}
