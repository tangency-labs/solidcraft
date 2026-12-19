//! Resize: the feature behind a face, and the size of it that a face edit changes.
//!
//! Press Pull grows a fillet or a chamfer from one of its faces; Resize sets a fillet's radius, a
//! chamfer's distance, a hole's diameter or a pattern's count from one of their faces. Both find
//! the feature through the face's persistent name here.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::persistent_name::FaceName;
use solidcraft_doc::{Expr, Feature, FeatureKind, PatternKind};

use super::CommandSpec;
use super::features::{length_operands, typed_length_unit};
use crate::params::{bad, req_expr, vec3};
use crate::schema::features::{ResizeParams, ResizeResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<ResizeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("solid.resize", "Resize", crate::checked!("solid.resize", resize))
    .begins_edit()
    .at("SOLID", "MODIFY")
    .icon("resize")
    .contract(&CONTRACT)
    .output(output_schema_for::<ResizeResult>)
    .params(concat!(
        "face: [x,y,z], a point on a fillet's or chamfer's face, a hole's bore, or a face a pattern copies; ",
        "value: expr, the size to set (not a change): a length, or a whole number for a count; ",
        "what?: radius|distance|diameter|count|count1|count2 (default: the size of the face's own feature); ",
        "body?: the body the face is on → feature, edited, field, old, new. One undo step",
    ))];

/// The feature that made a face, and the pattern that copied it there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FaceFeature {
    /// The feature whose `F<n>:` starts the face's name.
    pub feature: u64,
    /// The face's persistent name.
    pub name: String,
    /// The pattern whose copy the face is; `None` for the feature's own face and for a mirror's copy.
    pub copied_by: Option<u64>,
}

/// The feature behind the face at `point` (on `body`, when given): `None` where the face's name
/// names no feature, as on an imported body.
pub(crate) fn face_feature(s: &Session, point: Vec3, body: Option<&str>) -> Result<Option<FaceFeature>> {
    let name = {
        let st = s.model.state();
        match body {
            Some(body) => st.body(body).and_then(|b| solidcraft_doc::naming::face_name_at_body(b, point)),
            None => solidcraft_doc::naming::face_names_at(&st, &[point]).into_iter().next().filter(|n| !n.is_empty()),
        }
    };
    let Some(name) = name else { return Ok(None) };
    let Ok(parsed) = FaceName::parse(&name) else { return Ok(None) };
    let Some(feature) = parsed.made_by().map(|f| f.0) else { return Ok(None) };
    let copied_by = parsed
        .is_copy()
        .then(|| parsed.feature().map(|f| f.0))
        .flatten()
        .filter(|id| matches!(s.doc.feature(*id).map(|f| &f.kind), Some(FeatureKind::Pattern { .. })));
    Ok(Some(FaceFeature { feature, name, copied_by }))
}

/// Which round of a fillet with a radius per edge the face at `point` is: the index into its
/// edges, `None` where that cannot be told.
pub(crate) fn picked_round(s: &Session, point: Vec3, body: Option<&str>, name: &str, edge_names: &[String]) -> Option<usize> {
    let st = s.model.state();
    st.bodies
        .iter()
        .filter(|b| body.is_none_or(|t| b.name == t))
        .filter(|b| solidcraft_doc::naming::face_name_at_body(b, point).as_deref() == Some(name))
        .find_map(|b| solidcraft_doc::naming::blend_face_pick(b, point, edge_names))
}

/// The face at `point`, and the feature whose size Resize sets from it with the pattern that
/// copied the face there. A pattern rounds its copies of a fillet or chamfer itself (#27889):
/// their rounds are named by the pattern, so the round they copy is the pattern's one fillet or
/// chamfer. The error says why there is none.
fn resized_feature(s: &Session, point: Vec3, body: Option<&str>) -> std::result::Result<(FaceFeature, Feature, Option<u64>), String> {
    let behind = face_feature(s, point, body).ok().flatten().ok_or("no face there, or no feature made it")?;
    let made = s.doc.feature(behind.feature).cloned().ok_or("the feature that made the face is gone")?;
    match &made.kind {
        FeatureKind::Pattern { features, .. } if solidcraft_doc::persistent_name::is_blend(&behind.name) => {
            let blends: Vec<&Feature> = features
                .iter()
                .filter_map(|id| s.doc.feature(id.0))
                .filter(|f| matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::VertexChamfer { .. }))
                .collect();
            let [one] = blends.as_slice() else {
                return Err(format!("this round is a copy {} made of one of its rounds: resize the round it copies", made.name));
            };
            let one = (*one).clone();
            Ok((behind, one, Some(made.id)))
        }
        _ => {
            let copied_by = behind.copied_by;
            Ok((behind, made, copied_by))
        }
    }
}

