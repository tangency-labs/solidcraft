//! The parametric knurl command, shared by the CLI and command API.

use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::knurl::KnurlPattern;
use solidcraft_doc::{BodyName, Expr, FacePick, FeatureKind};

use super::CommandSpec;
use super::features::{add_feature_local, built_length};
use crate::params::{bad, req_expr, str_};
use crate::schema::knurl::{KnurlParams, KnurlResult, parse_pattern};
use crate::schema::{Contract, ParamCheck, TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

pub(crate) const CMD: &str = "solid.knurl";
const CONTRACT: TypedContract<KnurlParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(CMD, "Knurl", crate::checked!("solid.knurl", knurl))
        .at("SOLID", "MODIFY")
        .icon("knurl")
        .begins_edit_when(|params| {
            // A refused pattern must not finish an active sketch before validation.
            params.get("pattern").is_none_or(|value| value.as_str().and_then(KnurlPattern::from_id).is_some_and(KnurlPattern::is_available))
        })
        .contract(&CONTRACT)
        .output(output_schema_for::<KnurlResult>)
        .params(concat!(
            "face: point [x,y,z] in mm or name from model.faces; body?: body name; pattern?: straight (default); pitch, depth: length expressions; angle?: included V-groove profile angle expression (default 90 deg); offset?: axial length expression (default 0); length: axial length expression, or full_length: true for the entire cylinder with zero offset. Returns groove_count, effective_pitch and root_diameter (mm)",
            feature_common_doc!(),
        )),
];

pub(super) fn pattern_from_params(params: &Value) -> Result<KnurlPattern> {
    Ok(params.get("pattern").map(parse_pattern).transpose().map_err(|error| bad(CMD, error))?.unwrap_or_default())
}

fn knurl(s: &mut Session, p: &Value) -> Result<Value> {
    if s.param_check != ParamCheck::Strict
        && let Some(issue) = CONTRACT.check(p).into_iter().next()
    {
        return Err(bad(CMD, issue.message));
    }
    let pattern = pattern_from_params(p)?;
    let pick = p.get("face").ok_or_else(|| bad(CMD, "`face` is required: give a point or a face name from model.faces"))?;
    let pitch = req_expr(CMD, p, "pitch")?;
    let depth = req_expr(CMD, p, "depth")?;
    let angle = super::features::optional_expr(p, "angle", CMD)?.unwrap_or_else(|| Expr::new("90 deg"));
    let offset = super::features::optional_expr(p, "offset", CMD)?.unwrap_or_else(|| Expr::new("0 mm"));
    let length = super::features::optional_expr(p, "length", CMD)?;
    let full_length = p.get("full_length").and_then(Value::as_bool).unwrap_or(false);
    match (full_length, length.as_ref()) {
        (true, Some(_)) => return Err(bad(CMD, "give `length` or `full_length: true`, not both")),
        (false, None) => return Err(bad(CMD, "give an axial `length` or set `full_length: true`")),
        _ => {}
    }
    let length_value = |key, expr: &Expr| built_length(s, expr).map_err(|e| bad(CMD, format!("{key}: {e}")));
    for (key, expr) in [("pitch", &pitch), ("depth", &depth)].into_iter().chain(length.as_ref().map(|e| ("length", e))) {
        if length_value(key, expr)? <= 0.0 {
            return Err(bad(CMD, format!("`{key}` must be greater than zero")));
        }
    }
    let start = length_value("offset", &offset)?;
    if start < 0.0 || (full_length && start != 0.0) {
        return Err(bad(CMD, "`offset` must be nonnegative and must be zero in full-length mode"));
    }
    let included = s.doc.eval(&angle, Kind::Angle).map_err(|e| bad(CMD, format!("angle: {e}")))?;
    if !(0.0 < included && included < std::f64::consts::PI) {
        return Err(bad(CMD, "the included `angle` must be greater than 0 and less than 180 degrees"));
    }

    let input = s.model.state();
    let owner = super::face::single_face_owner(&input, pick, str_(p, "body"), CMD)?;
    let _local = crate::frames::local_geometry();
    let face = FacePick(super::face::face_ref(s, pick, Some(&owner.name), CMD)?);
    let body = BodyName(owner.definition_name().to_owned());
    let mut out = add_feature_local(s, p, FeatureKind::Knurl { body, face, pattern, pitch, depth, angle, offset, length })?;
    if !s.construct_only {
        let id = out.get("feature").and_then(Value::as_u64).ok_or_else(|| EngineError::Internal(CMD.into(), "missing Knurl feature id".into()))?;
        let state = s.model.state();
        let metrics = state.knurl_reports.get(&id).ok_or_else(|| EngineError::Internal(CMD.into(), "missing Knurl measurements".into()))?;
        out["groove_count"] = json!(metrics.groove_count);
        out["effective_pitch"] = json!(metrics.effective_pitch);
        out["root_diameter"] = json!(metrics.root_diameter);
    }
    Ok(out)
}
