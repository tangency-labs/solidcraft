//! `relief_groove.insert`: a relief groove turned into a shaft at a picked shoulder edge, in form E, F, G or H of
//! ISO 18388, with the sizes of its table (`solidcraft_doc::relief_groove_sizes`).
//!
//! The command adds ONE feature, `FeatureKind::ReliefGroove` (#36469): it stores the picked edge (with the edge's
//! lasting name and place, as a fillet stores its edges, so the rebuild finds it again after a change before it),
//! the keywords and every number as an expression, so the numbers stay parameters. The rebuild cuts the groove
//! again each time (`crates/doc`): with no size named, it takes the size of the diameter it reads each time. The
//! command reads the shaft at the edge and asks the same plan the rebuild asks
//! ([`solidcraft_doc::relief_groove::plan`]), so it refuses a bad pick or value with the same words the rebuild
//! would give, before anything is added. It is edited through `timeline.redefine`.

use std::collections::HashMap;

use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::relief_groove::{
    EDGE_REQUIRED, GrooveDesignation, GrooveForm, GrooveLoad, GrooveNumbers, GroovePlan, GrooveStandard, SeatSize, plan, size_named,
};
use solidcraft_doc::{BodyName, Expr, FeatureKind, Position};

use super::CommandSpec;
use super::features::add_feature;
use crate::params::{bad, req_expr, vec3};
use crate::schema::relief_groove::{
    DiameterRange, GrooveDesignationParam, GrooveFormParam, GrooveLoadParam, GrooveStandardParam, ReliefGrooveAdded, ReliefGrooveNumbers,
    ReliefGrooveParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "relief_groove.insert";
const CONTRACT: TypedContract<ReliefGrooveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("relief_groove.insert", "Relief Groove", crate::checked!("relief_groove.insert", relief_groove))
        .icon("shaft_spline")
        .contract(&CONTRACT)
        .output(output_schema_for::<ReliefGrooveAdded>)
        .from_selection(super::model_selection::one_edge)
        .params(
            "Adds one Relief Groove feature: a groove of ISO 18388 (DIN 509) turned into a shaft where it meets a shoulder, \
         so a grinding wheel or a turning tool runs out. Each number is a number or an expression in the design's \
         unit. edge: [x,y,z] a point on the round edge where the outside of the shaft meets the flat face of its \
         shoulder; body?: the body it is on; form?: E|F|G|H (default E; F adds a recess in the shoulder's face, G and \
         H are turning inserts' shapes); load?: normal|fatigue (default normal: the table's column the size is chosen \
         from); size?: auto (default: the size of the shaft's diameter, with a series 1 radius where there is one, \
         chosen again at every rebuild) or a size such as 0.8x0.3 or F 0.8 x 0.3 (kept when the diameter changes, \
         with a warning that names the size for it); radius?, depth?, width? (E, F), face_depth? (F, G, H): instead \
         of the size's (all needed for a diameter the table has no size for); standard?: iso_18388_2016 (default, \
         the only one; saved with its edition); designation?: din_509|iso_18388 (default din_509: the name the \
         designation starts with); name? → the feature, the bodies, designation, standard, standard_edition, form, \
         size, series, load, shaft_diameter, diameter_range, radius, depth, width, face_depth, face_height, rise \
         (how far the round rises above the shaft on the shoulder's face), mating_chamfer (the least chamfer of the \
         hub, table 3) and warnings",
        )];

/// A keyword the call may give, as its contract's type reads it.
fn keyword<T: serde::de::DeserializeOwned>(p: &Value, key: &str, allowed: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad(CMD, format!("`{key}` must be {allowed}"))),
    }
}

/// A length the call may give as a number or an expression, with the number it works out to in the design (mm;
/// a bare number is in the design's unit). Absent or `null` is none.
fn worked_out(s: &Session, p: &Value, key: &str) -> Result<Option<(Expr, f64)>> {
    if p.get(key).is_none_or(Value::is_null) {
        return Ok(None);
    }
    let e = req_expr(CMD, p, key)?;
    let typed = s.doc.with_design_unit(&e, Kind::Length);
    let v = crate::cmd::features::built_length(s, &typed).map_err(|err| bad(CMD, format!("{key}: {err}")))?;
    Ok(Some((e, v)))
}

fn form_of(f: GrooveFormParam) -> GrooveForm {
    match f {
        GrooveFormParam::E => GrooveForm::E,
        GrooveFormParam::F => GrooveForm::F,
        GrooveFormParam::G => GrooveForm::G,
        GrooveFormParam::H => GrooveForm::H,
    }
}

fn load_of(l: GrooveLoadParam) -> GrooveLoad {
    match l {
        GrooveLoadParam::Normal => GrooveLoad::Normal,
        GrooveLoadParam::Fatigue => GrooveLoad::Fatigue,
    }
}

fn load_param(l: GrooveLoad) -> GrooveLoadParam {
    match l {
        GrooveLoad::Normal => GrooveLoadParam::Normal,
        GrooveLoad::Fatigue => GrooveLoadParam::Fatigue,
    }
}

