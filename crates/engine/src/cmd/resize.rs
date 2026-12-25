//! Resize: the feature behind a face, and the size of it that a face edit changes.
//!
//! Press Pull grows a fillet or a chamfer from one of its faces; Resize sets a fillet's radius, a
//! chamfer's distance, a hole's diameter or a pattern's count from one of their faces. Both find
//! the feature through the face's persistent name here.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::persistent_name::FaceName;
use solidcraft_doc::{Expr, Feature, FeatureKind, FilletStyle, HoleKind, PatternKind};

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
        "body?: the body the face is on → feature, edited, field, old, new, recomputed, restored, failing (the features the change ",
        "leaves failing). One undo step; none when the value is the one the feature has",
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
    // A name the parser refuses (an older form, or one too deep or long) still says which
    // feature made it, as Press Pull read it before this lookup.
    let Ok(parsed) = FaceName::parse(&name) else {
        return Ok(solidcraft_doc::persistent_name::made_by(&name).map(|feature| FaceFeature { feature, name, copied_by: None }));
    };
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

/// What Resize finds behind a face: the face, the feature whose size it sets (or why there is
/// none), and the pattern that copied the face there.
struct Resized {
    behind: FaceFeature,
    own: std::result::Result<Feature, String>,
    pattern: Option<Feature>,
}

/// The face at `point`, and the features Resize can set from it. A pattern rounds its copies of
/// a fillet or chamfer itself (#27889): their rounds are named by the pattern, so the round they
/// copy is the pattern's one fillet or chamfer; with several, which one cannot be told, but the
/// pattern's count still can. The error says why there is no face.
fn resized_feature(s: &Session, point: Vec3, body: Option<&str>) -> std::result::Result<Resized, String> {
    let behind = face_feature(s, point, body)
        .ok()
        .flatten()
        .ok_or("no feature made a face there: a mesh or imported body has none, and a point off the model meets no face")?;
    let made = s.doc.feature(behind.feature).cloned().ok_or("the feature that made the face is gone")?;
    match &made.kind {
        FeatureKind::Pattern { features, .. } if solidcraft_doc::persistent_name::is_blend(&behind.name) => {
            let blends: Vec<&Feature> = features
                .iter()
                .filter_map(|id| s.doc.feature(id.0))
                .filter(|f| matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::VertexChamfer { .. }))
                .collect();
            let own = match blends.as_slice() {
                [one] => Ok((*one).clone()),
                _ => Err(format!("this round is a copy {} made of one of its rounds: resize the round it copies", made.name)),
            };
            Ok(Resized { behind, own, pattern: Some(made) })
        }
        _ => {
            let pattern = copying_pattern(s, &made, behind.copied_by);
            Ok(Resized { behind, own: Ok(made), pattern })
        }
    }
}

/// The surface of the face at `point` that bears `name` (on `body`, when given).
fn face_surface_named(s: &Session, point: Vec3, body: Option<&str>, name: &str) -> Option<solidcraft_kernel::FaceSurface> {
    let st = s.model.state();
    st.bodies.iter().filter(|b| body.is_none_or(|t| b.name == t)).find_map(|b| {
        let tolerance = (b.body.size() * 1e-3).max(1e-3);
        let index = b.body.face_at(point, tolerance)?;
        (solidcraft_doc::naming::face_names(b).get(index).map(String::as_str) == Some(name))
            .then(|| solidcraft_kernel::face_surface(&b.body, index))?
    })
}

/// The size of `f` Resize sets from the face: its field, its expression now, and for a fillet
/// with a radius per edge which edge's. The error says why the face has none.
struct Own {
    field: &'static str,
    old: Expr,
    edge: Option<usize>,
}

