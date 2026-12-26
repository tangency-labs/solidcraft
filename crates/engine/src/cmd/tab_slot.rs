//! `solid.tab_slot`: tabs on the tab plates' edges where they meet the slot plates, and matching
//! slots cut through the slot plates (#17422). The feature is `FeatureKind::TabSlot`, evaluated in
//! `crates/doc/src/eval_tab_slot.rs`; every refusal made before evaluation (design 11.1) is in
//! [`check`], which every writer of the feature runs.

use serde_json::{Map, Value, json};
use solidcraft_doc::dogbone::DogboneSide;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{Expr, FeatureKind, ModelState, TabSlotRelief};

use super::CommandSpec;
use super::features::{add_feature, built_length, check_expr};
use crate::params::{bad, bool_, expr, expr_problem, str_, vec3};
use crate::schema::tab_slot::{TabSlotParams, TabSlotResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const TAB_SLOT_CONTRACT: TypedContract<TabSlotParams> = TypedContract::new();

/// The most plates in one list.
const MAX_PLATES: usize = 64;
/// The largest length the command takes (mm), as Dogbone's.
const MAX_LENGTH: f64 = 100_000.0;
/// The most tabs per stretch.
const MAX_COUNT: f64 = 100.0;
/// The largest seed (exact in an f64).
const MAX_SEED: f64 = 9_007_199_254_740_992.0;
/// The clearance written when none is given.
const DEFAULT_CLEARANCE: &str = "0.1 mm";

const HELP: &str = concat!(
    "tab_plates?: [plate] (the plates that get tabs; a plate is a body name or {body, near: [x,y,z], key?}, near choosing between several contact planes, key a whole number from 1 that names the plate's tabs or slots and is kept on an edit; plates without one get the next free key; optional when tab_plate_features is given); tab_plate_features?: [feature id|name] (upstream features whose live bodies are resolved as tab plates alongside tab_plates, tracked across rebuilds); slot_plates?: [plate] (the plates that get slots; optional when slot_plate_features is given); slot_plate_features?: [feature id|name] (upstream features whose live bodies are resolved as slot plates alongside slot_plates, tracked across rebuilds); count?: expr (tabs per stretch, a whole number 1 to 100; default: as many as fit); spacing?: expr (center to center between tabs, instead of count); tab_width?: expr (default 3 x the tab plate's thickness); end_distance?: expr (from a stretch's end to the nearest tab; default the tab width); clearance?: expr (the room at each end of a tab in its slot, along the edge; default 0.1 mm); thickness_clearance?: expr (the room each side of a tab's faces in its slot, across the tab plate's thickness; default the clearance); protrusion?: expr (how far a tab stands out past the slot plate's far face; default 0); seed?: expr (whole number, default 1000; the same seed gives the same tab widths); width_jitter?: expr (vary each tab's width by up to this much either way, default 0 = off; not under a tenth of the tab width, never past the end distances, same layout on both plates); tip_chamfer?: expr (chamfers the two outer corners of each tab's free end so tabs enter the slots easily, default 0 = off; the slot is not chamfered; refused at half the tab width or more, or at the tab's length or more); relief?: none|dogbone|tbone (router reliefs at the joint's inside corners, so a router bit's round leaves room for the square tab: dogbone, a round across each corner; tbone, a round into one wall of each corner; default none, a laser joint; needs bit_diameter); bit_diameter?: expr (the router bit's diameter, more than 0; only with a relief; a slot the bit is wider than is left out as bit_too_wide, one whose corner reliefs meet along a wall as reliefs_meet); relief_side?: longer|shorter (tbone only: which wall each relief bites, as Dogbone's side; default longer); relief_tab_roots?: bool (also relieve each tab's two roots on the tab plate; only with a relief; default true); next_plate_key?: integer (the lowest key a new plate may get; stored by the feature so an edit never reuses a removed plate's key). Every tab plate is tried against every slot plate; a pair that cannot be cut is skipped and named. A pair with a sheet metal plate waits for the sheet metal route, not built yet (sheet_route_not_built). Not for mesh bodies",
    feature_common_doc!()
);

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("solid.tab_slot", "Tab and Slot", crate::checked!("solid.tab_slot", tab_slot))
    .icon("tab_slot")
    .contract(&TAB_SLOT_CONTRACT)
    .output(output_schema_for::<TabSlotResult>)
    .params(HELP)];

