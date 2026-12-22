//! UI version 2 trees, checked against version 2's own vocabulary and rewritten into kit calls.
//! Version 2 was a hand-written vocabulary (`column`, `line`, `label`, `button`, `checkbox`,
//! `slider`); a plugin that declared it keeps working because each of its nodes is the kit call it
//! always drew. This file is frozen: what version 2 took and what it refused, with its messages,
//! stay as released. New controls never come here, they are kit functions with `#[plugin]`.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::{MAX_DEPTH, MAX_NODES, printable};

pub const MAX_PROPS: usize = 32;

/// What a version 2 prop holds.
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Flag,
    Number,
    /// One of the listed values.
    Choice(&'static [&'static str]),
}

struct Prop {
    name: &'static str,
    kind: Kind,
    required: bool,
    /// The prop may be `{"bind": "/path"}` into the panel's data.
    bindable: bool,
}

const fn prop(name: &'static str, kind: Kind) -> Prop {
    Prop { name, kind, required: false, bindable: true }
}

/// Text the control can't be without.
const fn required(name: &'static str) -> Prop {
    Prop { name, kind: Kind::Text, required: true, bindable: true }
}

/// Only a literal value: the prop shapes the control, so it is not read from data.
const fn fixed(name: &'static str, kind: Kind) -> Prop {
    Prop { name, kind, required: false, bindable: false }
}

struct Control {
    name: &'static str,
    children: bool,
    props: &'static [Prop],
    event: Option<&'static str>,
}

static CONTROLS: &[Control] = &[
    Control { name: "column", children: true, props: &[], event: None },
    Control { name: "line", children: true, props: &[], event: None },
    Control { name: "label", children: false, props: &[required("text"), fixed("role", Kind::Choice(&["note", "hint", "heading"]))], event: None },
    Control {
        name: "button",
        children: false,
        props: &[required("label"), fixed("tone", Kind::Choice(&["normal", "primary"])), prop("enabled", Kind::Flag)],
        event: Some("on_press"),
    },
    Control { name: "checkbox", children: false, props: &[required("label"), prop("value", Kind::Flag)], event: Some("on_change") },
    Control {
        name: "slider",
        children: false,
        props: &[required("label"), prop("value", Kind::Number), fixed("min", Kind::Number), fixed("max", Kind::Number), fixed("step", Kind::Number)],
        event: Some("on_change"),
    },
];

/// Why a version 2 tree is refused, in version 2's words.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    NotANode,
    UnknownControl { control: String },
    UnknownProp { control: String, prop: String },
    UnknownValue { control: String, prop: String, value: String },
    BadValue { id: String, prop: String, expected: &'static str },
    MissingProp { id: String, prop: String },
    NoChildren { control: String },
    DuplicateId { id: String },
    UnknownEntry { id: String, entry: String },
    TooMany,
    TooDeep,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotANode => write!(f, "ui.not-a-node: each node is an object with a control and an id"),
            Self::UnknownControl { control } => write!(f, "ui.unknown-control: `{control}`"),
            Self::UnknownProp { control, prop } => write!(f, "ui.unknown-prop: `{control}` has no `{prop}`"),
            Self::UnknownValue { control, prop, value } => write!(f, "ui.unknown-value: `{control}.{prop}` can't be `{value}`"),
            Self::BadValue { id, prop, expected } => write!(f, "ui.bad-value: `{id}.{prop}` must be {expected}"),
            Self::MissingProp { id, prop } => write!(f, "ui.missing-prop: `{id}` needs `{prop}`"),
            Self::NoChildren { control } => write!(f, "ui.no-children: `{control}` holds no other controls"),
            Self::DuplicateId { id } => write!(f, "ui.duplicate-id: `{id}`"),
            Self::UnknownEntry { id, entry } => write!(f, "ui.unknown-entry: `{id}` names `{entry}`, which the plugin doesn't declare"),
            Self::TooMany => write!(f, "limit-exceeded: at most {MAX_NODES} nodes"),
            Self::TooDeep => write!(f, "limit-exceeded: at most {MAX_DEPTH} levels"),
        }
    }
}

/// Check a whole tree against version 2's vocabulary, before it is rewritten. `entry` says whether
/// the plugin declares a command entry of that name.
pub fn check(root: &Value, entry: &dyn Fn(&str) -> bool) -> Result<(), Refusal> {
    check_node(root, 0, &mut BTreeSet::new(), &mut 0, entry)
}