/// The pattern that copied the face (`copied_by`), or else the first that copies `f`.
fn copying_pattern(s: &Session, f: &Feature, copied_by: Option<u64>) -> Option<Feature> {
    copied_by
        .and_then(|id| s.doc.feature(id))
        .or_else(|| {
            s.doc.features.iter().find(|p| matches!(&p.kind, FeatureKind::Pattern { features, .. } if features.iter().any(|id| id.0 == f.id)))
        })
        .cloned()
}

/// The sizes Resize can set from the face at `point` (on `body`, when given), each a `what` with
/// its expression as it is now: the face's own feature's size first, then its pattern's counts.
/// Empty for a face with none.
pub fn resize_sizes(s: &Session, point: Vec3, body: Option<&str>) -> Vec<(String, String)> {
    let Ok((behind, f, copied_by)) = resized_feature(s, point, body) else { return Vec::new() };
    let mut out = Vec::new();
    let mut own = |what: &str, e: &Expr| out.push((what.to_string(), e.to_string()));
    match &f.kind {
        FeatureKind::Fillet { edge_radii, .. } if !edge_radii.is_empty() => {
            if let Some(r) = picked_round(s, point, body, &behind.name, &f.edge_names).and_then(|i| edge_radii.get(i)) {
                own("radius", r);
            }
        }
        FeatureKind::Fillet { radius, .. } => own("radius", radius),
        FeatureKind::Chamfer { distance, .. } | FeatureKind::VertexChamfer { distance, .. } => own("distance", distance),
        FeatureKind::Hole { thread: None, diameter, .. } => own("diameter", diameter),
        _ => {}
    }
    if let Some(Feature { kind: FeatureKind::Pattern { pattern, .. }, .. }) = copying_pattern(s, &f, copied_by) {
        match pattern {
            PatternKind::Rectangular { count1, count2, .. } => {
                out.push(("count1".into(), count1.to_string()));
                if let Some(count2) = count2 {
                    out.push(("count2".into(), count2.to_string()));
                }
            }
            PatternKind::Circular { count, .. } | PatternKind::Path { count, .. } => out.push(("count".into(), count.to_string())),
        }
    }
    out
}

/// A length typed for a feature, written so the feature reads it as typed: a bare number is in
/// the design's units, and a feature reads a bare number it stores as millimetres.
fn stored_length(s: &Session, typed: &Expr) -> String {
    let unit = typed_length_unit(s);
    if unit == "mm" {
        return typed.to_string();
    }
    let [out] = length_operands(s, [(typed, &unit)]);
    out
}