/// The expression keys of the feature, in the order the command reads them.
const EXPR_KEYS: &[&str] = &[
    "count",
    "spacing",
    "tab_width",
    "end_distance",
    "clearance",
    "thickness_clearance",
    "protrusion",
    "seed",
    "width_jitter",
    "tip_chamfer",
    "bit_diameter",
];

/// One plate as the stored pick (`{key?, body, near?}`). A `key` is the stored key Edit Feature
/// sends back, so the plate keeps its names; a plate without one gets a new key later.
fn plate(cmd: &str, list: &str, v: &Value) -> Result<Value> {
    let want = || bad(cmd, format!("`{list}`: a plate is a body name or {{body, near}}"));
    let mut key = None;
    let (body, near) = match v {
        Value::String(b) => (b.clone(), None),
        Value::Object(o) => {
            if let Some(k) = o.keys().find(|k| !["key", "body", "near"].contains(&k.as_str())) {
                return Err(bad(cmd, format!("`{list}`: a plate takes `body` and `near`, not `{k}`")));
            }
            key = match o.get("key").filter(|k| !k.is_null()) {
                None => None,
                Some(k) => Some(
                    k.as_u64()
                        .and_then(|k| u32::try_from(k).ok())
                        .filter(|k| *k > 0)
                        .ok_or_else(|| bad(cmd, format!("`{list}`: a plate's `key` must be a whole number from 1")))?,
                ),
            };
            let body = o.get("body").and_then(Value::as_str).ok_or_else(want)?.to_string();
            let near = match o.get("near").filter(|n| !n.is_null()) {
                None => None,
                Some(n) => Some(vec3(n).ok_or_else(|| bad(cmd, format!("`{list}`: `near` must be a point [x, y, z] of numbers")))?),
            };
            (body, near)
        }
        _ => return Err(want()),
    };
    if body.trim().is_empty() {
        return Err(want());
    }
    let mut out = json!({"body": body});
    if let Some(k) = key {
        out["key"] = json!(k);
    }
    if let Some(n) = near {
        out["near"] = json!([n.x, n.y, n.z]);
    }
    Ok(out)
}

/// The plates of `list`, with the keys they were given (none for a new plate).
fn plates(cmd: &str, p: &Value, list: &str, has_features: bool) -> Result<Vec<Value>> {
    let a = match p.get(list) {
        None | Some(Value::Null) if has_features => return Ok(Vec::new()),
        None | Some(Value::Null) => return Err(bad(cmd, "Pick the plates that get tabs and the plates that get slots")),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad(cmd, format!("`{list}` must be a list of plates"))),
    };
    if a.len() > MAX_PLATES {
        return Err(bad(cmd, format!("at most {MAX_PLATES} {}", list.replace('_', " "))));
    }
    a.iter().map(|v| plate(cmd, list, v)).collect()
}

/// Gives every plate without a key one: from past the largest key given and `next_plate_key`
/// (which Edit Feature sends back, so a key is never handed out twice). Returns the next key.
fn key_plates(cmd: &str, p: &Value, lists: [&mut Vec<Value>; 2]) -> Result<u32> {
    let [tabs, slots] = lists;
    let given: Vec<u64> = tabs.iter().chain(slots.iter()).filter_map(|v| v.get("key").and_then(Value::as_u64)).collect();
    if let Some(k) = given.iter().enumerate().find_map(|(i, k)| given[..i].contains(k).then_some(*k)) {
        return Err(bad(cmd, format!("two plates have the key {k}")));
    }
    let floor = p.get("next_plate_key").and_then(Value::as_u64).and_then(|k| u32::try_from(k).ok()).unwrap_or(1);
    let largest = given.iter().max().map_or(0, |k| *k as u32);
    let mut next = largest.saturating_add(1).max(floor).max(1);
    for v in tabs.iter_mut().chain(slots.iter_mut()).filter(|v| v.get("key").is_none()) {
        v["key"] = json!(next);
        next = next.checked_add(1).ok_or_else(|| bad(cmd, "the plate key space of this tab and slot is exhausted"))?;
    }
    Ok(next)
}

