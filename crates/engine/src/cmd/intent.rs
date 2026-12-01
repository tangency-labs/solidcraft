//! Manufacturing intent (#21070, RFC 0023): things the design says about how it is made, kept
//! apart from the features, so no body ever changes. The design has a fabrication mode (none by
//! default), settings for each mode, and items of registered kinds (print bridges first, see
//! [`crate::intent`]). An export applies the active mode's intent to its own copy of the bodies;
//! the view draws it as an overlay.
//!
//! - `intent.mode.set`: the fabrication mode.
//! - `intent.settings.set`: a mode's settings (FDM: print direction, layer height).
//! - `intent.list`: the items found now and the saved ones whose thing is gone (read-only).
//! - `intent.detect`: the items found now (read-only).
//! - `intent.set`: one item to auto, on or off, shown or hidden, with a value for a mode.

use serde_json::Value;
use solidcraft_doc::{FabricationMode, FdmSettings, IntentState, IntentValue, ModelState, ValueChange};

use super::CommandSpec;
use crate::intent::{self, Entry};
use crate::params::{bad, string_list};
use crate::schema::intent::{FdmOut, IntentResult, ItemOut, ModeResult, SetResult};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("intent.mode.set", "Fabrication Mode", crate::checked!("intent.mode.set", mode_set))
        .icon("print_face")
        .contract(&MODE_CONTRACT)
        .output(crate::schema::output_schema_for::<ModeResult>)
        .params("mode: none | fdm | cnc → {mode, fdm}: how the design is made. None (the default) applies no intent: exports are as they always were. FDM applies print bridges to STL and 3MF exports and shows them in the view; CNC has no kind yet. The items are kept for every mode. Saved in the design; the model never changes. Undoable"),
    CommandSpec::new("intent.settings.set", "Fabrication Settings", crate::checked!("intent.settings.set", settings_set))
        .icon("print_face")
        .contract(&SETTINGS_CONTRACT)
        .output(crate::schema::output_schema_for::<ModeResult>)
        .params("mode?: fdm (default the design's mode, required while it is none); direction?: [x, y, z] (FDM: the layers stack along it, up when printing; any non-zero length; default +Z for a new design); layer_height?: mm, 0.01 to 5 (FDM, default 0.2) → {mode, fdm}: a mode's settings: the print direction and the thickness of the floors an export adds. Saved in the design. Undoable"),
    CommandSpec::new("intent.list", "List Manufacturing Intent", crate::checked!("intent.list", list))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(crate::schema::output_schema_for::<IntentResult>)
        .params("kind?: print_bridge; mode?: none | fdm | cnc (read the intent as this mode; default the design's) → {mode, fdm, items: [{kind, body, variant?, target, state: auto|on|off, visible, detected, active, at?, radius_mm?}], active}: everything the kinds find in the mode, with the user's choice for each, and the saved items whose thing is no longer found (detected: false, active: false: the face is gone, or no longer needs it). Read-only"),
    CommandSpec::new("intent.detect", "Find Manufacturing Intent", crate::checked!("intent.detect", detect))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&DETECT_CONTRACT)
        .output(crate::schema::output_schema_for::<IntentResult>)
        .params("bodies?: name | [names] (default every solid body); kind?: print_bridge; mode?: none | fdm | cnc (default the design's) → as intent.list, only what the rules find now, on the exact geometry. Print bridge: a planar step facing down with a smaller hole continuing upward from it (a counterbore printed upside down, a hole opening onto a ledge above), and the round roof of a horizontal hole, along the print direction; each held by the persistent name of its hole wall (the first of target). Read-only"),
    CommandSpec::new("intent.set", "Manufacturing Intent", crate::checked!("intent.set", set))
        .icon("print_face")
        .at("SOLID", "INSPECT")
        .contract(&SET_CONTRACT)
        .output(crate::schema::output_schema_for::<SetResult>)
        .params("body; kind?: print_bridge (default the first kind that finds something there); face?: the item's first face by persistent name | point?: [x, y, z] on one of its faces or the edge between them, in mm; state?: auto | on | off | toggle (default toggle: auto, off, on, auto); visible?: bool (the item's eye in the view, apart from state); value?: {mode, number? | text? | flag?} (for kinds that take one; none of the three forgets it); mode?: read the intent as this mode (default the design's) → {item}: auto follows the search, on applies wherever the search finds the thing, off never applies. On where no rule finds anything is allowed at a picked circular edge (point on it): the floor uses that circle, with a warning in param_warnings (the item is then `detected: false`, variant `picked`); anywhere else it is refused, nothing is guessed. A print bridge's value, in the fdm mode, is its style as text: `floor` (one whole layer across the hole, drilled out) or `criss_cross` (no drilling: two layers over the counterbore, the first its outline less a slot as wide as the hole, the second the outline less a square the hole's diameter across); the default is criss_cross for a hole at least two 0.45 mm line widths across, else floor. A floor fills whole layers: it starts at the step plane and its top snaps up to the next multiple of the layer height from the body's lowest point along the print direction. Saved in the design as manufacturing intent, held by the exact face name so it follows edits that keep the face. The body's shape never changes. Undoable"),
];

