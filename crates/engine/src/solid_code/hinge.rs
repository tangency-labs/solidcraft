//! Narrow adapter for a single revolute between two root box occurrences.
//! Occurrence IDs are resolved from the document, never guessed from feature order.
use super::{checked, metadata, model, scalar, verified};
use crate::{EngineError, Session, cmd::CommandSpec};
pub use craft_script::ts::joint_refs::{Frame, Index};
use serde_json::{Value, json};
pub const PROMOTE: &str = "solid_code.promote";
const REFUSED: &str = "Select one unambiguous joint frame on its bound component, promote one endpoint, or edit the angle default. Build a separate design for other changes.";
const BAD_PAIR: &str = "Solid Code could not match the two joint frames, angle binding and component geometry. Rebuild the source in a separate tab.";

fn vector(v: &Value, p: [f64; 3]) -> bool {
    v.as_array().is_some_and(|a| a.len() == 3 && a.iter().zip(p).all(|(n, want)| n.as_f64().is_some_and(|x| (x - want).abs() < 1e-7)))
}
fn frame(snap: &Value, f: Frame) -> bool {
    snap["type"] == "point"
        && snap.as_object().is_some_and(|a| a.len() == 4)
        && vector(&snap["point"], f.point)
        && vector(&snap["x"], f.x)
        && vector(&snap["z"], f.z)
}

pub(super) fn validate(v: &Value, index: &Index) -> Result<(), String> {
    let exact = |key: &str, count: usize| v[key].as_array().is_some_and(|a| a.len() == count);
    let joints = v["assembly"]["joints"].as_array().ok_or(BAD_PAIR)?;
    let [joint] = joints.as_slice() else { return Err(BAD_PAIR.into()) };
    let p = &v["params"][0];
    if !exact("components", 2)
        || !exact("occurrences", 2)
        || !exact("features", 2)
        || !exact("params", 1)
        || p["name"] != index.angle
        || p["unit"] != "deg"
        || scalar(p["expr"].as_str().ok_or(BAD_PAIR)?, "deg")? != index.default
        || joint["kind"] != "revolute"
        || joint["flip"] != true
        || joint["name"] != index.joint
        || joint["exprs"]["values"] != json!([index.angle])
        || joint["angle"].as_f64() != Some(0.)
        || joint["offset"].as_f64() != Some(0.)
        || joint["suppressed"] == true
    {
        return Err(BAD_PAIR.into());
    }
    for (i, key) in ["a", "b"].iter().enumerate() {
        let end = &index.ends[i];
        let c = &v["components"][i];
        let occ = &v["occurrences"][i];
        let f = &v["features"][i];
        let descriptor = &end.descriptor;
        if c["name"] != end.occurrence
            || occ["name"] != format!("{}:1", end.occurrence)
            || occ["component"] != c["id"]
            || occ["grounded"] != (i == 0)
            || occ["parent"] != 0
            || occ["id"] != joint[*key]["occurrence"]
            || f["component"] != c["id"]
            || f["type"] != "box"
            || !vector(&f["corner"], descriptor.corner)
            || !frame(&joint[*key]["snap"], *descriptor.frames.get(&end.port).ok_or(BAD_PAIR)?)
        {
            return Err(BAD_PAIR.into());
        }
        for (key, size) in ["length", "width", "height"].into_iter().zip(descriptor.size) {
            if scalar(f[key].as_str().ok_or(BAD_PAIR)?, "mm")? != size {
                return Err(BAD_PAIR.into());
            }
        }
    }
    Ok(())
}