/// The feature the parameters `p` ask for. Lengths are stored as given (a bare number is the
/// design's unit); the clearance is written out when none is given.
fn feature_kind(s: &Session, cmd: &str, p: &Value) -> Result<FeatureKind> {
    let tab_plate_features = super::features::feature_body_refs(s, p, "tab_plate_features", cmd)?;
    let slot_plate_features = super::features::feature_body_refs(s, p, "slot_plate_features", cmd)?;
    let mut tab_plates = plates(cmd, p, "tab_plates", !tab_plate_features.is_empty())?;
    let mut slot_plates = plates(cmd, p, "slot_plates", !slot_plate_features.is_empty())?;
    let next = key_plates(cmd, p, [&mut tab_plates, &mut slot_plates])?;
    let mut o = Map::new();
    o.insert("type".into(), "tab_slot".into());
    o.insert("tab_plates".into(), tab_plates.into());
    if !tab_plate_features.is_empty() {
        o.insert("tab_plate_features".into(), json!(tab_plate_features));
    }
    o.insert("slot_plates".into(), slot_plates.into());
    if !slot_plate_features.is_empty() {
        o.insert("slot_plate_features".into(), json!(slot_plate_features));
    }
    o.insert("next_plate_key".into(), next.into());
    for &key in EXPR_KEYS {
        match expr(p, key) {
            Some(e) => {
                o.insert(key.into(), Value::String(e.to_string()));
            }
            None if p.get(key).is_some_and(|v| !v.is_null()) => {
                return Err(bad(cmd, format!("`{key}` must be a number or an expression ({})", expr_problem(p.get(key)))));
            }
            None => {}
        }
    }
    o.entry("clearance").or_insert_with(|| DEFAULT_CLEARANCE.into());
    relief_args(cmd, p, &mut o)?;
    serde_json::from_value(Value::Object(o)).map_err(|e| bad(cmd, format!("invalid tab and slot: {e}")))
}

/// The router relief keys of `p` into the stored feature `o`: `relief` (none is left out),
/// `relief_side` and `relief_tab_roots`, each read as the Dogbone command reads its style and side.
/// Whether they fit together is [`check`]'s.
fn relief_args(cmd: &str, p: &Value, o: &mut Map<String, Value>) -> Result<()> {
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if given("relief") {
        let x = str_(p, "relief").ok_or_else(|| bad(cmd, "`relief` must be none, dogbone or tbone"))?.to_ascii_lowercase();
        if x != "none" {
            let r = TabSlotRelief::parse(&x).ok_or_else(|| bad(cmd, format!("unknown relief `{x}` (none, dogbone or tbone)")))?;
            o.insert("relief".into(), r.id().into());
        }
    }
    if given("relief_side") {
        let x = str_(p, "relief_side").ok_or_else(|| bad(cmd, "`relief_side` must be longer or shorter"))?.to_ascii_lowercase();
        let side = DogboneSide::parse(&x).ok_or_else(|| bad(cmd, format!("unknown side `{x}` (longer or shorter)")))?;
        o.insert("relief_side".into(), side.id().into());
    }
    if given("relief_tab_roots") {
        let roots = bool_(p, "relief_tab_roots").ok_or_else(|| bad(cmd, "`relief_tab_roots` must be true or false"))?;
        o.insert("relief_tab_roots".into(), roots.into());
    }
    Ok(())
}

/// A length's value now, in mm (a bare number means the design's unit).
fn length_now(s: &Session, e: &Expr, key: &str, cmd: &str) -> Result<f64> {
    check_expr(s, e, Kind::Length, cmd, key)?;
    let typed: Expr = s.doc.with_design_unit(e, Kind::Length).into();
    let v = built_length(s, &typed).map_err(|err| bad(cmd, format!("{key}: {err}")))?;
    if !v.is_finite() {
        return Err(bad(cmd, format!("`{key}` must be a finite length")));
    }
    Ok(v)
}