const MODE_CONTRACT: crate::schema::TypedContract<crate::schema::intent::ModeSetParams> = crate::schema::TypedContract::new();
const SETTINGS_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SettingsSetParams> = crate::schema::TypedContract::new();
const LIST_CONTRACT: crate::schema::TypedContract<crate::schema::intent::ListParams> = crate::schema::TypedContract::new();
const DETECT_CONTRACT: crate::schema::TypedContract<crate::schema::intent::DetectParams> = crate::schema::TypedContract::new();
const SET_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetParams> = crate::schema::TypedContract::new();

fn reply<T: serde::Serialize>(r: T) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

fn mode_arg(cmd: &str, p: &Value, key: &str) -> Result<Option<FabricationMode>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => FabricationMode::parse(name).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be none, fdm or cnc"))),
        Some(_) => Err(bad(cmd, format!("`{key}` must be none, fdm or cnc"))),
    }
}

fn kind_arg(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("kind") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if intent::kind(id).is_some() => Ok(Some(id.clone())),
        Some(Value::String(id)) => {
            let known: Vec<&str> = intent::kinds().iter().map(|k| k.id()).collect();
            Err(bad(cmd, format!("no kind `{id}` of manufacturing intent (known: {})", known.join(", "))))
        }
        Some(_) => Err(bad(cmd, "`kind` must be text")),
    }
}

fn fdm_out(s: &Session) -> FdmOut {
    let fdm = &s.doc.manufacturing_intent.fdm;
    FdmOut { direction: fdm.direction, layer_height: fdm.layer_height }
}

fn item(e: &Entry) -> ItemOut {
    ItemOut {
        kind: e.kind.clone(),
        body: e.instance.clone(),
        variant: e.variant().map(str::to_string),
        target: e.target.clone(),
        state: e.state.name().to_string(),
        visible: e.visible,
        detected: e.detected,
        active: e.active,
        at: e.suggestion.as_ref().and_then(|x| x.at),
        radius_mm: e.suggestion.as_ref().and_then(|x| x.radius_mm),
    }
}

fn result(s: &Session, mode: FabricationMode, found: &[Entry]) -> IntentResult {
    IntentResult {
        mode: mode.name().to_string(),
        fdm: fdm_out(s),
        items: found.iter().map(item).collect(),
        active: found.iter().filter(|f| f.active).count(),
        param_warnings: Vec::new(),
    }
}

fn report(s: &Session, cmd: &str, state: &ModelState, mode: FabricationMode, kind: Option<&str>) -> Result<Vec<Entry>> {
    intent::report(&s.doc, state, mode, kind).map_err(|e| bad(cmd, e))
}

fn mode_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.mode.set";
    let mode = mode_arg(cmd, p, "mode")?.ok_or_else(|| bad(cmd, "give `mode`: none, fdm or cnc"))?;
    s.doc_mut().set_fabrication_mode(mode);
    reply(ModeResult { mode: mode.name().to_string(), fdm: fdm_out(s), param_warnings: Vec::new() })
}

