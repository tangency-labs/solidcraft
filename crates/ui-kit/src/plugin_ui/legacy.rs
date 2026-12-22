//! UI version 2 trees, rewritten into kit calls. Version 2 was a hand-written vocabulary (`column`,
//! `line`, `label`, `button`, `checkbox`, `slider`); a plugin that declared it keeps working
//! because each of its nodes is the kit call it always drew. This file is frozen: new controls
//! never come here, they are kit functions with `#[plugin]`.

use serde_json::{Map, Value, json};

use super::Refusal;

/// The kit tree a version 2 tree means. A control version 2 didn't have is refused, also when the
/// kit has one of that name; what isn't a node passes through to [`super::check`]. `prefix` is the panel's handle prefix: a version 2 label's text
/// handle was `<prefix>:<id>`, which keeps two plugins' labels apart.
pub fn upgrade(node: &Value, prefix: &str) -> Result<Value, Refusal> {
    let Some(object) = node.as_object() else { return Ok(node.clone()) };
    let mut out: Map<String, Value> = object.clone();
    if let Some(Value::Array(children)) = object.get("children") {
        out.insert("children".into(), Value::Array(children.iter().map(|child| upgrade(child, prefix)).collect::<Result<_, _>>()?));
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
            return Ok(json!({"control": "row", "id": format!("{id}/row"), "text": label, "children": [Value::Object(out)]}));
        }
        Some("column" | "line" | "checkbox") | None => {}
        Some(control) => return Err(Refusal::UnknownControl { control: control.into() }),
    }
    Ok(Value::Object(out))
}
