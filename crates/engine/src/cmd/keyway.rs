//! `keyway.insert`: a parallel key's seat cut into a picked shaft (the keyseat), its slot cut into a picked bore
//! (the keyway), or both with one size and one angle, from the DIN 6885-1 sizes (`solidcraft_doc::key_sizes`).
//!
//! The command adds ONE feature, `FeatureKind::Keyway` (#37696): it stores the picked faces, the keywords and
//! every number as an expression, so the numbers stay parameters, and the rebuild cuts the slots again each time
//! (`crates/doc`). With no size named, the rebuild takes the size of the diameter it reads each time. The command
//! works the expressions out to numbers, reads the picked round faces and asks the same plan the rebuild asks
//! ([`solidcraft_doc::keyway::plan`]), so it refuses a bad value with the same words the rebuild would give,
//! before anything is added. It is edited through `timeline.redefine`.

use std::collections::HashMap;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::expr::{Kind, is_bare_number};
use solidcraft_doc::key_sizes;
use solidcraft_doc::keyway::{FACE_REQUIRED, HubFit, KeyEnds, KeyNumbers, KeyPlan, KeyRefusal, KeyStandard, LENGTH_REQUIRED, plan};
use solidcraft_doc::{Expr, FacePick, FeatureKind};

use super::CommandSpec;
use super::features::add_feature;
use crate::params::{bad, req_expr, vec3};
use crate::schema::keyway::{HubFitParam, KeyEndsParam, KeyStandardParam, KeywayAdded, KeywayNumbers, KeywayParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "keyway.insert";
const CONTRACT: TypedContract<KeywayParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("keyway.insert", "Keyway", crate::checked!("keyway.insert", keyway))
    .icon("shaft_spline")
    .contract(&CONTRACT)
    .output(output_schema_for::<KeywayAdded>)
    .params(
        "Adds one Keyway feature: a parallel key's seat cut into a picked shaft (the keyseat), its slot cut into a \
         picked bore (the keyway), or both with one size and one angle. Each number is a number or an expression \
         (lengths in the design's unit, the angle in degrees). shaft_face?: [x,y,z] a point on the outside of the \
         shaft; bore_face?: [x,y,z] a point on the bore (at least one of the two; the keyway runs the whole bore); \
         shaft_start?: [x,y,z] a point on the face the keyseat starts from (left out: the end nearest shaft_face); \
         standard?: din6885_1 (default, the only one); size?: auto (default: the size of the shaft's diameter, else \
         the bore's, chosen again at every rebuild) or a size such as 8x7 (kept when the diameter changes, with a \
         warning that names the size for it); width?, shaft_depth?, hub_depth?: instead of the size's (needed for a \
         diameter of 6 mm or less, or over 500 mm); length: how far the keyseat runs along the shaft (with \
         shaft_face, except for through ends); offset?: from the end it starts from (default 0); angle?: degrees \
         counter-clockwise from angle 0, a Shaft Spline's (default 0); ends?: rounded|square|open_start|open_end|\
         through (default rounded; with shaft_face); hub_fit?: clearance|interference (default clearance; with \
         bore_face); name? → the feature, the bodies, standard, size, size_range, diameter, width, key_height, \
         shaft_depth, hub_depth, length and warnings",
    )];

/// The keys only a picked shaft's keyseat reads, and those only a picked bore's keyway reads.
const SHAFT_KEYS: &[&str] = &["shaft_start", "shaft_depth", "length", "offset", "ends"];
const BORE_KEYS: &[&str] = &["hub_depth", "hub_fit"];

/// Whether the call gives `key` a value (not `null`).
fn given(p: &Value, key: &str) -> bool {
    p.get(key).is_some_and(|v| !v.is_null())
}

/// A point the call may give: absent or `null` is none.
fn face_point(p: &Value, key: &str) -> Result<Option<Vec3>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => vec3(v).map(Some).ok_or_else(|| bad(CMD, format!("`{key}` must be a point [x, y, z]"))),
    }
}

/// A keyword the call may give, as its contract's type reads it.
fn keyword<T: serde::de::DeserializeOwned>(p: &Value, key: &str, allowed: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad(CMD, format!("`{key}` must be {allowed}"))),
    }
}