/// A length in `[least, MAX_LENGTH]` (`open`: more than `least`).
fn length_in(s: &Session, e: Option<&Expr>, key: &str, cmd: &str, least: f64, open: bool) -> Result<()> {
    let Some(e) = e else { return Ok(()) };
    let v = length_now(s, e, key, cmd)?;
    let low = if open { v <= least } else { v < least };
    if low || v > MAX_LENGTH {
        let from = if open { format!("more than {least}") } else { format!("{least} or more") };
        return Err(bad(cmd, format!("`{key}` must be {from} and at most {MAX_LENGTH} mm, not {v} mm")));
    }
    Ok(())
}

/// Every refusal of design 11.1 for the feature `kind` against the model `st` it would be added
/// to (the command: the model now; `timeline.edit`: the state before the feature). Changes
/// nothing.
pub(crate) fn check(s: &Session, st: &ModelState, kind: &FeatureKind) -> Result<()> {
    let cmd = "solid.tab_slot";
    let FeatureKind::TabSlot {
        tab_plates,
        tab_plate_features,
        slot_plates,
        slot_plate_features,
        count,
        spacing,
        tab_width,
        end_distance,
        clearance,
        thickness_clearance,
        protrusion,
        seed,
        width_jitter,
        tip_chamfer,
        relief,
        bit_diameter,
        relief_side,
        relief_tab_roots,
        ..
    } = kind
    else {
        return Ok(());
    };
    let resolve_names = |explicit: &[solidcraft_doc::PlatePick], features: &[solidcraft_doc::FeatureId]| -> Vec<String> {
        let mut names: Vec<String> = explicit.iter().map(|p| p.body.to_string()).collect();
        for id in features {
            if s.doc.feature(id.0).is_some_and(|f| f.suppressed) {
                continue;
            }
            for n in st.feature_body_names(id.0) {
                if !names.iter().any(|m| m == n) {
                    names.push(n.to_string());
                }
            }
        }
        names
    };
    let resolved_tabs = resolve_names(tab_plates, tab_plate_features);
    let resolved_slots = resolve_names(slot_plates, slot_plate_features);
    if resolved_tabs.is_empty() || resolved_slots.is_empty() {
        return Err(bad(cmd, "Pick the plates that get tabs and the plates that get slots"));
    }
    for (list, what) in [(&resolved_tabs, "tab plate"), (&resolved_slots, "slot plate")] {
        if list.len() > MAX_PLATES {
            return Err(bad(cmd, format!("at most {MAX_PLATES} {what}s")));
        }
        for (i, name) in list.iter().enumerate() {
            if list[..i].iter().any(|q| q == name) {
                return Err(bad(cmd, format!("{name} is picked twice as a {what}")));
            }
            let Some(body) = st.body(name) else {
                return Err(bad(cmd, format!("no body named {name}")));
            };
            if s.doc.body_offsets.contains_key(name) {
                return Err(bad(cmd, solidcraft_doc::tab_slot_offset_plate_text(name)));
            }
            if body.body.is_mesh() {
                return Err(bad(cmd, format!("{name} is a mesh body: tab and slot needs a solid")));
            }
            if st.surface_sheets.iter().any(|sh| sh.body == *name) {
                return Err(bad(
                    cmd,
                    format!("{name} is a sheet metal body: Tab and Slot works on solid plates (sheet metal tab and slot is #11398)"),
                ));
            }
        }
    }
    if let Some(both) = resolved_tabs.iter().find(|t| resolved_slots.iter().any(|q| q == *t)) {
        return Err(bad(cmd, format!("{both} is both a tab plate and a slot plate: pick it in one box")));
    }
    if count.is_some() && spacing.is_some() {
        return Err(bad(cmd, "give `count` or `spacing`, not both"));
    }
    if let Some(c) = count {
        let (vals, _) = s.doc.param_values();
        let n =
            super::features::typed(c).and_then(|()| solidcraft_doc::expr::eval_count(c, &vals)).map_err(|err| bad(cmd, format!("count: {err}")))?;
        if !(1.0..=MAX_COUNT).contains(&n) {
            return Err(bad(cmd, format!("`count` must be a whole number from 1 to {MAX_COUNT}, not {n}")));
        }
    }
    length_in(s, spacing.as_ref(), "spacing", cmd, 0.0, true)?;
    length_in(s, tab_width.as_ref(), "tab_width", cmd, 0.0, true)?;
    length_in(s, end_distance.as_ref(), "end_distance", cmd, 0.0, false)?;
    length_in(s, Some(clearance), "clearance", cmd, 0.0, false)?;
    length_in(s, thickness_clearance.as_ref(), "thickness_clearance", cmd, 0.0, false)?;
    length_in(s, protrusion.as_ref(), "protrusion", cmd, -MAX_LENGTH, false)?;
    length_in(s, width_jitter.as_ref(), "width_jitter", cmd, 0.0, false)?;
    length_in(s, tip_chamfer.as_ref(), "tip_chamfer", cmd, 0.0, false)?;
    if let (Some(c), Some(w)) = (tip_chamfer, tab_width) {
        let (cv, wv) = (length_now(s, c, "tip_chamfer", cmd)?, length_now(s, w, "tab_width", cmd)?);
        if cv > 0.0 && cv >= wv / 2.0 {
            return Err(bad(cmd, format!("`tip_chamfer` must be less than half the tab width: {cv} mm against {wv} mm")));
        }
    }
    match (relief, bit_diameter) {
        (None, Some(_)) => return Err(bad(cmd, "`bit_diameter` needs a relief style (`relief`: dogbone or tbone)")),
        (Some(_), None) => return Err(bad(cmd, "the router bit's diameter (`bit_diameter`) is needed for slot reliefs")),
        _ => {}
    }
    length_in(s, bit_diameter.as_ref(), "bit_diameter", cmd, 0.0, true)?;
    if relief_side.is_some() && *relief != Some(TabSlotRelief::TBone) {
        return Err(bad(cmd, "`relief_side` is for the tbone relief"));
    }
    if relief_tab_roots.is_some() && relief.is_none() {
        return Err(bad(cmd, "`relief_tab_roots` needs a relief style (`relief`: dogbone or tbone)"));
    }
    if let Some(e) = seed {
        let (vals, _) = s.doc.param_values();
        let n =
            super::features::typed(e).and_then(|()| solidcraft_doc::expr::eval_count(e, &vals)).map_err(|err| bad(cmd, format!("seed: {err}")))?;
        if !(0.0..=MAX_SEED).contains(&n) {
            return Err(bad(cmd, format!("`seed` must be a whole number from 0 to {MAX_SEED}, not {n}")));
        }
    }
    Ok(())
}