fn own_size(s: &Session, r: &Resized, point: Vec3, body: Option<&str>) -> std::result::Result<Own, String> {
    let f = r.own.as_ref().map_err(Clone::clone)?;
    let n = &f.name;
    let own = |field, old: &Expr| Ok(Own { field, old: old.clone(), edge: None });
    match &f.kind {
        FeatureKind::Fillet { style: FilletStyle::FullRound, .. } => {
            Err(format!("{n} is a full round, and the sides set its radius: change the distance between them instead"))
        }
        FeatureKind::Fillet { style, radius, edge_radii, .. } => {
            let other = match style {
                FilletStyle::Constant | FilletStyle::FullRound => None,
                FilletStyle::TwoDistance { .. } => Some("a fillet of two distances"),
                FilletStyle::Variable { .. } => Some("a variable fillet"),
                FilletStyle::Spline { .. } => Some("a fillet whose radius varies along a spline"),
                FilletStyle::Chord => Some("a chord fillet, sized by its chord and not its radius"),
                FilletStyle::Curvature => Some("a curvature fillet"),
            };
            if let Some(other) = other {
                return Err(format!("{n} is {other}: change its size in the fillet"));
            }
            if edge_radii.is_empty() {
                return own("radius", radius);
            }
            let i = picked_round(s, point, body, &r.behind.name, &f.edge_names)
                .filter(|i| *i < edge_radii.len())
                .ok_or("which edge's round this is cannot be told: change the fillet's radii in the fillet itself")?;
            Ok(Own { field: "radius", old: edge_radii[i].clone(), edge: Some(i) })
        }
        FeatureKind::Chamfer { distance2: Some(_), .. } => Err(format!("{n} sets two distances: change them in the chamfer")),
        FeatureKind::Chamfer { angle: Some(_), .. } => Err(format!("{n} sets a distance and an angle: change them in the chamfer")),
        FeatureKind::VertexChamfer { distance2, distance3, .. } if distance2.is_some() || distance3.is_some() => {
            Err(format!("{n} sets a distance along each edge: change them in the vertex chamfer"))
        }
        FeatureKind::Chamfer { distance, .. } | FeatureKind::VertexChamfer { distance, .. } => own("distance", distance),
        FeatureKind::Hole { thread: Some(thread), .. } => {
            Err(format!("{n} is tapped {thread}: its drill follows the thread, so change the thread's size in the hole"))
        }
        FeatureKind::Hole { hardware: Some(_), .. } => {
            Err(format!("{n} is the mounting hole of press-in hardware: its size follows the hardware, so change the hardware"))
        }
        FeatureKind::Hole { diameter, hole, .. } => {
            // Only the drill's wall carries the drill's diameter: a seat or a tip has sizes of its own.
            let drill = solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), diameter, Kind::Length).ok();
            let wall = face_surface_named(s, point, body, &r.behind.name);
            let on_drill = matches!((wall, drill), (Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }), Some(d)) if (2.0 * radius - d).abs() <= 1e-6 * d.max(1.0));
            if on_drill {
                return own("diameter", diameter);
            }
            let part = match hole {
                HoleKind::Counterbore { .. } => "its counterbore",
                HoleKind::Countersink { .. } => "its countersink",
                _ => "its floor, tip or seat",
            };
            Err(format!("that face of {n} is {part}: Resize sets the drill's diameter from the drill's wall, so change the rest in the hole"))
        }
        FeatureKind::Import { .. } | FeatureKind::MeshImport { .. } => {
            Err(format!("that face is a face of the base feature {n}, which has no sizes: Press Pull, Offset Face or Transform Face changes it"))
        }
        _ => Err(format!("that face is a face of {n}, which has no size Resize sets: Press Pull or Offset Face moves the face")),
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
/// Empty for a face with none. `point` and `body` are where the model shows them, as the viewport
/// picks them: a body of a moved component is read in its own frame, as `solid.resize` reads its
/// pick.
pub fn resize_sizes(s: &Session, point: Vec3, body: Option<&str>) -> Vec<(String, String)> {
    let frame = body.and_then(|b| s.body_frames().iter().find(|(world, ..)| world == b).map(|(_, own, _)| own.clone()));
    let (point, own) = match (body, frame) {
        (Some(b), Some(own)) => (crate::frames::in_body_frame(s, b, point).unwrap_or(point), Some(own)),
        _ => (point, body.map(str::to_string)),
    };
    let body = own.as_deref();
    let Ok(r) = resized_feature(s, point, body) else { return Vec::new() };
    let mut out = Vec::new();
    if let Ok(own) = own_size(s, &r, point, body) {
        out.push((own.field.to_string(), own.old.to_string()));
    }
    if let Some(Feature { kind: FeatureKind::Pattern { pattern, .. }, .. }) = &r.pattern {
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
    let r = resized_feature(s, face, body).map_err(|e| bad(cmd, e))?;
    if let Some(what @ ("count" | "count1" | "count2")) = p.get("what").and_then(Value::as_str) {
        let pattern = r.pattern.as_ref().ok_or_else(|| bad(cmd, "no pattern copies that face, so it has no count"))?;
        return set_count(s, cmd, pattern, what, &value);
    }
    let own = own_size(s, &r, face, body).map_err(|e| bad(cmd, e))?;
    let f = r.own.as_ref().map_err(|e| bad(cmd, e.clone()))?;
    let field = own.field;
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
    // The size the face has already: nothing to edit, and no undo step. The same text, or two
    // plain numbers of one value read as the feature reads them (`new` as stored, a bare number in
    // mm); a formula is set even where its value is the same, since it names other parameters.
    let values = s.doc.evaluation_values();
    let read = |e: &Expr| solidcraft_doc::Document::eval_as_features(&values, e, Kind::Length).ok();
    let new_expr = Expr::new(new.clone());
    if same_value(&own.old, &new_expr, || read(&own.old).is_some_and(|old| Some(old) == read(&new_expr))) {
        return Ok(unchanged(f, field, own.old.as_ref(), &new));
    }
    let mut set = json!({});
    match (&f.kind, own.edge) {
        (FeatureKind::Fillet { edge_radii, .. }, Some(i)) => {
            let mut radii = edge_radii.clone();
            if let Some(r) = radii.get_mut(i) {
                *r = Expr::new(new.clone());
            }
            set["edge_radii"] = json!(radii);
            // `radius` stays the first edge's.
            if i == 0 {
                set["radius"] = json!(new);
            }
        }
        _ => set[field] = json!(new),
    }
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    let out = (edit.run)(s, &json!({"feature": f.id, "set": set}))?;
    Ok(json!({
        "feature": f.id,
        "edited": f.name,
        "field": field,
        "old": own.old.to_string(),
        "new": new,
        "recomputed": out.get("recomputed"),
        "restored": out.get("restored"),
        "failing": out.get("failing").cloned().unwrap_or_else(|| json!([])),
    }))
}

/// Is `new` the value `old` is, so that setting it changes nothing: the same text, or two plain
/// numbers (with units) that `equal` reads alike. A formula is never the same as another text,
/// whatever its value: it names other parameters, so setting it changes what follows them.
fn same_value(old: &Expr, new: &Expr, equal: impl FnOnce() -> bool) -> bool {
    old.as_str().trim() == new.as_str().trim()
        || (solidcraft_doc::expr::is_literal(old.as_str()) && solidcraft_doc::expr::is_literal(new.as_str()) && equal())
}

/// The reply to a Resize to the size `feature` has already: the design is not edited, so
/// nothing is evaluated again and no undo step is recorded.
fn unchanged(feature: &Feature, field: &str, old: &str, new: &str) -> Value {
    json!({
        "feature": feature.id,
        "edited": feature.name,
        "field": field,
        "old": old,
        "new": new,
        "recomputed": 0,
        "restored": 0,
        "failing": [],
    })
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
    // The count the pattern has already: nothing to edit, and no undo step.
    if same_value(old, value, || {
        solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), old, Kind::Unitless).is_ok_and(|old| old == n)
    }) {
        return Ok(unchanged(pattern, field, old.as_ref(), value.as_ref()));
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
        "failing": out.get("failing").cloned().unwrap_or_else(|| json!([])),
    }))
}