fn check_node<'a>(
    node: &'a Value,
    depth: usize,
    ids: &mut BTreeSet<&'a str>,
    count: &mut usize,
    entry: &dyn Fn(&str) -> bool,
) -> Result<(), Refusal> {
    if depth >= MAX_DEPTH {
        return Err(Refusal::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(Refusal::TooMany);
    }
    let object = node.as_object().ok_or(Refusal::NotANode)?;
    let name = object.get("control").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let id = object.get("id").and_then(Value::as_str).ok_or(Refusal::NotANode)?;
    let control = CONTROLS.iter().find(|control| control.name == name).ok_or_else(|| Refusal::UnknownControl { control: name.into() })?;
    if !ids.insert(id) {
        return Err(Refusal::DuplicateId { id: id.into() });
    }
    if object.len() > MAX_PROPS + 3 {
        return Err(Refusal::TooMany);
    }
    for (key, value) in object {
        match key.as_str() {
            "control" | "id" => {}
            "children" if control.children => {
                for child in value.as_array().ok_or(Refusal::BadValue { id: id.into(), prop: key.clone(), expected: "a list of nodes" })? {
                    check_node(child, depth + 1, ids, count, entry)?;
                }
            }
            "children" => return Err(Refusal::NoChildren { control: name.into() }),
            key if control.event == Some(key) => {
                let named = value.as_str().unwrap_or_default();
                if !entry(named) {
                    return Err(Refusal::UnknownEntry { id: id.into(), entry: format!("{key}={named}") });
                }
            }
            key => {
                let unknown = || Refusal::UnknownProp { control: name.into(), prop: key.into() };
                check_value(name, control.props.iter().find(|prop| prop.name == key).ok_or_else(unknown)?, id, value)?;
            }
        }
    }
    match control.props.iter().find(|prop| prop.required && !object.contains_key(prop.name)) {
        Some(prop) => Err(Refusal::MissingProp { id: id.into(), prop: prop.name.into() }),
        None => Ok(()),
    }
}

/// `{"bind": "/path"}`, with version 2's limit on the path's length.
fn bound(value: &Value) -> bool {
    super::bind_path(value).is_some_and(|path| path.len() <= 1024)
}

fn check_value(control: &str, prop: &Prop, id: &str, value: &Value) -> Result<(), Refusal> {
    if prop.bindable && bound(value) {
        return Ok(());
    }
    let (ok, expected) = match prop.kind {
        Kind::Text => (value.as_str().is_some_and(printable), "text"),
        Kind::Flag => (value.is_boolean(), "true or false"),
        Kind::Number => (value.as_f64().is_some_and(f64::is_finite), "a number"),
        Kind::Choice(values) => match value.as_str() {
            Some(text) if !values.contains(&text) => {
                return Err(Refusal::UnknownValue { control: control.into(), prop: prop.name.into(), value: text.into() });
            }
            text => (text.is_some(), "one of its choices"),
        },
    };
    if ok { Ok(()) } else { Err(Refusal::BadValue { id: id.into(), prop: prop.name.into(), expected }) }
}

/// The kit tree a version 2 tree means, once [`check`] has passed it. `prefix` is the panel's handle
/// prefix: a version 2 label's text handle was `<prefix>:<id>`, which keeps two plugins' labels apart.
pub fn upgrade(node: &Value, prefix: &str) -> Value {
    let Some(object) = node.as_object() else { return node.clone() };
    let mut out: Map<String, Value> = object.clone();
    if let Some(Value::Array(children)) = object.get("children") {
        out.insert("children".into(), Value::Array(children.iter().map(|child| upgrade(child, prefix)).collect()));
    }
    let id = object.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
    match object.get("control").and_then(Value::as_str) {
        Some("label") => {
            let role = out.remove("role").and_then(|role| role.as_str().map(str::to_owned)).unwrap_or_else(|| "note".into());
            out.insert("control".into(), "text".into());
            out.insert("style".into(), json!({ role: format!("{prefix}:{id}") }));
        }
        Some("button") => {
            let tone = out.remove("tone").and_then(|tone| tone.as_str().map(str::to_owned)).unwrap_or_else(|| "normal".into());
            out.insert("options".into(), Value::from(if tone == "primary" { "primary" } else { "normal" }));
        }
        Some("slider") => {
            let label = out.remove("label").unwrap_or_else(|| Value::from(""));
            let number = |key: &str, or: f64| out.get(key).and_then(Value::as_f64).unwrap_or(or);
            let (min, max) = (number("min", 0.0), number("max", 1.0));
            let (min, max) = if min <= max { (min, max) } else { (max, min) };
            let step = number("step", 0.0);
            for key in ["min", "max", "step"] {
                out.remove(key);
            }
            out.insert("range".into(), json!({"start": min, "end": max}));
            out.insert("options".into(), json!({"step": (step > 0.0).then_some(step)}));
            // The row's id has a `/`, which no version 2 id may have, so it can't take a plugin's.
            return json!({"control": "row", "id": format!("{id}/row"), "text": label, "children": [Value::Object(out)]});
        }
        _ => {}
    }
    Value::Object(out)
}
