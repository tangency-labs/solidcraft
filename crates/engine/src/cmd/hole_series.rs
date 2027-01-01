//! `solid.hole_series`: the same axes drilled once into each of several bodies (#23888), each body
//! a stage with its own size, depth, hole shape and thread: a screw's clearance hole through a
//! plate and a spacer, its tapped hole in the block below. The feature is
//! `FeatureKind::HoleSeries`, evaluated in `crates/doc/src/eval_hole_series.rs`; every refusal made
//! before evaluation is in [`check`], which every writer of the feature runs.

use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::thread_forms::ThreadHand;
use solidcraft_doc::{
    BodyName, Expr, FacePick, FeatureKind, HoleKind, HoleSeriesFace, HoleSeriesSource, HoleSeriesStage, ModelState, SketchId, SketchPoints,
};

use super::CommandSpec;
use super::features::{
    CLEARANCE_FITS, HeadRecess, add_feature, brief, check_expr, clearance_diameter, feature_sketch, head_recess, runout_param, sketch_hole_points,
};
use crate::params::{bad, expr, expr_problem, req_expr, str_, string_list, vec3};
use crate::schema::hole_series::{HoleSeriesParams, HoleSeriesResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const HOLE_SERIES_CONTRACT: TypedContract<HoleSeriesParams> = TypedContract::new();

/// The most stages one series has.
const MAX_STAGES: usize = 64;
/// The most axes one series follows: sketch points, or round holes.
const MAX_AXES: usize = 1000;

const HELP: &str = concat!(
    "sketch: id|name + points?: [sketch point ids] (default: every hole point of the sketch) + flip?: bool (one axis at each sketch point, perpendicular to the sketch, drilled into the stage bodies' material; flip drills the other way) | faces: [[x,y,z] | {point: [x,y,z], body?: name}] + flip?: bool (the axes of existing round holes, each picked by a point on its wall (body names the body holding it; none: any body); the series runs from them towards the stage bodies and follows them when they move; a body that holds a picked hole cannot be a stage); \
stages: [stage] (1 to 64, drilled in this order, each body once; a stage is {body, diameter | thread | clearance, ...}: body: name (the body this stage drills, and the only body it cuts); diameter | thread (a tapped hole, drilled with the tap maker's tabulated drill; a diameter given with it chooses another drill) | clearance: \"M6\" with fit?: close|normal|loose (ISO 273); head?: \"ISO 4762\" | \"ISO 7380-1\" | \"ISO 10642\" with clearance (the recess the screw's head sits in) and head_gap?: length; depth?: length (from where the axis enters this body, default through this body: air gaps between bodies change nothing); type?: simple|drilled|counterbore|countersink; tip_angle?; cb_diameter?, cb_depth?, bridge? (counterbore); cs_diameter?, cs_angle? (countersink); thread_depth?; hand?: right|left; thread_class?; modeled?: bool; ease_out?: expr|standard|short, each as solid.hole's). A stage the axes miss, or whose holes remove nothing, is told in the warning and the other stages still cut. Not for mesh or sheet metal bodies",
    feature_common_doc!(),
);

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("solid.hole_series", "Hole Series", crate::checked!("solid.hole_series", hole_series))
    .begins_edit()
    .at("SOLID", "CREATE")
    .icon("hole")
    .contract(&HOLE_SERIES_CONTRACT)
    .output(output_schema_for::<HoleSeriesResult>)
    .params(HELP)];

/// The keys a stage takes.
const STAGE_KEYS: &[&str] = &[
    "body",
    "diameter",
    "thread",
    "clearance",
    "fit",
    "head",
    "head_gap",
    "depth",
    "type",
    "cb_diameter",
    "cb_depth",
    "cs_diameter",
    "cs_angle",
    "tip_angle",
    "bridge",
    "thread_depth",
    "hand",
    "thread_class",
    "modeled",
    "ease_out",
];

/// Whether `p` has a value (not `null`) for `key`.
fn given(p: &Value, key: &str) -> bool {
    p.get(key).is_some_and(|v| !v.is_null())
}