fn tab_slot(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.tab_slot";
    let kind = feature_kind(s, cmd, p)?;
    let st = s.model.state();
    check(s, &st, &kind)?;
    drop(st);
    let mut reply = add_feature(s, p, kind)?;
    with_report(s, &mut reply);
    Ok(reply)
}

/// Adds the feature's report (its plate joints, skips, left-out stretches and tabs, and each
/// plate's tool faces) to its reply. A feature that failed has no report.
fn with_report(s: &Session, reply: &mut Value) {
    let Some(id) = reply.get("feature").and_then(Value::as_u64) else { return };
    let st = s.model.state();
    let Some(r) = st.tab_slot_report(id) else { return };
    let left_out = |j: &solidcraft_doc::TabSlotJoint| -> Value {
        j.left_out.iter().map(|l| json!({"reason": l.reason, "detail": l.text})).collect::<Vec<_>>().into()
    };
    let mut joints = Vec::new();
    let mut skipped = Vec::new();
    for j in &r.joints {
        match (&j.reason, &j.skipped) {
            (Some(reason), detail) => skipped.push(json!({
                "tab_plate": j.tab,
                "slot_plate": j.slot,
                "reason": reason,
                "detail": detail.clone().unwrap_or_default(),
                "left_out": left_out(j),
            })),
            (None, _) => joints.push(json!({"tab_plate": j.tab, "slot_plate": j.slot, "tabs": j.tabs, "left_out": left_out(j)})),
        }
    }
    let tabs: usize = r.joints.iter().map(|j| j.tabs).sum();
    let tool_faces: Vec<Value> = r.tool_faces.iter().map(|(body, faces)| json!({"body": body, "faces": faces})).collect();
    let Some(o) = reply.as_object_mut() else { return };
    for (k, v) in [
        ("plate_joints", Value::from(joints)),
        ("skipped", skipped.into()),
        ("tabs", tabs.into()),
        ("slots", tabs.into()),
        ("tool_faces", tool_faces.into()),
    ] {
        o.insert(k.into(), v);
    }
}