/// The size the call names: none for `auto` or none given.
fn size_of(p: &Value) -> Result<Option<String>> {
    match p.get("size") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().eq_ignore_ascii_case("auto") => Ok(None),
        Some(Value::String(text)) => key_sizes::by_name(text)
            .map(|k| Some(k.name.to_string()))
            .ok_or_else(|| bad(CMD, format!("`size` must be auto or a {} size such as 8x7, not {text:?}", key_sizes::STANDARD))),
        Some(_) => Err(bad(CMD, "`size` must be auto or a size such as 8x7")),
    }
}

/// A number the call may give as a number or an expression, with the number it works out to in the design: a
/// length in mm (a bare number in the design's unit), an angle in degrees. Absent or `null` is none.
fn worked_out(s: &Session, p: &Value, key: &str, kind: Kind) -> Result<Option<(Expr, f64)>> {
    if p.get(key).is_none_or(Value::is_null) {
        return Ok(None);
    }
    let e = req_expr(CMD, p, key)?;
    let v = if kind == Kind::Angle && is_bare_number(&e) {
        // A bare angle is degrees as it stands.
        crate::cmd::features::typed_value(&s.doc, &e, Kind::Unitless)
    } else {
        let typed = s.doc.with_design_unit(&e, kind);
        if kind == Kind::Length {
            crate::cmd::features::built_length(s, &typed)
        } else {
            crate::cmd::features::typed_value(&s.doc, &typed, kind).map(|v| if kind == Kind::Angle { v.to_degrees() } else { v })
        }
    };
    let v = v.map_err(|err| bad(CMD, format!("{key}: {err}")))?;
    Ok(Some((e, v)))
}

fn standard_of(s: KeyStandardParam) -> KeyStandard {
    match s {
        KeyStandardParam::Din6885Part1 => KeyStandard::Din6885Part1,
    }
}

fn ends_of(e: KeyEndsParam) -> KeyEnds {
    match e {
        KeyEndsParam::Rounded => KeyEnds::Rounded,
        KeyEndsParam::Square => KeyEnds::Square,
        KeyEndsParam::OpenStart => KeyEnds::OpenStart,
        KeyEndsParam::OpenEnd => KeyEnds::OpenEnd,
        KeyEndsParam::Through => KeyEnds::Through,
    }
}

fn fit_of(f: HubFitParam) -> HubFit {
    match f {
        HubFitParam::Clearance => HubFit::Clearance,
        HubFitParam::Interference => HubFit::Interference,
    }
}

/// A refusal of the plan as this command's.
fn refused(r: KeyRefusal) -> EngineError {
    bad(CMD, r.words)
}

/// The plan's numbers for the feature's reply.
fn reply_numbers(standard: KeyStandardParam, k: &KeyPlan) -> KeywayNumbers {
    KeywayNumbers {
        standard,
        size: k.size.map(|s| s.name.to_string()),
        size_range: k.size.map(|s| [s.over, s.up_to]),
        diameter: k.diameter,
        width: k.width,
        key_height: k.key_height,
        shaft_depth: k.shaft_depth,
        hub_depth: k.hub_depth,
        length: k.length,
        warnings: k.warnings.clone(),
    }
}