/// The axes from the points of a sketch.
fn sketch_source(s: &Session, p: &Value, cmd: &str, flip: bool) -> Result<HoleSeriesSource> {
    let sketch = feature_sketch(s, p, cmd)?;
    // No points named: every sketch point a hole goes at (standalone points and circle centres).
    let ids = if given(p, "points") { string_list(cmd, p, "points")? } else { sketch_hole_points(s, sketch) };
    if ids.is_empty() || ids.len() > MAX_AXES {
        return Err(bad(cmd, format!("`points` must list 1…{MAX_AXES} sketch point ids")));
    }
    let st = s.model.state();
    let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
    if let Some(id) = ids.iter().find(|id| !ss.sketch.points.iter().any(|q| &q.id == *id)) {
        return Err(bad(cmd, format!("no point `{id}` in the sketch")));
    }
    Ok(HoleSeriesSource::SketchPoints {
        points: SketchPoints { sketch: SketchId(sketch), ids, flip, single: false, onto_face: false, legacy_face_roles: false },
    })
}

/// The picked walls of round holes: a point, or `{point, body?}`.
fn face_picks(p: &Value, cmd: &str) -> Result<Vec<HoleSeriesFace>> {
    let list = p.get("faces").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`faces` must be a list of points on the walls of round holes"))?;
    if list.is_empty() || list.len() > MAX_AXES {
        return Err(bad(cmd, format!("`faces` must pick 1…{MAX_AXES} round holes, not {}", list.len())));
    }
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            let point = vec3(v)
                .or_else(|| v.get("point").and_then(vec3))
                .ok_or_else(|| bad(cmd, format!("`faces[{i}]` must be a point [x, y, z] or {{point: [x, y, z], body?}}")))?;
            let body = match v.get("body") {
                None | Some(Value::Null) => None,
                Some(Value::String(b)) if !b.trim().is_empty() => Some(BodyName(b.trim().to_string())),
                Some(_) => return Err(bad(cmd, format!("`faces[{i}].body` must name a body"))),
            };
            Ok(HoleSeriesFace { face: FacePick(point), body })
        })
        .collect()
}