fn settings_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.settings.set";
    let mode = match mode_arg(cmd, p, "mode")? {
        Some(m) => m,
        None if s.doc.fabrication_mode().is_none() => return Err(bad(cmd, "the design's mode is none: give `mode` (fdm)")),
        None => s.doc.fabrication_mode(),
    };
    if mode != FabricationMode::Fdm {
        return Err(bad(cmd, format!("the {} mode has no settings", mode.name())));
    }
    let direction = match p.get("direction") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let d = crate::params::vec3(v).ok_or_else(|| bad(cmd, "`direction` must be [x, y, z] of numbers"))?;
            Some([d.x, d.y, d.z])
        }
    };
    let layer = match p.get("layer_height") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, "`layer_height` must be a number of mm"))?),
    };
    let was = s.doc.manufacturing_intent.fdm.clone();
    let (direction, layer) = (direction.unwrap_or(was.direction), layer.unwrap_or(was.layer_height));
    FdmSettings::check(direction, layer).map_err(|e| bad(cmd, e.to_string()))?;
    let fdm = &mut s.doc_mut().manufacturing_intent.fdm;
    fdm.direction = direction;
    fdm.layer_height = layer;
    reply(ModeResult { mode: s.doc.fabrication_mode().name().to_string(), fdm: fdm_out(s), param_warnings: Vec::new() })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.list";
    let mode = mode_arg(cmd, p, "mode")?.unwrap_or(s.doc.fabrication_mode());
    let kind = kind_arg(cmd, p)?;
    let world = s.world_state()?;
    let found = report(s, cmd, &world, mode, kind.as_deref())?;
    reply(result(s, mode, &found))
}

fn detect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.detect";
    let mode = mode_arg(cmd, p, "mode")?.unwrap_or(s.doc.fabrication_mode());
    let kind = kind_arg(cmd, p)?;
    let names = string_list(cmd, p, "bodies")?;
    let world = s.world_state()?;
    for name in &names {
        if world.body(name).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
    }
    let found: Vec<Entry> = report(s, cmd, &world, mode, kind.as_deref())?
        .into_iter()
        .filter(|f| f.detected && (names.is_empty() || names.contains(&f.instance)))
        .collect();
    reply(result(s, mode, &found))
}

