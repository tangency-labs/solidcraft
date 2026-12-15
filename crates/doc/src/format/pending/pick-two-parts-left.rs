//! A profile pick that saves the sides of its curves (`curves` with `sides`, or `sided_curves`)
//! can save `"before_two_parts": true`: the pick comes from a design saved before a size edit
//! could turn one line of a region past a corner and leave the rest of it. A region that two parts
//! of are left then builds as it did, with its warning (the part that lacks at most one saved
//! curve, when no other does), where a pick made now is refused and the person is asked to pick
//! again with the parts named. It is left out when false, so a pick made by this build saves as
//! before. Every pick of an older design that saves its sides gets it as the design opens, so an
//! older design is never refused by this change. The last release opens a design saved by this
//! build with a warning about its newer format number, ignores the field and builds every pick as
//! it did.
use serde_json::Value;

/// Marks every sided pick in the design, wherever features keep their picks (inside `mixed` lists
/// too).
fn mark(v: &mut Value) {
    match v {
        Value::Object(map) => {
            let sided = match map.get("type").and_then(Value::as_str) {
                Some("sided_curves") => true,
                Some("curves") => map.get("sides").and_then(Value::as_array).is_some_and(|s| !s.is_empty()),
                _ => false,
            };
            if sided {
                map.insert("before_two_parts".to_string(), Value::Bool(true));
            }
            map.values_mut().for_each(mark);
        }
        Value::Array(items) => items.iter_mut().for_each(mark),
        _ => {}
    }
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    mark(v);
    Ok(())
}
