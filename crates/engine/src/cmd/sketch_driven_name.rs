//! The read-only parameter name of a driven (reference) dimension, planar or 3D: the name the
//! caller gives (`name`), or with `auto_name` the next `dN`, one past the highest number in the
//! series driving dimensions share (#37434). `sketch.dimension` and `sketch.toggle_driven` choose it
//! here, for a planar dimension and a 3D one alike.

use serde_json::Value;
use solidcraft_doc::Document;

use super::sketch_store;
use crate::params::{bad, bool_};
use crate::{Result, Session};

/// Whether the call asks for automatic names. Never in a sheet sketch or on an annotation plane:
/// their dimensions define no parameter, so there `auto_name` is ignored, not refused.
pub(super) fn asked(s: &Session, p: &Value, cmd: &str) -> bool {
    bool_(p, "auto_name").unwrap_or(false)
        && !s.sheet_sketching()
        && sketch_store::target(s, p, cmd).is_ok_and(|id| !sketch_store::is_annotation(s, id))
}

/// The name of a new driven dimension: `given`, checked, else with `auto` the next `dN`, else none.
pub(super) fn for_new(doc: &Document, cmd: &str, given: Option<&str>, auto: bool) -> Result<Option<String>> {
    let Some(n) = given else { return Ok(auto.then(|| doc.next_driven_name())) };
    if let Some(why) = doc.flat_parameter_name_problem(n) {
        return Err(bad(cmd, format!("name: {why}")));
    }
    if doc.has_parameter(n) {
        return Err(bad(cmd, format!("name: there is already a parameter `{n}`")));
    }
    Ok(Some(n.to_string()))
}

/// The names to try, in order, for dimension `cid` of sketch `id` when `sketch.toggle_driven` with
/// `auto_name` leaves it driven. A driven dimension keeps the name it has. One that drives now
/// tries its own parameter's name first, so that what uses it follows the measured value, where
/// that parameter is its alone. Then comes the next `dN`. Empty when the call leaves the
/// dimension driving, or `cid` is no constraint of the sketch.
pub(super) fn for_toggle(doc: &Document, id: u64, cid: &str, want: Option<bool>) -> Vec<String> {
    let Ok(sk) = sketch_store::read(doc, id) else { return Vec::new() };
    let planar = sk.constraints.iter().find(|c| c.id == cid).map(|c| (c.driven, &c.driven_param));
    let wire = || sk.wire_constraints.iter().find(|c| c.id == cid).map(|c| (c.driven, &c.driven_param));
    let Some((driven, name)) = planar.or_else(wire) else { return Vec::new() };
    if !want.unwrap_or(!driven) {
        return Vec::new();
    }
    match name {
        Some(name) if driven => vec![name.clone()],
        _ if driven => vec![doc.next_driven_name()],
        _ => doc.own_dimension_param(id, cid).into_iter().chain([doc.next_driven_name()]).collect(),
    }
}