fn resize(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.resize";
    let face = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "needs `face`: a point on the face to resize"))?;
    let body = p.get("body").and_then(Value::as_str);
    let value = req_expr(cmd, p, "value")?;
    let (behind, f, copied_by) = resized_feature(s, face, body).map_err(|e| bad(cmd, e))?;
    if let Some(what @ ("count" | "count1" | "count2")) = p.get("what").and_then(Value::as_str) {
        let pattern =
            copying_pattern(s, &f, copied_by).ok_or_else(|| bad(cmd, format!("no pattern copies that face of {}, so it has no count", f.name)))?;
        return set_count(s, cmd, &pattern, what, &value);
    }
    let field = match &f.kind {
        FeatureKind::Fillet { .. } => "radius",
        FeatureKind::Chamfer { .. } | FeatureKind::VertexChamfer { .. } => "distance",
        FeatureKind::Hole { thread: Some(thread), .. } => {
            return Err(bad(cmd, format!("{} is tapped {thread}: its drill follows the thread, so change the thread's size in the hole", f.name)));
        }
        FeatureKind::Hole { .. } => "diameter",
        FeatureKind::Import { .. } | FeatureKind::MeshImport { .. } => {
            return Err(bad(
                cmd,
                format!("that face is a face of the base feature {}, which has no sizes: Press Pull, Offset Face or Move Face changes it", f.name),
            ));
        }
        _ => {
            return Err(bad(
                cmd,
                format!("that face is a face of {}, which has no size Resize sets: Press Pull or Offset Face moves the face", f.name),
            ));
        }
    };
    match p.get("what").and_then(Value::as_str) {
        None => {}
        Some(what) if what == field => {}
        Some(what @ ("radius" | "distance" | "diameter")) => {
            return Err(bad(cmd, format!("{} has no {what}: its size is its {field}", f.name)));
        }
        Some(what) => return Err(bad(cmd, format!("`{what}` is not a size: radius, distance, diameter, count, count1 or count2"))),
    }
    let size =
        solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), &value, Kind::Length).map_err(|e| bad(cmd, format!("value: {e}")))?;
    if !(size > 0.0) {
        return Err(bad(cmd, format!("the {field} must be more than zero")));
    }
    let new = stored_length(s, &value);
    let mut set = json!({});
    let old = match &f.kind {
        FeatureKind::Fillet { edge_radii, .. } if !edge_radii.is_empty() => {
            let mut radii = edge_radii.clone();
            let i = picked_round(s, face, body, &behind.name, &f.edge_names)
                .filter(|i| *i < radii.len())
                .ok_or_else(|| bad(cmd, "which edge's round this is cannot be told: change the fillet's radii in the fillet itself"))?;
            let old = std::mem::replace(&mut radii[i], Expr::new(new.clone()));
            set["edge_radii"] = json!(radii);
            // `radius` stays the first edge's.
            if i == 0 {
                set["radius"] = json!(new);
            }
            old
        }
        FeatureKind::Fillet { radius: old, .. } | FeatureKind::Hole { diameter: old, .. } => {
            set[field] = json!(new);
            old.clone()
        }
        FeatureKind::Chamfer { distance: old, .. } | FeatureKind::VertexChamfer { distance: old, .. } => {
            set[field] = json!(new);
            old.clone()
        }
        _ => return Err(bad(cmd, format!("that face is a face of {}, which has no size Resize sets", f.name))),
    };
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    let out = (edit.run)(s, &json!({"feature": f.id, "set": set}))?;
    Ok(json!({
        "feature": f.id,
        "edited": f.name,
        "field": field,
        "old": old.to_string(),
        "new": new,
        "recomputed": out.get("recomputed"),
        "restored": out.get("restored"),
    }))
}

/// Set the count `what` of `pattern` to `value`, a whole number of at least 1.
fn set_count(s: &mut Session, cmd: &str, pattern: &Feature, what: &str, value: &Expr) -> Result<Value> {
    let FeatureKind::Pattern { pattern: kind, .. } = &pattern.kind else {
        return Err(bad(cmd, format!("{} is not a pattern", pattern.name)));
    };
    let (field, old) = match (kind, what) {
        (PatternKind::Rectangular { count1, .. }, "count" | "count1") => ("count1", count1),
        (PatternKind::Rectangular { count2: Some(count2), .. }, "count2") => ("count2", count2),
        (PatternKind::Rectangular { count2: None, .. }, _) => {
            return Err(bad(cmd, format!("{} copies in one direction only: its count is `count1`", pattern.name)));
        }
        (PatternKind::Circular { count, .. } | PatternKind::Path { count, .. }, "count") => ("count", count),
        _ => return Err(bad(cmd, format!("{} has one count: `count`", pattern.name))),
    };
    let n =
        solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), value, Kind::Unitless).map_err(|e| bad(cmd, format!("value: {e}")))?;
    if !(n >= 1.0 && n.fract() == 0.0) {
        return Err(bad(cmd, format!("the count must be a whole number of at least 1, not {n}")));
    }
    let old = old.to_string();
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    let out = (edit.run)(s, &json!({"feature": pattern.id, "set": {"pattern": {field: value.to_string()}}}))?;
    Ok(json!({
        "feature": pattern.id,
        "edited": pattern.name,
        "field": field,
        "old": old,
        "new": value.to_string(),
        "recomputed": out.get("recomputed"),
        "restored": out.get("restored"),
    }))
}