/// Stage `n` as the hole of its body: what `solid.hole` makes of the same keys.
fn stage(s: &Session, cmd: &str, n: usize, v: &Value) -> Result<HoleSeriesStage> {
    let at = |what: String| bad(cmd, format!("`stages[{n}]`: {what}"));
    let Some(o) = v.as_object() else { return Err(at("a stage is an object {body, diameter | thread | clearance, ...}".into())) };
    if let Some(k) = o.keys().find(|k| !STAGE_KEYS.contains(&k.as_str())) {
        return Err(at(format!("unknown key `{k}`")));
    }
    let body = str_(v, "body").map(str::trim).filter(|b| !b.is_empty()).ok_or_else(|| at("`body` must name the body this stage drills".into()))?;
    let thread = str_(v, "thread").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let evaluated = thread.as_deref().map(|t| s.doc.eval_thread_designation(t, &s.doc.param_values().0));
    let hand = match str_(v, "hand") {
        None | Some("right") => ThreadHand::Right,
        Some("left") => ThreadHand::Left,
        Some(h) => return Err(at(format!("unknown hand `{h}` (right or left)"))),
    };
    if thread.is_none() && hand != ThreadHand::Right {
        return Err(at("`hand` needs `thread` (a tapped hole)".into()));
    }
    let tapped = match &evaluated {
        Some(t) => Some(super::threads::tapped_thread(t).map_err(at)?),
        None => None,
    };
    let thread_class = match v.get("thread_class") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) => Some(c.trim().to_string()).filter(|c| !c.is_empty()),
        Some(_) => return Err(at("`thread_class` must be text, such as \"6H\"".into())),
    };
    match (&thread_class, &tapped) {
        (None, _) => {}
        (Some(_), None) => return Err(at("`thread_class` needs `thread` (a tapped hole)".into())),
        (Some(class), Some(tapped)) => tapped.check_tapped_class(class).map_err(at)?,
    }
    let thread_depth = match v.get("thread_depth") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_expr(cmd, v, "thread_depth")?),
    };
    let modeled = match v.get("modeled") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(at("`modeled` must be true or false".into())),
    };
    if modeled && thread.is_none() {
        return Err(at("`modeled` needs `thread` (a tapped hole)".into()));
    }
    let ease_out = runout_param(s, v, cmd, "ease_out")?;
    if ease_out.is_some() && !modeled {
        return Err(at("`ease_out` is cut only on a modelled thread (`modeled: true`)".into()));
    }
    if let Some(d) = &thread_depth {
        if thread.is_none() {
            return Err(at("`thread_depth` requires `thread` (a tapped hole)".into()));
        }
        let depth = s.doc.eval(d, Kind::Length).map_err(|e| at(format!("`thread_depth`: {e}")))?;
        if !depth.is_finite() || depth <= 0.0 {
            return Err(at("`thread_depth` must be finite and positive".into()));
        }
    }
    // The diameter: given, or the tap drill of the thread, or an ISO 273 clearance hole for a bolt size.
    if matches!(v.get("diameter"), Some(Value::Number(_))) && expr(v, "diameter").is_none() {
        return Err(at(format!("`diameter` {}", expr_problem(v.get("diameter")))));
    }
    let auto_thread_diameter =
        expr(v, "diameter").is_none() && str_(v, "clearance").is_none() && thread.as_deref().is_some_and(|t| solidcraft_doc::read_thread(t).is_err());
    let diameter = match (expr(v, "diameter"), &tapped, str_(v, "clearance")) {
        (Some(d), _, _) => d,
        (None, _, Some(c)) => {
            let fit = str_(v, "fit").unwrap_or("normal").to_ascii_lowercase();
            if !CLEARANCE_FITS.contains(&fit.as_str()) {
                return Err(at(format!("`fit` must be close, normal or loose, not `{}`", brief(&fit))));
            }
            let d = clearance_diameter(c, &fit).ok_or_else(|| at(format!("no clearance hole for `{c}` ({fit} fit): M1.6 to M64")))?;
            Expr::new(format!("{d} mm"))
        }
        (None, Some(tapped), None) => Expr::new(format!("{} mm", tapped.tap_drill().map_err(at)?)),
        (None, None, None) => return Err(at("needs `diameter`, `thread` (a tapped hole) or `clearance` (a bolt size)".into())),
    };
    check_expr(s, &diameter, Kind::Length, cmd, "diameter")?;
    if let Some(tapped) = &tapped
        && (expr(v, "diameter").is_some() || str_(v, "clearance").is_some())
    {
        let with_unit = s.doc.with_design_unit(&diameter, Kind::Length);
        let given = s.doc.eval(&with_unit, Kind::Length).map_err(|e| at(format!("`diameter`: {e}")))?;
        tapped.check_drill(given, thread_class.as_deref()).map_err(at)?;
    }
    if given(v, "depth") && expr(v, "depth").is_none() {
        return Err(at(format!("`depth` {}", expr_problem(v.get("depth")))));
    }
    let depth = expr(v, "depth");
    if let Some(d) = &depth {
        check_expr(s, d, Kind::Length, cmd, "depth")?;
    }
    let get = |k: &str| req_expr(cmd, v, k);
    let bridge = match (expr(v, "bridge"), v.get("bridge")) {
        (Some(b), _) => Some(b),
        (None, None | Some(Value::Null)) => None,
        (None, bridge) => return Err(at(format!("`bridge` {}", expr_problem(bridge)))),
    };
    // A counterbore or countersink sized to the screw's head: `head` with `clearance`.
    let head = head_recess(s, cmd, v, str_(v, "clearance"), None)?;
    let head_type = match &head {
        Some(HeadRecess::Counterbore(..)) => Some("counterbore"),
        Some(HeadRecess::Countersink(_)) => Some("countersink"),
        None => None,
    };
    if let (Some(wanted), Some(given)) = (head_type, str_(v, "type"))
        && given != wanted
    {
        return Err(at(format!("this `head` needs `type: {wanted}` (the default with it)")));
    }
    let hole = match str_(v, "type").unwrap_or(head_type.unwrap_or("simple")) {
        "simple" => match expr(v, "tip_angle") {
            Some(t) if depth.is_some() => HoleKind::Drilled { tip_angle: t },
            _ => HoleKind::Simple,
        },
        "drilled" => HoleKind::Drilled { tip_angle: expr(v, "tip_angle").unwrap_or_else(|| "118 deg".into()) },
        "counterbore" => {
            let given = |k: &str| !matches!(v.get(k), None | Some(Value::Null));
            let (cb_diameter, cb_depth) = match &head {
                Some(HeadRecess::Counterbore(d, h)) => {
                    (if given("cb_diameter") { get("cb_diameter")? } else { d.clone() }, if given("cb_depth") { get("cb_depth")? } else { h.clone() })
                }
                _ => (get("cb_diameter")?, get("cb_depth")?),
            };
            HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle: expr(v, "tip_angle"), bridge: bridge.clone() }
        }
        "countersink" => HoleKind::Countersink {
            cs_diameter: match &head {
                Some(HeadRecess::Countersink(d)) if matches!(v.get("cs_diameter"), None | Some(Value::Null)) => d.clone(),
                _ => get("cs_diameter")?,
            },
            cs_angle: match v.get("cs_angle") {
                None | Some(Value::Null) => "90 deg".into(),
                Some(Value::String(t)) if t.trim().is_empty() => "90 deg".into(),
                Some(_) => req_expr(cmd, v, "cs_angle")?,
            },
            tip_angle: expr(v, "tip_angle"),
            head_clearance: None,
        },
        other => return Err(at(format!("unknown hole type `{other}`"))),
    };
    match (&hole, &bridge) {
        (HoleKind::Counterbore { .. }, Some(b)) => check_expr(s, b, Kind::Length, cmd, "bridge")?,
        (_, Some(_)) => return Err(at("`bridge` needs `type: counterbore`".into())),
        _ => {}
    }
    Ok(HoleSeriesStage {
        body: BodyName(body.to_string()),
        diameter,
        depth,
        hole,
        thread,
        auto_thread_diameter,
        thread_depth,
        hand,
        thread_class,
        modeled,
        ease_out,
    })
}