/// The command: one Keyway feature, the picks and every number as given (expressions stay expressions), after
/// the plan the rebuild makes has accepted the numbers they work out to on the faces picked.
fn keyway(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad(CMD, "the parameters must be an object"));
    }
    let shaft = face_point(p, "shaft_face")?;
    let bore = face_point(p, "bore_face")?;
    let shaft_start = face_point(p, "shaft_start")?;
    if shaft.is_none() && bore.is_none() {
        return Err(bad(CMD, FACE_REQUIRED));
    }
    // A key for a slot that is not cut would be ignored: it is refused.
    if let Some(key) = SHAFT_KEYS.iter().find(|k| shaft.is_none() && given(p, k)) {
        return Err(bad(CMD, format!("`{key}` is for the keyseat cut into a picked shaft: give it only with `shaft_face`")));
    }
    if let Some(key) = BORE_KEYS.iter().find(|k| bore.is_none() && given(p, k)) {
        return Err(bad(CMD, format!("`{key}` is for the keyway cut into a picked bore: give it only with `bore_face`")));
    }
    let standard = keyword::<KeyStandardParam>(p, "standard", "din6885_1")?.unwrap_or(KeyStandardParam::Din6885Part1);
    let ends = keyword::<KeyEndsParam>(p, "ends", "rounded, square, open_start, open_end or through")?.unwrap_or(KeyEndsParam::Rounded);
    let hub_fit = keyword::<HubFitParam>(p, "hub_fit", "clearance or interference")?.unwrap_or(HubFitParam::Clearance);
    let size = size_of(p)?;
    if let Some(key) = ["length", "offset"].into_iter().find(|k| ends == KeyEndsParam::Through && given(p, k)) {
        return Err(bad(CMD, format!("`{key}`: a keyseat with `ends` through runs the whole round face: leave `{key}` out")));
    }
    let mut exprs: HashMap<String, Expr> = HashMap::new();
    let mut numbers = {
        let at: &Session = s;
        let mut read = |key: &str, kind: Kind| -> Result<Option<f64>> {
            Ok(worked_out(at, p, key, kind)?.map(|(e, v)| {
                exprs.insert(key.to_string(), e);
                v
            }))
        };
        KeyNumbers {
            size: size.clone(),
            width: read("width", Kind::Length)?,
            shaft_depth: read("shaft_depth", Kind::Length)?,
            hub_depth: read("hub_depth", Kind::Length)?,
            hub_fit: fit_of(hub_fit),
            ends: ends_of(ends),
            length: read("length", Kind::Length)?,
            offset: read("offset", Kind::Length)?.unwrap_or(0.0),
            angle: read("angle", Kind::Angle)?.unwrap_or(0.0),
            shaft: None,
            bore: None,
        }
    };
    if shaft.is_some() && ends != KeyEndsParam::Through && numbers.length.is_none() {
        return Err(bad(CMD, LENGTH_REQUIRED));
    }
    // The picked round faces as they are now: the plan checks the numbers against them where both are found.
    // Where one is not, the rebuild says what is wrong with the pick.
    let (shaft_face, bore_face) = {
        let state = s.model.state();
        (
            shaft.map(|at| solidcraft_doc::keyway_face_at(&state, s.active_component, at, false)),
            bore.map(|at| solidcraft_doc::keyway_face_at(&state, s.active_component, at, true)),
        )
    };
    let known = shaft_face.is_none_or(|f| f.is_some()) && bore_face.is_none_or(|f| f.is_some());
    numbers.shaft = shaft_face.flatten();
    numbers.bore = bore_face.flatten();
    let planned = if known { Some(plan(&numbers).map_err(refused)?) } else { None };
    if s.active_sketch.is_some() {
        return Err(bad(CMD, "a sketch is being edited: finish it first (sketch.finish)"));
    }
    // A start left out is the end of the round face nearest the pick. It is stored as a point at that end, so the
    // keyseat keeps its end when the shaft is made longer or shorter later.
    let shaft_start = {
        let state = s.model.state();
        shaft_start.or_else(|| shaft.and_then(|at| solidcraft_doc::spline_start_at(&state, at, false)))
    };
    let mut take = |key: &str| exprs.remove(key);
    let kind = FeatureKind::Keyway {
        shaft: shaft.map(FacePick),
        shaft_start: shaft_start.map(FacePick),
        bore: bore.map(FacePick),
        standard: standard_of(standard),
        size,
        width: take("width"),
        shaft_depth: take("shaft_depth"),
        hub_depth: take("hub_depth"),
        length: take("length"),
        offset: take("offset"),
        angle: take("angle"),
        ends: ends_of(ends),
        hub_fit: fit_of(hub_fit),
    };
    let mut reply = add_feature(s, p, kind)?;
    if let Some(planned) = &planned {
        let numbers = serde_json::to_value(reply_numbers(standard, planned)).map_err(|e| EngineError::Other(e.to_string()))?;
        if let (Some(out), Value::Object(more)) = (reply.as_object_mut(), numbers) {
            out.extend(more);
        }
    }
    Ok(reply)
}

#[cfg(test)]
#[path = "keyway_tests.rs"]
mod tests;