/// The value change `value` asks for, for kind `kind` (which says the modes it takes one in).
fn value_change(cmd: &str, p: &Value, kind: &str) -> Result<ValueChange> {
    let v = match p.get("value") {
        None | Some(Value::Null) => return Ok(ValueChange::Keep),
        Some(v) => v,
    };
    let mode = mode_arg(cmd, v, "mode")?.ok_or_else(|| bad(cmd, "`value` needs its `mode`"))?;
    let Some(k) = intent::kind(kind).filter(|k| k.value_modes().contains(&mode)) else {
        return Err(bad(cmd, format!("the kind `{kind}` takes no value in the {} mode", mode.name())));
    };
    let number = v.get("number").filter(|x| !x.is_null());
    let text = v.get("text").filter(|x| !x.is_null());
    let flag = v.get("flag").filter(|x| !x.is_null());
    match (number, text, flag) {
        (None, None, None) => Ok(ValueChange::Clear(mode)),
        (Some(n), None, None) => {
            let n = n.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, "`value.number` must be a finite number"))?;
            let v = IntentValue::Number { value: n };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        (None, Some(t), None) => {
            let t = t.as_str().ok_or_else(|| bad(cmd, "`value.text` must be text"))?;
            let v = IntentValue::Text { value: t.to_string() };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        (None, None, Some(f)) => {
            let f = f.as_bool().ok_or_else(|| bad(cmd, "`value.flag` must be true or false"))?;
            let v = IntentValue::Flag { value: f };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        _ => Err(bad(cmd, "give one of `value.number`, `value.text` and `value.flag`")),
    }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.set";
    let name = crate::params::str_(p, "body").ok_or_else(|| bad(cmd, "give `body`"))?;
    let mode = mode_arg(cmd, p, "mode")?.unwrap_or(s.doc.fabrication_mode());
    let kind = kind_arg(cmd, p)?;
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    let key = body.definition_name().to_string();
    let found = report(s, cmd, &world, mode, kind.as_deref())?;
    let face = crate::params::str_(p, "face");
    let at = match p.get("point") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::vec3(v).ok_or_else(|| bad(cmd, "`point` must be [x, y, z] of numbers"))?),
    };
    let target = match (face, at) {
        (Some(face), None) => found.iter().find(|f| f.body == key && f.target.first().is_some_and(|t| t == face)),
        (None, Some(point)) => {
            // The faces that hold the point, decided on the exact faces: a pick on the circle where
            // the wall meets the step lands on both.
            let mut faces = solidcraft_doc::appearance::faces_within(body, point, 1e-3 * (1.0 + body.body.size()));
            faces.extend(solidcraft_doc::appearance::face_index_at(body, point));
            found.iter().find(|f| f.instance == name && f.suggestion.as_ref().is_some_and(|x| x.faces.iter().any(|i| faces.contains(i))))
        }
        _ => return Err(bad(cmd, "give `face` or `point`, one of them")),
    };
    let wants_on = crate::params::str_(p, "state") == Some("on");
    let mut warnings: Vec<String> = Vec::new();
    // Where no rule finds a thing, `on` at a picked point takes what was picked (a kind that can
    // build it from the pick, as print bridges do from a circular edge), and says so.
    let picked = match (target, at) {
        (None, Some(point)) if wants_on => {
            let cx = intent::Ctx { doc: &s.doc, state: &world, mode };
            let faces =
                intent::kinds().into_iter().filter(|k| kind.as_deref().is_none_or(|id| id == k.id()) && k.modes().contains(&mode)).find_map(|k| {
                    let faces = k.pick_edge(&cx, body, [point.x, point.y, point.z])?;
                    k.restore(&cx, body, &faces).map(|_| (k.id().to_string(), faces))
                });
            if faces.is_some() {
                warnings.push("no rule finds anything to bridge at that edge: the floor uses the circle you picked".to_string());
            }
            faces
        }
        _ => None,
    };
    if target.is_none() && picked.is_none() {
        let why = if mode.is_none() {
            "the design's fabrication mode is none, so no kind has anything to say: set a mode with intent.mode.set, or pass `mode`"
        } else if wants_on {
            "no rule of any kind finds anything at that face in this mode, and the pick is not on a circular edge to use"
        } else {
            "no rule of any kind finds anything at that face in this mode"
        };
        return Err(bad(cmd, format!("no manufacturing intent there: {why}")));
    }
    let (kind_id, faces, current) = match (target, picked) {
        (_, Some((kind_id, faces))) => (kind_id, faces, IntentState::Auto),
        (Some(t), None) => (t.kind.clone(), t.target.clone(), t.state),
        (None, None) => return Err(bad(cmd, "no manufacturing intent there")),
    };
    let next = match crate::params::str_(p, "state").unwrap_or("toggle") {
        "toggle" if p.get("state").is_none_or(Value::is_null) && (p.get("visible").is_some() || p.get("value").is_some()) => current,
        "toggle" => current.next(),
        other => IntentState::parse(other).ok_or_else(|| bad(cmd, "`state` must be auto, on, off or toggle"))?,
    };
    // A saved choice for a thing the search no longer finds can be turned on only where the kind
    // can build it again from what it holds (a picked circle).
    if next == IntentState::On && target.is_some_and(|t| t.suggestion.is_none()) {
        let cx = intent::Ctx { doc: &s.doc, state: &world, mode };
        let rebuilt =
            intent::kind(&kind_id).zip(world.bodies.iter().find(|b| b.definition_name() == key)).and_then(|(k, b)| k.restore(&cx, b, &faces));
        if rebuilt.is_none() {
            return Err(bad(
                cmd,
                format!(
                    "no `{kind_id}` rule finds anything at `{}` now, so `on` is refused: nothing is guessed. Pick the circular edge itself to use that circle, or use `off` or `auto` to forget the saved choice",
                    faces.first().map_or("", String::as_str)
                ),
            ));
        }
    }
    let visible = match p.get("visible") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "`visible` must be true or false")),
    };
    let change = value_change(cmd, p, &kind_id)?;
    let first = faces.first().cloned().unwrap_or_default();
    s.doc_mut().set_intent_item(&kind_id, &key, &faces, next, change, visible).map_err(|e| bad(cmd, e.to_string()))?;
    let world = s.world_state()?;
    let now = report(s, cmd, &world, mode, Some(&kind_id))?;
    let out =
        now.iter().find(|f| f.body == key && f.target.first().is_some_and(|t| *t == first)).map(item).ok_or_else(|| bad(cmd, "the item is gone"))?;
    reply(SetResult { item: out, param_warnings: warnings })
}

#[cfg(test)]
#[path = "intent_tests.rs"]
mod tests;
