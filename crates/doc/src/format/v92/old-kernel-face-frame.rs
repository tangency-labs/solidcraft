//! A face anchor of a design saved in format 48 or before saves `old_kernel_frame`. 0.30.1's
//! kernel read a reversed plane face with its axes swapped, where today's turns the second one
//! over, so on such a face of an imported body the anchor's origin and x direction are in that
//! frame; without the mark the sketch opens turned a quarter turn (#15891). Anchors captured
//! since have no mark. The last release warns about the newer format number, opens what it can
//! read and keeps the rest.

use serde_json::Value;

use crate::Result;

/// The last design format 0.30.1's kernel wrote.
const LAST_OLD_KERNEL_FORMAT: u32 = 48;

pub fn step(v: &mut Value) -> Result<()> {
    let version = match v.get("format").and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if version.is_some_and(|n| n <= LAST_OLD_KERNEL_FORMAT) {
        mark(v, 0);
    }
    Ok(())
}

/// Every face anchor under `v`, outside bulk geometry payloads.
fn mark(v: &mut Value, depth: usize) {
    if depth > 128 {
        return;
    }
    match v {
        Value::Object(fields) => {
            if fields.get("type").and_then(Value::as_str) == Some("face")
                && let Some(Value::Object(anchor)) = fields.get_mut("anchor")
            {
                anchor.insert("old_kernel_frame".into(), Value::Bool(true));
            }
            for (key, child) in fields.iter_mut() {
                if !["sketch", "meshes", "step", "configs", "appearances", "materials"].contains(&key.as_str()) {
                    mark(child, depth + 1);
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(|child| mark(child, depth + 1)),
        _ => {}
    }
}
