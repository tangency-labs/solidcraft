//! weld.create's `from` and `to` (#24180 W32): what a weld runs from and to, read into its settings.

use serde_json::{Map, Value};
use solidcraft_doc::weld::WeldPick;
use solidcraft_doc::weld_limits::{LimitAt, ORIGIN_PLANES, WeldLimit, WeldLimits};

use super::weld::{exact_coordinates, length};
use crate::params::{bad, req_expr};
use crate::{Result, Session};

/// The limits `raw`, weld.create's parameters, asks for, taken out of it: a face and a corner as they were
/// picked, not checked yet, a plane found by its name.
pub(super) fn read(s: &Session, cmd: &str, raw: &mut Map<String, Value>) -> Result<Option<WeldLimits>> {
    let mut given = |key: &str| raw.remove(key).filter(|v| !v.is_null()).map(|v| limit(s, cmd, v)).transpose();
    let (from, to) = (given("from")?, given("to")?);
    // (no length typed: on to the path's end)
    let to_end = from.is_some() && to.is_none() && !raw.contains_key("extent");
    Ok((from.is_some() || to.is_some()).then_some(WeldLimits { from, to, to_end, last: None }))
}

fn limit(s: &Session, cmd: &str, mut given: Value) -> Result<WeldLimit> {
    exact_coordinates(cmd, &mut given)?;
    let point = |key: &str| given.get(key).and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok());
    let body = given.get("body").and_then(Value::as_str).map(str::to_owned);
    let at = match (point("face"), point("point"), given.get("plane").and_then(Value::as_str)) {
        (Some(face), None, None) => {
            let index = given.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
            let (point, edge, name, from_edges, source) = (None, None, None, None, None);
            LimitAt::Face(Box::new(WeldPick { point, edge, face: Some(face), body, index, name, from_edges, source }))
        }
        // (named by [`solidcraft_doc::weld_follow::take_limits`])
        (None, Some(point), None) => LimitAt::Vertex { point, body: body.unwrap_or_default(), name: String::new() },
        (None, None, Some(name)) => plane(s, name, given.get("feature").and_then(Value::as_u64))
            .ok_or_else(|| bad(cmd, format!("there is no plane `{name}` for a weld to run from or to")))?,
        _ => return Err(bad(cmd, "a weld runs from or to one of a face, a point and a plane")),
    };
    let offset = if given.get("offset").is_some_and(|v| !v.is_null()) { length(s, cmd, &req_expr(cmd, &given, "offset")?)? } else { 0.0 };
    Ok(WeldLimit { at, offset, now: None })
}

/// The origin plane or the construction plane named `name`, or of `feature`, whose name another may share
/// (that it is there is checked with the rest: an edited weld keeps one that is gone).
fn plane(s: &Session, name: &str, feature: Option<u64>) -> Option<LimitAt> {
    if let Some(feature) = feature {
        return Some(LimitAt::Plane(feature));
    }
    if ORIGIN_PLANES.contains(&name) {
        return Some(LimitAt::Origin(name.to_owned()));
    }
    crate::view::construction_planes(s).into_iter().find(|(_, own, _)| own == name).map(|(id, ..)| LimitAt::Plane(id))
}