/// The feature the parameters `p` ask for.
fn feature_kind(s: &Session, p: &Value, cmd: &str) -> Result<FeatureKind> {
    let flip = match p.get("flip") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`flip` must be true or false")),
    };
    let source = match (given(p, "sketch"), given(p, "faces")) {
        (true, true) => return Err(bad(cmd, "give `sketch` (the points of a sketch) or `faces` (existing round holes), not both")),
        (false, false) => return Err(bad(cmd, "needs `sketch` (the points of a sketch) or `faces` (the walls of existing round holes)")),
        (true, false) => sketch_source(s, p, cmd, flip)?,
        (false, true) => {
            if given(p, "points") {
                return Err(bad(cmd, "`points` goes with `sketch`, not with `faces`"));
            }
            HoleSeriesSource::CylinderFaces { faces: face_picks(p, cmd)?, flip }
        }
    };
    let list = p
        .get("stages")
        .and_then(Value::as_array)
        .ok_or_else(|| bad(cmd, "`stages` must be a list of the bodies to drill, each {body, diameter | thread | clearance, ...}"))?;
    if list.is_empty() || list.len() > MAX_STAGES {
        return Err(bad(cmd, format!("`stages` must hold 1 to {MAX_STAGES} stages, not {}", list.len())));
    }
    let stages = list.iter().enumerate().map(|(n, v)| stage(s, cmd, n, v)).collect::<Result<Vec<_>>>()?;
    Ok(FeatureKind::HoleSeries { source, stages })
}

/// A length's value now, in mm (a bare number means the design's unit).
fn length_now(s: &Session, e: &Expr, what: &str, cmd: &str) -> Result<f64> {
    let typed: Expr = s.doc.with_design_unit(e, Kind::Length).into();
    let v = s.doc.eval(&typed, Kind::Length).map_err(|err| bad(cmd, format!("{what}: {err}")))?;
    if v.is_finite() { Ok(v) } else { Err(bad(cmd, format!("{what} must be a finite length"))) }
}