/// Reconstruct the single permitted token substitution from the native result.
/// Only the free placement and its driven value can accompany the endpoint change.
pub(super) fn reflect(old: &str, index: &Index, mut expected: Value, next: &Value, cmd: &str) -> Result<Value, String> {
    if expected == *next {
        return metadata(next, old);
    }
    let j = &next["assembly"]["joints"][0];
    let draft = match cmd {
        "joint.edit" => {
            let mut updated = None;
            for (i, key) in ["a", "b"].into_iter().enumerate() {
                let snap = &j[key]["snap"];
                if expected["assembly"]["joints"][0][key]["snap"] == *snap {
                    continue;
                }
                if updated.is_some() {
                    return Err(REFUSED.into());
                }
                let end = &index.ends[i];
                let (port, _) = end.descriptor.frames.iter().find(|(_, p)| frame(snap, **p)).ok_or(REFUSED)?;
                if port == &end.port {
                    return Err(REFUSED.into());
                }
                updated = index.edit(old, i, port, false);
                expected["assembly"]["joints"][0][key]["snap"] = snap.clone();
            }
            updated.ok_or(REFUSED)?
        }
        "parameters.change" => {
            let expr = &next["params"][0]["expr"];
            let angle = scalar(expr.as_str().ok_or(REFUSED)?, "deg")?;
            expected["params"][0]["expr"] = expr.clone();
            expected["assembly"]["joints"][0]["values"] = j["values"].clone();
            index.angle_edit(old, angle).ok_or(REFUSED)?
        }
        _ => return Err(REFUSED.into()),
    };
    expected["occurrences"][1]["transform"] = next["occurrences"][1]["transform"].clone();
    if expected != *next {
        return Err(REFUSED.into());
    }
    validate(next, &Index::parse(&draft).ok_or(REFUSED)?)?;
    metadata(next, &draft)
}

pub(super) fn command(old: &str, index: &Index, native: &Value, draft: &str) -> Result<(&'static str, Value), String> {
    validate(native, index)?;
    let proposed = Index::parse(draft).ok_or(REFUSED)?;
    if index.default != proposed.default && index.angle_edit(old, proposed.default).as_deref() == Some(draft) {
        return Ok(("parameters.change", json!({"name":index.angle,"expression":format!("{} deg",proposed.default)})));
    }
    for (side, key) in ["a", "b"].into_iter().enumerate() {
        let end = &index.ends[side];
        let want = &proposed.ends[side];
        if !end.typed && want.typed && index.edit(old, side, &end.port, true).as_deref() == Some(draft) {
            return Ok((PROMOTE, json!({"source":draft,"base":old})));
        }
        if end.port == want.port || index.edit(old, side, &want.port, false).as_deref() != Some(draft) {
            continue;
        }
        let occurrence = &native["occurrences"][side];
        let matrix = &occurrence["transform"];
        // joint.edit accepts world coordinates. Port metadata remains component-local.
        let world = |p: [f64; 3], w: f64| -> Result<Vec<f64>, String> {
            (0..3)
                .map(|r| {
                    [p[0], p[1], p[2], w].into_iter().enumerate().try_fold(0., |sum, (c, k)| Ok(sum + k * matrix[c][r].as_f64().ok_or(BAD_PAIR)?))
                })
                .collect()
        };
        let frame = end.descriptor.frames.get(&want.port).ok_or(REFUSED)?;
        let point = world(frame.point, 1.)?;
        let x = world(frame.x, 0.)?;
        let z = world(frame.z, 0.)?;
        let mut args = json!({"joint":index.joint});
        args[key] = json!({"occurrence":occurrence["name"],"point":point,"x":x,"z":z});
        return Ok(("joint.edit", args));
    }
    Err(REFUSED.into())
}

// No new public engine command or script permission. Use the normal engine command
// transaction solely for an explicit, model-neutral rewrite requested in the panel.
fn promote_inner(s: &mut Session, params: &Value) -> crate::Result<Value> {
    let (old, native) = checked(&s.doc).map_err(EngineError::Other)?;
    let draft = params["source"].as_str().ok_or_else(|| EngineError::Other(REFUSED.into()))?;
    if params["base"] != old
        || s.read_only
        || s.provisional
        || s.active_sketch.is_some()
        || s.moved_uncaptured()
        || std::env::var_os("SOLIDCRAFT_TSX_PANEL").as_deref() != Some(std::ffi::OsStr::new("1"))
        || super::command(&s.doc, draft).map_err(EngineError::Other)?.0 != PROMOTE
    {
        return Err(EngineError::Other(REFUSED.into()));
    }
    let data = metadata(&native, draft).map_err(EngineError::Other)?;
    s.doc_mut().container_generator = Some(data);
    Ok(json!({"promoted":true}))
}

pub fn promote(s: &mut Session, params: &Value) -> Result<(), String> {
    let spec = CommandSpec::new(PROMOTE, "Promote joint reference", promote_inner);
    s.check_command(&spec, params).map_err(|e| e.to_string())?;
    s.execute_spec(&spec, params).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn promoted(doc: &crate::doc::Document, previous: &Value) -> Result<Value, String> {
    let draft = verified(doc)?;
    if model(doc)? != *previous {
        return Err(REFUSED.into());
    }
    metadata(previous, draft)
}
