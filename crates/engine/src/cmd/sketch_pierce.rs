//! Pierce (#3599), `sketch.constraint.pierce`. A point of the sketch being edited is held where a curve of an earlier sketch crosses this sketch's
//! plane. The constraint keeps the curve in world coordinates; the sketch's links refresh it
//! (`solidcraft_doc::project::pierced_curve`), so the point follows the other sketch, and the
//! solve puts it on the crossing.

use serde_json::Value;
use solidcraft_doc::FeatureKind;
use solidcraft_sketch::ConstraintKind;

use super::sketch::{constrain_reply, point_ref};
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::bad;
use crate::schema::sketch::ConstraintResult;
use crate::schema::sketch_pierce::PierceParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const PIERCE_CONTRACT: TypedContract<PierceParams> = TypedContract::new();

// No ribbon button yet: the curve of the other sketch is named by its ids, which the ribbon
// cannot ask for. A button needs a pick flow for that curve first.
pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sketch.constraint.pierce", "Pierce", crate::checked!("sketch.constraint.pierce", c_pierce))
    .icon("c_pierce")
    .enabled(in_sketch)
    .contract(&PIERCE_CONTRACT)
    .output(output_schema_for::<ConstraintResult>)
    .params(concat!(
        "point: a point of this sketch; curve: {sketch, curve}, a curve of an earlier sketch (its id or name, and the curve's id) that crosses this sketch's plane: the point is held where it crosses (the first crossing along the curve) and follows the curve when that sketch changes",
        sketch_target_doc!(),
    ))];

fn c_pierce(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.pierce";
    let id = sketch_store::target(s, p, cmd)?;
    let curve = p.get("curve").and_then(Value::as_object).ok_or_else(|| bad(cmd, "`curve` must be {sketch, curve}: a curve of another sketch"))?;
    let key = match curve.get("sketch") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(name)) => name.clone(),
        _ => return Err(bad(cmd, "`curve.sketch` must be the id or name of another sketch")),
    };
    let curve_id = curve.get("curve").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`curve.curve` must be the id of a curve of that sketch"))?;
    let other = super::features::sketch_or_feature(s, &key, cmd)?.ok_or_else(|| bad(cmd, format!("no sketch `{key}` for the pierced curve")))?;
    if !matches!(other.kind, FeatureKind::Sketch { .. }) {
        return Err(bad(cmd, format!("`{key}` is not a sketch: the pierced curve must be a curve of another sketch")));
    }
    let other_id = other.id;
    if other_id == id {
        return Err(bad(cmd, "the pierced curve must be a curve of another sketch, not of this one"));
    }
    if let (Some(at), Some(here)) = (s.doc.feature_index(other_id), s.doc.feature_index(id))
        && at > here
    {
        return Err(bad(
            cmd,
            format!("sketch `{}` comes after this sketch in the timeline: the pierced curve must be in an earlier sketch", other.name),
        ));
    }
    let state = s.model.state();
    let plane = state.sketch(id).map(|ss| ss.plane).ok_or_else(|| bad(cmd, "this sketch has no plane yet"))?;
    // The other sketch is placed into this sketch's frame.
    let component = s.doc.feature(id).map_or(0, |f| f.component);
    let frame = s.doc.component_transform(component);
    let world = solidcraft_doc::project::pierced_curve(&s.doc, &state, (component, &frame), other_id, curve_id, &plane)
        .map_err(|e| bad(cmd, format!("the pierced curve: {e}")))?;
    let curve_id = curve_id.to_string();
    constrain_reply(s, p, cmd, |sk| {
        let point = point_ref(sk, p.get("point"), cmd, "point")?;
        Ok(ConstraintKind::Pierce { p: point, sketch: other_id, curve: curve_id, plane, world })
    })
}