/// Every refusal made before evaluation, for the feature `kind` against the model `st` it would
/// be added to (the command: the model now; `timeline.edit`: the state before the feature).
/// Changes nothing.
pub(crate) fn check(s: &Session, st: &ModelState, kind: &FeatureKind) -> Result<()> {
    check_with_model(s, st, kind, true)
}

/// Validates a Hole Series feature, optionally skipping `st` body/sketch lookups when the history
/// marker is rolled back ahead of dependencies whose names are not changing during an edit.
pub(crate) fn check_with_model(s: &Session, st: &ModelState, kind: &FeatureKind, check_model: bool) -> Result<()> {
    let cmd = "solid.hole_series";
    let FeatureKind::HoleSeries { source, stages } = kind else { return Ok(()) };
    if stages.is_empty() || stages.len() > MAX_STAGES {
        return Err(bad(cmd, format!("a hole series needs 1 to {MAX_STAGES} stages, not {}", stages.len())));
    }
    for (n, stage) in stages.iter().enumerate() {
        let name = stage.body.0.as_str();
        if stages[..n].iter().any(|q| q.body == stage.body) {
            return Err(bad(cmd, format!("`{name}` is a stage twice: each body takes one stage")));
        }
        if check_model {
            let Some(body) = st.body(name) else { return Err(bad(cmd, format!("no body named {name}"))) };
            if body.body.is_mesh() {
                return Err(bad(cmd, format!("{name} is a mesh body: a hole series needs a solid")));
            }
            if st.surface_sheets.iter().any(|sheet| sheet.body == name) {
                return Err(bad(cmd, format!("{name} is a sheet metal body: a hole series works on solid bodies")));
            }
        }
        let d = length_now(s, &stage.diameter, &format!("stages[{n}] diameter"), cmd)?;
        if d <= 0.0 {
            return Err(bad(cmd, format!("stages[{n}]: the diameter must be more than 0, not {d} mm")));
        }
    }
    match source {
        HoleSeriesSource::SketchPoints { points } => {
            if check_model && st.sketch(points.sketch.0).is_none() {
                return Err(bad(cmd, format!("sketch {} must come earlier in the timeline", points.sketch)));
            }
            if points.ids.is_empty() || points.ids.len() > MAX_AXES {
                return Err(bad(cmd, format!("a hole series needs 1…{MAX_AXES} sketch points")));
            }
        }
        HoleSeriesSource::CylinderFaces { faces, .. } => {
            if faces.is_empty() || faces.len() > MAX_AXES {
                return Err(bad(cmd, format!("a hole series follows 1…{MAX_AXES} round holes, not {}", faces.len())));
            }
            for face in faces {
                let Some(held) = &face.body else { continue };
                if check_model && st.body(&held.0).is_none() {
                    return Err(bad(cmd, format!("no body named {}", held.0)));
                }
                if stages.iter().any(|stage| stage.body == *held) {
                    return Err(bad(
                        cmd,
                        format!("{} holds a hole the series follows, so it cannot be a stage: a series drills the other bodies", held.0),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn hole_series(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.hole_series";
    let kind = feature_kind(s, p, cmd)?;
    let bodies: Vec<String> = match &kind {
        FeatureKind::HoleSeries { stages, .. } => stages.iter().map(|stage| stage.body.0.clone()).collect(),
        _ => Vec::new(),
    };
    let st = s.model.state();
    check(s, &st, &kind)?;
    drop(st);
    let mut reply = add_feature(s, p, kind)?;
    with_stages(&mut reply, &bodies);
    Ok(reply)
}

/// Adds to the reply, for each stage in order, its body and whether the series changed it.
fn with_stages(reply: &mut Value, bodies: &[String]) {
    let changed: Vec<String> =
        reply.get("changed_bodies").and_then(Value::as_array).into_iter().flatten().filter_map(|b| b.as_str().map(str::to_string)).collect();
    let stages: Vec<Value> = bodies.iter().map(|b| json!({"body": b, "cut": changed.contains(b)})).collect();
    if let Some(o) = reply.as_object_mut() {
        o.insert("stages".into(), stages.into());
    }
}

#[cfg(test)]
#[path = "hole_series_tests.rs"]
mod tests;