fn standard_of(s: GrooveStandardParam) -> GrooveStandard {
    match s {
        GrooveStandardParam::Iso18388_2016 => GrooveStandard::Iso18388_2016,
    }
}

fn designation_of(d: GrooveDesignationParam) -> GrooveDesignation {
    match d {
        GrooveDesignationParam::Din509 => GrooveDesignation::Din509,
        GrooveDesignationParam::Iso18388 => GrooveDesignation::Iso18388,
    }
}

/// The size the call names, by the size's own name: none for `auto` or none given.
fn size_of(p: &Value, form: GrooveForm) -> Result<Option<String>> {
    match p.get("size") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().eq_ignore_ascii_case("auto") => Ok(None),
        Some(Value::String(text)) => size_named(form, text).map(|k| Some(k.name.to_string())).map_err(|r| bad(CMD, r.words)),
        Some(_) => Err(bad(CMD, "`size` must be auto or a size such as 0.8x0.3")),
    }
}

/// The plan's numbers for the feature's reply.
fn reply_numbers(form: GrooveFormParam, standard: GrooveStandardParam, seat: SeatSize, k: &GroovePlan) -> ReliefGrooveNumbers {
    ReliefGrooveNumbers {
        designation: k.designation.clone(),
        standard,
        standard_edition: standard_of(standard).name().to_string(),
        form,
        size: k.size.map(|s| s.name.to_string()),
        series: k.size.map(|s| s.series),
        load: load_param(k.load),
        shaft_diameter: seat.diameter,
        diameter_range: k.size.map(|s| DiameterRange { over: s.over, up_to: s.up_to }),
        radius: k.radius,
        depth: k.depth,
        width: k.section.width,
        face_depth: k.section.face_depth,
        face_height: k.section.face_height,
        rise: k.section.rise,
        mating_chamfer: k.mating_chamfer,
        warnings: k.warnings.clone(),
    }
}

/// The command: one Relief Groove feature, the edge and every number as given (expressions stay expressions),
/// after the plan the rebuild makes has accepted the numbers they work out to on the shaft picked.
fn relief_groove(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad(CMD, "the parameters must be an object"));
    }
    let edge = match p.get("edge") {
        None | Some(Value::Null) => return Err(bad(CMD, EDGE_REQUIRED)),
        Some(v) => vec3(v).ok_or_else(|| bad(CMD, "`edge` must be a point [x, y, z]"))?,
    };
    let body = match p.get("body") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.trim().to_string()),
        Some(_) => return Err(bad(CMD, "`body` must be the name of a body")),
    };
    let form = keyword::<GrooveFormParam>(p, "form", "E, F, G or H")?.unwrap_or(GrooveFormParam::E);
    let load = keyword::<GrooveLoadParam>(p, "load", "normal or fatigue")?.unwrap_or(GrooveLoadParam::Normal);
    let standard = keyword::<GrooveStandardParam>(p, "standard", "iso_18388_2016")?.unwrap_or(GrooveStandardParam::Iso18388_2016);
    let designation = keyword::<GrooveDesignationParam>(p, "designation", "din_509 or iso_18388")?.unwrap_or(GrooveDesignationParam::Din509);
    let size = size_of(p, form_of(form))?;
    let mut exprs: HashMap<String, Expr> = HashMap::new();
    let (radius, depth, width, face_depth) = {
        let at: &Session = s;
        let mut given = |key: &str| -> Result<Option<f64>> {
            Ok(worked_out(at, p, key)?.map(|(e, v)| {
                exprs.insert(key.to_string(), e);
                v
            }))
        };
        (given("radius")?, given("depth")?, given("width")?, given("face_depth")?)
    };
    if s.active_sketch.is_some() {
        return Err(bad(CMD, "a sketch is being edited: finish it first (sketch.finish)"));
    }
    // The shaft at the edge as it is now: the plan checks the numbers against it, in the rebuild's words.
    let seat = {
        let state = s.model.state();
        solidcraft_doc::relief_groove_seat_at(&state, s.active_component, edge, body.as_deref()).map_err(|why| bad(CMD, why))?
    };
    let numbers = GrooveNumbers {
        form: form_of(form),
        load: load_of(load),
        designation: designation_of(designation),
        size: size.clone(),
        radius,
        depth,
        width,
        face_depth,
        seat,
    };
    let planned = plan(&numbers).map_err(|r| bad(CMD, r.words))?;
    let mut take = |key: &str| exprs.remove(key);
    let kind = FeatureKind::ReliefGroove {
        edge: Position(edge),
        body: body.map(BodyName::from),
        form: form_of(form),
        load: load_of(load),
        standard: standard_of(standard),
        designation: designation_of(designation),
        size,
        radius: take("radius"),
        depth: take("depth"),
        width: take("width"),
        face_depth: take("face_depth"),
    };
    let mut reply = add_feature(s, p, kind)?;
    let numbers = serde_json::to_value(reply_numbers(form, standard, seat, &planned)).map_err(|e| EngineError::Other(e.to_string()))?;
    if let (Some(out), Value::Object(more)) = (reply.as_object_mut(), numbers) {
        out.extend(more);
    }
    Ok(reply)
}

#[cfg(test)]
#[path = "relief_groove_tests.rs"]
mod tests;
